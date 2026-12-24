// Worker facet serving RewindSession and capturing per-turn git checkpoints and branch history.

import {
	type Context,
	contribute,
	defineFacet,
	forbidden,
	invalid,
	type PersonId,
	reportError,
	until,
} from "@earendil-works/pi-roam/v1";
import {
	type ConversationKey,
	conversationId,
	conversationKey,
	INPUT_ENTRY,
	inputAuthor,
	inputMentions,
	saidParts,
} from "@earendil-works/pi-roam/v1/harness";
import type { ModelId, ProviderId } from "@earendil-works/pi-roam/v1/providers";
import { codingEffect, workspaceEffectOf } from "@earendil-works/pi-roam/v1/tools";
import {
	admitBySessionAccess,
	CODEMODE_TOOL_NAME,
	type Conversation,
	type ConversationId,
	type ConversationRecord,
	defineDoc,
	defineExtension,
	type EntryId,
	type EntryRecord,
	hook,
	LiveDoc,
	ToolTask,
} from "@earendil-works/pi-roam/v1/worker";
import {
	HarnessPlugins,
	type OpenHarness,
	SessionHarness,
	SessionSettings,
} from "@earendil-works/pi-roam/v1/worker/harness";
import { stopConversation } from "@earendil-works/pi-roam/v1/worker/sessions";
import { type BranchGroup, type BranchInfo, type CheckpointSummary, RewindSession, type TurnInfo } from "./contract.ts";
import {
	captureTree,
	detectGitRoot,
	previewTreeRestore,
	recovery,
	restoreTree,
	saveCheckpoint,
	unpin,
} from "./git-checkpoint.ts";
import { copyHistory } from "./history-copy.ts";
import { rewindPlugin } from "./plugin.ts";

type StoredCheckpoint = {
	id: string;
	treeHash: string;
	createdAt: number;
	machine: string;
	folder: string;
	toolName: string;
	conversation: string;
	userEntryId: number;
};

type UndoBackup = {
	expectedTree?: string;
	pin?: string;
	treeHash: string;
	machine: string;
	folder: string;
	createdAt: number;
};

type CheckpointDocState = {
	byTurn: Record<string, StoredCheckpoint>;
	byId: Record<string, StoredCheckpoint>;
	undoBackup: UndoBackup | null;
	expiredThrough?: number;
};

const CheckpointDoc = defineDoc<CheckpointDocState>({
	scope: "session",
	kind: "pi.rewind.checkpoints",
	version: 1,
	initial: () => ({ byTurn: {}, byId: {}, undoBackup: null }),
	checkpointWhen: () => true,
});

// Scripts run in a VM. Their tool calls pass through beforeTool individually before execution.
// Preserve direct tool scope, and treat any unknown script operation (including Bash) as a possible write.
function directWrite(name: string) {
	return codingEffect(name) === "files" || name === "bash";
}

function extractUserMessage(entry: EntryRecord): {
	isPersonUser: boolean;
	person?: PersonId;
	text: string;
	hasAttachments: boolean;
	timestamp: number;
} {
	const modelMsg = entry.model?.[0];
	if (!modelMsg || modelMsg.role !== "user") {
		return {
			isPersonUser: false,
			text: "",
			hasAttachments: false,
			timestamp: 0,
		};
	}
	const author = inputAuthor(entry);
	const isPersonUser = entry.kind === "pi.user" || (entry.kind === INPUT_ENTRY && author?.kind === "person");
	if (!isPersonUser) {
		return {
			isPersonUser: false,
			text: "",
			hasAttachments: false,
			timestamp: 0,
		};
	}
	const rawContent = modelMsg.content;
	const parts = Array.isArray(rawContent)
		? entry.kind === INPUT_ENTRY
			? saidParts(rawContent, entry)
			: rawContent
		: [{ type: "text" as const, text: String(rawContent ?? "") }];
	const texts: string[] = [];
	let hasImages = false;
	for (const part of parts) {
		if (part && typeof part === "object" && "type" in part) {
			if (part.type === "text" && typeof part.text === "string") texts.push(part.text);
			else if (part.type === "image") hasImages = true;
		}
	}
	const mentions = inputMentions(entry);
	const timestamp = typeof modelMsg.timestamp === "number" ? modelMsg.timestamp : Date.now();
	return {
		isPersonUser: true,
		...(author?.kind === "person" && { person: author.person }),
		text: texts.join("\n\n"),
		hasAttachments: hasImages || mentions.length > 0,
		timestamp,
	};
}

