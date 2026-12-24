// Web facet wiring pi.rewind commands, session footer controls, answer-fork action, and overlays.

import { IconButton, Tooltip } from "@earendil-works/elanor-react";
import {
	type Context,
	defineFacet,
	type SessionId,
	sessionOf,
	Translations,
	Workspace,
} from "@earendil-works/pi-roam/v1";
import { AgentConversation, ROOT_MAIN, SessionWorkspace } from "@earendil-works/pi-roam/v1/sessions";
import {
	CallSplitIcon,
	type Command,
	Components,
	command,
	componentOf,
	HistoryIcon,
	pageHold,
	useAction,
	useCommand,
	useHeld,
	useHost,
	useLinks,
	useMessages,
	useNarrowViewport,
	usePageSlot,
} from "@earendil-works/pi-roam/v1/web";
import { useRoute } from "@earendil-works/pi-roam/v1/web/kit";
import { type SessionAgent, useSessionAgent } from "@earendil-works/pi-roam/v1/web/sessions";
import {
	AnswerFoot,
	type AnswerFootProps,
	ComposerPickerAction,
	type MessageSource,
	type SessionComposerPartProps,
	type SessionPartProps,
	SessionParts,
	TurnHistory,
	turnHistoryKey,
	UserMessageAction,
} from "@earendil-works/pi-roam/v1/web/transcript";
import { type ReactElement, useEffect, useLayoutEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { type RestorePreview, RewindSession, SiblingCopy, type TurnInfo } from "./contract.ts";
import { RewindOverlayRoot } from "./modals.tsx";
import { mountShortcuts } from "./overlay.ts";
import { rewindPlugin } from "./plugin.ts";
import {
	checkpointFor,
	getRewindState,
	openRewindDialog,
	patchRewindState,
	type RewindActions,
	showRewindToast,
	subscribeRewind,
	turnForMessage,
	useRewindState,
} from "./store.ts";
import { strings } from "./strings.ts";
import { REWIND_CSS } from "./styles.ts";

const AGENT_READ = ["main", "conversations"] as const;
const NO_READ = [] as const;

const RewindCommand: Command = {
	id: rewindPlugin.id("timeline"),
	title: strings.message("commandTitle"),
	searchTerms: [strings.message("commandSearchRewind"), strings.message("commandSearchChinese")],
	icon: HistoryIcon,
};

function useActiveWorkspaceId(): SessionId | null {
	const route = useRoute();
	if ((route.kind === "target" || route.kind === "at") && route.target.kind === "workspace") {
		return route.target.workspace as unknown as SessionId;
	}
	return null;
}

function SessionBridge({
	session,
	agent,
}: {
	readonly session: SessionId;
	readonly agent: SessionAgent<typeof AGENT_READ>;
}) {
	const { t } = useMessages(strings);
	const host = useHost();
	const links = useLinks();
	const main = agent.data.main!;
	const configure = agent.can.configure;
	const mainRow = agent.data.conversations.rows.find((c) => c.conversation === main);
	const isMainBusy = mainRow?.run.kind === "busy";

	const rewindHold = useHeld(RewindSession, { session }, NO_READ);
	const held = rewindHold.kind === "ready" ? rewindHold.held : undefined;
	const { overlap } = useAction(held);
	const rewindRead = held?.can.read;
	const rewindConfigure = held?.can.configure;
	const send = agent.can.send && held?.can.send;
	const canStop = !!agent.can.stop && !!held?.can.stop;
	const capabilities = { configure, rewindConfigure, rewindRead, send, canStop, isMainBusy, overlap, links, t };
	const latest = useRef(capabilities);
	const pending = useRef<{
		source: typeof main;
		target: typeof main;
		text?: string;
		count: number;
		edited: boolean;
	} | null>(null);
	useLayoutEffect(() => {
		latest.current = capabilities;
	});

	const actions: RewindActions = useMemo<RewindActions>(() => {
		const active = (): boolean => getRewindState().actions === actions;
		const run = async <T,>(call: (context: Context) => Promise<T>): Promise<T> => {
			const res = await latest.current.overlap(call);
			if (res.kind === "failed") throw new Error(res.error);
			return res.value;
		};
		let request = 0;
		const refresh = async () => {
			const { rewindRead: reader, t } = latest.current;
			if (!active() || !reader) return;
			const id = ++request;
			try {
				const turnsOnly = getRewindState().dialog?.kind !== "timeline";
				const snapshot = await run((context) => reader.snapshot({ conversation: main, turnsOnly }, context));
				if (active() && latest.current.rewindRead && id === request && snapshot.conversation === main)
					patchRewindState({ snapshot });
			} catch (err) {
				if (active() && id === request && getRewindState().dialog?.kind === "timeline")
					showRewindToast({
						text: err instanceof Error ? err.message : t("readFailed"),
						isError: true,
					});
			}
		};
		const finish = () => {
			if (active()) patchRewindState({ busyText: null });
		};
		const branch = async (turn: TurnInfo, preview: RestorePreview | undefined, text?: string, fill = false) => {
			const {
				configure: cfg,
				rewindConfigure: rw,
				send: canSendNow,
				canStop: stopAllowed,
				isMainBusy: busy,
				t,
			} = latest.current;
			const { snapshot, busyText } = getRewindState();
			const current = snapshot?.turns[turn.index];
			if (
				!active() ||
				busyText ||
				!cfg ||
				!rw ||
				snapshot?.conversation !== main ||
				current?.userEntryId !== turn.userEntryId ||
				current.beforeEntryId !== turn.beforeEntryId ||
				current.text !== turn.text
			)
				throw new Error(t("changed"));
			if ((busy || snapshot.busy) && !stopAllowed) throw new Error(t("stopDenied"));
			if (text && !canSendNow) throw new Error(t("resendDenied"));
			if (preview && (!preview.currentTree || preview.checkpointId !== checkpointFor(snapshot, turn.index)?.id))
				throw new Error(t("stale"));
			patchRewindState({
				busyText: preview ? t("restoring") : text ? t("sending") : t("rewinding"),
			});
			let submitted = false;
			try {
				const prepared = await run((context) =>
					rw.prepareBranch(
						{
							conversation: main,
							userEntryId: turn.userEntryId,
							atEntryId: turn.beforeEntryId,
							...(text ? { resend: true } : {}),
							...(preview
								? {
										restoreCheckpointId: preview.checkpointId,
										expectedTree: preview.currentTree,
									}
								: {}),
						},
						context,
					),
				);
				if (!active()) return;
				const target = prepared.conversation;
				// Keep the original conversation and the edited draft until send succeeds.
				if (text) {
					const sender = latest.current.send;
					if (!sender) throw new Error(t("resendDenied"));
					await run((context) => sender.submitToBranch({ conversation: target, text }, context));
					submitted = true;
					if (!active()) return;
				}
				pending.current = {
					source: main,
					target,
					count: prepared.restoredFiles,
					edited: !!text,
					...(fill ? { text: turn.text } : {}),
				};
				await run((context) => cfg.setMain({ conversation: target }, context));
			} catch (err) {
				if (active()) pending.current = null;
				if (submitted) throw new Error(t("submitted"));
				throw err;
			} finally {
				finish();
				if (active()) void refresh();
			}
		};
		return {
			refresh,
			switchBranch: async (target) => {
				const { configure: cfg, t } = latest.current;
				if (!active() || getRewindState().busyText || !cfg) return;
				patchRewindState({ busyText: t("switching") });
				try {
					await run((context) => cfg.setMain({ conversation: target }, context));
				} catch (err) {
					if (active())
						showRewindToast({
							text: err instanceof Error ? err.message : t("switchFailed"),
							isError: true,
						});
				} finally {
					finish();
				}
			},
			editAndResend: (turn, text, preview) => branch(turn, preview, text),
			rewindTo: (turn, fill, preview) => branch(turn, preview, undefined, fill),
			forkFromAnswer: async (turn) => {
				const { configure: cfg, rewindConfigure: rw, t } = latest.current;
				const conv = main;
				const { snapshot, busyText } = getRewindState();
				if (
					!active() ||
					busyText ||
					!cfg ||
					!rw ||
					!conv ||
					snapshot?.conversation !== conv ||
					!snapshot.turns.includes(turn) ||
					turn.answerEntryId === null
				)
					return;
				patchRewindState({ busyText: t("creating") });
				let made: SessionId | undefined;
				try {
					const args = { conversation: conv, at: turn.answerEntryId };
					await run(async (context) => {
						const { model, location } = await rw.describeFork(args, context);
						if (!active()) return;
						const place = await host.get(Workspace, { workspace: session }, context);
						const info = place.info.value;
						place.release();
						if (!info.parent) throw new Error(t("noParent"));
						const parent = await host.get(Workspace, { workspace: info.parent }, context);
						try {
							if (!active()) return;
							if (!parent.makeWorkspace) throw new Error(t("cannotCreate"));
							const branchName = t("branch", info.name).slice(0, 190);
							const result = await parent.makeWorkspace(
								{
									kind: SessionWorkspace.name,
									name: branchName,
									input: {
										shared: false,
										model,
										...(location ? { location: { kind: "folder", location } } : {}),
									},
								},
								context,
							);
							made = sessionOf(result.workspace);
							try {
								const broker = await host.get(SiblingCopy, { source: session, target: made }, context);
								try {
									await broker.copy(args, context);
								} finally {
									broker.release();
								}
							} catch (copyError) {
								// A failed RPC may have committed. Only archive a still-empty private sibling;
								// never delete or assume an unreachable target is empty.
								try {
									if (active() && parent.archiveWorkspace && made !== session) {
										const target = await host.get(Workspace, { workspace: made }, context);
										try {
											const reader = await host.get(RewindSession, { session: made }, context);
											const snap = await (async () => {
												try {
													return await reader.snapshot?.({ conversation: ROOT_MAIN }, context);
												} finally {
													reader.release();
												}
											})();
											const only = snap?.branches[0];
											if (
												!snap ||
												snap.busy ||
												snap.hasUndoBackup ||
												snap.turns.length ||
												snap.branches.length !== 1 ||
												only?.conversation !== ROOT_MAIN ||
												only.turnCount
											)
												throw copyError;
											// A transcript with no user turns can still have system or imported entries.
											const feed = await host.get(
												AgentConversation,
												{ session: made, conversation: ROOT_MAIN },
												context,
											);
											try {
												const page = await feed.entries?.({ limit: 1 }, context);
												const child = target.info.value;
												if (
													active() &&
													page &&
													!page.more &&
													!page.items.length &&
													child.present &&
													child.private &&
													child.parent === info.parent &&
													child.name === branchName
												) {
													await parent.archiveWorkspace({ workspace: made, archived: true }, context);
													made = undefined;
												}
											} finally {
												feed.release();
											}
										} finally {
											target.release();
										}
									}
								} catch {
									// Keep the workspace and report the original failure.
								}
								throw copyError;
							}
						} finally {
							parent.release();
						}
					});
					if (active() && made) latest.current.links.open({ kind: "workspace", workspace: made });
				} catch (err) {
					if (active())
						showRewindToast(
							{
								text: (made ? t("created") : "") + (err instanceof Error ? err.message : t("forkFailed")),
								isError: true,
							},
							7000,
						);
				} finally {
					finish();
				}
			},
			previewRestore: async (checkpointId) => {
				const { rewindConfigure: reader, t } = latest.current;
				if (!active() || !reader) throw new Error(t("unavailable"));
				return run((context) => reader.previewRestore({ checkpointId }, context));
			},
			undoFileRestore: async () => {
				if (!active() || getRewindState().busyText) return;
				const { rewindConfigure: rw, t } = latest.current;
				if (!rw) return;
				patchRewindState({ busyText: t("undoing") });
				try {
					const res = await run((context) => rw.undoFileRestore({}, context));
					await refresh();
					if (!active()) return;
					showRewindToast({
						text: t("undone", res.restoredFiles),
					});
				} catch (err) {
					if (active())
						showRewindToast(
							{
								text: err instanceof Error ? err.message : t("undoFailed"),
								isError: true,
							},
							5000,
						);
				} finally {
					finish();
				}
			},
		};
	}, [session, main, host]);

	const canConfigure = !!(configure && rewindConfigure && rewindRead);
	const canSend = !!send;
	const readable = !!rewindRead;
	useLayoutEffect(() => {
		patchRewindState({
			session,
			conversation: main,
			actions,
			canConfigure,
			canSend,
			canStop,
			...(!readable ? { snapshot: null, dialog: null } : {}),
			...(!canSend || !canConfigure ? { prefill: null } : {}),
		});
		const result = pending.current;
		if (result && (result.source !== main || !canConfigure)) {
			pending.current = null;
			// A different client may have switched away before we ever observed our branch.
			if (result.target !== main) return;
			showRewindToast({
				text: (result.edited ? t("resent") : t("rewound")) + (result.count ? t("restored", result.count) : ""),
				canUndoFiles: result.count > 0,
			});
			if (result.text && canSend && canConfigure) patchRewindState({ prefill: { text: result.text } });
		}
	}, [session, main, actions, t, canConfigure, canSend, canStop, readable]);
	useLayoutEffect(
		() => () => {
			if (getRewindState().actions === actions) patchRewindState({ actions: null });
		},
		[actions],
	);

	// Refresh on run boundaries and coalesce bursts of persisted transcript entries.
	useEffect(() => {
		if (!readable) return;
		const visible = () => {
			if (!document.hidden) void actions.refresh();
		};
		document.addEventListener("visibilitychange", visible);
		return () => document.removeEventListener("visibilitychange", visible);
	}, [actions, readable]);
	// biome-ignore lint/correctness/useExhaustiveDependencies: refresh when lastActivityAt advances
	useEffect(() => {
		if (!readable || document.hidden) return;
		const timer = setTimeout(() => void actions.refresh(), isMainBusy ? 450 : 80);
		return () => clearTimeout(timer);
	}, [actions, readable, isMainBusy, mainRow?.lastActivityAt]);

	useCommand(RewindCommand, rewindRead ? () => openRewindDialog({ kind: "timeline", tab: "turns" }) : undefined);

	return null;
}

function ActiveSessionGate({ workspace }: { readonly workspace: SessionId }) {
	const agent = useSessionAgent(workspace, AGENT_READ);
	const ready = agent.kind === "ready" && agent.held.data.main !== null;

	useEffect(() => {
		if (!ready) {
			patchRewindState({
				session: null,
				conversation: null,
				canConfigure: false,
				snapshot: null,
				actions: null,
			});
		}
	}, [ready]);

	if (!ready) return null;
	return <SessionBridge agent={agent.held} key={workspace} session={workspace} />;
}

/** Reuse the existing full timeline. No extra history scan when a transcript opens. */
function TimelineHistory() {
	const { session, conversation, snapshot } = useRewindState();
	const [, publish] = usePageSlot(TurnHistory, session && conversation ? turnHistoryKey(session, conversation) : "");
	useLayoutEffect(() => {
		if (!session || !conversation || snapshot?.conversation !== conversation) return;
		publish(
			snapshot.turns.map(({ userEntryId, text, answerPreview }) => ({
				userEntryId,
				text: text.slice(0, 240),
				answerPreview,
			})),
		);
		return () => publish([]);
	}, [session, conversation, snapshot, publish]);
	return null;
}

function RewindHold() {
	const workspace = useActiveWorkspaceId();

	useEffect(() => {
		const sheet = new CSSStyleSheet();
		sheet.replaceSync(REWIND_CSS);
		document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
		const stopShortcuts = mountShortcuts();
		return () => {
			stopShortcuts();
			document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
		};
	}, []);

	useEffect(() => {
		if (!workspace) {
			patchRewindState({
				session: null,
				conversation: null,
				canConfigure: false,
				snapshot: null,
				actions: null,
				dialog: null,
			});
		}
	}, [workspace]);

	return (
		<>
			{workspace ? <ActiveSessionGate workspace={workspace} /> : null}
			<TimelineHistory />
			<RewindOverlayRoot />
		</>
	);
}

function FootTip({ label, children }: { label: string; children: ReactElement }) {
	const narrow = useNarrowViewport();
	return (
		<Tooltip.Root disabled={narrow}>
			<Tooltip.Trigger render={children} />
			<Tooltip.Portal>
				<Tooltip.Positioner>
					<Tooltip.Popup>{label}</Tooltip.Popup>
				</Tooltip.Positioner>
			</Tooltip.Portal>
		</Tooltip.Root>
	);
}

// Subscribe only to visibility and disabled state. A press resolves the latest turn.
function useTurnAction(source: MessageSource | undefined, kind: "user" | "answer") {
	const turn = () => turnForMessage(getRewindState(), source, kind);
	const status = () => (turn() ? (getRewindState().busyText ? "busy" : "ready") : "hidden");
	const availability = useSyncExternalStore(subscribeRewind, status, status);
	return { turn, availability };
}

function RewindUserAction(source: MessageSource) {
	const { t } = useMessages(strings);
	const { turn, availability } = useTurnAction(source, "user");
	if (availability === "hidden") return null;
	return (
		<button
			type="button"
			className="pi-rewind-icon-btn pi-rewind-user-controls"
			title={t("before")}
			disabled={availability === "busy"}
			onClick={(event) => {
				event.stopPropagation();
				const current = turn();
				if (current) openRewindDialog({ kind: "rewind", turn: current });
			}}
		>
			{t("short")}
		</button>
	);
}

function RewindAnswerFoot(props: AnswerFootProps) {
	const { t } = useMessages(strings);
	const { BuiltIn } = props;
	const { turn, availability } = useTurnAction(props.source, "answer");
	if (availability === "hidden") return <BuiltIn {...props} />;

	const keepFocus = (e: { preventDefault(): void }) => e.preventDefault();
	return (
		<BuiltIn
			{...props}
			quoteButton={
				<>
					{props.quoteButton}
					<FootTip label={t("fork")}>
						<IconButton
							aria-label={t("fork")}
							disabled={availability === "busy"}
							onPointerDown={keepFocus}
							onMouseDown={keepFocus}
							onClick={() => {
								const current = turn();
								if (current) void getRewindState().actions?.forkFromAnswer(current);
							}}
						>
							<CallSplitIcon />
						</IconButton>
					</FootTip>
				</>
			}
		/>
	);
}

function FillDraft({ session, conversation, fillIfEmpty }: SessionComposerPartProps) {
	const { t } = useMessages(strings);
	const request = useSyncExternalStore(subscribeRewind, () => {
		const state = getRewindState();
		return state.session === session && state.conversation === conversation ? state.prefill : null;
	});
	useEffect(() => {
		const state = getRewindState();
		if (!request || !fillIfEmpty || state.prefill !== request) return;
		patchRewindState({ prefill: null });
		if (!fillIfEmpty(request.text))
			showRewindToast({ text: t("draftKept"), canUndoFiles: state.toast?.canUndoFiles });
	}, [request, fillIfEmpty, t]);
	return null;
}

function UndoButton({ session, conversation }: SessionPartProps) {
	const { t } = useMessages(strings);
	const available = useSyncExternalStore(subscribeRewind, () => {
		const state = getRewindState();
		if (
			state.session !== session ||
			state.conversation !== conversation ||
			!state.canConfigure ||
			!state.snapshot?.hasUndoBackup
		)
			return "hidden";
		return state.busyText ? "busy" : "ready";
	});
	if (available === "hidden") return null;
	return (
		<button
			type="button"
			className="pi-rewind-footer-btn"
			title={t("undoHint")}
			disabled={available === "busy"}
			onClick={() => void getRewindState().actions?.undoFileRestore()}
		>
			{t("undoArrow")}
		</button>
	);
}

export default defineFacet((_host, self) => {
	command(self, RewindCommand);
	pageHold(self, RewindHold);
	self.contribute(SessionParts, [
		{ slot: "composer", part: rewindPlugin.id("fill"), withDraft: true, component: FillDraft },
	]);
	self.contribute(Components, [
		componentOf(UserMessageAction, RewindUserAction),
		componentOf(AnswerFoot, RewindAnswerFoot, { replaces: true }),
		componentOf(ComposerPickerAction, UndoButton),
	]);
	self.contribute(Translations, strings.translations);
});
