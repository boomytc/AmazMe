// Durable swarm state and the atomic join and completion records written by carriers.

import { invalid } from "@earendil-works/pi-roam/v1";
import { type ConversationKey, conversationId, conversationKey } from "@earendil-works/pi-roam/v1/harness";
import { type ConversationId, defineDoc, type Tx } from "@earendil-works/pi-roam/v1/worker";
import type { Outcome } from "@earendil-works/pi-roam/v1/worker/subagents";
import { persisted } from "./compat.ts";
import { type Board, type Member, type Post, SwarmLink } from "./swarm.ts";

// Keep completed boards out of the live subscription. Load one on demand when replaying an older run.
export const SwarmArchive = defineDoc<{ runs: Board[] }>({
	scope: "session",
	kind: persisted.id("swarm-archive"),
	version: 1,
	initial: () => ({ runs: [] }),
	checkpointWhen: (_value, _ops, info) => info.deltasSinceBase >= 16,
});
export const SwarmDoc = defineDoc<{
	current?: Board;
	history: { id: number; title: string; members?: ConversationKey[] }[];
}>({
	scope: "session",
	kind: persisted.id("swarm"),
	version: 1,
	initial: () => ({ history: [] }),
	checkpointWhen: (_value, _ops, info) => info.deltasSinceBase >= 32,
});

export function requireBoard(board: Board | undefined, id?: number): Board {
	if (!board || (id !== undefined && board.id !== id))
		throw invalid("args", "No matching swarm. Start one or refresh the board.");
	return board;
}
/** The final position of the link and the terminal board phase must survive a restart together. */
export async function finishBoard(tx: Tx, board: Board) {
	board.phase = "finished";
	await tx.appendEntry(SwarmLink, conversationId(board.coordinator), { data: { id: board.id } });
}

export function requireLive(board: Board) {
	if (board.phase !== "live") throw invalid("args", `Swarm is ${board.phase}`);
}
export function write(
	board: Board,
	agent: string,
	text: string,
	kind: Post["kind"],
	now: number,
	channel = "main",
	targets: string[] = [],
) {
	const post: Post = { seq: board.posts.length + 1, time: now, agent, text, kind, channel, targets };
	board.posts.push(post);
	return post;
}

export type Assignment = { id: number } & Pick<
	Member,
	"role" | "name" | "task" | "channel" | "thread" | "description" | "title"
>;
export async function enlist(tx: Tx, assignment: Assignment, key: ConversationKey, now: number) {
	const board = requireBoard((await tx.doc(SwarmDoc)).current, assignment.id);
	requireLive(board);
	const { id: _id, ...member } = assignment;
	const { name, task, channel } = member;
	if (board.members.some((m) => m.name === name) || board.members.length >= 24)
		throw invalid("args", "Swarm member name taken or roster full");
	const post = write(board, "coordinator", task, "assignment", now, channel, [name]);
	board.members.push({
		...member,
		conversation: key,
		state: "working",
		last: now,
		notified: false,
		generation: 1,
		cursor: post.seq,
	});
}

export type Dispatch = { id: number; generation: number };
export function currentMember(board: Board | undefined, to: ConversationId, dispatch: Dispatch) {
	if (!board || board.phase !== "live" || board.id !== dispatch.id) return;
	return board.members.find(
		(m) => m.conversation === conversationKey(to) && m.generation === dispatch.generation && m.state !== "stopped",
	);
}

export async function recordResult(
	tx: Tx,
	to: ConversationId,
	dispatch: Dispatch,
	back: ConversationId,
	outcome: Outcome,
	now: number,
) {
	const board = (await tx.doc(SwarmDoc)).current;
	const m = currentMember(board, to, dispatch);
	if (!board || !m) return false;
	// Models may put the status on its own line after the evidence.
	const marker = /^\s*\[(done|blocked|waiting)\]/im.exec(outcome.text)?.[1]?.toLowerCase();
	const state =
		outcome.state !== "answered" ? outcome.state : marker === "blocked" || marker === "waiting" ? marker : "done";
	m.state = state;
	m.last = now;
	m.notified = false;
	write(board, m.name, outcome.text, "result", now, m.channel, ["coordinator"]).state = state;
	return board.coordinator === conversationKey(back) ? state : false;
}
