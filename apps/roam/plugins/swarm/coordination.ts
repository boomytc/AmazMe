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
export function validateDependencies(
	workers: readonly { name: string; dependencies?: string[] }[],
	names: Set<string>,
) {
	const pending = new Map(workers.map((w) => [w.name, w.dependencies ?? []]));
	const visiting = new Set<string>();
	function check(name: string) {
		if (!names.has(name)) throw invalid("args", "Invalid dependency");
		if (visiting.has(name)) throw invalid("args", "Cyclic assignment dependencies");
		const deps = pending.get(name);
		if (!deps) return;
		visiting.add(name);
		for (const dependency of deps) check(dependency);
		visiting.delete(name);
		pending.delete(name);
	}
	for (const name of pending.keys()) check(name);
}
export function dependenciesDone(b: Board, names: readonly string[]) {
	return names.length > 0 && names.every((name) => b.members.some((m) => m.name === name && m.state === "done"));
}
export function readyForReview(b: Board, m: Member, author: string) {
	return m.state === "waiting" && m.dependencies?.includes(author) && dependenciesDone(b, m.dependencies);
}
