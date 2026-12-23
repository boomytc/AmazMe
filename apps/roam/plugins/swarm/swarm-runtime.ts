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
import { checkOpen, consumeWait, listeners } from "./channels.ts";
import { readyForReview } from "./coordination.ts";
import { swarmPlugin } from "./plugin.ts";
import { diagnose } from "./stalls.ts";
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
export async function deliverResult(tx: Tx, team: AgentRuntime, b: Board, now: number) {
	const p = b.posts.at(-1);
	// A parking receipt is a state change. Broadcasting it as news makes two
	// any-post listeners wake one another forever without a single new message.
	if (!p || p.kind !== "result" || !team.enabled()) return;
	if (p.state === "waiting") {
		// A dependency may have reported while the reviewer was finishing its turn.
		// Handle that race once, without broadcasting the waiting receipt to peers.
		const m = b.members.find((m) => m.name === p.agent);
		if (!m?.dependencies?.length || !canMessage(b, m)) return;
		const result = b.posts.findLast(
			(post) =>
				post.seq > m.cursor && post.kind === "result" && post.state === "done" && readyForReview(b, m, post.agent),
		);
		if (result) {
			const note = `Dependencies ready at #${result.seq}. Read their reports before continuing.`;
			write(b, "system", note, "event", now, m.channel, [m.name]);
			await wake(tx, team, b, m, note, { kind: "conversation", conversation: b.coordinator, name: "Swarm" }, now);
		}
		return;
	}
	const waiting = listeners(b, p.agent, p.channel);
	for (const member of b.members) {
		const ready = p.state === "done" && readyForReview(b, member, p.agent);
		if ((!ready && !waiting.includes(member.name)) || !canMessage(b, member)) continue;
		const row = active(team, b).conversations.get(member.conversation);
		if (!row || row.archived || row.name !== agentName(b.id, member.name)) continue;
		if (!p.targets.includes(member.name)) p.targets.push(member.name);
		await wake(
			tx,
			team,
			b,
			member,
			`Swarm result #${p.seq} from @${p.agent}. Read the board and continue your assignment.`,
			{ kind: "conversation", conversation: b.coordinator, name: "Swarm" },
			now,
		);
	}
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
	consumeWait(board, m.name);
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
		checkOpen(board, room);
		if (/(?:^|[^\p{L}\p{N}_.+-])@#main(?![a-z0-9_-])/iu.test(text))
			throw invalid("args", "Use @all instead of @#main");
		const targets = targetsOf(text, board).filter((name) => name !== from);
		if (from === "user" && !targets.length && !text.includes("@#")) targets.push("coordinator");
		for (const name of listeners(board, from, room)) if (!targets.includes(name)) targets.push(name);
		if (targets.includes("coordinator")) consumeWait(board, "coordinator");
		delete board.lastEscalation;
		const now = Date.now();
		const p = write(board, from, text, "message", now, room, targets);
		if (member) {
			member.last = now;
			member.notified = false;
			if (/^\[blocked\]/i.test(text)) member.state = "blocked";
		}
		const message = `[Swarm #${room} · ${p.seq} · @${from}] ${text}`;
		// Durable admissions can read tables. Stage the coordinator input before creating any member tasks.
		if (targets.includes("coordinator")) await main!.admit(tx, messageDraft(message, author, `swarm:${id}:${p.seq}`));
		for (const m of board.members)
			if (targets.includes(m.name)) {
				delete m.retry;
				await wake(tx, team, board, m, message, author, now);
			}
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
			for (const reader of b.readers ?? []) delete reader.wait;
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
		delete b.lastEscalation;
		const now = Date.now();
		write(b, "system", "resumed", "event", now);
		for (const m of b.members)
			if (m.state === "working" || m.state === "waiting" || m.state === "blocked") {
				await wake(
					tx,
					team,
					b,
					m,
					`Swarm resumed. Read the board since ${Math.max(m.cursor, b.readers?.find((r) => r.name === m.name)?.read ?? 0)}, check existing work before continuing. Task: ${m.task}`,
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
	if (board.phase !== "live" || managing(open)) return;
	const unattended = (b: Board) => {
		const recent = b.posts.at(-1);
		return (
			recent &&
			now - recent.time >= 180000 &&
			!b.lastEscalation &&
			((recent.kind === "message" &&
				!recent.targets.length &&
				recent.agent !== "coordinator" &&
				recent.seq > (b.readers?.find((r) => r.name === "coordinator")?.read ?? 0)) ||
				b.members.some((m) => m.state === "failed" || m.state === "blocked"))
		);
	};
	if (!board.members.some(due) && !unattended(board)) return;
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
		if (working || (!names.length && !unattended(b))) return;
		const coordinator = await tx.doc(LiveDoc, conversationId(b.coordinator));
		if (coordinator.run || coordinator.compactions?.length) return;
		const diagnosis = diagnose(b, names);
		const author = { kind: "conversation", conversation: b.coordinator, name: "Swarm monitor" } as const;
		if (diagnosis.retry) {
			const m = diagnosis.retry;
			const row = settings.conversations.get(m.conversation);
			if (row && !row.archived && row.name === agentName(b.id, m.name)) {
				const message =
					"Check handoff #" +
					diagnosis.source.seq +
					" from @" +
					diagnosis.source.agent +
					". Read the board before continuing. Do not repeat completed work.";
				const retry = write(b, "system", message, "event", now, m.channel, [m.name]);
				m.retry = retry.seq;
				await wake(tx, team, b, m, message, author, now);
				return;
			}
		}
		for (const m of names) m.notified = true;
		const last =
			b.posts.findLast(
				(p) =>
					p.kind === "result" &&
					b.members.some((m) => m.name === p.agent && (m.state === "failed" || m.state === "blocked")),
			) ?? b.posts.at(-1);
		const reason = diagnosis.reason || `Check #${last?.seq} from @${last?.agent} (${last?.state})`;
		const p = write(b, "system", reason, "alert", now, "main", ["coordinator"]);
		b.lastEscalation = p.seq;
		consumeWait(b, "coordinator");
		await main!.admit(
			tx,
			messageDraft(
				`Swarm stalled: ${p.text}. Inspect the cited messages and dependencies, then resolve or reassign. Do not repeat a failed retry. Update overview with the risk and evidence.`,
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
	if (shouldWake(initial)) return;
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
	if (!observation) return;
	const cancel = () => ready.resolve();
	const timer = setTimeout(cancel, 25000);
	ctx.abortSignal?.addEventListener("abort", cancel, { once: true });
	try {
		ctx.abortSignal?.throwIfAborted();
		if (!shouldWake(observation.value.current)) await ready.promise;
		ctx.abortSignal?.throwIfAborted();
	} finally {
		clearTimeout(timer);
		ctx.abortSignal?.removeEventListener("abort", cancel);
		observation.detach();
	}
}
