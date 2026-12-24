// Goal's wire model. Keep only the focused goal and small history rows in the subscription.
import {
	arr,
	bool,
	int,
	method,
	obj,
	oneOf,
	opt,
	Session,
	SessionId,
	type Static,
	str,
} from "@earendil-works/pi-roam/v1";
import { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import { goalPlugin } from "./plugin.ts";

export const Phase = oneOf("active", "waiting", "reviewing", "paused", "blocked", "limited", "complete", "cancelled");
export type Phase = Static<typeof Phase>;
export const Review = oneOf("quick", "standard", "strict");
export const Policy = obj({ review: Review, ordered: bool(), budget: int(), rounds: int(), idle: int() });
export type Policy = Static<typeof Policy>;
// Existing goals store a board number only. Its namespace is the public command, even if the provider is off.
export const TEAM_COMMAND = "swarm";
export const defaults: Policy = { review: "quick", ordered: false, budget: 0, rounds: 64, idle: 4 };

const FileVersion = obj({ path: str(), version: str() });
export type FileVersion = Static<typeof FileVersion>;
const proof = opt(oneOf("answer", "result", "file"));
export const PlanItem = obj({
	proof,
	title: str({ min: 1, max: 200 }),
	check: str({ min: 1, max: 600 }),
	parent: opt(int({ min: 1 })),
});
export const Step = obj({
	proof,
	title: str(),
	check: str(),
	parent: opt(int()),
	evidence: opt(obj({ summary: str(), sources: arr(int()), files: arr(FileVersion), revision: int(), at: int() })),
});
export type Step = Static<typeof Step>;
// Only a single, verified session operation can outlive a workspace revision. A mixed script cannot.
const Receipt = obj({ id: int(), tool: str(), summary: str(), ok: bool(), revision: int(), operation: opt(str()) });
export type Receipt = Static<typeof Receipt>;
export const Goal = obj({
	id: int(),
	objective: str(),
	phase: Phase,
	revision: int(),
	policy: Policy,
	guided: bool(),
	question: opt(str()),
	clarified: opt(bool()),
	// Only real, matching question deliveries. Retrieve their original outcomes on independent review.
	replyEntries: opt(arr(int())),
	// Inputs queued when an allowance expired. Only entries that actually land may steer a later resume.
	pendingInputs: opt(arr(int())),
	sessionSince: opt(int()),
	canReplan: opt(bool()),
	created: int(),
	changed: int(),
	runningSince: int(),
	elapsed: int(),
	turns: int(),
	used: int(),
	baseline: int(),
	stalled: int(),
	rejections: int(),
	submitted: bool(),
	note: str(),
	current: int(),
	tasks: arr(Step),
	receipts: arr(Receipt),
	events: arr(obj({ seq: int(), at: int(), text: str() })),
	reviewed: opt(str()),
	team: opt(int()),
	lastCall: opt(int()),
	advanced: opt(bool()),
	hold: opt(oneOf("waiting", "blocked")),
	amendments: arr(str()),
	through: int(),
	forceReview: opt(bool()),
	answer: opt(int()),
});
export type Goal = Static<typeof Goal>;
export const Book = obj({
	current: opt(Goal),
	next: int(),
	defaults: Policy,
	history: arr(obj({ id: int(), title: str(), phase: Phase, at: int() })),
	panel: opt(obj({ id: str(), tab: oneOf("overview", "history", "settings", "edit") })),
});
export type Book = Static<typeof Book>;
export const missingInterview =
	"No interview card is pending and no choice has been confirmed. Text is not a tool call. Call codemode now with code: return await tools.pi__things__workspace__ask({question, choices, why, interview:true}). Supply concrete values. Leave skipped decisions open. Do not call goal_update wait.";

export const GoalNotice = goalPlugin.entry<{ id: number; command: string }>("notice");
export const GoalSession = goalPlugin.remote("goals", {
	version: 1,
	params: { session: SessionId, conversation: ConversationKey },
	hostAddress: ({ session }) => Session({ session }),
	admission: obj({}),
	state: { book: Book },
	methods: { history: method(obj({ id: int({ min: 1 }) }), Goal) },
	ticks: { read: { gives: ["book", "history"] } },
});
export function running(g: Goal) {
	return g.phase === "active" || g.phase === "reviewing" || g.phase === "waiting";
}
export function closed(g: Goal) {
	return g.phase === "complete" || g.phase === "cancelled";
}
export function valid(g: Goal, s: Step) {
	return s.evidence?.revision === g.revision;
}
export function pending(g: Goal) {
	return g.tasks.findIndex((s) => !valid(g, s)) + 1;
}
