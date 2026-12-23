// Swarm controls shared between the coordinator and authenticated session participants.

import {
	type Context,
	type FacetHost,
	forbidden,
	invalid,
	type PiRoamPrincipal,
	until,
} from "@earendil-works/pi-roam/v1";
import { conversationId, type InputAuthor, inputDraft } from "@earendil-works/pi-roam/v1/harness";
import { admitBySessionAccess, LiveDoc, type Tx } from "@earendil-works/pi-roam/v1/worker";
import { type OpenHarness, SessionHarness } from "@earendil-works/pi-roam/v1/worker/harness";
import { stopConversation } from "@earendil-works/pi-roam/v1/worker/sessions";
import { type AgentRuntime, SubagentRuntime } from "@earendil-works/pi-roam/v1/worker/subagents";
import { swarmPlugin } from "./plugin.ts";
import {
	agentName,
	type Board,
	canMessage,
	type Member,
	SwarmResult,
	SwarmSession,
	targetsOf,
	visiblePosts,
} from "./swarm.ts";
import { requireBoard, requireLive, SwarmArchive, SwarmDoc, write } from "./swarm-doc.ts";
import { manageWorkspace, managing, owned, serial } from "./swarm-workspaces.ts";

function messageDraft(text: string, author: InputAuthor, requestId: string, drawn?: Parameters<typeof inputDraft>[3]) {
	return { ...inputDraft(author, text, [], drawn), requestId, whenBusy: "steer" as const };
}
export function active(team: AgentRuntime, board: Board) {
	const settings = team.sources.settings.value;
	if (!settings?.known || settings.main !== board.coordinator)
		throw forbidden("Swarm belongs to a different main conversation");
	return settings;
}
export function checkChannel(channel: string) {
	if (!/^[a-z][a-z0-9_-]{0,39}$/.test(channel)) throw invalid("args", "Use a lowercase channel slug without #");
}
function wake(tx: Tx, team: AgentRuntime, board: Board, m: Member, text: string, author: InputAuthor, now: number) {
	if (!canMessage(board, m)) throw invalid("args", `Unavailable member: ${m.name}`);
	const tree = owned(board, m.name);
	if (tree) {
		tree.state = "ready";
		delete tree.head;
		delete tree.summary;
		delete tree.error;
	}
	const row = active(team, board).conversations.get(m.conversation);
	const name = agentName(board.id, m.name);
	if (!row || row.name !== name || row.archived) throw invalid("args", `Unavailable member: ${m.name}`);
	m.last = now;
	m.notified = false;
	m.state = "working";
	m.cursor = board.posts.length;
	return team.enqueue(tx, conversationId(board.coordinator), {
		to: conversationId(m.conversation),
		name,
		text,
		author,
		delivery: { owner: swarmPlugin.name, token: { id: board.id, generation: m.generation } },
	});
}

export async function postMessage(
	team: AgentRuntime,
	id: number,
	author: InputAuthor,
	text: string,
	channel: string | undefined,
	ctx: Context,
) {
	const open = team.sources.harness.value!;
	const snapshot = requireBoard((await open.durable.snapshot(SwarmDoc, ctx))?.current, id);
	const main = await open.durable.conversation(conversationId(snapshot.coordinator), ctx);
	if (!text.trim()) throw invalid("args", "Empty message");
	return open.durable.commit(async (tx) => {
		const board = requireBoard((await tx.doc(SwarmDoc)).current, id);
		requireLive(board);
		active(team, board);
		if (!team.enabled()) throw forbidden("Subagent tools disabled");
		const from =
			author.kind === "person"
				? "user"
				: author.kind === "conversation"
					? author.conversation === board.coordinator
						? "coordinator"
						: board.members.find((m) => m.conversation === author.conversation && m.state !== "stopped")?.name
					: undefined;
		if (!from) throw forbidden("Only swarm participants may post");
		const member = board.members.find((m) => m.name === from);
		const room = channel ?? member?.channel ?? "main";
		checkChannel(room);
		const targets = targetsOf(text, board).filter((name) => name !== from);
		if (from === "user" && !targets.length) targets.push("coordinator");
		const now = Date.now();
		const p = write(board, from, text, "message", now, room, targets);
		if (member) {
			member.last = now;
			member.notified = false;
			if (/^\[blocked\]/i.test(text)) member.state = "blocked";
		}
		const message = `[Swarm #${room} · ${p.seq} · @${from}] ${text}`;
		for (const m of board.members) if (targets.includes(m.name)) await wake(tx, team, board, m, message, author, now);
		if (targets.includes("coordinator")) await main!.admit(tx, messageDraft(message, author, `swarm:${id}:${p.seq}`));
		return { seq: p.seq, targets };
	}, ctx);
}

