// Durable swarm state and the atomic join and completion records written by carriers.

import { invalid } from "@earendil-works/pi-roam/v1";
import { type ConversationKey, conversationId, conversationKey } from "@earendil-works/pi-roam/v1/harness";
import { type ConversationId, defineDoc, type Tx } from "@earendil-works/pi-roam/v1/worker";
import type { Outcome } from "@earendil-works/pi-roam/v1/worker/subagents";
import { consumeWait } from "./channels.ts";
import { persisted } from "./compat.ts";
import { type Board, type LinkData, type Member, type Post, SwarmLink } from "./swarm.ts";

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

/** Use short public titles in the transcript, leaving full worker instructions on the board. */
export function linkData(board: Board, planned?: readonly Pick<Member, "name" | "task" | "title">[]): LinkData {
	const people = planned ?? board.members.slice(0, board.initialSize);
	const data: LinkData = { id: board.id };
	if (planned) data.pending = true;
	if (people.length) {
		data.brief = {
			goal: excerpt(board.goal, 180),
			assignments: people.map(({ name, title, task }) => ({
				name,
				title: excerpt(title?.trim() || task.trim().split("\n", 1)[0]!, 100),
			})),
		};
	}
	return data;
}

function excerpt(text: string, max: number) {
	const line = text.trim().replace(/\s+/g, " ");
	const characters = Array.from(line);
	return characters.length > max ? `${characters.slice(0, max).join("")}…` : line;
}

/** The final position of the link and the terminal board phase must survive a restart together. */
export async function finishBoard(tx: Tx, board: Board) {
	board.phase = "finished";
	await tx.appendEntry(SwarmLink, conversationId(board.coordinator), { data: linkData(board) });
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
	// The document owns a copy. Attach outcome metadata to that copy, never to the detached input.
	return board.posts.at(-1)!;
}

export type Assignment = { id: number } & Pick<
	Member,
	| "role"
	| "name"
	| "task"
	| "channel"
	| "thread"
	| "description"
	| "title"
	| "subscriptions"
	| "fork"
	| "writes"
	| "dependencies"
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
	const reader = board.readers?.find((r) => r.name === m.name);
	const waiting = !!reader?.wait && state === "done" && !marker;
	m.state = waiting ? "waiting" : state;
	if (m.state !== "waiting") consumeWait(board, m.name);
	consumeWait(board, "coordinator");
	m.last = now;
	m.notified = false;
	write(board, m.name, outcome.text, "result", now, m.channel, ["coordinator"]).state = m.state;
	return board.coordinator === conversationKey(back) ? { state: m.state, board } : false;
}
