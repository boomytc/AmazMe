// The coordinator chooses assignments. Derive isolation, verification coverage and actionable handoffs
// from those assignments so the model never needs to count active workers or infer a workspace from a title.
import { invalid } from "@earendil-works/pi-roam/v1";
import { type Board, canMessage, type Member } from "./swarm.ts";

type Plan = { role?: string; writes?: boolean; workspace?: "inherit" | "share" | "worktree" | "clone" | "branch" };
export function reviewer(w: Plan) {
	return /^(verifier|reviewer|validator)$/i.test(w.role?.trim() ?? "");
}
/** An unspecified writer flag alone is no promise that a member will leave the workspace untouched. */
export function readOnlyAssignment(w: Plan) {
	return w.writes === false || (w.writes === undefined && reviewer(w));
}
export function writesFiles(w: Plan) {
	return (
		w.writes ??
		(!reviewer(w) &&
			((!!w.workspace && w.workspace !== "inherit") ||
				/^(author|writer|implementer|developer|builder)$/i.test(w.role?.trim() ?? "")))
	);
}
export function isolation(w: Plan, writers: number) {
	if (w.workspace === "clone" || w.workspace === "branch") return "clone";
	if (w.workspace === "share" || w.workspace === "worktree") return "worktree";
	return !w.workspace && writers > 1 && writesFiles(w) ? "worktree" : "inherit";
}

export function coverage(b: Board) {
	const active = b.members.filter((m) => m.state !== "stopped" && m.state !== "failed");
	const authors = active.filter((m) => m.writes);
	const reviewers = active.filter((m) => !m.writes && reviewer(m));
	const recommended = authors.length > 1 ? Math.ceil(authors.length / 4) : 0;
	return {
		authors: authors.map((m) => m.name),
		reviewers: reviewers.map((m) => m.name),
		additionalReviewers: Math.max(0, recommended - reviewers.length),
		available: active.filter((m) => m.state === "done" && canMessage(b, m)).map((m) => m.name),
		blocked: b.members.filter((m) => m.state === "blocked" || m.state === "failed").map((m) => m.name),
	};
}
/** Return the closed path for both plan validation and live wait diagnostics. */
export function dependencyCycle(edges: ReadonlyMap<string, readonly string[]>) {
	const visited = new Set<string>();
	const path: string[] = [];
	function visit(name: string): string[] | undefined {
		if (visited.has(name)) {
			const start = path.indexOf(name);
			return start < 0 ? undefined : [...path.slice(start), name];
		}
		visited.add(name);
		path.push(name);
		for (const next of edges.get(name) ?? []) {
			const cycle = visit(next);
			if (cycle) return cycle;
		}
		path.pop();
	}
	for (const name of edges.keys()) {
		const cycle = visit(name);
		if (cycle) return cycle;
	}
}
export function validateDependencies(
	workers: readonly { name: string; dependencies?: string[] }[],
	names: Set<string>,
) {
	const edges = new Map(workers.map((w) => [w.name, w.dependencies ?? []]));
	for (const [name, deps] of edges)
		if (!names.has(name) || deps.some((n) => !names.has(n))) throw invalid("args", "Invalid dependency");
	if (dependencyCycle(edges)) throw invalid("args", "Cyclic assignment dependencies");
}
export function dependenciesDone(b: Board, names: readonly string[]) {
	return names.length > 0 && names.every((name) => b.members.some((m) => m.name === name && m.state === "done"));
}
export function readyForReview(b: Board, m: Member, author: string) {
	return m.state === "waiting" && m.dependencies?.includes(author) && dependenciesDone(b, m.dependencies);
}
