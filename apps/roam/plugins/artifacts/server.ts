// Server facet serving the Lifecycle remote for previewing, adopting, releasing, and trashing artifacts.

import { randomUUID } from "node:crypto";
import { join } from "node:path";
import {
	allow,
	type Context,
	constant,
	defineFacet,
	deny,
	invalid,
	type SessionId,
	type Static,
} from "@earendil-works/pi-roam/v1";
import { callerKey, ServerRuntime, SessionAccess } from "@earendil-works/pi-roam/v1/server";
import { guard } from "./guard.ts";
import { Lifecycle } from "./lifecycle.ts";
import { Ledger } from "./private.ts";
import { authorize } from "./references.ts";
import type { Delivery } from "./register.ts";
import { inspectOwned, trashOwned } from "./trash.ts";

type Row = { item: Static<typeof Delivery>; mark: string };
type Choice = Row & {
	name: string;
	fingerprint: string;
	problem: string;
	bytes: number;
};

function reason(e: unknown) {
	return e instanceof SyntaxError
		? "目录记录格式未知，已保留文件"
		: e instanceof Error
			? e.message.slice(0, 250)
			: "校验失败，已中止";
}

function verify(root: { readonly folder: string; readonly machine: string }, item: Row["item"]) {
	const name = item.path.slice(root.folder.length + 1);
	if (
		item.folder !== root.folder ||
		item.machine !== root.machine ||
		item.path !== join(root.folder, name) ||
		!name ||
		name.includes("/") ||
		name.startsWith(".")
	)
		throw Error("仅支持本机专属临时目录的直接子文件");
	return name;
}

export default defineFacet((host) => {
	const busy = new Set<SessionId>();
	host.serve(
		Lifecycle,
		({ session }, principal, _admission, self) => {
			const runtime = self.registry(ServerRuntime).value;
			let plan: { token: string; until: number; choices: Map<string, Choice[]> } | undefined;
			const list = (ctx: Context) =>
				runtime.host.root(async (c) => (await c.get(Ledger, { session })).list({}, c), ctx);
			async function locked<T>(job: () => Promise<T>) {
				if (busy.has(session)) throw invalid("args", "有操作进行中");
				busy.add(session);
				try {
					return await job();
				} finally {
					busy.delete(session);
				}
			}
			return {
				preview: async ({ path }, ctx) =>
					locked(async () => {
						plan = undefined;
						await authorize(runtime, session, principal, ctx);
						const rows = (await list(ctx)).filter((r) => !path || path === r.item.path);
						let problem = "";
						const root = rows.length
							? await guard(runtime, session, ctx).catch((e) => {
									problem = reason(e);
									return null;
								})
							: null;
						const choices = rows.map((r) => ({ ...r, problem, bytes: -1, fingerprint: "", name: "" }));
						const byPath = Map.groupBy(choices, (x) => x.item.path);
						for (const x of choices) {
							if (ctx.abortSignal?.aborted) throw invalid("args", "已取消检查");
							if (!root) continue;
							try {
								if (byPath.get(x.item.path)!.length !== 1) throw Error("多个交付登记指向此路径，暂不清理");
								x.name = verify(root, x.item);
								const { fingerprint, size } = await inspectOwned(root.folder, x.name, x.mark || undefined);
								x.fingerprint = fingerprint;
								x.bytes = size;
							} catch (e) {
								x.problem = reason(e);
							}
						}
						const token = randomUUID();
						plan = { token, until: Date.now() + 120000, choices: byPath };
						return {
							token,
							items: choices.map((x) => ({
								path: x.item.path,
								bytes: x.bytes,
								problem: x.problem,
								status: x.mark ? "owned" : "registered",
							})),
						};
					}),
				apply: async ({ token, paths, action }, ctx) =>
					locked(async () => {
						const p = plan;
						plan = undefined;
						const done: string[] = [];
						let moved = false;
						try {
							if (
								!p ||
								token !== p.token ||
								p.until < Date.now() ||
								!paths.length ||
								paths.length !== new Set(paths).size ||
								!["adopt", "release", "trash"].includes(action)
							)
								throw Error("请重新预览并确认");
							if (paths.length > 1) await authorize(runtime, session, principal, ctx);
							const selected = paths.map((path) => {
								const hits = p.choices.get(path) ?? [];
								const x = hits[0];
								if (
									hits.length !== 1 ||
									!x ||
									!x.mark !== (action === "adopt") ||
									(action !== "release" && x.problem)
								)
									throw Error("选项或状态不符，请重新预览");
								return x;
							});
							async function check(batch: Choice[], applying = false) {
								const rows = await list(ctx);
								const current = applying ? undefined : Map.groupBy(rows, (r) => r.item.path);
								const root = action === "release" ? undefined : await guard(runtime, session, ctx);
								for (const x of batch) {
									const hits = current
										? current.get(x.item.path)
										: rows.filter((r) => r.item.path === x.item.path);
									const r = hits?.length === 1 ? hits[0] : undefined;
									if (
										!r ||
										r.item.machine !== x.item.machine ||
										r.item.folder !== x.item.folder ||
										r.mark !== x.mark
									)
										throw Error("交付登记已变化");
									if (!root) continue;
									verify(root, x.item);
									// The move verifies the original fingerprint again under an exclusive lock.
									if (!applying || action !== "trash") await inspectOwned(root.folder, x.name, x.fingerprint);
								}
							}
							// Preflight the batch once. Permissions, ownership and file identity are live at each change.
							if (selected.length > 1) await check(selected);
							for (const x of selected) {
								await authorize(runtime, session, principal, ctx);
								await check([x], true);
								if (ctx.abortSignal?.aborted || p.until < Date.now())
									throw Error("操作已取消或预览过期，请重新检查");
								if (action === "trash") {
									await trashOwned(x.item.folder, x.name, x.mark);
									moved = true;
								}
								await runtime.host.root(
									async (c) =>
										(await c.get(Ledger, { session })).change(
											{
												item: x.item,
												expected: x.mark,
												next: action === "trash" ? "removed" : action === "adopt" ? x.fingerprint : "",
											},
											c,
										),
									ctx,
								);
								done.push(x.item.path);
								moved = false;
							}
							return { done, error: "" };
						} catch (e) {
							return {
								done,
								error: (moved ? "文件已移至废纸篓，登记更新失败，请核对：" : "") + reason(e),
							};
						}
					}),
			};
		},
		{
			admit: ({ session }, p, self) => {
				const no = deny("无权清理会话产物");
				if (p.kind !== "person") return constant(no);
				const access = self.get(SessionAccess, {
					session,
					callerKey: callerKey(p),
				}).answer;
				return self.derive([access], ([a]) => (a?.ticks.includes("configure") ? allow({}) : no));
			},
		},
	);
});
