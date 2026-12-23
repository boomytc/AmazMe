// The native desktop exercises the real session contract with an isolated worker and a local test provider.

import assert from "node:assert/strict";
import { symlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { it } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import {
	BACKGROUND_CONTEXT as context,
	createHost,
	type PiRoamPrincipal,
	Question,
	SessionRequestWrites,
	sessionOf,
	type WorkspaceId,
	webSocketLink,
} from "@earendil-works/pi-roam/v1";
import type { ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import { DocumentKind } from "@earendil-works/pi-roam/v1/markdown-documents";
import { type McpServerId, McpServerKind } from "@earendil-works/pi-roam/v1/mcp";
import { raiseAsServer, Things } from "@earendil-works/pi-roam/v1/server";
import { SignIns } from "@earendil-works/pi-roam/v1/server/sign-in";
import {
	owner,
	TEST_MODEL_PROVIDER,
	testModelProvider,
	testServer,
	thingsStore,
} from "@earendil-works/pi-roam/v1/testing";
import type { EntryRecord } from "@earendil-works/pi-roam/v1/web";
import { ThingRequest } from "@earendil-works/pi-roam/v1/worker";
import { desktop, messageRows } from "../scripts/desktop-session.ts";
import { LINK_PROTOCOL, TOKEN_PROTOCOL } from "../src/app.ts";
import { AskElevation } from "../src/things/request-builtins.ts";
import { browse, oauthMcp } from "./mcp/oauth-server.ts";

it("native client signs in, sends once, switches, resumes and archives its own session (slow)", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, context);
	t.after(() => server.close(context));
	const by = await owner(server, context);
	const workspace = (await thingsStore(server.host, context)).pi;
	await testModelProvider(server, { workspace, by, script: ["一条回复", "附件已收到"] }, context);
	const events: Record<string, unknown>[] = [];
	const { token } = await server.host.root(
		async (ctx) =>
			(await ctx.get(SignIns, {})).issue(
				{ person: by.person, name: by.name, provider: "test", subject: by.person, label: "test", kind: "browser" },
				ctx,
			),
		context,
	);
	const client = createHost<PiRoamPrincipal>({ onError: () => {}, readyTimeout: 10000 });
	const socket = new WebSocket(`ws://127.0.0.1:${server.port}/chord`, [LINK_PROTOCOL, TOKEN_PROTOCOL + token]);
	client.connect(webSocketLink(socket), { principal: { kind: "server" } }, context);
	await client.load([], context);
	const bridge = await desktop(client, context, (e) => events.push(e), `http://127.0.0.1:${server.port}`);
	t.after(async () => {
		await bridge.close();
		await client.close(context);
	});
	const latest = (name: string) => events.findLast((e) => e.event === name);
	const model = (latest("models")?.models as ModelChoice[])[0];
	assert.ok(model);
	await assert.rejects(bridge.command({ op: "send", id: "stale", text: "wrong", model }));
	await bridge.command({ op: "send", text: "你好", model });
	const id = latest("sent")?.id as string;
	assert.ok(id);
	const rows = () => latest("view")?.rows as { role: string; text: string }[] | undefined;
	for (let i = 0; i < 300 && !rows()?.some((r) => r.text === "一条回复"); i++) await sleep(50);
	assert.deepEqual(
		rows()?.map((x) => x.text),
		["你好", "一条回复"],
	);
	await bridge.command({ op: "older", id, before: 1000000 });
	assert.deepEqual(
		(latest("older")?.rows as { text: string }[]).map((x) => x.text),
		["你好", "一条回复"],
	);
	await bridge.command({ op: "open", id: "" });
	await assert.rejects(bridge.command({ op: "send", id, text: "wrong", model }));
	await bridge.command({ op: "open", id });
	assert.equal(latest("selected")?.id, id);
	assert.equal(rows()?.at(-1)?.text, "一条回复");
	await bridge.command({ op: "export", id });
	assert.equal(latest("export")?.text, "## 我\n\n你好\n\n## AmazMe\n\n一条回复");
	await bridge.command({ op: "changes", id });
	assert.ok(latest("changes"));
	await assert.rejects(bridge.command({ op: "patch", id, path: "unknown" }));
	await bridge.command({ op: "history", id });
	const main = latest("history")?.main as string;
	const turns = latest("history")?.turns as { name: string; id: string }[];
	assert.equal(turns[0].name, "你好");
	await assert.rejects(bridge.command({ op: "branch", id, text: "unknown" }));
	await bridge.command({ op: "fork", id, text: turns[0].id });
	await bridge.command({ op: "history", id });
	assert.notEqual(latest("history")?.main, main);
	await bridge.command({ op: "branch", id, text: main });
	assert.equal(rows()?.at(-1)?.text, "一条回复");
	await bridge.command({ op: "rename", id, text: "查找会话" });
	await bridge.command({ op: "search", text: "一条回复" });
	assert.ok((latest("hits")?.hits as { id: string }[]).some((x) => x.id === id));
	await bridge.command({ op: "inbox" });
	assert.deepEqual(latest("inbox")?.items, []);
	await assert.rejects(bridge.command({ op: "grant", id: "missing" }));
	await bridge.command({ op: "default", id: workspace, model });
	assert.ok(latest("saved"));
	await bridge.command({ op: "providers" });
	assert.ok((latest("providers")?.items as { id: string }[]).some((p) => p.id === "deepseek"));
	await assert.rejects(bridge.command({ op: "loginstart", id: "unknown", method: "api_key" }));
	const login = () => latest("login")?.step as { id: string; prompt: string; kind: string; status: string } | null;
	await bridge.command({ op: "loginstart", id: "deepseek", method: "api_key" });
	for (let n = 0; n < 100 && !login()?.prompt; n++) await sleep(30);
	assert.equal(login()?.kind, "secret");
	const pending = login()!;
	await assert.rejects(bridge.command({ op: "loginsave", id: pending.id }));
	await assert.rejects(bridge.command({ op: "loginanswer", id: pending.id, prompt: "old", text: "test" }));
	await bridge.command({ op: "logincancel", id: pending.id });
	assert.equal(login(), null);
	await bridge.command({ op: "loginstart", id: "deepseek", method: "api_key" });
	for (let n = 0; n < 100 && !login()?.prompt; n++) await sleep(30);
	assert.notEqual(login()?.id, pending.id);
	await assert.rejects(bridge.command({ op: "logincancel", id: pending.id }));
	const saving = login()!;
	const value = "desktop-credential-fixture";
	await bridge.command({ op: "loginanswer", id: saving.id, prompt: saving.prompt, text: value });
	for (let n = 0; n < 100 && login()?.status !== "done"; n++) await sleep(30);
	assert.equal(login()?.status, "done");
	await assert.rejects(bridge.command({ op: "loginsave", id: saving.id, text: "x".repeat(201) }));
	await bridge.command({ op: "loginsave", id: saving.id, text: "本地验证" });
	await assert.rejects(bridge.command({ op: "loginsave", id: saving.id }));
	assert.equal(login(), null);
	assert.equal(JSON.stringify(events).includes(value), false);
	const compatible = {
		op: "loginstart",
		id: "compatible",
		method: "api_key",
		form: { choice: "compatible", api: "openai-completions", value: "http://127.0.0.1:11434/v1" },
	};
	await assert.rejects(bridge.command({ ...compatible, form: { ...compatible.form, value: "file:///tmp" } }));
	await assert.rejects(bridge.command({ ...compatible, form: { ...compatible.form, api: "unknown" } }));
	await bridge.command(compatible);
	for (let n = 0; n < 100 && !login()?.prompt; n++) await sleep(30);
	assert.equal(login()?.kind, "secret");
	await bridge.command({ op: "logincancel", id: login()!.id });
	const raised = await server.host.root(
		async (ctx) =>
			raiseAsServer(
				await ctx.get(Things, {}),
				Question,
				{
					workspace: id as WorkspaceId,
					input: { question: "是否继续？", choices: ["继续", "取消"] },
					why: "测试",
					by: { kind: "agent", session: sessionOf(id as WorkspaceId) },
					to: [by.person],
				},
				ctx,
			),
		context,
	);
	await bridge.command({ op: "inbox" });
	await assert.rejects(bridge.command({ op: "grant", id: raised.request }));
	await bridge.command({ op: "answer", id: raised.request, text: "继续" });
	await assert.rejects(bridge.command({ op: "answer", id: raised.request, text: "继续" }));
	const session = sessionOf(id as WorkspaceId);
	const ask = async (type: string, input: Record<string, string>, invocation: string) =>
		server.host.root(
			async (ctx) => {
				const writes = await ctx.get(SessionRequestWrites, { session });
				return writes.raise(
					{
						type,
						workspace: id as WorkspaceId,
						input,
						why: "验证请求表单",
						origin: { conversation: "1", toolCall: `form_${invocation}` },
						invocation,
					},
					ctx,
				);
			},
			context,
			{ principal: { kind: "worker", session } },
		);
	const permission = await ask(AskElevation.name, {}, "1001");
	const creation = await ask(ThingRequest.name, { kind: DocumentKind.name }, "1002");
	await bridge.command({ op: "inbox" });
	await bridge.command({ op: "reviewrequest", id: permission.request });
	const grants = latest("requestform")?.options as { id: string }[];
	assert.ok(grants.some((v) => v.id === id));
	await assert.rejects(
		bridge.command({ op: "complete", id: permission.request, form: { choice: "stale", minutes: 60 } }),
	);
	await assert.rejects(bridge.command({ op: "complete", id: permission.request, form: { choice: id, minutes: -1 } }));
	await bridge.command({ op: "complete", id: permission.request, form: { choice: id, minutes: 15 } });
	await assert.rejects(bridge.command({ op: "complete", id: permission.request, form: { choice: id, minutes: 15 } }));
	await bridge.command({ op: "reviewrequest", id: creation.request });
	const makes = latest("requestform")?.options as { id: string }[];
	assert.ok(makes.some((v) => v.id === DocumentKind.name));
	await assert.rejects(
		bridge.command({ op: "complete", id: creation.request, form: { name: " ", choice: DocumentKind.name } }),
	);
	await bridge.command({
		op: "complete",
		id: creation.request,
		form: { name: "创建测试", choice: DocumentKind.name, value: "内容" },
	});
	await assert.rejects(
		bridge.command({ op: "complete", id: creation.request, form: { name: "重复", choice: DocumentKind.name } }),
	);
	const fake = await oauthMcp();
	t.after(() => fake.close());
	const target = (await (
		await thingsStore(server.host, context)
	).make(
		{
			kind: McpServerKind.name,
			name: "测试连接",
			workspace,
			input: { transport: { kind: "http", url: fake.url } },
			by: { kind: "person", person: by.person },
		},
		context,
	)) as McpServerId;
	const signIn = await ask("pi.mcp.sign-in", { server: target, workspace }, "1003");
	await bridge.command({ op: "inbox" });
	const mcpChoice = () => (latest("requestform")?.options as { field: string; id: string }[])[0];
	await bridge.command({ op: "reviewrequest", id: signIn.request });
	assert.equal(mcpChoice()?.field, "mcp");
	await bridge.command({ op: "complete", id: signIn.request, form: { choice: mcpChoice().id } });
	const link = () => (latest("login")?.step as { links: { id: string }[] } | null)?.links[0]?.id;
	for (let n = 0; n < 100 && !link(); n++) await sleep(40);
	assert.equal(new URL(link()!).origin, new URL(fake.url).origin);
	const redirect = await browse(link()!);
	assert.ok(redirect);
	await bridge.command({ op: "loginanswer", id: login()!.id, prompt: login()!.prompt, text: redirect });
	for (let n = 0; n < 100 && login()?.status !== "done"; n++) await sleep(40);
	assert.equal(login()?.status, "done");
	await bridge.command({ op: "loginsave", id: login()!.id });
	await assert.rejects(bridge.command({ op: "reviewrequest", id: signIn.request }));
	await bridge.command({ op: "startterm", id });
	const terminal = latest("attached")?.terminal as string;
	assert.ok(terminal);
	const waitFor = async (ok: () => boolean) => {
		for (let i = 0; i < 200 && !ok(); i++) await sleep(50);
		assert.ok(ok());
	};
	await waitFor(() => !!latest("screen"));
	await bridge.command({ op: "terminals", id });
	assert.ok((latest("terminals")?.items as { id: string }[]).some((r) => r.id === terminal));
	await bridge.command({ op: "resize", id, terminal, cols: 61, rows: 16 });
	await bridge.command({ op: "keys", id, terminal, text: "echo AMAZME-$((3+4))\r" });
	await waitFor(() => String(latest("screen")?.text).includes("AMAZME-7"));
	await bridge.command({
		op: "keys",
		id,
		terminal,
		text: "git init -q && echo review > desktop-change.txt && git add desktop-change.txt && echo DIFF-$((2+3))\r",
	});
	await waitFor(() => String(latest("screen")?.text).includes("DIFF-5"));
	await bridge.command({ op: "changes", id });
	assert.ok((latest("changes")?.files as { path: string }[]).some((f) => f.path === "desktop-change.txt"));
	await bridge.command({ op: "patch", id, path: "desktop-change.txt", text: String(latest("changes")?.revision) });
	assert.match(String(latest("patch")?.text), /\+review/);
	const screen = (which: string) => events.findLast((e) => e.event === "screen" && e.terminal === which);
	await bridge.command({ op: "startterm", id });
	const second = latest("attached")?.terminal as string;
	assert.notEqual(second, terminal);
	await waitFor(() => !!screen(second));
	await bridge.command({
		op: "keys",
		id,
		terminal: second,
		text: "printf '\\033[38;2;17;34;51mCOLOR-%d\\033[0m\\n' $((6*8))\r",
	});
	await waitFor(() => String(screen(second)?.text).includes("COLOR-48"));
	assert.ok(JSON.parse(String(screen(second)?.style)).runs.some((run: number[]) => run[2] === 0x112233));
	assert.ok(!String(screen(terminal)?.text).includes("COLOR-48"));
	await bridge.command({ op: "detach", id, terminal: second });
	await assert.rejects(bridge.command({ op: "keys", id, terminal: second, text: "x" }));
	await bridge.command({ op: "keys", id, terminal, text: "echo KEEP-$((5+4))\r" });
	await waitFor(() => String(screen(terminal)?.text).includes("KEEP-9"));
	await assert.rejects(bridge.command({ op: "restartterm", id, terminal: second }));
	const beforeReconnect = events.filter((e) => e.event === "screen" && e.terminal === second).length;
	await bridge.command({ op: "attachterm", id, terminal: second });
	const folder = latest("attached")?.folder;
	await waitFor(() => events.filter((e) => e.event === "screen" && e.terminal === second).length > beforeReconnect);
	await bridge.command({ op: "keys", id, terminal: second, text: "exit 0\r" });
	await waitFor(() => !!screen(second)?.ended);
	await bridge.command({ op: "restartterm", id, terminal: second });
	const restarted = latest("attached")?.terminal as string;
	assert.equal(latest("attached")?.replaces, second);
	assert.equal(latest("attached")?.folder, folder);
	assert.notEqual(restarted, second);
	await waitFor(() => !!screen(restarted));
	await assert.rejects(bridge.command({ op: "attachterm", id, terminal: second }));
	await bridge.command({ op: "endterm", id, terminal: restarted });
	await bridge.command({ op: "detach", id });
	await assert.rejects(bridge.command({ op: "keys", id, terminal, text: "x" }));
	await bridge.command({ op: "attachterm", id, terminal });
	await bridge.command({ op: "endterm", id, terminal });
	const attachment = join(server.home, "附件.txt");
	await writeFile(attachment, "这是附件的内容");
	await assert.rejects(bridge.command({ op: "send", id, paths: [server.home], text: "拒绝目录" }));
	await assert.rejects(bridge.command({ op: "withdraw", id, item: 9999 }));
	assert.deepEqual(latest("returned")?.items, []);
	await assert.rejects(bridge.command({ op: "take", id, item: 9999 }));
	await bridge.command({ op: "send", id, paths: [attachment], text: "请阅读", mode: "followUp" });
	await waitFor(() => !!rows()?.some((r) => r.role === "user" && r.text.includes("@附件.txt")));
	assert.ok(!rows()?.some((r) => r.text.includes("这是附件的内容")));
	await bridge.command({ op: "archive", id });
	await bridge.command({ op: "archives" });
	assert.ok((latest("archives")?.sessions as { id: string }[]).some((x) => x.id === id));
	await bridge.command({ op: "restore", id });
	await assert.rejects(bridge.command({ op: "create", text: "../secret" }));
	await bridge.command({ op: "create", text: server.home });
	assert.notEqual(latest("sessions")?.parent, workspace);
	const project = latest("sessions")?.parent as string;
	await writeFile(join(server.home, "demo.txt"), "中文内容");
	await symlink("demo.txt", join(server.home, "alias.txt"));
	await bridge.command({ op: "files", id: project });
	const path = join(String(latest("directory")?.folder), "demo.txt");
	assert.equal(latest("directory")?.local, true);
	await bridge.command({ op: "readfile", id: project, path });
	assert.equal(latest("file")?.text, "中文内容");
	await bridge.command({ op: "native", id: project, path, text: "trash" });
	assert.equal(latest("native")?.path, path);
	await assert.rejects(
		bridge.command({ op: "native", id: project, path: join(server.home, "alias.txt"), text: "trash" }),
	);
	await assert.rejects(bridge.command({ op: "files", id: project, path: "/" }));
	await assert.rejects(bridge.command({ op: "mkdir", id: project, text: "../escape" }));
	await bridge.command({ op: "mkdir", id: project, text: "新目录" });
	assert.ok((latest("directory")?.items as { name: string }[]).some((i) => i.name === "新目录"));
	await bridge.command({ op: "project", id: "" });
	await assert.rejects(bridge.command({ op: "native", id: project, path, text: "trash" }));
	assert.equal(latest("sessions")?.parent, workspace);
});

