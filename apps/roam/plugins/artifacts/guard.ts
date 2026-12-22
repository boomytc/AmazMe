// Fail-closed SQLite guard checking that a session exclusively owns a folder before file cleanup.

import type { Context, SessionId } from "@earendil-works/pi-roam/v1";
import type { ServerRuntime } from "@earendil-works/pi-roam/v1/server";
import { exclusive } from "./references.ts";

// 1.11.0 locations include archived workspaces, archived conversations and
// per-conversation overrides (`pi.sessions.store:pi.sessions.{agents,settings,conversations}`,
// with `location` JSON column versioned by `"location$v"` = 1). No workspace contents or chat
// text are queried. Deliberately fail closed if a future release changes the table layout.
const SESSION_LOCATIONS_SQL = `
SELECT session AS id, location AS loc, busy, "location$v" AS version FROM "pi.sessions.store:pi.sessions.agents"
UNION ALL SELECT session, location, 0, "location$v" FROM "pi.sessions.store:pi.sessions.settings"
UNION ALL SELECT a.session, c.location, 0, c."location$v" FROM "pi.sessions.store:pi.sessions.conversations" c LEFT JOIN "pi.sessions.store:pi.sessions.agents" a ON a.agentThing = c.agentThing`;

/**
 * Verifies against the sessions SQLite store that `root` is referenced exclusively by `session`,
 * and that `session` is not busy and has no other working directory.
 */
export async function checkSessionReferences(
	store: ServerRuntime["store"],
	session: SessionId,
	root: { readonly folder: string; readonly machine: string },
	ctx: Context,
): Promise<{ readonly folder: string; readonly machine: string }> {
	const rows = await store.read(async (db) => {
		try {
			return await db.all<{
				id: string;
				loc: string;
				busy: number;
				version: number;
			}>(SESSION_LOCATIONS_SQL);
		} catch {
			return null;
		}
	}, ctx);
	if (!rows) throw Error("当前版本无法验证工作目录引用，已保留文件");
	const canon = (p: string) => p.normalize("NFD").toLowerCase().replace(/\/+$/, "");
	const base = canon(root.folder);
	let found = false;
	for (const { id, loc, busy, version } of rows) {
		if (!id || version !== 1) throw Error("不能确认会话目录引用");
		if (id === session && busy !== 0) throw Error("会话仍有运行中的任务");
		const v = JSON.parse(loc);
		const at = v?.kind === "set" ? v.value : v?.kind === "unset" ? null : v;
		if (at === null) continue;
		if (!at?.machine || typeof at.folder !== "string") throw Error("无法验证工作目录");
		if (at.machine !== root.machine) continue;
		const path = canon(at.folder);
		if (id === session) {
			if (path !== base) throw Error("本会话另有工作目录");
			found = true;
			continue;
		}
		// machine-paths: Darwin POSIX scratch path containment check (exclusive() verifies darwin).
		if (path === base || path.startsWith(`${base}/`) || base.startsWith(`${path}/`))
			throw Error("其他会话（可能已归档）仍使用此目录，已保护");
	}
	if (!found) throw Error("无法确认独占");
	return root;
}

export async function guard(runtime: ServerRuntime, session: SessionId, ctx: Context) {
	const root = await exclusive(runtime, session, ctx);
	return checkSessionReferences(runtime.store, session, root, ctx);
}
