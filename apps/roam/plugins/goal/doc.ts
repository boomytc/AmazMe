// One goal can drive a conversation. Inactive goals stay off its live subscription.
import { BACKGROUND_CONTEXT, invalid } from "@earendil-works/pi-roam/v1";
import { conversationKey, inputAuthor, saidParts } from "@earendil-works/pi-roam/v1/harness";
import {
	type ConversationId,
	type Cursor,
	defineDoc,
	type EntryId,
	InboxDoc,
	LiveDoc,
	type SubmissionId,
	type Tx,
	UsageDoc,
} from "@earendil-works/pi-roam/v1/worker";
import type { PersonCommand } from "@earendil-works/pi-roam/v1/worker/harness";
import { stopConversation } from "@earendil-works/pi-roam/v1/worker/sessions";
import { type Book, closed, type Goal, GoalNotice, running, valid } from "./contract.ts";
import { goalPlugin } from "./plugin.ts";
import { account, create, index, initial, invalidate, parse, revise, transition, usable } from "./state.ts";

export const Goals = defineDoc<Book>({
	kind: goalPlugin.id("goals"),
	version: 1,
	scope: "conversation",
	history: "latest",
	fork: "initial",
	initial,
	checkpointWhen: (_v, _d, i) => i.deltasSinceBase >= 24,
});
export const Archive = defineDoc<{ items: Record<string, Goal> }>({
	kind: goalPlugin.id("archive"),
	version: 1,
	scope: "conversation",
	history: "latest",
	fork: "initial",
	initial: () => ({ items: {} }),
	checkpointWhen: (_v, _d, i) => i.deltasSinceBase >= 16,
});

export async function usage(tx: Tx, id: ConversationId) {
	const totals = await tx.doc(UsageDoc, id);
	return [...Object.values(totals.models), ...Object.values(totals.tools)].reduce(
		(sum, item) => sum + item.totalTokens,
		0,
	);
}

export async function queuedInputs(tx: Tx, id: ConversationId) {
	return (await tx.doc(InboxDoc, id)).items.flatMap((row) => (row.mode !== "write" ? [row.id] : []));
}

// Keep the user's corrections, not related prompt expansions, through a compaction. An input still queued
// might be withdrawn. Only placed messages and delivered question answers are authoritative.
export async function directions(tx: Tx, conversationId: ConversationId, g: Goal, now: number, resuming = false) {
	const pending = new Set<EntryId>();
	if (resuming) {
		for (const id of g.pendingInputs ?? []) {
			const placed = await tx.submission(id as SubmissionId);
			if (placed?.entry && placed.type === "input") pending.add(placed.entry);
		}
		delete g.pendingInputs;
		if (!pending.size && !g.question) return;
	}
	const through = await tx.latestEntryId(conversationId);
	if (!through || through <= g.through) return;
	const query = {
		conversationId,
		minEntryId: (g.through + 1) as EntryId,
		maxEntryId: through,
		order: "ascending" as const,
	};
	let cursor: Cursor | undefined;
	do {
		const messages = await tx.scanEntries(query, 64, cursor);
		cursor = messages.next;
		for (const entry of messages.items) {
			const m = entry.model?.[0];
			if (m?.role !== "user") continue;
			let note: string;
			if (entry.kind === "pi.things.reply") {
				const row = entry.data;
				if (!row || typeof row !== "object" || Array.isArray(row) || !g.question || row.request !== g.question)
					continue;
				delete g.question;
				g.replyEntries = [...(g.replyEntries ?? []).slice(-15), entry.id];
				const answer = row.answer;
				if (row.status !== "resolved") {
					g.hold = "blocked";
					g.note = "Interview ended without an answer";
				} else if (answer && typeof answer === "object" && !Array.isArray(answer) && !answer.skipped)
					g.clarified = true;
				note =
					answer && typeof answer === "object" && !Array.isArray(answer) && typeof answer.text === "string"
						? (answer.skipped ? "Skipped: " : "") + answer.text
						: g.note;
			} else if ((!resuming || pending.delete(entry.id)) && inputAuthor(entry)?.kind === "person") {
				note =
					typeof m.content === "string"
						? m.content
						: saidParts(m.content, entry)
								.map((c) => (c.type === "text" ? c.text : ""))
								.join("\n");
				if (/^\/goal(?:\s|$)/.test(note)) continue;
			} else continue;
			if (note.trim()) {
				if (g.tasks.some((step) => valid(g, step)) || g.receipts.some((row) => usable(g, row) && !row.operation))
					invalidate(g, "Additional instructions", now, entry.kind === "pi.things.reply");
				g.amendments.push(note.slice(0, 4500));
				g.stalled = 0;
				if (g.amendments.length > 16) g.amendments.shift();
			}
		}
	} while (cursor && (!resuming || g.question || pending.size > 0));
	g.through = through;
}

