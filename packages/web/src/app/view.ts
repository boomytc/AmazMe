import { errorMessageCopy } from "../errors.ts";
import * as actions from "../actions.ts";
import { commandPalette, type CommandLike } from "../commands.ts";
import { dockView, type DockView } from "../dock.ts";
import type { Locale } from "../locale.ts";
import type { ApprovalPolicy } from "../permission-picker.ts";
import type { ModelConnectionsLike } from "../model-connections.ts";
import type { PanelView } from "../panels.ts";
import { sidebarDocument } from "../sidebar.ts";
import { isRecord, parseContract } from "../transport/api.ts";
import type { ClientConnection } from "../transport/client.ts";
import type {
	AnswerFeedback,
	AnswerFeedbackList,
	Event as StreamEvent,
	HistoryPage,
	ModelCatalog,
	Preview,
	ProjectView,
	Receipt,
	Session,
	SessionModel,
	Snapshot,
	ToolResult,
	TranscriptMessage,
	UsageReport,
	WorkspaceGrantView,
} from "../generated/contracts.ts";
import { requestStatusCopy, seq, settled } from "../transport/stream.ts";
import { shortcuts } from "../shortcuts.ts";
import { translate } from "../strings.ts";
import { toolArguments } from "../tool-args.ts";
import { gitReviewSummary, toolResultView } from "../tool-results.ts";
import type { Typography } from "../typography.ts";
import {
	approvalCards,
	approvalIndicator,
	failureView,
	feedbackControls,
	modelPicker,
	runControls,
	sessionCapabilities,
	statusMeter,
	type Attachment,
	type ModelsStateLike,
	type SessionDirectoryLike,
	type SubmitMode,
	type TranscriptBlock,
	type WebView,
} from "../view.ts";

/**
 * The host writes a job notice as a status line followed by model instructions; only the status
 * line is meant for the conversation.
 */
function jobNoticeText(text: string): string {
	const line = text.split("\n", 1)[0]?.trim() ?? "";
	return line.length > 0 ? line : text;
}

function executedResult(value: string): ToolResult | undefined {
	try {
		return parseContract("ToolResult", JSON.parse(value));
	} catch {
		return undefined;
	}
}

interface CachedReceiptBase {
	readonly locale: Locale;
	readonly sessionId: string;
	readonly hasFeedbackForSession: boolean;
	readonly rating: AnswerFeedback["rating"] | null;
	readonly ratingRevision: number;
	readonly toolEvents: readonly StreamEvent[];
	readonly messageEvents: readonly StreamEvent[];
	readonly prefixBlocks: readonly TranscriptBlock[];
	readonly statusBlock: TranscriptBlock | undefined;
	readonly direct: boolean;
	readonly finalMessage: boolean;
	readonly review: ToolResult["repository_diff"] | undefined;
	readonly controls: ReturnType<typeof feedbackControls> | undefined;
}

interface CachedReceiptFull {
	readonly base: CachedReceiptBase;
	readonly preview: Preview | undefined;
	readonly blocks: readonly TranscriptBlock[];
}

const receiptBaseCache = new WeakMap<Receipt, CachedReceiptBase>();
const receiptFullCache = new WeakMap<Receipt, CachedReceiptFull>();

function sameEventList(left: readonly StreamEvent[], right: readonly StreamEvent[]): boolean {
	if (left === right) return true;
	if (left.length !== right.length) return false;
	for (let index = 0; index < left.length; index++) {
		if (left[index] !== right[index]) return false;
	}
	return true;
}

const EMPTY_EVENTS: readonly StreamEvent[] = [];

