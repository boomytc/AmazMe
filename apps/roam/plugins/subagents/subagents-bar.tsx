// A compact summary in the composer dock. The list opens above it, and hands focus to the
// selected conversation or back to the summary on dismissal. The session worker stays asleep.

import { Chip } from "@earendil-works/elanor-react";
import type { SessionId } from "@earendil-works/pi-roam/v1";
import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import type { SubagentRow } from "@earendil-works/pi-roam/v1/sessions";
import { ChevronRightIcon, Popover, useComponent, useMessages, usePopup } from "@earendil-works/pi-roam/v1/web";
import { useSessionAgent } from "@earendil-works/pi-roam/v1/web/sessions";
import {
	type OpenConversation,
	useOpenConversation,
	useSessionSide,
	WorkingMark,
} from "@earendil-works/pi-roam/v1/web/transcript";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AgentList } from "./agent-list.tsx";
import { branches, groupOf } from "./agents.ts";
import { AgentRoster } from "./contract.web.ts";
import { messages } from "./messages.ts";
import styles from "./subagents.module.css";

/** The summary and its list for `session` (see the file's head). */
export function SubagentsBarView({ session }: { readonly session: SessionId }) {
	const hold = useSessionAgent(session, BAR_READ);
	const open = useOpenConversation();
	const side = useSessionSide();
	const Roster = useComponent(AgentRoster);
	// Nothing while A loads, is refused or failed (a quiet line: the session's header says why), with no subagent left
	// unarchived, or where nothing opens one.
	if (hold.kind !== "ready" || open === undefined) return null;
	const { subagents } = hold.held.data;
	if (subagents.rows.length === 0) return null;
	return side && Roster ? (
		<Roster session={session} rows={subagents.rows} open={open} BuiltIn={Bar} />
	) : (
		<Bar open={open} rows={subagents.rows} session={session} />
	);
}

/** What the summary reads of A: its subagents not archived. */
const BAR_READ = ["subagents"] as const;

/** The summary of a session with subagents `rows` (not archived), and its list while open; `open` opens a tab. */
function Bar({
	session,
	rows,
	open,
}: {
	readonly session: SessionId;
	readonly rows: readonly SubagentRow[];
	readonly open: OpenConversation;
}) {
	const popup = usePopup();
	const { t } = useMessages(messages);
	const counts = useCounts(rows);
	const settled = useSettled(counts, popup.open);
	const [first, second] = rows;
	const only = second === undefined && settled.running === 0 ? first?.name : undefined;
	// The composer's column: the popover's anchor, so it is as wide as the composer.
	const line = useRef<HTMLDivElement>(null);
	const focus = useRef<HTMLDivElement>(null);
	const { onOpenChange } = popup;
	// A tab opened from the list: the focus is the new view's, never back on the chip (on a phone the strip hides the
	// transcript, the chip with it): set by the row's press, read once as the popover hands the focus back.
	const toTab = useRef(false);
	const finalFocus = useCallback(() => {
		const tab = toTab.current;
		toTab.current = false;
		return !tab;
	}, []);
	// A row's press closes the list and opens its subagent's tab. One function while the popup and the opener stay.
	const onOpen = useCallback(
		(conversation: ConversationKey) => {
			toTab.current = true;
			onOpenChange(false);
			open(conversation);
		},
		[onOpenChange, open],
	);
	return (
		<div className={styles.bar} data-subagents-bar="" ref={line}>
			<Popover.Root popup={popup}>
				<SummaryChip counts={settled} name={only} />
				<Popover.Portal>
					{/* Above the chip, never flipped over the composer: its height is the room above (the list scrolls); as far
					from the chip as the chip is from the composer (`trayPlace`). */}
					<Popover.Positioner
						align="start"
						anchor={line}
						className={styles.trayPlace}
						collisionAvoidance={{ side: "none" }}
						side="top"
					>
						{/* The popup itself takes the focus as it opens: no row looks chosen before the reader chose one. */}
						<Popover.Popup
							className={styles.tray}
							data-subagents-list=""
							finalFocus={finalFocus}
							initialFocus={focus}
							ref={focus}
						>
							{/* The list's name alone: the chip under it says the counts, the groups say them again. */}
							<Popover.Title className={styles.trayTitle}>{t("listTitle")}</Popover.Title>
							<AgentList visible={rows} onOpen={onOpen} session={session} />
						</Popover.Popup>
					</Popover.Positioner>
				</Popover.Portal>
			</Popover.Root>
		</div>
	);
}

