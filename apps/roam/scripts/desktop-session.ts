// The native desktop holds the same authenticated contracts as a page. Only
// presentation data and explicit intents cross its private child-process pipes.
import { basename, isAbsolute } from "node:path";
import { type Context, withAbortSignal } from "@earendil-works/chord/context";
import type { Watchable } from "@earendil-works/chord/watch";
import {
	ArchivedList,
	type Host,
	idOf,
	PI_WORKSPACE,
	type PiRoamPrincipal,
	type SessionId,
	sessionOf,
	ThingsList,
	until,
	uuidv7,
	Workspace,
	type WorkspaceId,
	withTicks,
} from "@earendil-works/pi-roam/v1";
import { Project } from "@earendil-works/pi-roam/v1/coding";
import type { ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import { SessionModels } from "@earendil-works/pi-roam/v1/providers";
import {
	AgentConversation,
	AgentKind,
	SessionDefaultsKind,
	SessionWorkspace,
} from "@earendil-works/pi-roam/v1/sessions";
import type { ConversationView, EntryRecord, LiveState } from "@earendil-works/pi-roam/v1/web";
import { ModelProviderModels } from "../plugins/providers/own.ts";

import { saidOf } from "../plugins/transcript/content.ts";

type Client = Host<PiRoamPrincipal>;
type Output = (event: Record<string, unknown>) => void;
type Message = { id: string; role: string; text: string; title?: string };
type Choice = ModelChoice & { name: string; levels: readonly string[] };
type Command = { op: string; id?: string; text?: string; model?: ModelChoice; before?: number };
function record(v: unknown): Record<string, unknown> {
	return v !== null && typeof v === "object" ? (v as Record<string, unknown>) : {};
}

export function messageRows(entries: readonly EntryRecord[]): Message[] {
	const rows: Message[] = [];
	const writes = new Map<string, { title: string; text: string }>();
	for (const entry of entries) {
		for (const [index, m] of (entry.model ?? []).entries()) {
			const id = `${entry.id}-${index}`;
			const message = record(m);
			const role = message.role;
			if (role !== "user" && role !== "assistant" && role !== "toolResult") continue;
			const content = role === "user" ? saidOf(entry, message.content).content : message.content;
			if (role === "assistant" && Array.isArray(content)) {
				for (const part of content.map(record)) {
					const args = record(part.arguments);
					if (
						part.type === "toolCall" &&
						part.name === "write" &&
						typeof part.id === "string" &&
						typeof args.path === "string" &&
						typeof args.content === "string"
					) {
						writes.set(part.id, { title: basename(args.path), text: args.content });
					}
				}
			}
			const text =
				typeof content === "string"
					? content
					: Array.isArray(content)
						? content
								.map(record)
								.filter((p) => p.type === "text" && typeof p.text === "string")
								.map((p) => p.text)
								.join("")
						: "";
			if (role === "toolResult") {
				const written = typeof message.toolCallId === "string" ? writes.get(message.toolCallId) : undefined;
				if (written && message.isError === false && written.text.length <= 512000) {
					rows.push({ id, role: "file", ...written });
					continue;
				}
				const title = typeof message.toolName === "string" ? message.toolName : "工具结果";
				rows.push({
					id,
					role: "tool",
					title,
					text: text.length > 64000 ? `${text.slice(0, 64000)}\n…` : text || "操作完成",
				});
			} else if (text.trim()) rows.push({ id, role, text });
			else if (message.stopReason === "error")
				rows.push({ id, role: "error", text: "模型未能完成回复，请检查模型设置后重试。" });
		}
	}
	return rows;
}

async function follow<T>(source: Watchable<T>, ctx: Context, receive: (value: T) => void) {
	const watch = await source.watch(ctx);
	receive(watch.value);
	watch.start(async (call) => {
		if (call.kind === "value" && !ctx.abortSignal?.aborted) receive(call.value);
	});
	return watch;
}
async function catalog(client: Client, workspace: WorkspaceId, agents: "own" | "new", ctx: Context) {
	return client.root(async (scope) => {
		const models = await scope.get(SessionModels, { workspace, agents });
		await until(models.complete, Boolean, scope);
		const listed = await until(models.listed, () => true, scope);
		const choices: Choice[] = [];
		for (const { provider } of [...listed.rows].reverse()) {
			const info = await scope.get(ModelProviderModels, { provider });
			const rows = await until(info.models, () => true, scope);
			for (const model of rows.rows) {
				const levels = model.thinkingLevels;
				choices.push({
					provider,
					model: model.model,
					name: model.name,
					levels,
					thinking: levels.includes("medium") ? "medium" : (levels[0] ?? "off"),
				});
			}
		}
		return choices;
	}, ctx);
}
async function preset(client: Client, workspace: WorkspaceId, ctx: Context) {
	return client.root(async (scope) => {
		const list = await scope.get(ThingsList, { workspace, kind: SessionDefaultsKind.name, from: "" });
		const row = (await until(list.list, () => true, scope)).rows.findLast((x) => !x.hidden);
		if (!row) return;
		const thing = idOf(SessionDefaultsKind, row);
		if (!thing) return;
		const defaults = await scope.get(SessionDefaultsKind.contract, { workspace, thing });
		return withTicks(defaults, "read")?.defaults.value.model;
	}, ctx);
}
async function conversation(client: Client, id: SessionId, ctx: Context, emit: Output) {
	const thing = await client.root(async (scope) => {
		const list = await scope.get(ThingsList, { workspace: id, kind: AgentKind.name, from: "" });
		const rows = await until(list.list, (x) => x.rows.length > 0, scope);
		return idOf(AgentKind, rows.rows[0])!;
	}, ctx);
	const agent = await client.get(AgentKind.contract, { workspace: id, thing }, ctx);
	try {
		const main = (await until(agent.main, (x) => x !== null, ctx))!;
		const feed = await client.get(AgentConversation, { session: id, conversation: main }, ctx);
		try {
			const read = withTicks(feed, "read");
			if (!read) throw new Error("read");
			const settings = await until(agent.settings, () => true, ctx);
			const model = settings.rows.find((s) => s.conversation === main)?.model ?? agent.model.value;
			const watch = await follow(read.view, ctx, (raw) => {
				const value = raw as ConversationView | null;
				if (!value) return;
				const live = value.docs["pi.live"] as LiveState | undefined;
				const fragment =
					live?.generation?.message?.content
						?.filter((x) => x.type === "text")
						.map((x) => x.text)
						.join("") ?? "";
				emit({
					event: "view",
					id,
					rows: messageRows(value.entries),
					busy: !!live?.run,
					fragment,
					before: value.before,
				});
			});
			return {
				id,
				model,
				async submit(text: string, requestId: string) {
					const send = withTicks(feed, "send");
					if (!send) throw new Error("send");
					await send.submit({ parts: [text], whenBusy: "followUp", requestId }, ctx);
				},
				async stop() {
					const stop = withTicks(feed, "stop");
					if (!stop) throw new Error("stop");
					await stop.abort(ctx);
				},
				async choose(choice: ModelChoice) {
					if (!agent.setModel) throw new Error("configure");
					await agent.setModel({ conversation: main, model: choice }, ctx);
				},
				async older(before: number) {
					const page = await read.entries(
						{ maxEntry: before as EntryRecord["id"], limit: 50, order: "descending" },
						ctx,
					);
					const entries = page.items as readonly EntryRecord[];
					emit({
						event: "older",
						id,
						rows: messageRows(entries),
						before: page.more && entries.length ? entries[0].id - 1 : undefined,
					});
				},
				async close() {
					await watch.stop();
					feed.release();
					agent.release();
				},
			};
		} catch (error) {
			feed.release();
			throw error;
		}
	} catch (error) {
		agent.release();
		throw error;
	}
}

export async function desktop(client: Client, ctx: Context, emit: Output) {
	const root = await client.get(Workspace, { workspace: PI_WORKSPACE }, ctx);
	let place = root;
	let current: Awaited<ReturnType<typeof conversation>> | undefined;
	let choices: Choice[] = [];
	let parent = root.info.value.workspace;
	const screen = uuidv7();
	async function loadModels(workspace: WorkspaceId, agents: "own" | "new") {
		choices = await catalog(client, workspace, agents, withAbortSignal(AbortSignal.timeout(20000), ctx));
		const model = current?.model ?? (agents === "new" ? await preset(client, workspace, ctx) : undefined);
		emit({ event: "models", models: choices, model });
	}
	const children = await follow(root.children, ctx, ({ rows }) => {
		const projects = rows
			.filter((x) => !x.leaf && x.presence.kind === "present")
			.map((x) => ({ id: x.workspace, name: x.name }));
		emit({ event: "projects", projects });
	});
	async function list() {
		return follow(place.children, ctx, ({ rows }) => {
			const sessions = rows
				.filter((x) => x.kind === SessionWorkspace.name && x.presence.kind === "present")
				.map((x) => ({
					id: x.workspace,
					name: x.name,
					touched: x.presence.kind === "present" ? x.presence.touchedAt : 0,
				}))
				.sort((a, b) => b.touched - a.touched);
			emit({ event: "sessions", sessions, parent });
		});
	}
	let listing = await list();
	await loadModels(parent, "new");
	async function select(id: SessionId | undefined) {
		if (id === current?.id) return;
		const next = id ? await conversation(client, id, ctx, emit) : undefined;
		await current?.close();
		current = next;
		emit({ event: "selected", id: id ?? "", model: current?.model });
	}
	function chosen(input: ModelChoice | undefined) {
		const known = choices.find((m) => m.provider === input?.provider && m.model === input.model);
		if (!known || !input || !(known.levels.includes(input.thinking) || known.thinking === input.thinking))
			throw new Error("unknown model");
		return { provider: known.provider, model: known.model, thinking: input.thinking };
	}
	async function command(cmd: Command) {
		const id = cmd.id ?? "";
		switch (cmd.op) {
			case "create":
			case "project": {
				let target = id;
				if (cmd.op === "create") {
					const make = withTicks(root, "make");
					if (!make || !cmd.text || !isAbsolute(cmd.text) || !basename(cmd.text)) throw new Error("folder");
					const made = await make.makeWorkspace(
						{ kind: Project.name, name: basename(cmd.text), input: { folder: cmd.text } },
						ctx,
					);
					target = made.workspace;
				}
				const next = target ? await client.get(Workspace, { workspace: target as WorkspaceId }, ctx) : root;
				await select(undefined);
				await listing.stop();
				if (place !== root) place.release();
				place = next;
				parent = place.info.value.workspace;
				listing = await list();
				await loadModels(parent, "new");
				break;
			}
			case "open": {
				await select(id ? sessionOf(id as WorkspaceId) : undefined);
				await loadModels(current?.id ?? parent, current ? "own" : "new");
				break;
			}
			case "send": {
				if ((current?.id ?? "") !== id || !cmd.text?.trim() || cmd.text.length > 1000000) throw new Error("stale");
				if (!current) {
					const make = withTicks(place, "make");
					if (!make) throw new Error("make");
					const made = await make.makeWorkspace(
						{
							kind: SessionWorkspace.name,
							name: "新会话",
							input: { model: chosen(cmd.model), nameFromFirstMessage: true },
						},
						ctx,
					);
					await select(sessionOf(made.workspace));
				}
				await current!.submit(cmd.text, uuidv7());
				emit({ event: "sent", id: current!.id });
				break;
			}
			case "archive":
			case "restore": {
				const move = withTicks(place, "move");
				if (!move || !id) throw new Error("move");
				await move.archiveWorkspace({ workspace: id as WorkspaceId, archived: cmd.op === "archive" }, ctx);
				if (id === current?.id) {
					await select(undefined);
					await loadModels(parent, "new");
				}
				break;
			}
			case "archives": {
				await client.root(async (scope) => {
					const l = await scope.get(ArchivedList, { workspace: parent, screen });
					const data = await until(l.list, () => true, scope);
					emit({
						event: "archives",
						sessions: data.rows
							.filter((x) => x.kind === SessionWorkspace.name && x.parent === parent)
							.map((x) => ({ id: x.workspace, name: x.name })),
					});
				}, ctx);
				break;
			}
			default: {
				if (!current || current.id !== id) throw new Error("stale");
				if (cmd.op === "stop") await current.stop();
				else if (cmd.op === "choose") {
					const model = chosen(cmd.model);
					await current.choose(model);
					current.model = model;
					emit({ event: "model", model });
				} else if (cmd.op === "older" && cmd.before) await current.older(cmd.before);
				else throw new Error("command");
			}
		}
	}
	return {
		command,
		async close() {
			await current?.close();
			await listing.stop();
			await children.stop();
			if (place !== root) place.release();
			root.release();
		},
	};
}
