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
import { CredentialSignIn, flowOf } from "@earendil-works/pi-roam/v1/auth";
import { Project } from "@earendil-works/pi-roam/v1/coding";
import type { ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import { BUILT_IN_PROVIDERS, builtInKindOf, SessionModels } from "@earendil-works/pi-roam/v1/providers";
import { RewindSession } from "@earendil-works/pi-roam/v1/rewind";
import { SessionSearch } from "@earendil-works/pi-roam/v1/search";
import {
	AgentConversation,
	AgentKind,
	SessionDefaultsKind,
	SessionWorkspace,
} from "@earendil-works/pi-roam/v1/sessions";
import type { ConversationView, EntryRecord, LiveState } from "@earendil-works/pi-roam/v1/web";
import { ModelProviderModels } from "../plugins/providers/own.ts";
import { saidOf, textOf } from "../plugins/transcript/content.ts";
import { type QueuedInput, showsQueuedInput } from "../plugins/transcript/live-store.ts";
import { attachments, filePane } from "./desktop-files.ts";
import { desktopInbox } from "./desktop-inbox.ts";
import { review } from "./desktop-review.ts";
import { terminalPane } from "./desktop-terminal.ts";

type Client = Host<PiRoamPrincipal>;
type Output = (event: Record<string, unknown>) => void;
type Message = { id: string; role: string; text: string; title?: string };
type Choice = ModelChoice & { name: string; levels: readonly string[] };
type Command = {
	op: string;
	path?: string;
	paths?: string[];
	mode?: "followUp" | "steer";
	item?: number;
	folder?: string;
	terminal?: string;
	limit?: number;
	hidden?: boolean;
	cols?: number;
	rows?: number;
	id?: string;
	text?: string;
	model?: ModelChoice;
	before?: number;
};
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
async function defaults(client: Client, workspace: WorkspaceId, ctx: Context, change?: ModelChoice) {
	return client.root(async (scope) => {
		const list = await scope.get(ThingsList, { workspace, kind: SessionDefaultsKind.name, from: "" });
		const row = (await until(list.list, () => true, scope)).rows.findLast((x) => !x.hidden);
		if (!row) return;
		const thing = idOf(SessionDefaultsKind, row);
		if (!thing) return;
		const defaults = await scope.get(SessionDefaultsKind.contract, { workspace, thing });
		if (change) {
			const edit = withTicks(defaults, "edit");
			if (!edit) throw new Error("denied");
			return edit.setFields({ model: change }, scope);
		}
		return withTicks(defaults, "read")?.defaults.value;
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
			const send = withTicks(feed, "send");
			let queued: { item: number; text: string }[] = [];
			const watch = await follow(read.view, ctx, (raw) => {
				const value = raw as ConversationView | null;
				if (!value) return;
				const queue = value.docs["pi.inbox"] as { items?: QueuedInput[] } | undefined;
				queued = (queue?.items ?? []).filter(showsQueuedInput).map((item) => {
					const text =
						item.entry && item.content ? textOf(saidOf(item.entry as EntryRecord, item.content).content) : "";
					return { item: item.id, text: text || "待发送消息" };
				});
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
					queued,
					busy: !!live?.run,
					fragment,
					before: value.before,
				});
			});
			let returned: { item: number; text: string }[] = [];
			const returns = send
				? await follow(send.returned, ctx, (rows) => {
						returned = (rows ?? []).map((r) => ({ item: r.item, text: r.said }));
						emit({ event: "returned", id, items: returned });
					})
				: undefined;
			return {
				id,
				model,
				async take(item: number) {
					const message = returned.find((m) => m.item === item);
					if (!send || !message) throw new Error("stale return");
					if (await send.take({ item }, ctx)) emit({ event: "withdrawn", id, text: message.text });
				},
				get location() {
					return agent.location.value;
				},
				async history(cmd: Command) {
					return client.root(async (scope) => {
						const rewind = await scope.get(RewindSession, { session: id });
						if (!rewind.snapshot) throw new Error("history");
						const snapshot = await rewind.snapshot({ conversation: main }, scope);
						if (cmd.op === "history") {
							const children = await until(agent.subagents, (x) => x !== undefined, scope);
							emit({
								event: "history",
								main,
								branches: snapshot.branches.map((b) => ({
									id: b.conversation,
									name: (b.firstDiffPreview || b.lastPreview || "新分支").slice(0, 140),
								})),
								agents: children?.rows.map((a) => ({ id: a.conversation, name: a.name })) ?? [],
								turns: snapshot.turns.map((t) => ({
									id: String(t.userEntryId),
									name: t.text.trim().slice(0, 140) || "附件",
								})),
								busy: snapshot.busy,
							});
							return;
						}
						if (!agent.setMain || snapshot.busy || snapshot.conversation !== main || agent.main.value !== main)
							throw new Error("stale");
						let target = snapshot.branches.find((b) => b.conversation === cmd.text)?.conversation;
						if (cmd.op === "fork") {
							const turn = snapshot.turns.find((t) => String(t.userEntryId) === cmd.text);
							if (!turn || !rewind.prepareBranch) throw new Error("turn");
							const prepared = await rewind.prepareBranch(
								{ conversation: main, userEntryId: turn.userEntryId, atEntryId: turn.beforeEntryId },
								scope,
							);
							target = prepared.conversation;
						}
						if (!target) throw new Error("branch");
						await agent.setMain({ conversation: target }, scope);
					}, ctx);
				},
				async exportText(cmd: Command) {
					await client.root(async (scope) => {
						const children =
							cmd.op === "agent" ? await until(agent.subagents, (x) => x !== undefined, scope) : undefined;
						const conversation =
							cmd.op === "agent" ? children?.rows.find((a) => a.conversation === cmd.text)?.conversation : main;
						if (!conversation) throw new Error("conversation");
						const source = await scope.get(AgentConversation, { session: id, conversation });
						const reader = withTicks(source, "read");
						if (!reader) throw new Error("read");
						const pages: string[] = [];
						let minEntry = 1;
						for (;;) {
							const page = await reader.entries(
								{ order: "ascending", minEntry: minEntry as EntryRecord["id"], limit: 100 },
								scope,
							);
							const entries = page.items as EntryRecord[];
							for (const row of messageRows(entries)) {
								if (row.role === "assistant" || row.role === "user")
									pages.push(`## ${row.role === "user" ? "我" : "AmazMe"}\n\n${row.text}`);
							}
							const last = entries.at(-1);
							if (!page.more) break;
							if (!last || last.id < minEntry) throw new Error("pagination");
							minEntry = last.id + 1;
						}
						emit({ event: cmd.op === "agent" ? "agent" : "export", text: pages.join("\n\n") });
					}, ctx);
				},
				async compact() {
					const configure = withTicks(feed, "configure");
					if (!configure) throw new Error("configure");
					await configure.compact({}, ctx);
				},
				async withdraw(item: number) {
					const message = queued.find((m) => m.item === item);
					if (!send || !message) throw new Error("stale queue");
					if ((await send.withdraw({ item }, ctx)) === "withdrawn")
						emit({ event: "withdrawn", id, text: message.text });
				},
				async submit(text: string, requestId: string, origin: string, paths: string[], mode: "steer" | "followUp") {
					if (!send) throw new Error("send");
					const files = await attachments(client, ctx, origin, id, agent.location.value, paths);
					await send.submit({ parts: [...files, text], whenBusy: mode, requestId }, ctx);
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
					await returns?.stop();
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

export async function desktop(client: Client, ctx: Context, emit: Output, origin = "") {
	const terminal = terminalPane(client, ctx, origin, emit);
	const files = filePane(client, ctx, emit);
	let inbox: Awaited<ReturnType<typeof desktopInbox>> | undefined;
	const root = await client.get(Workspace, { workspace: PI_WORKSPACE }, ctx);
	let place = root;
	let current: Awaited<ReturnType<typeof conversation>> | undefined;
	let choices: Choice[] = [];
	let parent = root.info.value.workspace;
	const screen = uuidv7();
	async function loadModels(workspace: WorkspaceId, agents: "own" | "new") {
		choices = await catalog(client, workspace, agents, withAbortSignal(AbortSignal.timeout(20000), ctx));
		const model = current?.model ?? (agents === "new" ? (await defaults(client, workspace, ctx))?.model : undefined);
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
		terminal.detach();
		files.reset();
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
			case "inbox":
				if (inbox) return inbox.refresh();
				inbox = await desktopInbox(client, ctx, emit);
				break;
			case "answer":
			case "decline":
			case "grant":
				if (!inbox) throw new Error("no inbox");
				return inbox.answer(id, cmd.op, cmd.text);
			case "providers": {
				await client.root(async (scope) => {
					const sign = await scope.get(CredentialSignIn, {});
					const flows = await until(sign.flows, () => true, scope);
					const items = BUILT_IN_PROVIDERS.filter((p) => {
						const kind = builtInKindOf(p.providerType);
						return (
							kind && flows.some((f) => f.flow === flowOf(kind) && f.methods.some((m) => m.method === "api_key"))
						);
					}).map((p) => ({ id: p.providerType, name: p.name }));
					emit({ event: "providers", items });
				}, ctx);
				break;
			}
			case "addprovider": {
				const value = cmd.text?.trim();
				const provider = BUILT_IN_PROVIDERS.find((p) => p.providerType === id);
				const kind = builtInKindOf(id);
				const make = withTicks(root, "make");
				if (!value || !provider || !kind || !make) throw new Error("provider");
				await client.root(
					async (scope) => {
						const sign = await scope.get(CredentialSignIn, {});
						const previous = await until(sign.attempt, () => true, scope);
						if (previous?.status === "working") throw new Error("busy");
						const attempt = await sign.start({ flow: flowOf(kind), method: "api_key" }, scope);
						try {
							const step = await until(
								sign.attempt,
								(v) => v?.attempt === attempt && (v.status !== "working" || !!v.prompt),
								scope,
							);
							if (step?.status !== "working" || step.prompt?.type !== "secret") throw new Error("prompt");
							const prompt = step.prompt.prompt;
							await sign.answer({ prompt, value }, scope);
							const result = await until(
								sign.attempt,
								(v) =>
									v?.attempt !== attempt ||
									v.status !== "working" ||
									(!!v.prompt && v.prompt.prompt !== prompt),
								scope,
							);
							if (result?.attempt !== attempt || result.status !== "done") throw new Error("login");
							await make.makeThing({ kind: kind.name, name: provider.name, input: { attempt } }, scope);
						} catch (error) {
							await sign.cancel({ attempt }, scope).catch(() => {});
							throw error;
						}
					},
					withAbortSignal(AbortSignal.timeout(30000), ctx),
				);
				await loadModels(current?.id ?? parent, current ? "own" : "new");
				emit({ event: "saved" });
				break;
			}
			case "search": {
				if (!cmd.text?.trim()) throw new Error("query");
				const query = cmd.text.trim().slice(0, 200);
				const hits = await client.root(async (scope) => {
					const index = await scope.get(SessionSearch, {});
					return index.search({ query, limit: Math.min(cmd.limit ?? 20, 100) }, scope);
				}, ctx);
				emit({
					event: "hits",
					query,
					hits: hits.map((hit) => ({
						id: hit.session,
						name: hit.place.title,
						parent: hit.place.path.at(-1)?.workspace ?? root.info.value.workspace,
						snippet: hit.snippet,
						entry: hit.entry,
					})),
				});
				break;
			}
			case "rename": {
				if (!id || !cmd.text?.trim() || (id !== current?.id && id !== parent)) throw new Error("stale");
				const name = cmd.text.trim();
				await client.root(async (scope) => {
					const held = await scope.get(Workspace, { workspace: id as WorkspaceId });
					const rename = withTicks(held, "rename");
					if (!rename) throw new Error("denied");
					await rename.setName({ name }, scope);
				}, ctx);
				break;
			}
			case "default": {
				if (id !== parent) throw new Error("stale");
				const model = chosen(cmd.model);
				if (!(await defaults(client, parent, ctx, model))) throw new Error("defaults");
				emit({ event: "saved" });
				break;
			}
			case "files":
			case "readfile":
			case "mkdir":
			case "findfile":
			case "native":
			case "newfile": {
				if (id !== (current?.id ?? parent)) throw new Error("stale");
				const start = current ? null : (await defaults(client, parent, ctx))?.location;
				return files.command(
					current?.id ?? parent,
					current ? current.location : start?.kind === "folder" ? start.location : null,
					cmd,
				);
			}
			case "changes":
			case "patch":
				if (!current || current.id !== id) throw new Error("stale");
				return review(client, ctx, current.id, current.location, cmd, emit);
			case "export":
			case "agent":
				if (!current || current.id !== id) throw new Error("stale");
				return current.exportText(cmd);
			case "history":
			case "fork":
			case "branch": {
				if (!current || current.id !== id) throw new Error("stale");
				await current.history(cmd);
				if (cmd.op !== "history") {
					const target = current.id;
					terminal.detach();
					files.reset();
					await current.close();
					current = undefined;
					emit({ event: "branch", id });
					await select(target);
					await loadModels(target, "own");
				}
				break;
			}
			case "compact":
				if (!current || current.id !== id) throw new Error("stale");
				await current.compact();
				break;
			case "terminals":
			case "startterm":
			case "attachterm":
			case "endterm":
			case "forceend":
			case "renameterm":
			case "resize":
			case "pointer":
			case "keys":
			case "paste":
			case "detach":
				if (!current || current.id !== id) throw new Error("stale");
				return terminal.command(current.id, current.location, cmd);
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
				files.reset();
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
			case "take":
				if (current?.id !== id || !cmd.item) throw new Error("stale");
				await current.take(cmd.item);
				break;
			case "withdraw":
				if (current?.id !== id || !cmd.item) throw new Error("stale");
				await current.withdraw(cmd.item);
				break;
			case "send": {
				const paths = cmd.paths ?? [];
				const text = cmd.text ?? "";
				if ((current?.id ?? "") !== id || (!text.trim() && !paths.length) || text.length > 1000000)
					throw new Error("stale");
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
				await current!.submit(text, uuidv7(), origin, paths, cmd.mode ?? "followUp");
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
			terminal.detach();
			files.reset();
			await current?.close();
			await listing.stop();
			await inbox?.close();
			await children.stop();
			if (place !== root) place.release();
			root.release();
		},
	};
}