function buildReceiptBase(
	locale: Locale,
	sessionId: string,
	receipt: Receipt,
	toolEvents: readonly StreamEvent[],
	messageEvents: readonly StreamEvent[],
	rating: AnswerFeedback | undefined,
	hasFeedbackForSession: boolean,
): CachedReceiptBase {
	const prefixBlocks: TranscriptBlock[] = [];
	const controls =
		hasFeedbackForSession && receipt.kind === "root" && receipt.status === "succeeded" && receipt.answer
			? feedbackControls(
					locale,
					JSON.stringify([sessionId, receipt.request_id, rating?.rating ?? null, rating?.revision ?? 0]),
					rating?.rating ?? null,
				)
			: undefined;
	if (receipt.text || receipt.image_count) {
		prefixBlocks.push({
			id: `${receipt.request_id}:user`,
			kind: receipt.input_origin === "job" ? "notice" : "user",
			title: translate(locale, receipt.input_origin === "job" ? "transcript.backgroundJob" : "transcript.you"),
			text: receipt.input_origin === "job" ? jobNoticeText(receipt.text) : receipt.text,
			tone: "plain",
			running: false,
			images: Array.from({ length: receipt.image_count ?? 0 }, (_, index) => ({
				dataUrl: `/api/v1/sessions/${encodeURIComponent(sessionId)}/requests/${encodeURIComponent(receipt.request_id)}/images/${index}`,
				alt: translate(locale, "transcript.imageAlt", { index: String(index + 1) }),
			})),
		});
	}
	const tools = new Map<string, TranscriptBlock>();
	for (const event of toolEvents) {
		let value: unknown;
		try {
			value = JSON.parse(event.text);
		} catch {
			value = undefined;
		}
		if (isRecord(value) && value.kind === "model") continue;
		if (
			!isRecord(value) ||
			!isRecord(value.call) ||
			typeof value.call.id !== "string" ||
			typeof value.call.name !== "string" ||
			typeof value.call.arguments !== "string"
		) {
			tools.set(`event:${event.seq}`, {
				id: `${receipt.request_id}:tool:${event.seq}`,
				kind: "notice",
				title: translate(locale, "transcript.executionRecord"),
				text: event.text,
				tone: "muted",
				running: false,
			});
			continue;
		}
		const call = value.call;
		const argumentsView = toolArguments(locale, String(call.arguments));
		const result = typeof value.result === "string" ? value.result : "";
		const error = typeof value.error === "string" ? value.error : "";
		const phase = typeof value.phase === "string" ? value.phase : "";
		const native = executedResult(result);
		const done = ["applied", "result", "observed", "succeeded", "completed", "failed", "unknown", "denied"].includes(phase);
		const id = `${receipt.request_id}:tool:${call.id}`;
		let backgroundAccepted = false;
		if (done && call.name === "shell" && isRecord(argumentsView.args) && argumentsView.args.run_in_background === true) {
			try {
				const envelope: unknown = JSON.parse(result);
				if (isRecord(envelope) && envelope.exit_code === 0 && typeof envelope.stdout === "string") {
					parseContract("JobView", JSON.parse(envelope.stdout));
					backgroundAccepted = true;
				}
			} catch {
				/* Other shell results retain their existing presentation. */
			}
		}
		tools.set(String(call.id), {
			id,
			kind: "tool",
			title: String(call.name),
			toolName: String(call.name),
			text: native?.repository_diff
				? gitReviewSummary(locale, native.repository_diff)
				: native
					? [native.stdout, native.stderr].filter(Boolean).join("\n")
					: result || error || (done ? phase : ""),
			...(native ? { raw: result } : {}),
			toolArgs: argumentsView.view,
			...(done
				? {
						result: {
							...toolResultView(locale, String(call.name), argumentsView.args, {
								content: [{ type: "text", text: result || error }],
								native,
								isError: Boolean(error) || ["failed", "unknown", "denied"].includes(phase),
							}),
							...(backgroundAccepted ? { status: translate(locale, "transcript.backgroundAccepted") } : {}),
						},
					}
				: {}),
			tone: error || (native && native.exit_code !== 0) ? "error" : "plain",
			running: !done && !settled.has(receipt.status),
		});
	}
	const messages = new Map<string, TranscriptMessage>();
	for (const event of messageEvents) {
		if (event.message) messages.set(event.message.key, event.message);
	}
	let finalMessage = false;
	for (const message of [...messages.values()].sort((a, b) => a.ordinal - b.ordinal)) {
		if (message.key === "compaction" || message.key.startsWith("history:")) continue;
		if (message.role === "assistant") {
			if (message.content) {
				prefixBlocks.push({
					id: `${receipt.request_id}:message:${message.key}`,
					kind: "assistant",
					title: "AmazMe",
					text: message.content,
					tone: "plain",
					running: false,
					...(!message.tool_calls?.length ? { feedback: controls } : {}),
				});
			}
			if (!message.tool_calls?.length) finalMessage = true;
			for (const call of message.tool_calls ?? []) {
				const block = tools.get(call);
				if (block) {
					prefixBlocks.push(block);
					tools.delete(call);
				}
			}
		}
	}
	prefixBlocks.push(...tools.values());
	const review = !finalMessage ? executedResult(receipt.answer ?? "")?.repository_diff : undefined;
	/* A direct tool call has no model answer: its result block is the turn's outcome. */
	const toolBlocks = prefixBlocks.flatMap((block, index) => (block.kind === "tool" ? [{ block, index }] : []));
	const direct =
		!finalMessage &&
		!review &&
		toolBlocks.length === 1 &&
		!prefixBlocks.some((block) => block.kind === "assistant" && block.text.trim().length > 0) &&
		(receipt.answer ?? "").length > 0;
	if (direct) prefixBlocks[toolBlocks[0]!.index] = { ...toolBlocks[0]!.block, open: true };
	const statusBlock: TranscriptBlock | undefined =
		receipt.error || ["failed", "unknown", "interrupted", "cancelled"].includes(receipt.status)
			? (() => {
					const statusLabel = requestStatusCopy(locale, receipt.status);
					return {
						id: `${receipt.request_id}:status`,
						kind: "notice",
						title: statusLabel,
						text: receipt.error ?? statusLabel,
						tone: receipt.status === "failed" ? "error" : "muted",
						running: false,
					};
				})()
			: undefined;
	return {
		locale,
		sessionId,
		hasFeedbackForSession,
		rating: rating?.rating ?? null,
		ratingRevision: rating?.revision ?? 0,
		toolEvents,
		messageEvents,
		prefixBlocks,
		statusBlock,
		direct,
		finalMessage,
		review,
		controls,
	};
}

