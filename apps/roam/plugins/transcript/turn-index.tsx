// The conversation's turn markers, previews and device-local bookmarks, including turns outside the loaded pages.

import type { EntryId } from "@earendil-works/pi-durable";
import { arr, int, withAbortSignal } from "@earendil-works/pi-roam/v1";
import { type AssistantMessage, useAction, useMessages, usePageSlot } from "@earendil-works/pi-roam/v1/web";
import { type CSSProperties, type RefObject, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { answerOf, saidOf, textOf } from "./content.ts";
import { TurnHistory, type TurnPreview, turnHistoryKey } from "./contract.web.ts";
import { fromEnd } from "./list/edges.ts";
import { visibleRows } from "./list/keep-row.ts";
import { messages } from "./messages.ts";
import { plainText } from "./quote-text.ts";
import { questionReply } from "./request-entries.tsx";
import { type Row, scrollAnchor } from "./rows.ts";
import { useTranscript } from "./transcript-context.ts";
import styles from "./turn-index.module.css";
import { transcriptWeb } from "./web-plugin.ts";

const Bookmarks = transcriptWeb.pageSlot<readonly number[]>("turn-bookmarks", {
	initial: [],
	stored: { version: 1, schema: arr(int({ min: 1 })) },
});

// The visible page can be newer than the timeline. Include chat and question replies here too.
// Never preview the sender block, mention expansions, tool results or model thinking.
function indexTurns(rows: readonly Row[], history: readonly TurnPreview[]) {
	const turns = new Map(history.map((turn) => [turn.userEntryId, turn]));
	const byAnchor = new Map<string, number>();
	let current: TurnPreview | undefined;
	for (const row of rows) {
		if (row.kind === "gap") current = undefined;
		let prompt: string | undefined;
		if (row.kind === "user") {
			const said = saidOf(row.entry, row.entry.model?.[0]?.content);
			if (said.author?.kind === "person") prompt = textOf(said.content);
		} else if (row.kind === "entry" && row.entry.kind === "pi.things.reply") prompt = questionReply(row.entry).answer;
		if (prompt !== undefined && (row.kind === "user" || row.kind === "entry")) {
			const userEntryId = row.entry.id;
			current = {
				userEntryId,
				text: prompt.slice(0, 240),
				answerPreview: turns.get(userEntryId)?.answerPreview ?? "",
			};
			turns.set(userEntryId, current);
		} else if (current && row.kind === "answer" && (row.final || !current.answerPreview)) {
			const message = row.entry.model?.[0] as AssistantMessage;
			current = { ...current, answerPreview: answerOf(message).text.slice(0, 400) };
			turns.set(current.userEntryId, current);
		}
		if (current) byAnchor.set(scrollAnchor(row), current.userEntryId);
	}
	return { turns: [...turns.values()].sort((a, b) => a.userEntryId - b.userEntryId), byAnchor };
}

type Props = {
	readonly rows: readonly Row[];
	readonly scroller: RefObject<HTMLElement | null>;
	readonly onJump: (entry: EntryId) => void;
};

export function TurnIndex({ rows, scroller, onJump }: Props) {
	const { session, conversation, model, feed } = useTranscript();
	const { t } = useMessages(messages);
	const key = turnHistoryKey(session, conversation);
	const [history] = usePageSlot(TurnHistory, key);
	const [saved, setSaved] = usePageSlot(Bookmarks, key);
	const bookmarks = useMemo(() => new Set(saved), [saved]);
	const { turns, byAnchor } = useMemo(() => indexTurns(rows, history), [rows, history]);
	const [active, setActive] = useState<number>();
	const [preview, setPreview] = useState<{ id: number; top: number }>();
	const rail = useRef<HTMLDivElement>(null);
	const [failed, setFailed] = useState(false);
	const { overlap } = useAction(feed);
	const pending = useRef<AbortController | undefined>(undefined);
	useEffect(() => () => pending.current?.abort(), []);
	const jump = async (id: number) => {
		pending.current?.abort();
		const abort = new AbortController();
		pending.current = abort;
		setPreview(undefined);
		setFailed(false);
		// History IDs come from the worker. Resolve across gaps through the same bounded read as a search result.
		const entry = id as EntryId;
		const found = await overlap((ctx) => model.reveal(entry, withAbortSignal(abort.signal, ctx)));
		if (abort.signal.aborted) return;
		if (found.kind === "done" && found.value) onJump(entry);
		else setFailed(true);
	};

	useLayoutEffect(() => {
		const element = scroller.current;
		const content = element?.firstElementChild;
		if (!element || !(content instanceof HTMLElement) || !rail.current) return;
		const follow = () => {
			if (!rail.current?.clientWidth) return;
			const anchor =
				fromEnd(element) > 4 ? visibleRows(element, content, element.clientHeight / 4)[0]?.anchor : undefined;
			setActive(anchor === undefined ? turns.at(-1)?.userEntryId : (byAnchor.get(anchor) ?? turns[0]?.userEntryId));
		};
		follow();
		element.addEventListener("scroll", follow);
		const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(follow);
		observer?.observe(element);
		observer?.observe(content);
		return () => {
			observer?.disconnect();
			element.removeEventListener("scroll", follow);
		};
	}, [scroller, turns, byAnchor]);
	useLayoutEffect(() => {
		const list = rail.current;
		// A refreshed history must not move a different target under the pointer between hover and click.
		const mark = list?.querySelector<HTMLElement>(`[data-turn="${active}"]`);
		if (list && mark && !list.matches(":hover, :focus-within")) {
			list.scrollTop = mark.offsetTop - (list.clientHeight - mark.offsetHeight) / 2;
		}
	}, [active]);

	if (turns.length < 2) return null;
	const selected = turns.find((turn) => turn.userEntryId === preview?.id);
	const focus = turns.findIndex((turn) => turn.userEntryId === (selected?.userEntryId ?? active));
	const show = (button: HTMLElement, id: number) => {
		setFailed(false);
		const list = rail.current!;
		setPreview({ id, top: list.offsetTop + button.offsetTop + button.offsetHeight / 2 - list.scrollTop });
	};
	const toggle = (id: number) =>
		setSaved((before) => (before.includes(id) ? before.filter((n) => n !== id) : [...before, id]));
	return (
		<nav
			aria-label={t("turnIndex")}
			className={styles.index}
			data-turn-index=""
			onMouseLeave={() => {
				setFailed(false);
				setPreview(undefined);
			}}
			onBlur={(event) => {
				if (!event.currentTarget.contains(event.relatedTarget)) setPreview(undefined);
			}}
			onKeyDown={(event) => {
				if (event.key === "Escape") {
					event.preventDefault();
					setFailed(false);
					setPreview(undefined);
					scroller.current?.focus({ preventScroll: true });
				}
			}}
		>
			<div className={styles.rail} ref={rail}>
				{turns.map(({ userEntryId: id, text }, i) => (
					<button
						type="button"
						key={id}
						data-turn={id}
						data-saved={bookmarks.has(id) || undefined}
						data-highlight={i === focus || undefined}
						aria-current={active === id ? "location" : undefined}
						aria-label={text || t("message")}
						tabIndex={i === (focus < 0 ? 0 : focus) ? 0 : -1}
						style={{ "--distance": Math.min(4, Math.abs(i - focus)) } as CSSProperties}
						onMouseEnter={(event) => show(event.currentTarget, id)}
						onFocus={(event) => show(event.currentTarget, id)}
						onClick={() => void jump(id)}
						onKeyDown={(event) => {
							const targets: Record<string, number> = {
								ArrowUp: i - 1,
								ArrowDown: i + 1,
								Home: 0,
								End: turns.length - 1,
							};
							const at = targets[event.key];
							if (at === undefined) return;
							event.preventDefault();
							const next = rail.current?.children[at];
							if (next instanceof HTMLElement) {
								next.scrollIntoView({ block: "nearest" });
								next.focus({ preventScroll: true });
							}
						}}
					/>
				))}
			</div>
			{selected && preview && (
				<div className={styles.preview} style={{ top: preview.top }} data-turn-preview="">
					<button type="button" className={styles.jump} onClick={() => void jump(selected.userEntryId)}>
						<strong>{selected.text || t("message")}</strong>
						{selected.answerPreview && <span>{plainText(selected.answerPreview)}</span>}
					</button>
					<button
						type="button"
						className={styles.save}
						aria-label={t("bookmarkTurn")}
						aria-pressed={bookmarks.has(selected.userEntryId)}
						onClick={() => toggle(selected.userEntryId)}
					>
						<svg
							aria-hidden="true"
							viewBox="0 0 16 16"
							width="16"
							height="16"
							fill="none"
							stroke="currentColor"
							strokeWidth="1.4"
						>
							<path d="M3 4a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v9a.6.6 0 0 1-.9.5L8 11l-4.1 2.5A.6.6 0 0 1 3 13Z" />
						</svg>
					</button>
				</div>
			)}
			{failed && <output className={styles.preview}>{t("revealFailed")}</output>}
		</nav>
	);
}
