// Translate supported requests to explicit actions. A response always rereads its authority at the server.
import type { Context } from "@earendil-works/chord/context";
import {
	type Host,
	type PiRoamPrincipal,
	Question,
	Request,
	RequestInbox,
	type RequestView,
	withTicks,
} from "@earendil-works/pi-roam/v1";
import type { AttemptId } from "@earendil-works/pi-roam/v1/auth";
import { McpSignInRequest } from "../plugins/mcp/sign-in-request.ts";
import { AskElevation, ThingRequestForm } from "../src/things/request-builtins.ts";
import { type FormInput, requestForms } from "./desktop-forms.ts";
import type { desktopLogin } from "./desktop-login.ts";

export function card(row: RequestView) {
	const kind =
		row.type === Question.name
			? "question"
			: row.type === AskElevation.name
				? "elevation"
				: row.type === McpSignInRequest.name
					? "mcp"
					: row.type === ThingRequestForm.name
						? "make"
						: "other";
	const input = row.input as { choices?: string[] };
	return {
		id: row.request,
		kind,
		place: row.place.replace(/^Root › /, "").replace(/^Root$/, "本机"),
		asker: row.asker
			.replace(/'s agent$/, " 的智能体")
			.replace(/^Agent$/, "智能体")
			.replace(/^Plugin$/, "插件"),
		why: row.why,
		description:
			kind === "elevation"
				? "申请管理员权限"
				: kind === "make"
					? "请求创建资源"
					: kind === "mcp"
						? "登录 MCP 服务器"
						: row.description,
		choices: kind === "question" ? (input.choices ?? []) : [],
		available: row.available && row.canAnswer,
	};
}

export async function desktopInbox(
	client: Host<PiRoamPrincipal>,
	ctx: Context,
	emit: (e: Record<string, unknown>) => void,
	login: Awaited<ReturnType<typeof desktopLogin>>,
) {
	const forms = requestForms(client, ctx, login);
	const inbox = await client.get(RequestInbox, {}, ctx);
	let closed = false;
	let queue = Promise.resolve();
	let seen: RequestView[] = [];
	function refresh() {
		queue = queue
			.catch(() => {})
			.then(async () => {
				if (closed) return;
				const page = await inbox.actionablePage({ limit: 100 }, ctx);
				if (closed) return;
				seen = page.rows;
				emit({ event: "inbox", items: seen.map(card) });
			});
		return queue;
	}
	const watch = await inbox.revision.watch(ctx);
	watch.start(async (change) => {
		if (change.kind === "value") await refresh().catch(() => emit({ event: "inboxerror" }));
	});
	await refresh();
	async function answer(
		id: string,
		action: string,
		text?: string,
		form?: FormInput,
		attempt?: AttemptId,
	): Promise<void> {
		const selected = seen.find((x) => x.request === id);
		if (!selected) throw new Error("stale request");
		await client.root(async (scope) => {
			const held = await scope.get(Request, { request: selected.request });
			const read = withTicks(held, "view");
			const respond = withTicks(held, "respond");
			if (!read || !respond) throw new Error("permission");
			const row = await read.read({}, scope);
			if (
				row.outcome ||
				!row.canAnswer ||
				row.type !== selected.type ||
				row.workspace !== selected.workspace ||
				row.youAnswered ||
				row.youDeclined
			)
				throw new Error("closed");
			if (action === "decline") await respond.decline({}, scope);
			else if (action === "answer" && row.available && row.type === Question.name && text?.trim())
				await respond.answer({ answer: { text } }, scope);
			else if (action === "reviewrequest" && row.available) {
				const input = row.input as {
					prefill?: { name?: string };
					renewal?: { workspace?: string; lasted?: number };
				};
				emit({
					event: "requestform",
					id,
					options: await forms.options(row),
					name: input.prefill?.name ?? "",
					renewal: input.renewal,
				});
			} else if (action === "complete" && form && row.available) {
				const value = await forms.complete(
					row,
					form,
					(loginId) => answer(id, "complete", undefined, form, loginId),
					attempt,
				);
				if (value !== undefined) await respond.answer({ answer: value }, scope);
			} else throw new Error("unsupported");
		}, ctx);
		await refresh();
	}
	return {
		refresh,
		answer,
		async close() {
			closed = true;
			await watch.stop();
			inbox.release();
		},
	};
}