function finalizeReceiptBlocks(
	locale: Locale,
	receipt: Receipt,
	base: CachedReceiptBase,
	preview: Preview | undefined,
): readonly TranscriptBlock[] {
	const text = !settled.has(receipt.status) && preview?.text
		? preview.text
		: !base.finalMessage
			? base.review
				? gitReviewSummary(locale, base.review)
				: receipt.answer
			: undefined;
	const answerBlock: TranscriptBlock | undefined =
		text && !base.direct
			? {
					id: `${receipt.request_id}:answer`,
					kind: "assistant",
					title: "AmazMe",
					text,
					tone: "plain",
					running: !settled.has(receipt.status),
					interrupted: receipt.status === "interrupted" || receipt.status === "cancelled",
					feedback: base.controls,
				}
			: undefined;
	if (answerBlock === undefined && base.statusBlock === undefined) return base.prefixBlocks;
	const blocks = [...base.prefixBlocks];
	if (answerBlock !== undefined) blocks.push(answerBlock);
	if (base.statusBlock !== undefined) blocks.push(base.statusBlock);
	return blocks;
}

/** Project only the host's committed receipts and generation-matched previews, reusing settled blocks. */
export function transcriptBlocks(locale: Locale, snapshot: Snapshot | undefined, feedback?: AnswerFeedbackList): TranscriptBlock[] {
	if (!snapshot) return [];
	const toolEventsByRequest = new Map<string, StreamEvent[]>();
	const messageEventsByRequest = new Map<string, StreamEvent[]>();
	for (const event of snapshot.events) {
		if (event.kind === "tool") {
			let list = toolEventsByRequest.get(event.request_id);
			if (!list) {
				list = [];
				toolEventsByRequest.set(event.request_id, list);
			}
			list.push(event);
		} else if (event.kind === "message" && event.message) {
			let list = messageEventsByRequest.get(event.request_id);
			if (!list) {
				list = [];
				messageEventsByRequest.set(event.request_id, list);
			}
			list.push(event);
		}
	}
	const previewsByRequest = new Map<string, Preview>();
	for (const item of snapshot.previews ?? []) previewsByRequest.set(item.request_id, item);
	const hasFeedbackForSession = feedback?.session_id === snapshot.session_id;
	const feedbackByRequest = new Map<string, AnswerFeedback>();
	if (hasFeedbackForSession) {
		for (const item of feedback.records ?? []) feedbackByRequest.set(item.request_id, item);
	}
	const blocks: TranscriptBlock[] = [];
	for (const receipt of snapshot.requests) {
		const toolEvents = toolEventsByRequest.get(receipt.request_id) ?? EMPTY_EVENTS;
		const messageEvents = messageEventsByRequest.get(receipt.request_id) ?? EMPTY_EVENTS;
		const rawPreview = previewsByRequest.get(receipt.request_id);
		const preview =
			rawPreview !== undefined && rawPreview.run_id === receipt.run_id && rawPreview.generation === receipt.generation
				? rawPreview
				: undefined;
		const rating = feedbackByRequest.get(receipt.request_id);
		const ratingValue = rating?.rating ?? null;
		const ratingRevision = rating?.revision ?? 0;
		const cachedBase = receiptBaseCache.get(receipt);
		const base =
			cachedBase !== undefined &&
			cachedBase.locale === locale &&
			cachedBase.sessionId === snapshot.session_id &&
			cachedBase.hasFeedbackForSession === hasFeedbackForSession &&
			cachedBase.rating === ratingValue &&
			cachedBase.ratingRevision === ratingRevision &&
			sameEventList(cachedBase.toolEvents, toolEvents) &&
			sameEventList(cachedBase.messageEvents, messageEvents)
				? cachedBase
				: (() => {
						const built = buildReceiptBase(
							locale,
							snapshot.session_id,
							receipt,
							toolEvents,
							messageEvents,
							rating,
							hasFeedbackForSession,
						);
						receiptBaseCache.set(receipt, built);
						return built;
					})();
		const cachedFull = receiptFullCache.get(receipt);
		if (cachedFull !== undefined && cachedFull.base === base && cachedFull.preview === preview) {
			for (const block of cachedFull.blocks) blocks.push(block);
			continue;
		}
		const builtBlocks = finalizeReceiptBlocks(locale, receipt, base, preview);
		receiptFullCache.set(receipt, { base, preview, blocks: builtBlocks });
		for (const block of builtBlocks) blocks.push(block);
	}
	return blocks;
}