export async function pause(team: AgentRuntime, id: number, ctx: Context) {
	const open = team.sources.harness.value!;
	const keys = await open.durable.commit(async (tx) => {
		const b = requireBoard((await tx.doc(SwarmDoc)).current, id);
		active(team, b);
		if (b.phase === "paused" || b.phase === "finished") return [];
		if (b.phase === "live") {
			b.phase = "pausing";
			for (const m of b.members) {
				m.generation++;
				m.notified = false;
			}
		}
		return b.members
			.filter((m) => m.state === "working" || m.state === "blocked" || m.state === "waiting")
			.map((m) => m.conversation);
	}, ctx);
	for (const key of keys) await stopConversation(open, key, ctx);
	await open.durable.commit(async (tx) => {
		const b = requireBoard((await tx.doc(SwarmDoc)).current, id);
		if (b.phase !== "pausing") return;
		b.phase = "paused";
		write(b, "system", "paused", "event", Date.now());
	}, ctx);
}

export async function resume(team: AgentRuntime, id: number, author: InputAuthor, ctx: Context) {
	const open = team.sources.harness.value!;
	await open.durable.commit(async (tx) => {
		const b = requireBoard((await tx.doc(SwarmDoc)).current, id);
		active(team, b);
		if (!team.enabled() || b.phase !== "paused") throw invalid("args", "Cannot resume this swarm");
		b.phase = "live";
		const now = Date.now();
		write(b, "system", "resumed", "event", now);
		for (const m of b.members)
			if (m.state === "working" || m.state === "waiting" || m.state === "blocked") {
				await wake(
					tx,
					team,
					b,
					m,
					`Swarm resumed. Read the board since ${m.cursor}, check existing work before continuing. Task: ${m.task}`,
					author,
					now,
				);
			}
	}, ctx);
}

export async function monitor(team: AgentRuntime, ctx: Context, now = Date.now()) {
	const open = team.sources.harness.value;
	if (!open || open.closing || !team.enabled()) return;
	const board = (await open.durable.snapshot(SwarmDoc, ctx))?.current;
	const settings = team.sources.settings.value;
	if (!board || !settings?.known || board.coordinator !== settings.main) return;
	// Recover an interrupted pause without racing a live stop or a subsequent resume.
	if (board.phase === "pausing") {
		if (!managing(open)) await serial(open, () => pause(team, board.id, ctx));
		return;
	}
	const due = (m: Member) =>
		(m.notified || now - m.last >= 180000) && (m.state === "working" || m.state === "waiting");
	if (board.phase !== "live" || !board.members.some(due)) return;
	const main = await open.durable.conversation(conversationId(board.coordinator), ctx);
	await open.durable.commit(async (tx) => {
		const b = (await tx.doc(SwarmDoc)).current;
		if (!b || b.id !== board.id || b.phase !== "live") return;
		// A quiet board is normal during a generation, tool call or compaction. Read the
		// run and update its warning in one transaction, including recovery after restart.
		const idle: Member[] = [];
		let working = false;
		for (const member of b.members) {
			if (!due(member)) {
				if (member.state === "working") working = true;
				continue;
			}
			const live = await tx.doc(LiveDoc, conversationId(member.conversation));
			if (live.run || live.compactions?.length) {
				working = true;
				if (member.notified) member.notified = false;
			} else idle.push(member);
		}
		// A dependent may legitimately wait for a busy peer. Polling never changes the
		// last message time used to order the team in the pane.
		const names = idle.filter((member) => {
			if (member.state === "waiting" && working) {
				if (member.notified) member.notified = false;
				return false;
			}
			return !member.notified;
		});
		if (!names.length) return;
		for (const m of names) m.notified = true;
		const p = write(b, "system", names.map((m) => m.name).join(", "), "alert", now, "main", ["coordinator"]);
		await main!.admit(
			tx,
			messageDraft(
				`Swarm: no active run or update in 3 minutes from ${p.text}. Check progress before intervening.`,
				{ kind: "conversation", conversation: b.coordinator, name: "Swarm monitor" },
				`swarm:${b.id}:${p.seq}`,
				{ kind: SwarmResult, data: { id: b.id } },
			),
		);
	}, ctx);
}