type Counts = { readonly failed: number; readonly running: number; readonly total: number };

/** Count concurrent assignments at the top level. A busy descendant keeps its branch running,
 * even after its parent has answered. Failures and the overall total include every level. */
function useCounts(rows: readonly SubagentRow[]): Counts {
	const total = rows.length;
	const failed = rows.filter((row) => groupOf(row) === "failed").length;
	const running = rows.some((row) => row.parent !== undefined)
		? branches(rows).groups.running.length
		: rows.filter((row) => groupOf(row) === "running").length;
	return useMemo(() => ({ failed, running, total }), [failed, running, total]);
}

/**
 * How long the summary keeps a run's look after the last run ended: a subagent's report steered on to it again (a
 * follow-up from the main agent) starts its next run well within it, so the mark and the words never flicker.
 */
const SETTLE_MS = 1500;

/**
 * The counts the summary shows: the current ones while any subagent runs (a start shows at once), else the last ones
 * with a run until the subagents rested for `SETTLE_MS`; the current ones at once for any other change, and once none
 * is left unarchived (an archived run shows no more).
 */
function useSettled(counts: Counts, inspecting: boolean): Counts {
	const working = counts.running > 0;
	const none = counts.total === 0;
	const [rested, setRested] = useState(counts);
	useEffect(() => {
		if (working || inspecting) {
			setRested(counts);
			return;
		}
		const timer = setTimeout(() => setRested(counts), SETTLE_MS);
		return () => clearTimeout(timer);
	}, [counts, working, inspecting]);
	return inspecting || working || none || rested.running === 0 ? counts : rested;
}

/** One of the summary's words: its key, its text, and whether it counts failures (the negative colour). */
type SummaryWord = { readonly key: "running" | "all" | "failed"; readonly text: string };

/**
 * What the summary says after its title: while any runs, how many run; at rest, how many there are; then how many
 * failed, if any.
 */
function useSummaryWords(counts: Counts): readonly SummaryWord[] {
	const { t } = useMessages(messages);
	const all = counts.total;
	const first: SummaryWord =
		counts.running > 0
			? { key: "running", text: t("runningCount", counts.running) }
			: { key: "all", text: t("allCount", all) };
	return counts.failed > 0 ? [first, { key: "failed", text: t("failedCount", counts.failed) }] : [first];
}

/** The summary's words after a title, each after a middle dot (see `useSummaryWords`). */
function SummaryWords({ counts }: { readonly counts: Counts }) {
	return useSummaryWords(counts).map(({ key, text }) => (
		<span className={styles.count} data-subagents-count={key} key={key}>
			{text}
		</span>
	));
}

/**
 * The summary chip, the list's trigger: the agents' working mark (running while any subagent runs, else still: one
 * place and size, so starting and stopping moves nothing), its title (the one subagent's name, else "Subagents"; muted
 * at rest) and its words. The caret points to the list above it. A memo: it renders only when a shown
 * count or its name changes.
 */
const SummaryChip = memo(function SummaryChip({
	name,
	counts,
}: {
	readonly name: string | undefined;
	readonly counts: Counts;
}) {
	const { t } = useMessages(messages);
	const title = name ?? t("listTitle");
	const working = counts.running > 0;
	const words = useSummaryWords(counts);
	// One subagent at rest and not failed: its name says it all.
	const quiet = name !== undefined && !working && counts.failed === 0;
	return (
		<Popover.Trigger
			render={
				<Chip.Root
					className={styles.summary}
					data-subagents-summary=""
					data-subagents-summary-state={working ? "running" : "resting"}
					render={
						<button
							aria-label={
								quiet
									? title
									: t(
											"summaryLabel",
											title,
											words.map(({ text }) => text),
										)
							}
							type="button"
						/>
					}
					variant="soft"
				/>
			}
		>
			<Chip.Icon>
				<WorkingMark working={working} />
			</Chip.Icon>
			<Chip.Label>
				<span className={styles.summaryTitle}>{title}</span>
				{quiet ? null : <SummaryWords counts={counts} />}
			</Chip.Label>
			<Chip.Icon>
				<ChevronRightIcon aria-hidden className={styles.chevron} />
			</Chip.Icon>
		</Popover.Trigger>
	);
});