export interface PresentationInput {
	readonly locale: Locale;
	readonly typography: Typography;
	readonly sessions: readonly Session[];
	readonly projects?: readonly ProjectView[];
	readonly selectedProject?: string;
	readonly projectsRevealed: boolean;
	readonly workspaces: readonly WorkspaceGrantView[];
	readonly connection?: ClientConnection;
	readonly catalog?: ModelCatalog;
	readonly selection?: SessionModel;
	readonly thinking: string;
	readonly approvalPolicy?: ApprovalPolicy;
	readonly enabledModels: readonly string[] | null;
	readonly connections?: ModelConnectionsLike;
	readonly rosterFilter: string;
	readonly draft: string;
	readonly promptHistory?: readonly string[];
	readonly paletteSelection: number;
	readonly commands: readonly CommandLike[];
	readonly attachments: readonly Attachment[];
	readonly panel: PanelView;
	readonly dock?: DockView;
	readonly mode: SubmitMode;
	readonly usage?: UsageReport;
	readonly history?: HistoryPage;
	readonly feedback?: AnswerFeedbackList;
	readonly historyMore?: boolean;
	readonly historyLoading?: boolean;
	readonly newSessionPending: boolean;
	readonly ready: boolean;
}

export function pythonView(input: PresentationInput): WebView {
	const { locale, connection, catalog } = input;
	const snapshot = connection?.snapshot;
	const session = input.sessions.find((item) => item.session_id === connection?.sessionId);
	const cwd = input.workspaces.find((item) => item.name === session?.workspace)?.host_path ?? "";
	const directory = pythonDirectory(input.sessions, input.projects ?? [], input.workspaces);
	const sidebar = sidebarDocument({
		locale,
		directory,
		attachedId: connection?.sessionId,
		now: Date.now(),
		filter: input.rosterFilter,
		selectedProjectId: input.selectedProject,
		projectsRevealed: input.projectsRevealed === true,
	});
	const selected = input.selection ?? (catalog ? { provider: catalog.current.provider, model: catalog.current.model } : undefined);
	const availableProviders = new Set(input.connections?.state.providers.filter((provider) => provider.available).map((provider) => provider.id));
	const enabledModelIds = (input.connections?.enabledModels ?? [])
		.map((model) => `${model.provider}/${model.modelId}`)
		.filter((id) => input.enabledModels === null || input.enabledModels.includes(id));
	const models: ModelsStateLike | undefined = catalog
		? {
				catalog: {
					revision: 0,
					enabledModelIds,
					availableModels: catalog.models
						.filter((item) => availableProviders.has(item.provider))
						.map((item) => ({
							provider: item.provider,
							modelId: item.model,
							name: item.label,
							reasoning: item.thinking_levels?.some((level) => level !== "off") ?? false,
							...(item.context_window ? { contextWindow: item.context_window } : {}),
						})),
				},
				configuration: { model: selected ? { provider: selected.provider, modelId: selected.model } : null, thinkingLevel: input.thinking },
				refresh: { status: "idle" },
			}
		: undefined;
	const levels = catalog?.models.find((item) => item.provider === selected?.provider && item.model === selected.model)?.thinking_levels;
	const pending = snapshot?.requests.filter((item) => !settled.has(item.status)) ?? [];
	const approvalState = {
		pending: (snapshot?.approvals ?? [])
			.filter((item) => item.state === "pending")
			.map((item) => ({ id: item.approval_id, tool: item.call.name, detail: item.call.arguments })),
	};
	const approvals = approvalCards(locale, approvalState);
	const base = failureView(locale, "");
	const readOnly = session?.archived === true;
	const capabilities = sessionCapabilities(readOnly);
	const unavailable =
		connection?.failure !== undefined
			? errorMessageCopy(locale, connection.failure)
			: !readOnly && snapshot && ["blocked", "stopping"].includes(snapshot.state)
				? translate(locale, snapshot.state === "blocked" ? "greeting.blocked" : "greeting.stopping")
				: undefined;
	return {
		...base,
		typography: input.typography,
		modelConnections: input.connections,
		sidebar,
		approvalPolicy: input.approvalPolicy,
		rosterFilter: input.rosterFilter,
		transcriptScope: connection ? `${connection.identity.profile_id}:${connection.sessionId}` : undefined,
		attachedId: connection?.ready ? connection.sessionId : undefined,
		sessionLabel: session?.title,
		readOnly: !capabilities.chat,
		capabilities,
		connectionIssue: connection && unavailable !== undefined ? { sessionId: connection.sessionId, message: unavailable } : undefined,
		connecting: session?.archived !== true && connection !== undefined && (!connection.ready || !input.ready || snapshot?.state !== "ready"),
		blocks: [
			...(input.history?.truncated
				? [
						{
							id: "history:truncated",
							kind: "notice" as const,
							title: translate(locale, "transcript.historyTitle"),
							text: translate(locale, "transcript.historyTruncated"),
							tone: "muted" as const,
							running: false,
						},
					]
				: []),
			...transcriptBlocks(locale, withHistory(snapshot, input.history), input.feedback),
		],
		history: { blocks: [], more: input.historyMore ?? false, loading: input.historyLoading ?? false },
		status:
			snapshot === undefined
				? ""
				: snapshot.state === "ready"
					? pending.length
						? requestStatusCopy(locale, pending[0]!.status)
						: ""
					: translate(
							locale,
							snapshot.state === "blocked"
								? "session.state.blocked"
								: snapshot.state === "stopping"
									? "session.state.stopping"
									: "session.state.recovering",
						),
		queue: [
			...pending
				.filter((item) => item.status === "queued" || item.status === "waiting_time")
				.map((item) => ({
					id: item.request_id,
					text: item.text,
					cancel: {
						id: actions.QUEUE_CANCEL_ACTION,
						data: item.request_id,
						label: translate(locale, "queue.cancel"),
						weight: "text" as const,
					},
				})),
			...(snapshot?.effects ?? [])
				.filter((item) => !item.reconciled)
				.map((item) => ({
					id: `effect:${item.call_id}`,
					text: translate(
						locale,
						item.resource_clean ? "queue.effectPending" : "queue.effectWaitingResource",
						{ reason: item.reason },
					),
					retry: {
						id:
							item.reason === "codemode_outcome_unknown" && !item.resource_clean
								? actions.EFFECT_CLEANUP_ACTION
								: actions.EFFECT_REVIEW_ACTION,
						data: JSON.stringify([snapshot?.session_id, item.call_id]),
						label: translate(
							locale,
							item.reason === "codemode_outcome_unknown" && !item.resource_clean
								? "queue.verifyScriptExit"
								: "queue.verifyEffect",
						),
						weight: "line" as const,
						disabled: !connection?.ready || (!item.resource_clean && item.reason !== "codemode_outcome_unknown"),
					},
				})),
		],
		attachments: input.attachments,
		approvals,
		questions: snapshot?.questions?.filter((question) => question.state === "pending"),
		approvalIndicator: approvalIndicator(locale, approvalState),
		busy: pending.some((item) => item.status !== "queued"),
		newSession: { enabled: input.ready && !input.newSessionPending, pending: input.newSessionPending },
		run: runControls(locale, input.mode, Boolean(connection?.ready), Boolean(snapshot?.requests.some((item) => settled.has(item.status)))),
		model: modelPicker(locale, models, levels, connection?.ready === true),
		panel: input.panel,
		promptHistory: input.promptHistory ?? [],
		palette: commandPalette(locale, { draft: input.draft, commands: input.commands, selected: input.paletteSelection }),
		shortcuts: shortcuts(locale, typeof navigator === "undefined" ? "" : navigator.platform),
		dock: input.dock ?? dockView(locale, { open: false, tab: "files", cwd, workspace: undefined, conversations: undefined }),
		meter: statusMeter(
			input.usage?.latest_context_tokens,
			catalog?.models.find((item) => item.provider === selected?.provider && item.model === selected.model)?.context_window,
			input.usage?.priced && input.usage.cost_micro_usd !== null && input.usage.cost_micro_usd !== undefined
				? `$${(input.usage.cost_micro_usd / 1_000_000).toFixed(3)}`
				: "?",
		),
	};
}

