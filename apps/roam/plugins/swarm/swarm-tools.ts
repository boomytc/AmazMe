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
import { swarmPlugin } from "./plugin.ts";
import { agentName, type Board, Channel, Message, SwarmLink, visiblePosts, type Workspace } from "./swarm.ts";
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
import { active, checkChannel, pause, postMessage, resume, waitForBoard } from "./swarm-runtime.ts";
import { manageWorkspace, owned, prepare, serial } from "./swarm-workspaces.ts";

const Worker = obj({
	workspace: opt(oneOf("inherit", "share", "worktree", "branch", "clone")),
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
	goal: opt(Message),
	title: opt(str({ min: 1, max: 160 })),
	workers: opt(arr(Worker)),
	name: opt(Channel),
	channel: opt(Channel),
	model: opt(ModelChoice),
	summary: opt(Message),
});
const Cursor = obj({ since: opt(int({ min: 0 })), mentions_only: opt(bool()) });
const prefix = `${SUBAGENTS_NAMESPACE}__`;
function participant(b: Board, api: ToolExecutionApi) {
	const key = conversationKey(api.conversationId);
	if (key === b.coordinator) return "coordinator";
	const member = b.members.find((m) => m.conversation === key && m.state !== "stopped");
	if (!member) throw forbidden("Not a member of this swarm");
	return member.name;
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
		members: b.members.map(({ name, role, task, channel, conversation, state }) => ({
			name,
			workspace: owned(b, name)?.kind ?? (owned(b, name) ? "worktree" : "inherit"),
			role,
			model:
				settings.conversations.get(conversation)?.model ?? settings.conversations.get(b.coordinator)?.model ?? null,
			task,
			channel,
			conversation,
			state,
		})),
	};
}

