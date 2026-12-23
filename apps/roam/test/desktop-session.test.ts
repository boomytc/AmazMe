// The native desktop exercises the real session contract with an isolated worker and a local test provider.
import assert from "node:assert/strict";
import { it } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { BACKGROUND_CONTEXT as context } from "@earendil-works/pi-roam/v1";
import type { ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import {
	owner,
	TEST_MODEL_PROVIDER,
	testModelProvider,
	testServer,
	thingsStore,
} from "@earendil-works/pi-roam/v1/testing";
import type { EntryRecord } from "@earendil-works/pi-roam/v1/web";
import { desktop, messageRows } from "../scripts/desktop-session.ts";

it("native client signs in, sends once, switches, resumes and archives its own session (slow)", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, context);
	t.after(() => server.close(context));
	const by = await owner(server, context);
	const workspace = (await thingsStore(server.host, context)).pi;
	await testModelProvider(server, { workspace, by, script: ["一条回复"] }, context);
	const events: Record<string, unknown>[] = [];
	const bridge = await desktop(await server.client(by, context), context, (e) => events.push(e));
	t.after(() => bridge.close());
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
	await bridge.command({ op: "archive", id });
	await bridge.command({ op: "archives" });
	assert.ok((latest("archives")?.sessions as { id: string }[]).some((x) => x.id === id));
	await bridge.command({ op: "restore", id });
	await assert.rejects(bridge.command({ op: "create", text: "../secret" }));
	await bridge.command({ op: "create", text: server.home });
	assert.notEqual(latest("sessions")?.parent, workspace);
	await bridge.command({ op: "project", id: "" });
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