it("only exposes a document when the corresponding write succeeded", () => {
	const call = {
		role: "assistant",
		content: [
			{ type: "toolCall", name: "write", id: "x", arguments: { path: "notes/example.md", content: "一篇文稿" } },
		],
	};
	const result = {
		role: "toolResult",
		toolCallId: "x",
		toolName: "write",
		isError: false,
		content: [{ type: "text", text: "done" }],
	};
	const rows = (response: typeof result) =>
		messageRows([
			{ id: 1, model: [call] },
			{ id: 2, model: [response] },
		] as unknown as EntryRecord[]);
	assert.deepEqual(rows(result), [{ id: "2-0", role: "file", title: "example.md", text: "一篇文稿" }]);
	assert.equal(rows({ ...result, isError: true })[0].role, "tool");
	assert.equal(rows({ ...result, toolCallId: "y" })[0].role, "tool");
});

it("uses Ghostty mouse modes, styled UTF16 spans and local selection fallback", async () => {
	const { desktopFrame, pointerBytes, terminalEngine } = await import("../scripts/desktop-terminal.ts");
	const vt = (await terminalEngine()).terminal({ cols: 50, rows: 6, scrollback: 50 });
	try {
		const event = (action: string, key: string) =>
			pointerBytes(vt, JSON.stringify([action, key, 3, 2, 9, 18, false, false, 1]))
				.map((v) => new TextDecoder().decode(v))
				.join("");
		assert.equal(event("press", "left"), "");
		vt.write(
			new TextEncoder().encode("🙂中文\x1b[1;38;2;17;34;51;48;2;68;85;102mHELLO\x1b[0m\x1b[?1002h\x1b[?1006h"),
		);
		const frame = desktopFrame(vt);
		const { runs, mouse } = JSON.parse(frame.style);
		assert.equal(mouse, true);
		assert.deepEqual(runs[0], [4, 5, 0x112233, 0x445566, 1]);
		assert.equal(event("press", "left"), "\x1b[<0;4;3M");
		assert.equal(event("release", "left"), "\x1b[<0;4;3m");
		assert.equal(event("press", "wheelUp"), "\x1b[<64;4;3M");
		vt.write(new TextEncoder().encode("\x1b[?1002l"));
		assert.equal(event("press", "left"), "");
	} finally {
		vt.free();
	}
});

it("only exposes allowed browser links and the outstanding device-code step", async () => {
	const { loginView } = await import("../scripts/desktop-login.ts");
	const view = loginView(
		{
			status: "working",
			attempt: "test",
			prompt: {
				type: "select",
				prompt: "question",
				said: { kind: "known", key: "chooseMethod" },
				options: [{ option: "manual", label: { kind: "known", key: "pasteCode" } }],
			},
			notices: [
				{ type: "auth_url", url: "file:///tmp/blocked" },
				{ type: "auth_url", url: "https://bad:password@example.org/" },
				{ type: "device_code", verificationUri: "https://example.org/login", userCode: "DEVICE" },
			],
		} as unknown as import("@earendil-works/pi-roam/v1/auth").Attempt,
		{ name: "示例", method: "oauth" },
	);
	assert.equal(view.options[0]?.name, "改为粘贴验证码");
	assert.equal(view.code, "DEVICE");
	assert.deepEqual(view.links, [{ id: "https://example.org/login", name: "example.org" }]);
});
