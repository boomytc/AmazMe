// Server-side authorization and exclusive workspace-reference checks for artifact cleanup operations.

import { lstat, realpath } from "node:fs/promises";
import { join } from "node:path";
import {
	type Context,
	forbidden,
	type PiRoamPrincipal,
	type SessionId,
	until,
	Workspace,
} from "@earendil-works/pi-roam/v1";
import { ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import {
	callerKey,
	envPathsOn,
	OneThing,
	OwnerAccess,
	type ServerRuntime,
	SessionAccess,
	Things,
} from "@earendil-works/pi-roam/v1/server";
import { scratchRootOf } from "@earendil-works/pi-roam/v1/server/environments";
import { AgentKind, SessionWorkspace } from "@earendil-works/pi-roam/v1/sessions";
import { trashAdapter } from "./trash.ts";

/** Check the requesting person, never the server's own permission or an ID from the page. */
export async function authorize(
	runtime: ServerRuntime,
	session: SessionId,
	principal: PiRoamPrincipal,
	ctx: Context,
): Promise<void> {
	const denied = () => forbidden("仅本机所有者且拥有本会话管理权限时可操作");
	if (principal?.kind !== "person") throw denied();
	const key = callerKey(principal);
	await runtime.host.root(async (root) => {
		const owner = await root.get(OwnerAccess, { callerKey: key });
		const access = await root.get(SessionAccess, { session, callerKey: key });
		const things = await root.get(Things, {});
		const workspace = await things.answerOf({ workspace: session, thing: session, callerKey: key }, root);
		if (
			!owner.owner.value ||
			!access.answer.value?.ticks.includes("configure") ||
			!workspace ||
			!workspace.ticks.includes("share")
		)
			throw denied();
	}, ctx);
}

/** Current session only. This does not replace the separate all-session (including archived) reference check. */
export async function exclusive(
	runtime: ServerRuntime,
	session: SessionId,
	ctx: Context,
): Promise<{ folder: string; machine: string }> {
	const denied = () => forbidden("仅允许操作本机独立会话的专属临时目录");
	if (!trashAdapter(process.platform) || !/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(session))
		throw denied();
	return runtime.host.root(async (root) => {
		const things = await root.get(Things, {});
		const pi = await things.pi({}, root);
		const place = await root.get(Workspace, { workspace: session });
		const info = place.info.value;
		if (!info.present || info.kind !== SessionWorkspace.name || info.parent !== pi) throw denied();
		const machine = (await root.get(OneThing, { kind: ThisDevice.name })).thing.value;
		if (!machine) throw denied();
		const scratch = scratchRootOf(envPathsOn(process.platform, process.env, runtime.home));
		const folder = join(scratch, session);
		const stat = await lstat(folder);
		if (!stat.isDirectory() || stat.uid !== process.getuid?.() || (await realpath(folder)) !== folder) throw denied();
		const answer = (
			await root.get(SessionAccess, {
				session,
				callerKey: callerKey({ kind: "server" }),
			})
		).answer.value;
		if (!answer) throw denied();
		const agent = await root.get(AgentKind.contract, {
			workspace: session,
			thing: answer.agentThing,
		});
		const { rows, moreAfter } = await until(agent.conversations, (v) => v !== undefined, root);
		const { rows: settings, moreAfter: moreSettings } = await until(agent.settings, (v) => v !== undefined, root);
		if (moreAfter || moreSettings) throw denied();
		const main = agent.main.value;
		const own = agent.location.value;
		const matches = (location: typeof own) => location?.machine === machine && location.folder === folder;
		if (
			!matches(own) ||
			!main ||
			rows.some((r) => r.conversation === main && !matches(r.location)) ||
			settings.some((r) => r.location && !matches(r.location))
		)
			throw denied();
		if (rows.some((r) => r.run.kind === "busy")) throw forbidden("请先等待当前会话和子任务停止");
		return { machine, folder };
	}, ctx);
}
