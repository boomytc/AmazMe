// Goal state changes are committed with the input, tool or decision that caused them.
import { invalid } from "@earendil-works/pi-roam/v1";
import {
	type Book,
	closed,
	defaults,
	type Goal,
	type Phase,
	type Policy,
	pending,
	type Receipt,
	running,
	valid,
} from "./contract.ts";

export function initial(): Book {
	return { next: 1, defaults: { ...defaults }, history: [] };
}
export function event(g: Goal, text: string, at: number) {
	g.changed = at;
	g.events.push({ seq: (g.events.at(-1)?.seq ?? 0) + 1, at, text: text.slice(0, 600) });
	if (g.events.length > 40) g.events.shift();
}
export function transition(g: Goal, phase: Phase, note: string, now: number) {
	if (g.runningSince) {
		g.elapsed += Math.max(0, now - g.runningSince);
	}
	g.phase = phase;
	g.runningSince = g.phase === "active" || g.phase === "reviewing" ? now : 0;
	g.note = note.slice(0, 1000);
	if (!running(g)) {
		g.submitted = false;
		delete g.hold;
		delete g.advanced;
	}
	event(g, note || phase, now);
}
export function invalidate(g: Goal, why: string, at: number, keepSession = false) {
	if (keepSession) g.sessionSince ??= g.revision;
	else delete g.sessionSince;
	g.revision++;
	g.submitted = false;
	delete g.reviewed;
	delete g.answer;
	g.current = pending(g);
	event(g, why, at);
}
export function account(g: Goal, total: number) {
	g.used += Math.max(0, total - g.baseline);
	g.baseline = total;
}
export function exhausted(g: Goal) {
	return (g.policy.budget > 0 && g.used >= g.policy.budget) || (g.policy.rounds > 0 && g.turns >= g.policy.rounds);
}
export function limit(g: Goal, now: number) {
	if (!exhausted(g)) return false;
	transition(
		g,
		"limited",
		g.policy.budget && g.used >= g.policy.budget ? "Token budget reached" : "Round limit reached",
		now,
	);
	return true;
}
export function usable(g: Goal, r: Receipt) {
	return r.ok && (r.revision === g.revision || (!!r.operation && r.revision >= (g.sessionSince ?? g.revision)));
}
export function sourcesFor(g: Goal) {
	return g.receipts
		.filter((r) => usable(g, r))
		.slice(-12)
		.map((r) => ({ id: r.id, tool: r.operation ?? r.tool, excerpt: r.summary.slice(0, 120) }));
}

export const missingInterview =
	"No interview card is pending and no choice has been confirmed. Text is not a tool call. Call codemode now with code: return await tools.pi__things__workspace__ask({question, choices, why, interview:true}). Supply concrete values. Leave skipped decisions open. Do not call goal_update wait.";