async function stopped(tx: Tx, id: ConversationId) {
	const goal = (await tx.doc(Goals, id)).current;
	if (goal && running(goal)) {
		account(goal, await usage(tx, id));
		transition(goal, "paused", "Stopped", Date.now());
	}
}

function archiveFocused(book: Book, archive: { items: Record<string, Goal> }, now: number) {
	const g = book.current;
	if (!g) return;
	if (running(g)) transition(g, "paused", "Switched goals", now);
	index(book, g);
	archive.items[String(g.id)] = g;
	delete book.current;
}

export const command: PersonCommand = {
	name: "goal",
	stopped,
	async run(open, target, text, draft, ctx) {
		const cmd = parse(text),
			id = target.id;
		let stopRun: Parameters<typeof stopConversation>[3];
		const submission = await target.commit(async (tx) => {
			const previous = await tx.submissionByRequest(id, draft.requestId);
			if (previous) return previous.id;
			const book = await tx.doc(Goals, id);
			const now = Date.now();
			const current = book.current;
			const action = cmd.action;
			const live = await tx.doc(LiveDoc, id);
			const busy = !!live.run || (await queuedInputs(tx, id)).length > 0;
			if (cmd.expected !== undefined && current?.id !== cmd.expected)
				throw invalid("args", "Goal changed. Refresh the panel.");
			const notify = () =>
				target.admit(tx, {
					type: "write",
					requestId: draft.requestId,
					entry: { kind: GoalNotice.kind, data: { id: book.current?.id ?? current?.id ?? 0, command: action } },
				});
			const hasOptions = Object.keys(cmd.policy).length > 0;
			const edit = action === "edit" && !cmd.text && !hasOptions && !cmd.guided;
			if (action === "history" || action === "status" || action === "settings" || edit) {
				if (edit && (!current || closed(current) || busy)) throw invalid("args", "Pause an open goal to edit it");
				if (action === "settings") Object.assign(book.defaults, cmd.policy);
				book.panel = {
					id: draft.requestId,
					tab:
						action === "history"
							? "history"
							: edit
								? "edit"
								: action === "settings" && !hasOptions
									? "settings"
									: "overview",
				};
				return notify();
			}
			delete book.panel;
			if (action === "pause" || action === "clear") {
				if (!current || (closed(current) && action === "pause")) throw invalid("args", "No open goal");
				if (running(current)) {
					account(current, await usage(tx, id));
					if (live.run) stopRun = { first: live.run.inputs[0], taskId: live.run.taskId };
				}
				if (action === "pause") transition(current, "paused", "Paused", now);
				else {
					if (!closed(current)) transition(current, "cancelled", "Cancelled", now);
					archiveFocused(book, await tx.doc(Archive, id), now);
				}
				return notify();
			}
			if (busy) throw invalid("args", "Pause the current run before changing the goal");
			const total = await usage(tx, id);
			if (action === "start" || action === "focus") {
				const archive = await tx.doc(Archive, id);
				const to = action === "focus" ? archive.items[cmd.text] : undefined;
				if (action === "focus" && (!to || closed(to))) throw invalid("args", "Choose an open goal from history");
				archiveFocused(book, archive, now);
				if (to) {
					book.current = to;
					delete archive.items[cmd.text];
					book.history = book.history.filter((x) => x.id !== Number(cmd.text));
					book.panel = { id: draft.requestId, tab: "overview" };
					return notify();
				}
				book.current = create(book.next++, cmd, book.defaults, total, now);
			} else {
				if (!current) throw invalid("args", "No focused goal");
				if (current.question || current.pendingInputs?.length) await directions(tx, id, current, now, true);
				current.baseline = total;
				revise(current, cmd, now);
			}
			// A paused conversation may have been used for unrelated work. Only new, placed inputs steer the goal.
			book.current!.through = (await tx.latestEntryId(id)) ?? 0;
			return target.admit(tx, { ...draft, whenBusy: "reject" });
		}, ctx);
		// Once pause/clear is durable, closing the caller must not strand the original run.
		if (stopRun) await stopConversation(open, conversationKey(id), BACKGROUND_CONTEXT, stopRun);
		return submission;
	},
};
