// Code mode tools for the coordinator and the members of its swarm.

import {
	arr,
	bool,
	type Context,
	forbidden,
	int,
	invalid,
	type JsonValue,
	obj,
	oneOf,
	opt,
	type Static,
	str,
	unknown,
} from "@earendil-works/pi-roam/v1";
import { conversationKey, ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import type { ToolExecutionApi } from "@earendil-works/pi-roam/v1/worker";
import { answered, defineTool } from "@earendil-works/pi-roam/v1/worker/harness";
import { PlaceInput, stopConversation } from "@earendil-works/pi-roam/v1/worker/sessions";
import { type AgentActions, type AgentRuntime, SUBAGENTS_NAMESPACE } from "@earendil-works/pi-roam/v1/worker/subagents";
import { changeChannel, checkChannel, checkOpen, consumeWait, readPage, rooms } from "./channels.ts";
import {
	coverage,
	isolation,
	readOnlyAssignment,
	reviewer,
	validateDependencies,
	writesFiles,
} from "./coordination.ts";
import { closingHighlights, updateOverview } from "./overview.ts";
import { swarmPlugin } from "./plugin.ts";
import {
	agentName,
	type Board,
	Channel,
	Highlights,
	Layout,
	Message,
	SwarmLink,
	subscriptions,
	type Workspace,
} from "./swarm.ts";
import {
	type Assignment,
	enlist,
	finishBoard,
	linkData,
	requireBoard,
	requireLive,
	SwarmArchive,
	SwarmDoc,
	write,
} from "./swarm-doc.ts";
import { active, pause, postMessage, resume, waitForBoard } from "./swarm-runtime.ts";
import { manageWorkspace, owned, prepare, serial } from "./swarm-workspaces.ts";

const Worker = obj({
	workspace: opt(oneOf("inherit", "share", "worktree", "branch", "clone")),
	writes: opt(bool()),
	channels: opt(arr(Channel)),
	fork: opt(Channel),
	dependencies: opt(arr(Channel)),
	name: Channel,
	role: opt(str({ max: 80 })),
	task: Message,
	thread: opt(str({ max: 120 })),
	description: opt(str({ max: 320 })),
	title: opt(str({ max: 120 })),
	channel: opt(Channel),
	context: opt(oneOf("fork", "fresh")),
	model: opt(ModelChoice),
	location: opt(PlaceInput),
});
const Manage = obj({
	head: opt(str()),
	action: oneOf(
		"overview",
		"inspect",
		"merge",
		"cleanup",
		"start",
		"status",
		"add",
		"title",
		"channel",
		"models",
		"model",
		"kill",
		"pause",
		"resume",
		"finish",
	),
	op: opt(oneOf("create", "list", "subscribe", "unsubscribe", "archive")),
	topic: opt(str({ max: 240 })),
	highlights: opt(Highlights),
	layout: opt(Layout),
	goal: opt(Message),
	title: opt(str({ min: 1, max: 160 })),
	workers: opt(arr(Worker)),
	name: opt(Channel),
	channel: opt(Channel),
	model: opt(ModelChoice),
	summary: opt(Message),
});
const Cursor = obj({
	channel: opt(str()),
	status: opt(bool()),
	since: opt(int({ min: 0 })),
	mentions_only: opt(bool()),
});
const prefix = `${SUBAGENTS_NAMESPACE}__`;
/** The worker owns the tool names and the meaning of a successful board receipt. */
export const teamRun = {
	command: "swarm",
	receipt(name: string, subject: unknown, success: boolean) {
		if (name === `${prefix}swarm_wait` || name === `${prefix}read_board`)
			return { operation: name.slice(prefix.length) };
		if (name !== `${prefix}swarm`) return undefined;
		const data = subject as { action?: string; run?: number; failed?: boolean; boardOnly?: boolean } | undefined;
		return {
			...(success && data?.action === "start" && Number.isSafeInteger(data.run) && data.run! > 0
				? { started: data.run }
				: {}),
			...(data?.failed ? { failed: true } : {}),
			...(data?.boardOnly === true ? { operation: `swarm.${data.action}` } : {}),
		};
	},
};
export function delegates(name: string, args: Readonly<Record<string, unknown>>) {
	return name === `${prefix}swarm` && (args.action === "start" || args.action === "add");
}
function channelsOf(w: Static<typeof Worker>) {
	return [...new Set([...(w.channel ? [w.channel] : []), ...(w.channels ?? [])])].filter((r) => r !== "main");
}
function participant(b: Board, api: ToolExecutionApi) {
	const key = conversationKey(api.conversationId);
	if (key === b.coordinator) return "coordinator";
	const member = b.members.find((m) => m.conversation === key && m.state !== "stopped");
	if (!member) throw forbidden("Not a member of this swarm");
	return member.name;
}

function canFinish(b: Board) {
	return (
		(b.phase === "live" || b.phase === "paused") &&
		b.members.every((m) => m.state === "done" || m.state === "stopped")
	);
}
function status(b: Board, team: AgentRuntime) {
	const settings = active(team, b);
	return {
		id: b.id,
		title: b.title,
		goal: b.goal,
		phase: b.phase,
		head: b.posts.length,
		worktrees: b.worktrees ?? [],
		staffing: coverage(b),
		channels: rooms(b),
		readers: b.readers ?? [],
		overview: b.highlights ?? null,
		layout: b.layout ?? null,
		members: b.members.map((m) => {
			const { name, role, task, channel, conversation, state } = m;
			const tree = owned(b, name);
			return {
				channels: subscriptions(m).map((s) => s.channel),
				dependencies: m.dependencies ?? [],
				fork: m.fork ?? null,
				name,
				workspace: tree ? (tree.kind ?? "worktree") : "inherit",
				role,
				model:
					settings.conversations.get(conversation)?.model ??
					settings.conversations.get(b.coordinator)?.model ??
					null,
				task,
				channel,
				conversation,
				state,
			};
		}),
	};
}

/** Only the shared goal and branch constraints travel to further delegations.
 * Board membership, committing and reporting belong to the assigned member. */
function brief(a: Assignment, goal: string, roster: string, tree?: Workspace) {
	const checkout = tree
		? `Work only in this Git ${tree.kind === "clone" ? "clone" : "worktree"}: ${tree.path}, branch ${tree.branch}, based on ${tree.base}. The coordinator's uncommitted changes are excluded. Never push, switch branches, remove worktrees or merge into the coordinator checkout.`
		: "Other members may edit the same checkout.";
	const constraints = [...(readOnlyAssignment(a) ? ["Read-only assignment. Do not edit files."] : []), checkout].join(
		" ",
	);
	const task = [
		`Swarm #${a.id}: you are @${a.name}, ${a.role} in #${a.channel}. Team: ${roster}.`,
		`Channels: ${["main", ...(a.subscriptions ?? []).map((s) => s.channel)].join(", ")}. Dependencies: ${a.dependencies?.join(", ") || "none"}.`,
		...(a.dependencies?.length
			? [
					"Read their results with read_board({channel:'*'}) before verifying. If incomplete reply [waiting] and name the missing members.",
				]
			: []),
		`Prior conversation is context only. Work within your assignment and permissions. Your assignment: ${a.task}`,
		...(tree && a.writes
			? [
					"Respect user limits on commands. Verify and commit only your assigned changes on this branch before reporting [done]. Report the commit and tests.",
				]
			: []),
		"If delegating, specify the narrower scope and verify the result before reporting. Use wait:true if you need the answer inline.",
		`Coordinate using tools.${prefix}read_board({since:0}) and tools.${prefix}post_message({text:"@name ..."}). Avoid chatter. Do not send results via send or post_message. Your final text is automatically posted and delivered to the coordinator.`,
		"Start your final reply with [done] and evidence, [blocked] and what is needed, or [waiting] if awaiting a dependency. When waiting name each dependency with @name in the [waiting] reply. Use swarm_wait({since:lastSeen,mentions_only:false}) to park for any subscribed post or omit mentions_only for direct calls. A targeted mention wakes you.",
	].join("\n");
	return {
		task,
		handoff: { objective: goal, constraints, purpose: reviewer(a) ? ("review" as const) : ("delivery" as const) },
	};
}

export function swarmTools(team: AgentRuntime, { launch, update }: AgentActions, started: () => void) {
	const { sources } = team;
	const board = async (ctx: Context) =>
		requireBoard((await sources.harness.value!.durable.snapshot(SwarmDoc, ctx))?.current);
	async function manage(args: Static<typeof Manage>, api: ToolExecutionApi, ctx: Context): Promise<JsonValue> {
		const { action, workers = [] } = args;
		const coordinator = conversationKey(api.conversationId);
		const settings = sources.settings.value;
		if (action !== "overview" && (args.highlights || args.layout))
			throw invalid("args", "Use action overview for highlights and layout");
		if (action === "channel") {
			return api.commit(async (tx) => {
				const b = requireBoard((await tx.doc(SwarmDoc)).current);
				active(team, b);
				requireLive(b);
				changeChannel(b, participant(b, api), args);
				return { channels: rooms(b) };
			}, ctx);
		}
		if (!settings?.known || settings.main !== coordinator)
			throw forbidden("Only the main conversation manages a swarm");
		if (action === "models")
			return {
				models: (
					await api.models.getAvailableOfType("chat", undefined, {
						...(ctx.abortSignal ? { signal: ctx.abortSignal } : {}),
					})
				).map((m) => ({ provider: m.provider, model: m.id })),
			};
		const open = sources.harness.value!;
		const access = { open, ctx };
		const previous = (await open.durable.snapshot(SwarmDoc, ctx))?.current;
		if (action === "status" && !previous) return { phase: "idle" };
		if (action === "overview") {
			return api.commit(async (tx) => {
				const b = requireBoard((await tx.doc(SwarmDoc)).current, previous?.id);
				active(team, b);
				updateOverview(b, args);
				return { updated: true };
			}, ctx);
		}
		if (action === "start" || action === "add") {
			if (!workers.length || workers.length > 12) throw invalid("args", "Provide 1–12 workers");
			const prior = action === "add" ? previous : undefined;
			const writers =
				workers.filter((w) => writesFiles(w)).length +
				(prior?.members.filter((m) => m.writes && m.state === "working").length ?? 0);
			const names = new Set(prior?.members.map((m) => m.name));
			for (const w of workers) {
				checkChannel(w.name);
				if (w.workspace && w.workspace !== "inherit" && w.location !== undefined)
					throw invalid("args", "Specify either workspace or location");
				for (const room of channelsOf(w)) prior ? checkOpen(prior, room) : checkChannel(room);
				if (w.writes && reviewer(w)) throw invalid("args", "An independent reviewer cannot be an author");
				if (w.fork && w.context) throw invalid("args", "Specify fork or context");
				if (
					w.fork &&
					w.fork !== "coordinator" &&
					!prior?.members.some((m) => m.name === w.fork && m.state !== "stopped")
				)
					throw invalid("args", "Fork from an existing member of this run");
				if (w.location && !w.workspace && writers > 1 && writesFiles(w))
					throw invalid("args", "Parallel authors need isolation or explicit inherit");
				if (
					!w.task.trim() ||
					["all", "main", "user", "coordinator", "system"].includes(w.name) ||
					names.has(w.name)
				)
					throw invalid("args", `Invalid or duplicate worker: ${w.name}`);
				names.add(w.name);
			}
			validateDependencies(
				workers,
				new Set([
					...workers.map((w) => w.name),
					...(prior?.members.filter((m) => m.state !== "stopped").map((m) => m.name) ?? []),
				]),
			);
			if (names.size > 24) throw invalid("args", "Roster full");
			const run = await api.commit(async (tx) => {
				const doc = await tx.doc(SwarmDoc);
				if (action === "start") {
					if (doc.current && doc.current.phase !== "finished")
						throw invalid("args", "Swarm active. Use status, add, resume or finish.");
					const goal = args.goal?.trim();
					if (!goal) throw invalid("args", "Start needs a goal");
					if (doc.current) {
						if (!previous || previous.id !== doc.current.id || previous.phase !== "finished")
							throw invalid("args", "Swarm changed, check status");
						const archive = await tx.doc(SwarmArchive);
						archive.runs.push(previous);
						doc.history.push({
							id: previous.id,
							title: previous.title,
							members: previous.members.map((m) => m.conversation),
						});
					}
					doc.current = {
						id: (doc.current?.id ?? 0) + 1,
						coordinator,
						goal,
						title: args.title?.trim() || goal.slice(0, 60),
						phase: "live",
						members: [],
						posts: [],
					};
					await tx.appendEntry(SwarmLink, api.conversationId, { data: linkData(doc.current, workers) });
				}
				const b = requireBoard(doc.current);
				active(team, b);
				requireLive(b);
				// Members are appended in launch order. Later additions belong only on the board.
				if (action === "add") b.initialSize ??= b.members.length;
				// A failed launch may have reserved the alias before the member could join.
				if (b.worktrees) {
					const retry = new Set(workers.map((w) => w.name));
					for (const tree of b.worktrees) {
						if (retry.has(tree.name) && tree.state !== "removed")
							throw invalid("args", "Clean up the previous worktree before retrying this member");
					}
					b.worktrees = b.worktrees.filter((tree) => !retry.has(tree.name));
				}
				return { id: b.id, goal: b.goal };
			}, ctx);
			if (action === "start") started();
			const errors: string[] = [];
			for (const w of workers) {
				const {
					name,
					role = "worker",
					task,
					thread,
					description,
					title,
					channel: _room,
					channels: _rooms,
					dependencies,
					fork,
					writes: _writes,
					workspace: _workspace,
					...options
				} = w;
				const channels = channelsOf(w);
				const channel = channels[0] ?? "main";
				const parent = prior?.members.find((m) => m.name === fork);
				if (fork === "coordinator") options.context = "fork";
				const assignment = {
					...(w.writes !== undefined || writesFiles(w) || reviewer(w) ? { writes: writesFiles(w) } : {}),
					...(dependencies ? { dependencies } : {}),
					...(fork ? { fork } : {}),
					subscriptions: channels.map((channel) => ({ channel, since: prior?.posts.length ?? 0 })),
					id: run.id,
					name,
					role,
					task,
					channel,
					...(thread ? { thread } : {}),
					...(description ? { description } : {}),
					...(title?.trim() ? { title: title.trim() } : {}),
				};
				try {
					const workspace = isolation(w, writers);
					const tree =
						workspace === "inherit" ? undefined : await prepare(access, await board(ctx), name, workspace);
					if (tree) options.location = { machine: tree.machine, folder: tree.folder };
					await launch(
						api,
						ctx,
						{
							...options,
							name: agentName(run.id, name),
							...brief(assignment, run.goal, [...names].join(", "), tree),
						},
						{
							...(parent ? { forkFrom: parent.conversation } : {}),
							delivery: { owner: swarmPlugin.name, token: { id: run.id, generation: 1 } },
							register: (tx, key) => enlist(tx, assignment, key, Date.now()),
							rollback: async (tx, key) => {
								const b = (await tx.doc(SwarmDoc)).current;
								if (b?.id === run.id) {
									b.members = b.members.filter((m) => m.conversation !== key);
								}
							},
						},
					);
				} catch (error) {
					ctx.abortSignal?.throwIfAborted();
					errors.push(`${name}: ${String(error)}`);
					const current = await board(ctx);
					if (owned(current, name) && !current.members.some((m) => m.name === name)) {
						try {
							await manageWorkspace(access, current, name, "cleanup");
						} catch (cleanup) {
							ctx.abortSignal?.throwIfAborted();
							errors.push(String(cleanup));
						}
					}
				}
			}
			if (errors.length) {
				await api.commit(async (tx) => {
					const b = requireBoard((await tx.doc(SwarmDoc)).current, run.id);
					write(b, "system", errors.join("\n"), "alert", Date.now());
					// An empty failed launch must not block a fresh start. Retain the board while Git needs attention.
					if (!b.members.length && !b.worktrees?.some((tree) => tree.state !== "removed")) {
						await finishBoard(tx, b);
					}
				}, ctx);
			}
			return { ...status(await board(ctx), team), errors };
		}
		const b = requireBoard(previous);
		active(team, b);
		const author = { kind: "conversation" as const, conversation: coordinator, name: "main", main: true as const };
		if (action === "inspect" || action === "merge" || action === "cleanup") {
			if (!args.name) throw invalid("args", "Specify a member name");
			await manageWorkspace(access, b, args.name, action, args.head);
		} else if (action === "pause") await pause(team, b.id, ctx);
		else if (action === "resume") await resume(team, b.id, author, ctx);
		else if (action === "model") {
			requireLive(b);
			const m = b.members.find((m) => m.name === args.name);
			if (!m || !args.model) throw invalid("args", "Provide member name and model");
			const name = agentName(b.id, m.name);
			const row = settings.conversations.get(m.conversation);
			if (row?.archived || row?.name !== name) throw invalid("args", "Member unavailable");
			await update(api, ctx, { name, model: args.model });
		} else if (action !== "status") {
			if (action === "finish") {
				if (!canFinish(b))
					throw invalid("args", "Resolve failed or unfinished tasks, or explicitly stop their workers first");
				for (const w of b.worktrees ?? [])
					if (w.state !== "removed") await manageWorkspace(access, await board(ctx), w.name, "cleanup");
			}
			const stop = await api.commit(async (tx) => {
				const current = requireBoard((await tx.doc(SwarmDoc)).current, b.id);
				if (action === "finish") {
					if (current.worktrees?.some((w) => w.state !== "removed") || !canFinish(current))
						throw invalid("args", "Resolve failed or unfinished tasks, or explicitly stop their workers first");
					if (args.summary?.trim()) {
						const final = closingHighlights(current, args.summary);
						if (final) current.highlights = final;
					}
					await finishBoard(tx, current);
					write(current, "coordinator", args.summary ?? "finished", "event", Date.now());
					return;
				}
				requireLive(current);
				if (action === "title" && args.title) {
					current.title = args.title;
					return;
				}
				const m = current.members.find((m) => m.name === args.name);
				if (!m) throw invalid("args", "Provide a valid member name");
				if (action === "kill") {
					m.state = "stopped";
					consumeWait(current, m.name);
					m.notified = false;
					m.generation++;
					write(current, "coordinator", `Stopped @${m.name}`, "event", Date.now(), m.channel, [m.name]).state =
						"stopped";
					return m.conversation;
				}
				throw invalid("args", "Missing title");
			}, ctx);
			if (stop) {
				await stopConversation(open, stop, ctx);
				if (args.name && owned(b, args.name)) await manageWorkspace(access, await board(ctx), args.name, "cleanup");
			}
		}
		return status(await board(ctx), team);
	}
	return [
		defineTool({
			name: `${prefix}swarm`,
			description:
				"Manage an explicitly requested swarm. start needs goal and workers [{name, task, role?, writes?, dependencies?, channel?, channels?, fork?, thread?, description?, title?, model?, context?, location?, workspace?}]. Lowercase slugs. Workers run concurrently and report automatically. add takes workers. kill and model take name. Only coordinator manages except channel list or self subscriptions. channel op create/list/archive/subscribe/unsubscribe uses channel, topic?, name?. workspace: inherit, worktree (parallel writers default), clone (isolated Git, alias branch). fork takes a current member name. overview takes highlights {result?,risk?,decision?,sources:[seq]} and/or layout {sections:[summary,progress,threads,team],compact,fields?:[result,risk,decision],focus?}. inspect with name, verify the worktree, merge with name and inspected head. cleanup, kill and finish only remove clean integrated trees. Never push.",
			parameters: Manage,
			structuredOutputSchema: unknown(),
			// Preserve the operation independently of the script's output or truncated arguments.
			subject: ({ action, workers }, outcome) => {
				const status = outcome?.structuredOutput;
				const run =
					status && typeof status === "object" && !Array.isArray(status) && typeof status.id === "number"
						? status.id
						: 0;
				const boardOnly =
					["status", "overview", "channel", "title", "models", "inspect", "finish"].includes(action) ||
					((action === "start" || action === "add") &&
						!!workers?.every((w) => readOnlyAssignment(w) && (!w.workspace || w.workspace === "inherit")));
				const failed = !!(
					status &&
					typeof status === "object" &&
					!Array.isArray(status) &&
					Array.isArray(status.errors) &&
					status.errors.length
				);
				return { action, run, boardOnly, failed };
			},
			execute: async (args, api, ctx) =>
				answered(await serial(sources.harness.value!, () => manage(args, api, ctx))),
		}),
		defineTool({
			name: `${prefix}post_message`,
			description:
				"Post to the swarm board. @name, @prefix for numbered workers, @#channel, @coordinator or @all wakes recipients. Use @all instead of @#main. Untargeted posts wake only any-post listeners.",
			parameters: obj({ text: Message, channel: opt(Channel) }),
			structuredOutputSchema: unknown(),
			execute: async (args, api, ctx) => {
				const b = await board(ctx);
				return answered(
					await postMessage(
						team,
						b.id,
						{
							kind: "conversation",
							conversation: conversationKey(api.conversationId),
							name: participant(b, api),
						},
						args.text,
						args.channel,
						ctx,
					),
				);
			},
		}),
		...(["read_board", "swarm_wait"] as const).map((action) =>
			defineTool({
				name: prefix + action,
				description:
					action === "read_board"
						? "Read main and own channel messages plus mentions after since. Coordinator sees all. channel selects history, * all. Use next for pagination and status:true for readers."
						: "Park for mentions by default. mentions_only:false includes any subscribed post. Pass since:next from the last page. If parked, end the turn now. Reports and mentions automatically start your next turn; never poll.",
				parameters: Cursor,
				structuredOutputSchema: unknown(),
				execute: async (args, api, ctx) => {
					// Only a coordinator chaining wait and another action needs a bounded observation.
					// The final transaction checks identity and reads through the current head before parking.
					let run: number | undefined;
					if (action === "swarm_wait" && !args.channel) {
						const initial = await board(ctx);
						run = initial.id;
						const actor = participant(initial, api);
						if (actor === "coordinator" && (args.since ?? 0) <= initial.posts.length)
							await waitForBoard(
								sources.harness.value!,
								initial,
								actor,
								args.since ?? 0,
								args.mentions_only ?? true,
								ctx,
							);
					}
					return answered(
						await api.commit(async (tx) => {
							const b = requireBoard((await tx.doc(SwarmDoc)).current, run);
							const who = participant(b, api);
							const page = readPage(b, who, args, action === "swarm_wait");
							// Transaction overlays expire when the commit settles. Detach nested post and reader arrays here.
							return {
								...page,
								posts: page.posts.map((p) => ({ ...p, targets: [...p.targets] })),
								members: b.members.map((m) => ({
									name: m.name,
									state: m.state,
									channel: m.channel,
									channels: subscriptions(m).map((s) => s.channel),
								})),
								...(args.status
									? {
											readers:
												b.readers?.map((r) => ({ ...r, ...(r.wait ? { wait: { ...r.wait } } : {}) })) ?? [],
											channels: rooms(b),
										}
									: {}),
							};
						}, ctx),
					);
				},
			}),
		),
	];
}
