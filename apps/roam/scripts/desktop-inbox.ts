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
import { AskElevation } from "../src/things/request-builtins.ts";

export function card(row: RequestView) {
	const kind = row.type === Question.name ? "question" : row.type === AskElevation.name ? "elevation" : "other";
	const input = row.input as { choices?: string[] };
	return {
		id: row.request,
		kind,
		place: row.place,
		asker: row.asker,
		why: row.why,
		description: kind === "elevation" ? "申请管理员权限" : row.description,
		choices: kind === "question" ? (input.choices ?? []) : [],
		available: row.available && row.canAnswer,
	};
}

export async function desktopInbox(
	client: Host<PiRoamPrincipal>,
	ctx: Context,
	emit: (e: Record<string, unknown>) => void,
) {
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
	async function answer(id: string, action: string, text?: string) {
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
			else if (action === "grant" && row.available && row.type === AskElevation.name)
				await respond.answer({ answer: { workspace: row.workspace, until: Date.now() + 3600000 } }, scope);
			else throw new Error("unsupported");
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