function brief(a: Assignment, goal: string, roster: string, tree?: Workspace) {
	const checkout = tree
		? `Your independent Git ${tree.kind ?? "worktree"} is ${tree.path}, branch ${tree.branch}, based on ${tree.base}. Work only there. The coordinator's uncommitted changes are excluded. Verify the work and commit only your assigned changes on this branch before reporting [done]. Report commit id and tests if available. Respect user limits on commands; the coordinator can inspect the head independently. Never push, switch branches, remove worktrees or merge into the coordinator checkout.`
		: "Other members may edit the same checkout.";
	return `Swarm #${a.id}: you are @${a.name}, ${a.role} in #${a.channel}. Goal: ${goal}
Team: ${roster}. Your assignment: ${a.task}
Work only within this scope. No nested delegation. ${checkout} Coordinate using tools.${prefix}read_board({since:0}) and tools.${prefix}post_message({text:"@name ..."}). Avoid chatter. Do not send results via send or post_message. Your final text is automatically posted and delivered to the coordinator. Start your final reply with [done] and evidence, [blocked] and what is needed, or [waiting] if awaiting a dependency. A targeted mention wakes you.`;
}
export function swarmTools(team: AgentRuntime, { launch, update }: AgentActions) {
	const { sources } = team;
	const board = async (ctx: Context) =>
		requireBoard((await sources.harness.value!.durable.snapshot(SwarmDoc, ctx))?.current);
	async function manage(args: Static<typeof Manage>, api: ToolExecutionApi, ctx: Context): Promise<JsonValue> {
		const { action, workers = [] } = args;
		const coordinator = conversationKey(api.conversationId);
		const settings = sources.settings.value;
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
		if (action === "start" || action === "add") {
			if (!workers.length || workers.length > 12) throw invalid("args", "Provide 1–12 workers");
			const names = new Set(action === "add" ? previous?.members.map((m) => m.name) : []);
			for (const w of workers) {
				checkChannel(w.name);
				if (w.workspace && w.workspace !== "inherit" && w.location !== undefined)
					throw invalid("args", "Specify either workspace or location");
				checkChannel(w.channel ?? "main");
				if (
					!w.task.trim() ||
					["all", "main", "user", "coordinator", "system"].includes(w.name) ||
					names.has(w.name)
				)
					throw invalid("args", `Invalid or duplicate worker: ${w.name}`);
				names.add(w.name);
			}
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
			const errors: string[] = [];
			for (const w of workers) {
				const {
					name,
					role = "worker",
					task,
					thread,
					description,
					title,
					channel = "main",
					workspace = "inherit",
					...options
				} = w;
				const assignment = {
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
					const tree =
						workspace === "inherit"
							? undefined
							: await prepare(
									access,
									await board(ctx),
									name,
									workspace === "branch" || workspace === "clone" ? "clone" : "worktree",
								);
					if (tree) options.location = { machine: tree.machine, folder: tree.folder };
					await launch(
						api,
						ctx,
						{
							...options,
							name: agentName(run.id, name),
							task: brief(assignment, run.goal, [...names].join(", "), tree),
						},
						{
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
				if (b.members.some((m) => ["working", "waiting", "blocked"].includes(m.state)))
					throw invalid("args", "Resolve unfinished tasks or kill their workers first");
				for (const w of b.worktrees ?? [])
					if (w.state !== "removed") await manageWorkspace(access, await board(ctx), w.name, "cleanup");
			}
			const stop = await api.commit(async (tx) => {
				const current = requireBoard((await tx.doc(SwarmDoc)).current, b.id);
				if (action === "finish") {
					if (
						current.worktrees?.some((w) => w.state !== "removed") ||
						current.phase === "pausing" ||
						current.phase === "finished" ||
						current.members.some((m) => m.state === "working" || m.state === "waiting" || m.state === "blocked")
					)
						throw invalid("args", "Resolve unfinished tasks or kill their workers first");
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
					m.notified = false;
					m.generation++;
					write(current, "coordinator", `Stopped @${m.name}`, "event", Date.now(), m.channel, [m.name]).state =
						"stopped";
					return m.conversation;
				}
				if (action === "channel" && args.channel) {
					checkChannel(args.channel);
					if (m.channel !== args.channel) {
						delete m.thread;
						delete m.description;
						m.channel = args.channel;
					}
					return;
				}
				throw invalid("args", "Missing title or channel");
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
			scope: "main",
			description:
				"Manage an explicitly requested swarm. start needs goal and workers [{name, task, role?, channel?, thread?, description?, title?, model?, context?, location?, workspace?}]. Lowercase slugs. Workers run concurrently and report automatically. add takes workers. kill, channel and model take name. workspace: inherit (default) worktree or clone (independent Git metadata, alias branch). inspect with name, verify the worktree, merge with name and inspected head. cleanup, kill and finish only remove clean integrated trees. Never push.",
			parameters: Manage,
			structuredOutputSchema: unknown(),
			execute: async (args, api, ctx) =>
				answered(await serial(sources.harness.value!, () => manage(args, api, ctx))),
		}),
		defineTool({
			name: `${prefix}post_message`,
			description:
				"Post to the swarm board. @name, @prefix for numbered workers, @#channel, @coordinator or @all wakes recipients. Untargeted posts are passive.",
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
						? "Read main and own channel messages plus mentions after since. Coordinator sees all."
						: "Check for new messages. If parked, end the turn now. Reports and mentions automatically start your next turn; never poll.",
				parameters: Cursor,
				structuredOutputSchema: unknown(),
				replay: "safe",
				execute: async (args, api, ctx) => {
					let b = await board(ctx);
					const who = participant(b, api);
					if (action === "swarm_wait") {
						b = await waitForBoard(
							sources.harness.value!,
							b,
							who,
							args.since ?? 0,
							args.mentions_only ?? false,
							ctx,
						);
						participant(b, api);
					}
					const posts = visiblePosts(b, who, args.since ?? 0, args.mentions_only).slice(0, 100);
					return answered({
						phase: b.phase,
						members: b.members.map(({ name, state, channel }) => ({ name, state, channel })),
						posts,
						head: b.posts.length,
						next: posts.length === 100 ? posts.at(-1)!.seq : b.posts.length,
						parked:
							action === "swarm_wait" &&
							!posts.length &&
							b.phase === "live" &&
							b.members.some((m) => m.state === "working" && m.name !== who),
					});
				},
			}),
		),
	];
}
