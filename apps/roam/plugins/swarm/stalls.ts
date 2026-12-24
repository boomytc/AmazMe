// A quiet board alone does not prove a stall. The caller checks live runs in the same transaction.
import { dependenciesDone, dependencyCycle } from "./coordination.ts";
import { type Board, canMessage, type Member, type Post, targetsOf } from "./swarm.ts";

export function diagnose(b: Board, idle: Member[]) {
	const reasons: string[] = [];
	const edges = new Map<string, string[]>();
	// A member reading a post does not prove it replied. Index actual posts and handoffs once.
	const lastPost = new Map<string, Post>();
	const pending = new Map<string, Post>();
	const completed = new Map<string, Post>();
	const blocked = new Set(b.members.filter((m) => m.state === "blocked" || m.state === "failed").map((m) => m.name));
	let latest: Post | undefined;
	const read = b.readers?.find((r) => r.name === "coordinator")?.read ?? 0;
	const orphans: number[] = [];
	for (const p of b.posts) {
		lastPost.set(p.agent, p);
		if (p.kind === "result") {
			if (p.state === "done") completed.set(p.agent, p);
			if (blocked.has(p.agent)) latest = p;
		}
		if (p.kind !== "message") continue;
		if (p.seq > read && !p.targets.length && p.agent !== "coordinator") orphans.push(p.seq);
		for (const target of p.targets) pending.set(target, p);
	}
	for (const m of idle) {
		const last = lastPost.get(m.name);
		const mention = pending.get(m.name);
		const waiting = last?.kind === "result" && last.state === "waiting" ? targetsOf(last.text, b) : [];
		const needs = [...new Set([...(m.dependencies ?? []), ...waiting])].filter((name) => name !== m.name);
		edges.set(m.name, needs);
		let missed = mention && mention.seq > (last?.seq ?? 0) ? mention : undefined;
		if (!missed && dependenciesDone(b, needs))
			for (const name of needs) {
				const post = completed.get(name);
				if (post && post.seq > (missed?.seq ?? m.cursor)) missed = post;
			}
		if (missed && !m.retry && canMessage(b, m)) return { retry: m, source: missed };
		const source = last?.seq ?? m.cursor;
		reasons.push(
			`@${m.name} #${source}${needs.length ? ` → ${needs.map((n) => `@${n}`).join(", ")}` : ""}${m.retry ? ` (retry #${m.retry})` : ""}`,
		);
	}
	const loop = dependencyCycle(edges);
	if (loop) reasons.unshift(`Cycle: @${loop.join(" → @")}`);
	if (orphans.length) reasons.push(`Unaddressed: #${orphans.slice(-4).join(", #")}`);
	if (!reasons.length) {
		const last = latest ?? b.posts.at(-1);
		if (last) reasons.push(`Check #${last.seq} from @${last.agent} (${last.state})`);
	}
	return { reason: reasons.join(" · ") };
}

export const STALL_MS = 180000;
function unanswered(b: Board) {
	const recent = b.posts.at(-1);
	if (!recent || b.lastEscalation) return;
	if (
		(recent.kind === "message" &&
			!recent.targets.length &&
			recent.agent !== "coordinator" &&
			recent.seq > (b.readers?.find((r) => r.name === "coordinator")?.read ?? 0)) ||
		b.members.some((m) => m.state === "failed" || m.state === "blocked")
	)
		return recent.time + STALL_MS;
}
export function unattended(b: Board, now: number) {
	return (unanswered(b) ?? Infinity) <= now;
}

/** Recompute from durable timestamps after a restart. Finished and paused boards own no timer. */
export function monitorAt(board: Board | undefined): number | undefined {
	if (board?.phase === "pausing") return 0;
	if (board?.phase !== "live") return;
	let at = unanswered(board) ?? Infinity;
	for (const m of board.members)
		if (!m.notified && (m.state === "working" || m.state === "waiting")) at = Math.min(at, m.last + STALL_MS);
	return Number.isFinite(at) ? at : undefined;
}