export function serveSwarm(host: FacetHost<PiRoamPrincipal>) {
	host.serve(
		SwarmSession,
		(_params, principal, _admitted, self) => {
			const harness = self.registry(SessionHarness);
			const team = self.registry(SubagentRuntime);
			const get = async (ctx: Context) => (await until(team, (x) => x !== undefined, ctx))!;
			function author(): InputAuthor {
				if (principal.kind !== "person") throw forbidden("Person required");
				return { kind: "person", person: principal.person, name: principal.name };
			}
			return {
				board: () => {
					const followed = self.follow(harness, async (open: OpenHarness, observer, ctx) => {
						await open.durable.commit(async (tx) => {
							await tx.doc(SwarmDoc);
						}, ctx);
						return (await open.durable.observeDoc(SwarmDoc, observer, ctx))!;
					});
					return self.derive([followed], ([doc]) => doc);
				},
				worktree: async ({ id, name, action, head }, ctx) => {
					author();
					const runtime = await get(ctx);
					const open = await until(harness, (x) => x !== undefined, ctx);
					if (!open || !runtime.enabled()) throw forbidden("Subagent tools disabled");
					await serial(open, async () => {
						const b = requireBoard((await open.durable.snapshot(SwarmDoc, ctx))?.current, id);
						active(runtime, b);
						await manageWorkspace({ open, ctx, scope: ctx }, b, name, action, head);
					});
					return null;
				},
				history: async ({ id }, ctx) => {
					const open = await until(harness, (x) => x !== undefined, ctx);
					const archive = await open!.durable.snapshot(SwarmArchive, ctx);
					return requireBoard(
						archive?.runs.find((run) => run.id === id),
						id,
					);
				},
				post: async ({ id, text, channel }, ctx) => {
					await postMessage(await get(ctx), id, author(), text, channel, ctx);
					return null;
				},
				pause: async ({ id }, ctx) => {
					const runtime = await get(ctx);
					await serial(runtime.sources.harness.value!, () => pause(runtime, id, ctx));
					return null;
				},
				resume: async ({ id }, ctx) => {
					const runtime = await get(ctx);
					await serial(runtime.sources.harness.value!, () => resume(runtime, id, author(), ctx));
					return null;
				},
			};
		},
		{ admit: admitBySessionAccess(SwarmSession) },
	);
}

// Observe before checking the starting value, so a post committed as a tool parks cannot be lost.
// A bounded wait releases the model turn even when nobody speaks. Carriers still deliver later replies.
export async function waitForBoard(
	open: OpenHarness,
	initial: Board,
	who: string,
	since: number,
	mentionsOnly: boolean,
	ctx: Context,
) {
	const shouldWake = (b: Board | undefined) =>
		!b ||
		b.id !== initial.id ||
		b.phase !== "live" ||
		!b.members.some((m) => m.state === "working" && m.name !== who) ||
		visiblePosts(b, who, since, mentionsOnly).length > 0;
	if (shouldWake(initial)) return initial;
	const ready = Promise.withResolvers<void>();
	const observation = await open.durable.observeDoc(
		SwarmDoc,
		{
			advance(call) {
				if (call.kind === "failed" || shouldWake(call.value.current)) ready.resolve();
			},
			end() {
				ready.resolve();
			},
		},
		ctx,
	);
	if (!observation) return initial;
	const cancel = () => ready.resolve();
	const timer = setTimeout(cancel, 25000);
	ctx.abortSignal?.addEventListener("abort", cancel, { once: true });
	try {
		ctx.abortSignal?.throwIfAborted();
		if (!shouldWake(observation.value.current)) await ready.promise;
		ctx.abortSignal?.throwIfAborted();
		return requireBoard((await open.durable.snapshot(SwarmDoc, ctx))?.current, initial.id);
	} finally {
		clearTimeout(timer);
		ctx.abortSignal?.removeEventListener("abort", cancel);
		observation.detach();
	}
}