export function gap(g: Goal): string | undefined {
	if (g.question) return "Wait for the interview reply.";
	if (g.guided && !g.clarified) return missingInterview;
	if (!g.tasks.length) return "Define acceptance criteria with goal_update plan.";
	const next = pending(g);
	if (next) return `Missing current evidence for #${next}: ${g.tasks[next - 1]!.check}`;
	if (!g.submitted) return "Audit every requirement and call goal_update submit.";
	return undefined;
}
export function needsReview(g: Goal) {
	return (
		g.forceReview ||
		g.policy.review === "strict" ||
		(g.policy.review === "standard" &&
			(!!g.team ||
				g.tasks.length > 1 ||
				g.tasks.some((s) => !s.evidence?.sources.length || s.evidence.files.length > 0) ||
				g.receipts.some((r) => !r.ok || r.tool !== "read")))
	);
}
export function index(book: Book, g: Goal) {
	book.history = book.history.filter((row) => row.id !== g.id);
	book.history.unshift({ id: g.id, phase: g.phase, title: g.objective.slice(0, 120), at: g.changed });
}
export type Command = {
	action: "start" | "status" | "history" | "pause" | "resume" | "edit" | "verify" | "clear" | "focus" | "settings";
	text: string;
	policy: Partial<Policy>;
	guided: boolean;
	expected?: number;
};
export function parse(input: string): Command {
	let text = input.replace(/^\/goal(?:\s+|$)/, "").trim();
	const policy: Partial<Policy> = {};
	let guided = false,
		expected: number | undefined;
	const literal = text.startsWith("-- ");
	const separator = text.indexOf(" -- ");
	const suffix = separator < 0 ? "" : text.slice(separator + 4);
	if (!literal && separator >= 0) text = text.slice(0, separator);
	const action = literal
		? undefined
		: (/^(status|history|pause|resume|edit|verify|clear|focus|settings)(?=\s|$)/.exec(text)?.[1] as
				| Command["action"]
				| undefined);
	if (action) text = text.slice(action.length).trim();
	if (literal) text = text.slice(3).trim();
	else
		text = text
			.replace(
				/(^|\s)--(budget|rounds|idle|review|id)(?=\s|$)(?:\s+(\S+))?/g,
				(_m, space, key: string, value: string) => {
					if (key === "review") {
						if (value !== "standard" && value !== "quick" && value !== "strict")
							throw invalid("args", "Review must be quick, standard or strict");
						policy.review = value;
					} else {
						const n = Number(value);
						if (!/^\d+$/.test(value) || !Number.isSafeInteger(n) || n > 1e9 || (key !== "budget" && !n))
							throw invalid("args", `Invalid --${key}`);
						if (key === "id") expected = n;
						else if (key === "budget") policy.budget = n;
						else if (key === "idle") policy.idle = n;
						else policy.rounds = n;
					}
					return space;
				},
			)
			.replace(/(^|\s)--(ordered|flexible|guided)(?=\s|$)/g, (_m, space, key) => {
				if (key === "guided") guided = true;
				else policy.ordered = key === "ordered";
				return space;
			})
			.trim();
	if (!literal && suffix) text = `${text} ${suffix}`.trim();
	if (text.length > 12000) throw invalid("args", "Goal is too long");
	if (action === "focus" && !/^[1-9]\d*$/.test(text)) throw invalid("args", "Use /goal focus <id>");
	if (guided && (action ? action !== "edit" : !text))
		throw invalid("args", "Use --guided when creating or revising a goal");
	if (Object.keys(policy).length && (action ? !["settings", "edit", "resume", "verify"].includes(action) : !text))
		throw invalid("args", "Use /goal settings to change defaults");
	if (action && !["edit", "focus", "resume"].includes(action) && text)
		throw invalid("args", `Unexpected arguments to /goal ${action}`);
	return { action: action ?? (text ? "start" : "status"), text, policy, guided, expected };
}
export function create(id: number, cmd: Command, policy: Policy, total: number, at: number): Goal {
	return {
		id,
		objective: cmd.text,
		phase: "active",
		policy: { ...policy, ...cmd.policy },
		guided: cmd.guided,
		revision: 1,
		created: at,
		changed: at,
		runningSince: at,
		elapsed: 0,
		turns: 0,
		used: 0,
		baseline: total,
		stalled: 0,
		rejections: 0,
		submitted: false,
		note: "",
		current: 0,
		tasks: [],
		receipts: [],
		events: [],
		amendments: [],
		through: 0,
	};
}
export function revise(g: Goal, c: Command, now: number) {
	if (closed(g) && !(c.action === "verify" && g.phase === "complete")) throw invalid("args", "Goal is archived");
	if (c.action === "edit" || c.action === "resume" || c.action === "verify") {
		const ordered = g.policy.ordered;
		Object.assign(g.policy, c.policy);
		if (c.action === "edit" && (c.text || c.guided)) {
			event(g, `Previous objective: ${g.objective}`, now);
			g.objective = c.text || g.objective;
			g.amendments = [];
			g.tasks = [];
			g.receipts = [];
			g.guided = c.guided;
			delete g.question;
			delete g.clarified;
			delete g.replyEntries;
			delete g.canReplan;
			delete g.team;
			invalidate(g, "Objective revised", now);
		} else if (!ordered && g.policy.ordered && g.tasks.some((t) => valid(g, t))) invalidate(g, "Order changed", now);
		if (c.action === "resume" && c.text) {
			g.amendments.push(c.text);
			if (g.amendments.length > 16) g.amendments.shift();
			invalidate(g, "Additional instructions", now);
		}
		g.forceReview = c.action === "verify" || (c.action === "resume" && !c.policy.review && !!g.forceReview);
		delete g.reviewed;
		g.rejections = 0;
		g.stalled = 0;
		g.submitted = c.action === "verify" && g.tasks.length > 0 && !pending(g);
		if (exhausted(g)) throw invalid("args", "Raise --budget or --rounds to resume");
		transition(g, "active", c.action === "verify" ? "Verify against current evidence" : "", now);
	}
}
