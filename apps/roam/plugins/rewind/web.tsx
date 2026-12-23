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
	ComposerFooterView,
	type ComposerFooterViewProps,
	TurnHistory,
	turnHistoryKey,
} from "@earendil-works/pi-roam/v1/web/transcript";
import { type ReactElement, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { type RestorePreview, RewindSession, SiblingCopy, type TurnInfo } from "./contract.ts";
import { RewindOverlayRoot } from "./modals.tsx";
import { mountOverlay } from "./overlay.ts";
import { rewindPlugin } from "./plugin.ts";
import {
	getRewindState,
	openRewindDialog,
	patchRewindState,
	prefillComposerText,
	type RewindActions,
	showRewindToast,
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
	const linksRef = useRef(links);
	linksRef.current = links;
	const main = agent.data.main!;
	const configure = agent.can.configure;
	const mainRow = agent.data.conversations.rows.find((c) => c.conversation === main);
	const isMainBusy = mainRow?.run.kind === "busy";

	const rewindParams = useMemo(() => ({ session }), [session]);
	const rewindHold = useHeld(RewindSession, rewindParams, NO_READ);
	const { overlap } = useAction(rewindHold.kind === "ready" ? rewindHold.held : undefined);

	const rewindRead = rewindHold.kind === "ready" ? rewindHold.held.can.read : undefined;
	const rewindConfigure = rewindHold.kind === "ready" ? rewindHold.held.can.configure : undefined;

	const send = rewindHold.kind === "ready" && agent.can.send ? rewindHold.held.can.send : undefined;
	const canStop = !!agent.can.stop && rewindHold.kind === "ready" && !!rewindHold.held.can.stop;
	const latest = useRef({
		configure,
		rewindConfigure,
		rewindRead,
		send,
		canStop,
		isMainBusy,
		overlap,
	});
	const pending = useRef<{
		target: typeof main;
		text?: string;
		count: number;
		edited: boolean;
	} | null>(null);
	useLayoutEffect(() => {
		latest.current = {
			configure,
			rewindConfigure,
			rewindRead,
			send,
			canStop,
			isMainBusy,
			overlap,
		};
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
			const reader = latest.current.rewindRead;
			if (!active() || !reader) return;
			const id = ++request;
			try {
				const snapshot = await run((context) => reader.snapshot({ conversation: main }, context));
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
			if (
				preview &&
				(!preview.currentTree ||
					preview.checkpointId !==
						snapshot.turns.slice(turn.index).find((t) => t.checkpoint || t.fileBarrier)?.checkpoint?.id)
			)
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
					target,
					count: prepared.restoredFiles,
					edited: !!text,
					...(fill ? { text: turn.text } : {}),
				};
				await run((context) => cfg.setMain({ conversation: target }, context));
			} catch (err) {
				pending.current = null;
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
				const cfg = latest.current.configure;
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
				const { configure: cfg, rewindConfigure: rw } = latest.current;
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
					if (active() && made) linksRef.current.open({ kind: "workspace", workspace: made });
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
				const reader = latest.current.rewindConfigure;
				if (!active() || !reader) throw new Error(t("unavailable"));
				return run((context) => reader.previewRestore({ checkpointId }, context));
			},
			undoFileRestore: async () => {
				if (!active() || getRewindState().busyText) return;
				const rw = latest.current.rewindConfigure;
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
	}, [session, main, host, t]);

	const canConfigure = !!(configure && rewindConfigure && rewindRead);
	const canSend = !!send;
	const readable = !!rewindRead;
	useLayoutEffect(() => {
		patchRewindState({ session, conversation: main, actions });
		const result = pending.current;
		pending.current = null;
		if (result?.target === main) {
			showRewindToast({
				text: (result.edited ? t("resent") : t("rewound")) + (result.count ? t("restored", result.count) : ""),
				canUndoFiles: result.count > 0,
			});
			if (result.text) prefillComposerText(result.text);
		}
		return () => {
			if (getRewindState().actions === actions) patchRewindState({ actions: null });
		};
	}, [session, main, actions, t]);
	useLayoutEffect(() => {
		patchRewindState({
			canConfigure,
			canSend,
			canStop,
			...(!readable ? { snapshot: null, dialog: null } : {}),
		});
	}, [canConfigure, canSend, canStop, readable]);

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

	useCommand(
		RewindCommand,
		rewindRead
			? () => {
					void actions.refresh();
					openRewindDialog({ kind: "timeline", tab: "turns" });
				}
			: undefined,
	);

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
	const { t } = useMessages(strings);
	const workspace = useActiveWorkspaceId();

	useEffect(() => {
		const sheet = new CSSStyleSheet();
		sheet.replaceSync(REWIND_CSS);
		document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
		const stopOverlay = mountOverlay(t("short"), t("before"));
		return () => {
			stopOverlay();
			document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
		};
	}, [t]);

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

function findTurnForAnswer(turns: readonly TurnInfo[], answerKey: string, markdown: string): TurnInfo | undefined {
	const matches = turns.filter((t) => t.answerKey === answerKey || t.answerKey?.startsWith(`${answerKey}:`));
	if (matches.length === 1) return matches[0];
	const text = markdown.replace(/\s+/g, " ").trim();
	const byText = matches.filter((t) => t.answerPreview && text.startsWith(t.answerPreview.replace(/…$/, "")));
	return byText.length === 1 ? byText[0] : undefined;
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

function RewindAnswerFoot(props: AnswerFootProps) {
	const { t } = useMessages(strings);
	const { BuiltIn } = props;
	const { snapshot, canConfigure, busyText, actions } = useRewindState();
	const turn = useMemo(() => {
		if (!snapshot) return undefined;
		return findTurnForAnswer(snapshot.turns, props.answer.key, props.answer.markdown);
	}, [snapshot, props.answer.key, props.answer.markdown]);

	if (!canConfigure || !turn) {
		return <BuiltIn {...props} />;
	}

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
							disabled={!!busyText}
							onPointerDown={keepFocus}
							onMouseDown={keepFocus}
							onClick={() => void actions?.forkFromAnswer(turn)}
						>
							<CallSplitIcon />
						</IconButton>
					</FootTip>
				</>
			}
		/>
	);
}

function RewindComposerFooter(props: ComposerFooterViewProps) {
	const { t } = useMessages(strings);
	const { BuiltIn } = props;
	const { snapshot, canConfigure, busyText, actions } = useRewindState();

	const showUndo = canConfigure && snapshot?.hasUndoBackup === true;

	if (!showUndo) {
		return <BuiltIn {...props} />;
	}

	return (
		<BuiltIn
			{...props}
			pickers={
				<>
					{props.pickers}
					<span className="pi-rewind-footer-cluster">
						{showUndo ? (
							<button
								type="button"
								className="pi-rewind-footer-btn"
								data-warn=""
								title={t("undoHint")}
								disabled={!!busyText}
								onClick={() => void actions?.undoFileRestore()}
							>
								{t("undoArrow")}
							</button>
						) : null}
					</span>
				</>
			}
		/>
	);
}

export default defineFacet((_host, self) => {
	command(self, RewindCommand);
	pageHold(self, RewindHold);
	self.contribute(Components, [
		componentOf(AnswerFoot, RewindAnswerFoot, { replaces: true }),
		componentOf(ComposerFooterView, RewindComposerFooter, { replaces: true }),
	]);
	self.contribute(Translations, strings.translations);
});
