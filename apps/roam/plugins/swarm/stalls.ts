// A quiet board alone does not prove a stall. The caller checks live runs in the same transaction.
import { dependenciesDone } from "./coordination.ts";
import { type Board, canMessage, type Member, targetsOf } from "./swarm.ts";

export function diagnose(b: Board, idle: Member[]) {
	const reasons: string[] = [];
	const edges = new Map<string, string[]>();
	for (const m of idle) {
		const last = b.posts.findLast((p) => p.agent === m.name);
		const pending = b.posts.findLast(
			(p) => p.kind === "message" && p.targets.includes(m.name) && p.seq > (last?.seq ?? 0),
		);
		const waiting = last?.kind === "result" && last.state === "waiting" ? targetsOf(last.text, b) : [];
		const needs = [...new Set([...(m.dependencies ?? []), ...waiting])].filter((name) => name !== m.name);
		edges.set(m.name, needs);
		const ready = b.posts.findLast(
			(p) => p.kind === "result" && p.state === "done" && needs.includes(p.agent) && p.seq > m.cursor,
		);
		const missed = pending ?? (dependenciesDone(b, needs) ? ready : undefined);
		if (missed && !m.retry && canMessage(b, m)) return { retry: m, source: missed };
		const source = last?.seq ?? m.cursor;
		reasons.push(
			`@${m.name} #${source}${needs.length ? ` → ${needs.map((n) => `@${n}`).join(", ")}` : ""}${m.retry ? ` (retry #${m.retry})` : ""}`,
		);
	}
	function cycle(name: string, path: string[]): string[] | undefined {
		const index = path.indexOf(name);
		if (index >= 0) return [...path.slice(index), name];
		if (visited.has(name)) return;
		visited.add(name);
		for (const next of edges.get(name) ?? []) {
			const found = cycle(next, [...path, name]);
			if (found) return found;
		}
	}
	const visited = new Set<string>();
	for (const name of edges.keys()) {
		const loop = cycle(name, []);
		if (loop) {
			reasons.unshift(`Cycle: ${loop.map((n) => `@${n}`).join(" → ")}`);
			break;
		}
	}
	const read = b.readers?.find((r) => r.name === "coordinator")?.read ?? 0;
	const orphans = b.posts.filter(
		(p) => p.seq > read && p.kind === "message" && !p.targets.length && p.agent !== "coordinator",
	);
	if (orphans.length)
		reasons.push(
			"Unaddressed: " +
				orphans
					.slice(-4)
					.map((p) => `#${p.seq}`)
					.join(", "),
		);
	return { reason: reasons.join(" · ") };
}