function extractFinalAssistant(
	entry: EntryRecord,
	duplicateTimes: ReadonlySet<number>,
): { key: string; preview: string; timestamp: number } | null {
	const msg = entry.model?.[0];
	if (!msg || msg.role !== "assistant" || !Array.isArray(msg.content)) return null;
	const hasToolCall = msg.content.some((p) => p && typeof p === "object" && p.type === "toolCall");
	if (hasToolCall) return null;
	const textParts = msg.content
		.filter(
			(p): p is { type: "text"; text: string } =>
				!!p && typeof p === "object" && p.type === "text" && typeof p.text === "string",
		)
		.map((p) => p.text.trim())
		.filter(Boolean);
	if (!textParts.length) return null;
	const ts = typeof msg.timestamp === "number" ? msg.timestamp : 0;
	const base = `a:${ts}`;
	const key = duplicateTimes.has(ts) ? `${base}:${entry.id}` : base;
	const joined = textParts.join(" ").replace(/\s+/g, " ");
	return {
		key,
		preview: joined.length > 90 ? `${joined.slice(0, 90)}…` : joined,
		timestamp: ts,
	};
}

// Durable entry ids are increasing, and committed entries are immutable. Retain only
// timeline fields, never tool output, expanded mentions, base64 images or reasoning.
const noDuplicates = new Set<number>();
type FileActivity = "write" | { scripts: string[] } | { readOnly: string };
function fileActivity(entry: EntryRecord): FileActivity | undefined {
	const msg = entry.model?.[0];
	if (msg?.role === "assistant" && Array.isArray(msg.content)) {
		const scripts: string[] = [];
		for (const part of msg.content) {
			if (part.type !== "toolCall") continue;
			if (directWrite(part.name)) return "write";
			if (part.name === CODEMODE_TOOL_NAME) scripts.push(part.id);
		}
		if (scripts.length) return { scripts };
	}
	if (msg?.role !== "toolResult" || msg.toolName !== CODEMODE_TOOL_NAME) return;
	const d = msg.details;
	if (
		!msg.isError &&
		d &&
		typeof d === "object" &&
		"calls" in d &&
		Array.isArray(d.calls) &&
		d.calls.every((call) => call?.status === "ok" && workspaceEffectOf(call.subject) === "read")
	)
		return { readOnly: msg.toolCallId };
	return "write";
}
function timelineRow(entry: EntryRecord) {
	const extracted = extractUserMessage(entry);
	const answer = extractFinalAssistant(entry, noDuplicates);
	return { id: entry.id, extracted, answer, activity: fileActivity(entry) };
}
type TimelineRow = ReturnType<typeof timelineRow>;
// Only a matching, complete receipt can clear a script. Missing results, interrupted calls and
// older histories without details stay barriers, even when a later turn reuses the same call id.
function canChangeFiles(rows: TimelineRow[], start: number, end: number) {
	const pending = new Set<string>();
	for (let i = start; i < end; i++) {
		const { extracted, activity } = rows[i]!;
		if (extracted.isPersonUser && pending.size) return true;
		if (!activity) continue;
		if (activity === "write") return true;
		if ("scripts" in activity) {
			for (const id of activity.scripts) {
				if (pending.has(id)) return true;
				pending.add(id);
			}
		} else if (!pending.delete(activity.readOnly)) return true;
	}
	return pending.size > 0;
}
function timelineReader() {
	const cache = new Map<ConversationId, TimelineRow[]>();
	return async (conv: Conversation, ctx: Context) => {
		const saved = cache.get(conv.id) ?? [];
		const last = saved.at(-1)?.id;
		const query = {
			order: "ascending" as const,
			...(last ? { minEntryId: (last + 1) as EntryId } : {}),
		};
		let cursor: Parameters<Conversation["entries"]>[2];
		const added: TimelineRow[] = [];
		do {
			const page = await conv.entries(query, 250, cursor, ctx);
			for (const e of page.items) added.push(timelineRow(e));
			cursor = page.next;
		} while (cursor);
		const next = added.length ? saved.concat(added) : saved;
		if (next.length >= (cache.get(conv.id)?.length ?? 0)) cache.set(conv.id, next);
		return next;
	};
}