const mergedHistoryCache = new WeakMap<
	HistoryPage,
	{
		readonly requestsRef: readonly Receipt[];
		readonly eventsRef: readonly StreamEvent[];
		readonly requests: Receipt[];
		readonly events: StreamEvent[];
	}
>();

/** A display cache never changes the live snapshot used for admissions, cancellation or ACK. */
function withHistory(snapshot: Snapshot | undefined, history: HistoryPage | undefined): Snapshot | undefined {
	if (!snapshot || !history || snapshot.session_id !== history.session_id) return snapshot;
	const cached = mergedHistoryCache.get(history);
	if (cached !== undefined && cached.requestsRef === snapshot.requests && cached.eventsRef === snapshot.events) {
		return { ...snapshot, requests: cached.requests, events: cached.events };
	}
	const rows = new Map(history.requests.map((row) => [row.request_id, row]));
	for (const row of snapshot.requests) {
		const older = rows.get(row.request_id);
		if (!older || seq(row.revision ?? "0") >= seq(older.revision ?? "0")) rows.set(row.request_id, row);
	}
	const requests = [...rows.values()].sort((a, b) =>
		seq(a.accepted_revision ?? "0") < seq(b.accepted_revision ?? "0")
			? -1
			: seq(a.accepted_revision ?? "0") > seq(b.accepted_revision ?? "0")
				? 1
				: 0,
	);
	const events = [...history.events, ...snapshot.events].sort((a, b) => (seq(a.seq) < seq(b.seq) ? -1 : seq(a.seq) > seq(b.seq) ? 1 : 0));
	mergedHistoryCache.set(history, {
		requestsRef: snapshot.requests,
		eventsRef: snapshot.events,
		requests,
		events,
	});
	return { ...snapshot, requests, events };
}

export function pythonDirectory(
	sessions: readonly Session[],
	projects: readonly ProjectView[],
	workspaces: readonly WorkspaceGrantView[],
): SessionDirectoryLike {
	return {
		sessions: sessions.map((item) => ({
			sessionId: item.session_id,
			projectId: item.project_id || undefined,
			name: item.title,
			createdAt: item.updated_ms ?? 0,
			cwd: workspaces.find((root) => root.name === (item.workspace ?? "primary"))?.host_path,
			...(item.archived ? { archivedAt: item.updated_ms ?? 0 } : {}),
		})),
		projects: projects.map((item) => {
			const paths = (item.workspaces ?? ["primary"]).map((name) => workspaces.find((root) => root.name === name)?.host_path ?? name);
			return {
				id: item.project_id,
				name: item.name,
				cwd: paths[0] ?? "",
				workspaces: paths,
				createdAt: 0,
				revision: item.revision,
				...(item.removed ? { removed: true as const } : {}),
			};
		}),
	};
}
