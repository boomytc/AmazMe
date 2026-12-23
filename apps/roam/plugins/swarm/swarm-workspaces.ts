// Coordinate durable worktree records with the filesystem. Git is authoritative after cancellation or restart.
import {
	type Context,
	type Ctx,
	forbidden,
	invalid,
	type PiRoamPrincipal,
	withTicks,
} from "@earendil-works/pi-roam/v1";
import { conversationId } from "@earendil-works/pi-roam/v1/harness";
import { chord, LiveDoc } from "@earendil-works/pi-roam/v1/worker";
import type { OpenHarness } from "@earendil-works/pi-roam/v1/worker/harness";
import type { Board, Workspace } from "./swarm.ts";
import { requireBoard, requireLive, SwarmDoc, write } from "./swarm-doc.ts";
import { assertRepository, createWorkspace, operate, planWorkspace } from "./worktree.ts";

const running = new WeakSet<OpenHarness>();
export const managing = (open: OpenHarness) => running.has(open);
export async function serial<T>(open: OpenHarness, fn: () => Promise<T>) {
	if (managing(open)) throw invalid("args", "Another swarm operation is running. Retry after it settles.");
	running.add(open);
	try {
		return await fn();
	} finally {
		running.delete(open);
	}
}

type Access = { open: OpenHarness; ctx: Context; scope?: Ctx<PiRoamPrincipal> };
async function access({ open, ctx }: Access, b: Board) {
	const loc = await open.location(b.coordinator, ctx);
	const env = loc && (await open.env(loc, ctx));
	const coordinator = await open.durable.conversation(conversationId(b.coordinator), ctx);
	if (!loc || !env || !coordinator) throw invalid("args", "A Git working folder is required for isolated authors.");
	if (!(await coordinator.agent(ctx)).tools.some((t) => t.name === "bash"))
		throw forbidden("Worktrees need the session's Bash tool.");
	return { loc, env };
}

export function owned(b: Board, name: string) {
	return b.worktrees?.find((w) => w.name === name);
}

async function save({ open, ctx }: Access, id: number, w: Workspace, event?: string) {
	await open.durable.commit(async (tx) => {
		const b = requireBoard((await tx.doc(SwarmDoc)).current, id);
		const row = owned(b, w.name);
		if (!row || row.path !== w.path) throw invalid("args", "Workspace changed");
		const index = b.worktrees!.findIndex((tree) => tree.path === row.path);
		b.worktrees![index] = w;
		if (event) write(b, "system", event, "event", Date.now(), b.members.find((m) => m.name === w.name)?.channel);
	}, ctx);
}

export async function prepare(a: Access, b: Board, name: string, kind: "clone" | "worktree" = "worktree") {
	const { loc, env } = await access(a, b);
	const w = await planWorkspace(env, loc.machine, loc.folder, name, a.ctx, kind);
	// Record the exact generated path before creating a ref or touching the working directory.
	await a.open.durable.commit(async (tx) => {
		const board = requireBoard((await tx.doc(SwarmDoc)).current, b.id);
		requireLive(board);
		if (owned(board, name)) throw invalid("args", "Workspace already reserved");
		board.worktrees = [...(board.worktrees ?? []), w];
	}, a.ctx);
	try {
		await createWorkspace(env, w, a.ctx);
		const ready: Workspace = { ...w, state: "ready" };
		delete ready.operation;
		await save(
			a,
			b.id,
			ready,
			`@${name} · ${w.branch} · ${w.base.slice(0, 10)}${w.dirtyBase ? " (HEAD only, local changes excluded)" : ""}`,
		);
		return ready;
	} catch (error) {
		a.ctx.abortSignal?.throwIfAborted();
		const failed = { ...w, error: String(error) };
		delete failed.operation;
		await save(a, b.id, failed);
		throw error;
	}
}

export async function manageWorkspace(
	a: Access,
	b: Board,
	name: string,
	action: "inspect" | "merge" | "cleanup",
	expected?: string,
) {
	const w = owned(b, name);
	if (!w) throw invalid("args", "No managed worktree for this member");
	if (w.state === "removed") {
		if (action === "cleanup") return;
		throw invalid("args", "Worktree already removed");
	}
	const { loc, env } = await access(a, b);
	if (loc.machine !== w.machine) throw invalid("args", "Coordinator machine changed");
	const member = b.members.find((m) => m.name === name);
	await assertRepository(env, loc.folder, w, a.ctx);
	if (action === "merge" && member?.state !== "done" && member?.state !== "stopped")
		throw invalid("args", "Finish or stop the assignment before merging the reviewed commit");
	if (member && (await a.open.durable.snapshot(LiveDoc, conversationId(member.conversation), a.ctx))?.run)
		throw invalid("args", "Worker still running");
	await a.open.durable.commit(async (tx) => {
		const current = requireBoard((await tx.doc(SwarmDoc)).current, b.id);
		const row = owned(current, name);
		if (
			!row ||
			row.path !== w.path ||
			current.phase === "finished" ||
			current.phase === "pausing" ||
			current.members.some((m) => m.name === name && m.state === "working")
		)
			throw invalid("args", "Workspace unavailable or worker still running");
		if (
			action === "cleanup" &&
			current.members.some((m) => m.name === name && (m.state === "waiting" || m.state === "blocked"))
		)
			throw invalid("args", "Resolve the assignment or stop it before cleanup");
		row.operation = action;
	}, a.ctx);
	const updated = { ...w };
	delete updated.operation;
	delete updated.error;
	let removed = false;
	try {
		const archive =
			action === "cleanup" && member && a.open.objects ? withTicks(a.open.objects.agent, "archive") : undefined;
		if (action === "cleanup" && member && !archive)
			throw forbidden("Archive the worktree agent when cleaning up: archive permission required.");
		const result = await operate(env, w, action, a.ctx, expected);
		removed = result.state === "removed";
		if (archive && member) {
			// Never leave an active subagent pointing to a deleted directory. Repeating an interrupted cleanup is safe.
			const close = (scope: Ctx<PiRoamPrincipal>) =>
				archive.archiveAgent({ conversation: member.conversation, archived: true }, scope);
			if (a.scope) await close(a.scope);
			else await chord(close, a.ctx);
		}
		updated.state = result.state;
		if (result.head) updated.head = result.head;
		if (result.summary) updated.summary = result.summary;
		else delete updated.summary;
	} catch (error) {
		a.ctx.abortSignal?.throwIfAborted();
		updated.error = String(error);
		// Git may already have deleted the directory. Keep the retry path and prevent new assignments.
		if (removed || w.operation === "cleanup") updated.operation = "cleanup";
		delete updated.head;
		await save(a, b.id, updated, `@${name} · ${updated.error}`);
		throw error;
	}
	await save(a, b.id, updated, action === "inspect" ? undefined : `@${name} · ${updated.state} · ${updated.branch}`);
}