function toSummary(cp: StoredCheckpoint | undefined): CheckpointSummary | null {
	if (!cp) return null;
	return {
		id: cp.id,
		treeHash: cp.treeHash,
		createdAt: cp.createdAt,
		folder: cp.folder,
		toolName: cp.toolName,
	};
}

export default defineFacet((host) => {
	contribute(host, rewindPlugin.id("hooks"), (self) => {
		const harness = self.registry(SessionHarness);
		const inFlight = new Map<string, Promise<void>>();
		const attempted = new Map<ConversationId, EntryId>();

		const ext = defineExtension({
			name: rewindPlugin.id("checkpoints"),
			hooks: [
				hook(ToolTask, {
					beforeTool: async (call, api, ctx) => {
						if (call.parent) {
							if (call.name === "read") {
								const tool = (await api.agent(ctx)).callable.find((t) => t.name === call.name);
								if (workspaceEffectOf(tool) === "read") return;
							}
						} else if (!directWrite(call.name)) return;
						const open = harness.value;
						if (!open || open.closing) return undefined;
						const convKey = conversationKey(api.conversationId);
						try {
							const conv = await open.durable.conversation(api.conversationId, ctx);
							if (
								!conv ||
								(await open.durable.commit((tx) => tx.conversation(conv.id), ctx))?.owner !== undefined
							)
								return undefined;
							// Find the latest person user entry in this conversation (newest first).
							let cursor: Parameters<Conversation["entries"]>[2];
							let latestUserEntry: EntryId | undefined;
							do {
								const recent = await conv.entries({ order: "descending" }, 60, cursor, ctx);
								latestUserEntry = recent.items.find((e) => extractUserMessage(e).isPersonUser)?.id;
								cursor = recent.next;
							} while (!latestUserEntry && cursor);
							if (!latestUserEntry) return undefined;
							const turnKey = `${conv.id}:${latestUserEntry}`;
							const previous = inFlight.get(turnKey);
							if (previous) {
								await previous;
								return undefined;
							}
							// A later tool cannot retroactively capture a failed first snapshot.
							if (attempted.get(conv.id) === latestUserEntry) return undefined;
							attempted.set(conv.id, latestUserEntry);
							const capture = async () => {
								const existing = await open.durable.commit(async (tx) => {
									const doc = await tx.doc(CheckpointDoc);
									return !!doc.byTurn[turnKey];
								}, ctx);
								if (existing) return undefined;

								const loc = await open.location(convKey, ctx);
								if (!loc) return undefined;
								const env = await open.env(loc, ctx);
								if (!env) return undefined;
								const repoRoot = await detectGitRoot(env, loc.folder, ctx);
								if (!repoRoot) return undefined;

								const id = `cp-${crypto.randomUUID()}`;
								const retired = await saveCheckpoint(
									env,
									repoRoot,
									id,
									ctx,
									async (treeHash, context) => {
										const record: StoredCheckpoint = {
											id,
											treeHash,
											createdAt: Date.now(),
											machine: loc.machine,
											folder: repoRoot,
											toolName: call.name,
											conversation: convKey,
											userEntryId: latestUserEntry,
										};
										return open.durable.commit(async (tx) => {
											const doc = await tx.doc(CheckpointDoc);
											if (!doc.byTurn[turnKey]) {
												doc.byTurn[turnKey] = record;
												doc.byId[id] = record;
												const old = Object.values(doc.byId)
													.filter((c) => c.machine === loc.machine && c.folder === repoRoot)
													.sort((a, b) => b.createdAt - a.createdAt)
													.slice(100);
												for (const c of old) {
													delete doc.byId[c.id];
													delete doc.byTurn[`${c.conversation}:${c.userEntryId}`];
													doc.expiredThrough = Math.max(doc.expiredThrough ?? 0, c.userEntryId);
												}
												return old.map(({ id, treeHash }) => ({ id, treeHash }));
											}
											return [{ id, treeHash }];
										}, context);
									},
									(context) =>
										open.durable.commit(async (tx) => !!(await tx.doc(CheckpointDoc)).byId[id], context),
								);
								for (const pin of retired ?? []) {
									await unpin(env, repoRoot, pin.id, recovery(), pin.treeHash).catch((error) =>
										reportError("pi.rewind: retire checkpoint", error, ctx),
									);
								}
							};
							const task = capture();
							inFlight.set(turnKey, task);
							try {
								await task;
							} finally {
								inFlight.delete(turnKey);
							}
						} catch (error) {
							reportError("pi.rewind: checkpoint beforeTool", error, ctx);
						}
						return undefined;
					},
				}),
			],
		});
		self.contribute(HarnessPlugins, [ext]);
	});

	let writing = false;
	const exclusive = async <T>(fn: () => Promise<T>) => {
		if (writing) throw invalid("args", "已有回退操作正在执行");
		writing = true;
		try {
			return await fn();
		} finally {
			writing = false;
		}
	};
	const prepared = new Map<string, { person: string; until: number }>();
	host.serve(
		RewindSession,
		({ session: _session }, _principal, _admitted, self) => {
			const harness = self.registry(SessionHarness);

			const timeline = timelineReader();
			const settings = self.registry(SessionSettings);
			const current = () => {
				const value = settings.value;
				if (!value?.known || value.ended) throw invalid("args", "会话尚未就绪");
				return value.main;
			};
			const getOpen = async (ctx: Context): Promise<OpenHarness> => {
				const open = await until(harness, (v) => v !== undefined, ctx);
				if (!open || open.closing) throw invalid("args", "rewind: session closed");
				return open;
			};

			const getConversation = async (
				open: OpenHarness,
				key: ConversationKey,
				ctx: Context,
			): Promise<Conversation> => {
				const found = await open.durable.conversation(conversationId(key), ctx);
				if (!found) throw invalid("args", `rewind: no conversation ${key}`);
				return found;
			};

			const resolveEnvForFolder = async (open: OpenHarness, machine: string, folder: string, ctx: Context) => {
				const loc = await open.location(current(), ctx);
				if (!loc || loc.machine !== machine) throw invalid("args", "当前机器与快照不一致");
				const env = await open.env(loc, ctx);
				if (env && (await detectGitRoot(env, loc.folder, ctx)) !== folder)
					throw invalid("args", "当前仓库与快照不一致");
				if (!env) throw invalid("args", "rewind: machine environment unavailable");
				return env;
			};

			return {
				describeFork: async ({ conversation, at }, ctx) => {
					if (ctx.principal?.kind !== "person") throw forbidden("需要用户操作");
					const open = await getOpen(ctx);
					const conv = await getConversation(open, conversation, ctx);
					if ((await open.durable.commit((tx) => tx.conversation(conv.id), ctx))?.owner !== undefined)
						throw forbidden("不能复制子代理对话");
					const end = (
						await conv.entries({ minEntryId: at as EntryId, maxEntryId: at as EntryId }, 1, undefined, ctx)
					).items[0];
					if (!end || !extractFinalAssistant(end, new Set())) throw invalid("args", "只能从已完成的回复创建分支");
					const agent = await conv.agent(ctx);
					const location = await open.location(conversation, ctx);
					const model = agent.model
						? {
								provider: agent.model.provider as ProviderId,
								model: agent.model.modelId as ModelId,
								thinking: agent.thinkingLevel,
							}
						: null;
					return { model, location: location ?? null };
				},
				historyPage: async ({ conversation, at, from }, ctx) => {
					if (ctx.principal?.kind !== "server") throw forbidden("仅限会话复制服务");
					const open = await getOpen(ctx);
					const conv = await getConversation(open, conversation, ctx);
					if ((await open.durable.commit((tx) => tx.conversation(conv.id), ctx))?.owner !== undefined)
						throw forbidden("不能复制子代理对话");
					const page = await conv.entries(
						{
							order: "ascending",
							minEntryId: from as EntryId,
							maxEntryId: at as EntryId,
						},
						32,
						undefined,
						ctx,
					);
					return { rows: JSON.stringify(page.items) };
				},
				importHistory: async ({ chunks }, ctx) => {
					if (ctx.principal?.kind !== "server") throw forbidden("仅限会话复制服务");
					const entries: EntryRecord[] = chunks.flatMap((chunk) => JSON.parse(chunk));
					if (!extractFinalAssistant(entries.at(-1)!, new Set())) throw invalid("args", "无效的回复边界");
					const open = await getOpen(ctx);
					await open.ready(ctx);
					const root = await open.durable.root(ctx);
					await copyHistory(open.durable, root.id, entries, ctx);
					return { count: entries.length };
				},
				snapshot: async ({ conversation }, ctx) => {
					const open = await getOpen(ctx);
					const targetId = conversationId(conversation);
					const conv = await getConversation(open, conversation, ctx);

					const { ownerless, checkpoints, busy } = await open.durable.commit(async (tx) => {
						const list: ConversationRecord[] = [];
						let cursor: Parameters<typeof tx.scanConversations>[2];
						do {
							const scanned = await tx.scanConversations({}, 200, cursor);
							list.push(...scanned.items.filter((c) => !c.owner));
							cursor = scanned.next;
						} while (cursor);
						if (!list.some((c) => c.id === targetId)) throw forbidden("非顶层对话");
						const doc = await tx.doc(CheckpointDoc);
						const live = await tx.doc(LiveDoc, targetId);
						return {
							ownerless: list,
							checkpoints: {
								byTurn: Object.fromEntries(Object.entries(doc.byTurn).map(([k, c]) => [k, { ...c }])),
								expiredThrough: doc.expiredThrough ?? 0,
								hasUndoBackup: !!doc.undoBackup?.expectedTree,
							},
							busy: live.run !== undefined,
						};
					}, ctx);

					const entriesByConv = new Map<ConversationId, TimelineRow[]>();
					const offsets = new Map<ConversationId, Map<EntryId, number>>();
					for (const rec of ownerless) {
						const c = rec.id === targetId ? conv : await open.durable.conversation(rec.id, ctx);
						if (!c) continue;
						const rows = await timeline(c, ctx);
						entriesByConv.set(rec.id, rows);
						offsets.set(rec.id, new Map(rows.map((row, i) => [row.id, i])));
					}
					const activeEntries = entriesByConv.get(targetId)!;
					const userPositions = activeEntries
						.map((entry, entryIndex) => ({
							entry,
							entryIndex,
							extracted: entry.extracted,
						}))
						.filter((r) => r.extracted.isPersonUser);
					const seen = new Set<number>();
					const dupTimes = new Set<number>();
					for (const { answer } of activeEntries)
						if (answer) {
							if (seen.has(answer.timestamp)) dupTimes.add(answer.timestamp);
							seen.add(answer.timestamp);
						}
					// Helper to find sibling branches diverging right after `beforeEntryId` (or at root).
					function computeForkGroup(beforeEntryId: EntryId | null): BranchGroup | null {
						// Map distinct next-entry key -> representative conversation (preferring active conversation, else newest).
						const repByNext = new Map<string, ConversationId>();
						for (const rec of ownerless) {
							const ents = entriesByConv.get(rec.id) ?? [];
							let nextKey: string | null = null;
							if (beforeEntryId === null) {
								const firstUser = ents.find((e) => e.extracted.isPersonUser);
								if (rec.parent !== undefined && !firstUser) continue;
								nextKey = firstUser ? `e:${firstUser.id}` : `empty:${rec.id}`;
							} else {
								const pos = offsets.get(rec.id)?.get(beforeEntryId) ?? -1;
								if (pos === -1) continue;
								const next = ents[pos + 1];
								nextKey = next ? `e:${next.id}` : `empty:${rec.id}`;
							}
							const existing = repByNext.get(nextKey);
							if (
								existing === undefined ||
								rec.id === targetId ||
								(existing !== targetId && rec.id > existing)
							) {
								repByNext.set(nextKey, rec.id);
							}
						}
						if (repByNext.size <= 1) return null;
						const convIds = [...repByNext.values()].sort((a, b) => a - b);
						const idx = convIds.indexOf(targetId);
						if (idx === -1) return null;
						return {
							index: idx,
							total: convIds.length,
							conversations: convIds.map((id) => conversationKey(id)),
						};
					}

					// Helper to find a turn's checkpoint (check current conversation or any ancestor that owned userEntryId).
					function findCheckpoint(userEntryId: number): CheckpointSummary | null {
						const direct = checkpoints.byTurn[`${targetId}:${userEntryId}`];
						if (direct) return toSummary(direct);
						for (const cp of Object.values(checkpoints.byTurn)) {
							if (cp.userEntryId === userEntryId) return toSummary(cp);
						}
						return null;
					}

					const turns: TurnInfo[] = userPositions.map((u, idx) => {
						const beforeEntryId = u.entryIndex > 0 ? activeEntries[u.entryIndex - 1]!.id : null;
						const nextUserIndex =
							idx + 1 < userPositions.length ? userPositions[idx + 1]!.entryIndex : activeEntries.length;
						const afterEntryId = activeEntries[nextUserIndex - 1]!.id;

						let answerEntryId: number | null = null;
						let answerKey: string | null = null;
						let answerPreview = "";
						for (let j = nextUserIndex - 1; j > u.entryIndex; j--) {
							const cand = activeEntries[j]!.answer;
							if (cand) {
								answerEntryId = activeEntries[j]!.id;
								answerKey = dupTimes.has(cand.timestamp) ? `${cand.key}:${answerEntryId}` : cand.key;
								answerPreview = cand.preview;
								break;
							}
						}

						return {
							index: idx,
							userEntryId: u.entry.id,
							beforeEntryId,
							afterEntryId,
							text: u.extracted.text,
							hasAttachments: u.extracted.hasAttachments,
							timestamp: u.extracted.timestamp,
							answerEntryId,
							answerKey,
							answerPreview,
							checkpoint: findCheckpoint(u.entry.id),
							fileBarrier:
								u.entry.id <= checkpoints.expiredThrough ||
								canChangeFiles(activeEntries, u.entryIndex, nextUserIndex),
							forkGroup: computeForkGroup(beforeEntryId),
						};
					});

					// Build branch overview list (all ownerless conversations).
					const branches: BranchInfo[] = ownerless
						.slice()
						.sort((a, b) => a.id - b.id)
						.map((rec) => {
							const ents = entriesByConv.get(rec.id) ?? [];
							const users = ents.map((e) => ({ e, u: e.extracted })).filter((x) => x.u.isPersonUser);
							const forkedAt = rec.parent?.at ?? null;
							const firstAfterFork =
								forkedAt === null ? users[0] : (users.find((x) => x.e.id > forkedAt) ?? users.at(-1));
							const lastUser = users.at(-1);
							const firstText = (firstAfterFork?.u.text ?? "").replace(/\s+/g, " ").trim();
							const lastText = (lastUser?.u.text ?? "").replace(/\s+/g, " ").trim();
							return {
								conversation: conversationKey(rec.id),
								parentConversation: rec.parent ? conversationKey(rec.parent.conversationId) : null,
								forkedAt,
								turnCount: users.length,
								firstDiffPreview:
									firstText.length > 72 ? `${firstText.slice(0, 72)}…` : firstText || "(空分支)",
								lastPreview: lastText.length > 72 ? `${lastText.slice(0, 72)}…` : lastText || "(暂无消息)",
								createdAt: firstAfterFork?.u.timestamp ?? lastUser?.u.timestamp ?? 0,
							};
						});

					// Check if current folder is a Git repo.
					let gitRepo = false;
					try {
						const loc = await open.location(conversation, ctx);
						if (loc) {
							const env = await open.env(loc, ctx);
							if (env) gitRepo = (await detectGitRoot(env, loc.folder, ctx)) !== null;
						}
					} catch {}

					return {
						conversation,
						turns,
						branches,
						hasUndoBackup: checkpoints.hasUndoBackup,
						gitRepo,
						busy,
					};
				},

				previewRestore: async ({ checkpointId }, ctx) => {
					const open = await getOpen(ctx);
					const cp = await open.durable.commit(async (tx) => {
						const doc = await tx.doc(CheckpointDoc);
						const found = doc.byId[checkpointId];
						return found ? { ...found } : null;
					}, ctx);
					if (!cp) throw invalid("args", `rewind: unknown checkpoint ${checkpointId}`);
					const env = await resolveEnvForFolder(open, cp.machine, cp.folder, ctx);
					const { files, currentTree } = await previewTreeRestore(env, cp.folder, cp.treeHash, ctx);
					return {
						checkpointId: cp.id,
						currentTree,
						folder: cp.folder,
						files,
						clean: files.length === 0,
					};
				},

				prepareBranch: async (
					{ conversation, atEntryId, userEntryId, resend, restoreCheckpointId, expectedTree },
					ctx,
				) =>
					exclusive(async () => {
						const principal = ctx.principal;
						if (principal?.kind !== "person" || current() !== conversation) throw forbidden("请刷新当前会话");
						if (resend && !_admitted.granted.has("send")) throw forbidden("没有发送权限");
						const open = await getOpen(ctx);
						const conv = await getConversation(open, conversation, ctx);
						const entries = await timeline(conv, ctx);
						const pos = entries.findIndex((e) => e.id === userEntryId);
						const entry = entries[pos];
						if (!entry?.extracted.isPersonUser || (entries[pos - 1]?.id ?? null) !== atEntryId)
							throw invalid("args", "消息边界已变化，请刷新");
						if (resend && entry.extracted.person !== principal.person) throw forbidden("只能重发本人消息");
						const { busy, cp } = await open.durable.commit(async (tx) => {
							if ((await tx.conversation(conv.id))?.owner) throw forbidden("非顶层对话");
							const isBusy = (await tx.doc(LiveDoc, conv.id)).run !== undefined;
							if (!restoreCheckpointId) return { busy: isBusy, cp: null };
							const doc = await tx.doc(CheckpointDoc);
							if (userEntryId <= (doc.expiredThrough ?? 0)) throw invalid("args", "该时间点的快照已过期");
							const byUser = new Map(Object.values(doc.byTurn).map((c) => [c.userEntryId, c]));
							const index = entries.findIndex((e, i) => i >= pos && byUser.has(e.id));
							const found = index < 0 ? undefined : byUser.get(entries[index]!.id);
							if (
								!found ||
								found.id !== restoreCheckpointId ||
								!expectedTree ||
								canChangeFiles(entries, pos, index)
							)
								throw invalid("args", "快照已变化，请重新预览");
							return { busy: isBusy, cp: { ...found } };
						}, ctx);
						if (cp && busy) throw invalid("args", "请先停止运行，再重新预览文件恢复");
						if (busy) {
							if (!_admitted.granted.has("stop")) throw forbidden("没有停止权限");
							await stopConversation(open, conversation, ctx);
						}
						if (current() !== conversation) throw invalid("args", "主对话已变化");
						let restoredFiles = 0;
						const env = cp ? await resolveEnvForFolder(open, cp.machine, cp.folder, ctx) : null;
						const currentAgent = await conv.agent(ctx);
						const inherited = currentAgent.model
							? {
									model: currentAgent.model,
									thinkingLevel: currentAgent.thinkingLevel ?? null,
								}
							: undefined;
						const branch = async (context: Context) => {
							if (current() !== conversation) throw invalid("args", "主对话已变化");
							const options = {
								ownership: { kind: "ownerless" as const },
								...(inherited ? { agent: inherited } : {}),
							};
							return atEntryId === null
								? open.durable.createConversation(options, context)
								: conv.fork(atEntryId as EntryId, options, context);
						};
						let nextConv: Conversation | undefined;
						if (cp && env && expectedTree && expectedTree !== cp.treeHash) {
							if (current() !== conversation) throw invalid("args", "主对话已变化");
							const pin = `undo-${crypto.randomUUID()}`;
							const previous = await open.durable.commit(async (tx) => {
								const b = (await tx.doc(CheckpointDoc)).undoBackup;
								return b ? { ...b } : null;
							}, ctx);
							const result = await restoreTree(env, cp.folder, cp.treeHash, ctx, {
								expectedTree,
								backupPin: pin,
								commit: async (context) => {
									if (await open.durable.commit(async (tx) => !!(await tx.doc(LiveDoc, conv.id)).run, context))
										throw invalid("args", "会话正在运行");
									nextConv = await branch(context);
								},
								rolledBack: async (context) => {
									await open.durable.commit(async (tx) => {
										const doc = await tx.doc(CheckpointDoc);
										if (doc.undoBackup?.pin === pin) doc.undoBackup = previous;
									}, context);
								},
								beforeWrite: async (treeHash) => {
									if (current() !== conversation) throw invalid("args", "主对话已变化");
									await open.durable.commit(async (tx) => {
										if ((await tx.doc(LiveDoc, conv.id)).run) throw invalid("args", "会话正在运行");
										const doc = await tx.doc(CheckpointDoc);
										doc.undoBackup = {
											treeHash,
											machine: cp.machine,
											folder: cp.folder,
											createdAt: Date.now(),
											expectedTree: cp.treeHash,
											pin,
										};
									}, ctx);
								},
							});
							if (previous?.pin && previous.folder === cp.folder && previous.machine === cp.machine)
								await unpin(env, cp.folder, previous.pin, recovery(), previous.treeHash).catch((error) =>
									reportError("pi.rewind: retire backup", error, ctx),
								);
							restoredFiles = result.restoredFiles;
						} else {
							// A clean preview skips restoreTree and its locked verification.
							if (cp && env && (await captureTree(env, cp.folder, ctx)) !== expectedTree)
								throw invalid("args", "文件已变化，请重新预览");
							nextConv = await branch(ctx);
						}
						if (!nextConv) throw new Error("Rewind branch was not created");
						const next = conversationKey(nextConv.id);
						for (const [key, grant] of prepared) if (grant.until < Date.now()) prepared.delete(key);
						if (resend)
							prepared.set(next, {
								person: principal.person,
								until: Date.now() + 120000,
							});
						return { conversation: next, restoredFiles };
					}),
				submitToBranch: async ({ conversation, text }, ctx) => {
					const principal = ctx.principal;
					if (principal?.kind !== "person") {
						throw forbidden("rewind: only a person may submit edited messages");
					}
					const open = await getOpen(ctx);
					const grant = prepared.get(conversation);
					if (
						!_admitted.granted.has("configure") ||
						grant?.person !== principal.person ||
						grant.until < Date.now()
					)
						throw forbidden("重发请求已过期或无权限");
					prepared.delete(conversation);
					await open.submit(
						conversation,
						{
							text,
							requestId: crypto.randomUUID(),
							author: {
								kind: "person",
								person: principal.person,
								name: principal.name,
							},
						},
						ctx,
					);
					return { ok: true };
				},

				undoFileRestore: async (_args, ctx) =>
					exclusive(async () => {
						if (ctx.principal?.kind !== "person") throw forbidden("仅限本人操作");
						const open = await getOpen(ctx);
						const main = current();
						const backup = await open.durable.commit(async (tx) => {
							if ((await tx.doc(LiveDoc, conversationId(main))).run) throw invalid("args", "请等待会话停止");
							const saved = (await tx.doc(CheckpointDoc)).undoBackup;
							return saved ? { ...saved } : null;
						}, ctx);
						if (!backup?.expectedTree) throw invalid("args", "无安全可用的撤销备份");
						const env = await resolveEnvForFolder(open, backup.machine, backup.folder, ctx);
						const pin = `undo-${crypto.randomUUID()}`;
						const result = await restoreTree(env, backup.folder, backup.treeHash, ctx, {
							expectedTree: backup.expectedTree,
							backupPin: pin,
							commit: async (context) => {
								if (current() !== main) throw invalid("args", "主对话状态已变化");
								await open.durable.commit(async (tx) => {
									const doc = await tx.doc(CheckpointDoc);
									if (
										doc.undoBackup?.treeHash !== backup.treeHash ||
										doc.undoBackup.pin !== backup.pin ||
										(await tx.doc(LiveDoc, conversationId(main))).run
									)
										throw invalid("args", "撤销备份或会话状态已变化");
									doc.undoBackup = null;
								}, context);
							},
							beforeWrite: async () => {
								if (
									current() !== main ||
									(await open.durable.commit(
										async (tx) => !!(await tx.doc(LiveDoc, conversationId(main))).run,
										ctx,
									))
								)
									throw invalid("args", "主对话状态已变化");
							},
						});
						for (const [ref, tree] of [
							[pin, result.backupTree],
							[backup.pin, backup.treeHash],
						] as const)
							if (ref)
								await unpin(env, backup.folder, ref, recovery(), tree).catch((error) =>
									reportError("pi.rewind: retire undo", error, ctx),
								);
						return {
							restoredFiles: result.restoredFiles,
							folder: backup.folder,
						};
					}),
			};
		},
		{ admit: admitBySessionAccess(RewindSession) },
	);
});
