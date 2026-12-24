// A conversation's committed rows on the page, shared by every view building them at one detail level.
// One build per change of the items, the cards or the detail, over one row cache, however many views show it.

import type { EntryId } from "@earendil-works/pi-durable";
import type { SessionId, TableItem } from "@earendil-works/pi-roam/v1";
import { inputAuthor } from "@earendil-works/pi-roam/v1/harness";
import { type EntryRecord, type TranscriptItem, useRegistry } from "@earendil-works/pi-roam/v1/web";
import { useMemo, useState } from "react";
import { resultPlacement, standaloneTools } from "./cards.ts";
import { entryTime } from "./content.ts";
import { type EntryRendererEntry, EntryRenderers, type ToolCardEntry, useSessionSide } from "./contract.web.ts";
import type { ConversationModel } from "./conversation-model.ts";
import { type Detail, groupsNotes } from "./detail.ts";
import { RowCache } from "./row-cache.ts";
import { type AnyRow, CallCache, committedRows, type Row } from "./rows.ts";

/**
 * What one detail level's rows were last built from, the rows, and the caches they are kept in. The cards are held
 * weakly: a level not shown now would keep the tool cards of its last build (other plugins' code) for the
 * conversation's life; a collected map is none the registry has now, so it compares unequal.
 */
type Built = {
	readonly items: readonly TranscriptItem[];
	readonly cards: WeakRef<ReadonlyMap<string, TableItem<ToolCardEntry>>> | undefined;
	readonly session: SessionId;
	readonly revealEntry: EntryId | undefined;
	readonly rows: readonly Row[];
	readonly caches: { readonly rows: RowCache<Row>; readonly calls: CallCache };
};

type RowBuilds = { standard?: Built; revealed?: Built };

/** Each model's last builds, by detail level. The Steps view shares the standard rows. */
const builds = new WeakMap<ConversationModel, Map<Detail, RowBuilds>>();

/**
 * `model`'s committed rows of `items` at `detail`, with `cards`' standalone tools and result placements (`session`'s):
 * the last build's rows while all of them are the same, else built again over the level's row cache.
 */
export function sharedRows(
	model: ConversationModel,
	items: readonly TranscriptItem[],
	cards: ReadonlyMap<string, TableItem<ToolCardEntry>> | undefined,
	session: SessionId,
	detail: Detail,
	revealEntry?: EntryId,
): readonly Row[] {
	const target = groupsNotes(detail) ? revealEntry : undefined;
	const variant = target === undefined ? "standard" : "revealed";
	let byDetail = builds.get(model);
	if (byDetail === undefined) {
		byDetail = new Map();
		builds.set(model, byDetail);
	}
	let variants = byDetail.get(detail);
	if (variants === undefined) {
		variants = {};
		byDetail.set(detail, variants);
	}
	const last = variants[variant];
	if (
		last !== undefined &&
		last.items === items &&
		sameCards(last.cards, cards) &&
		last.session === session &&
		last.revealEntry === target
	)
		return last.rows;
	const caches = last?.caches ?? { rows: new RowCache<Row>(), calls: new CallCache() };
	const rows = committedRows(
		items,
		caches.rows,
		caches.calls,
		standaloneTools(cards),
		resultPlacement(cards, session),
		detail,
		target,
	);
	variants[variant] = {
		items,
		cards: cards === undefined ? undefined : new WeakRef(cards),
		session,
		revealEntry: target,
		rows,
		caches,
	};
	return rows;
}

/** Whether `kept` (a build's cards, held weakly) is `cards`: none both, or the same map, not collected since. */
function sameCards(kept: Built["cards"], cards: ReadonlyMap<string, TableItem<ToolCardEntry>> | undefined): boolean {
	return cards === undefined ? kept === undefined : kept?.deref() === cards;
}

/** The transcript and the steps panel must see the same boundaries between runs. */
export function usePresentedRows(rows: readonly Row[], detail: Detail, reveal?: EntryId, busy = false) {
	const side = useSessionSide() !== undefined;
	// Keep a one-line activity preview where the full steps can be opened.
	const compactActivity = side && detail <= 2;
	const renderers = useRegistry(EntryRenderers);
	const [cache] = useState(() => new RowCache<Row>());
	const summaries = useMemo(
		() =>
			new Set(
				compactActivity
					? Array.from(renderers?.values() ?? [], (r) => r.value.summarizes).filter((kind) => kind !== undefined)
					: [],
			),
		[compactActivity, renderers],
	);
	return useMemo(
		() => ({ ...presentEntries(rows, renderers, summaries, reveal, side, busy, cache), compactActivity }),
		[rows, renderers, summaries, reveal, side, busy, cache, compactActivity],
	);
}

/** Present a plugin's progress and closing entries as one link. Keep the shared rows intact:
 * the steps view and the run's streaming handover rely on the original turn boundaries. */
export function presentEntries(
	rows: readonly Row[],
	renderers: ReadonlyMap<string, TableItem<EntryRendererEntry>> | undefined,
	summaries: ReadonlySet<string>,
	reveal: EntryId | undefined,
	side: boolean,
	busy = false,
	cache = new RowCache<Row>(),
) {
	const following: Row[] = [];
	const hidden = new Set<Row>();
	const progress = new Set<string>();
	const open = new Map<string, { link: Extract<Row, { kind: "entry" }>; start: number }>();
	let awaitingSummary: number | undefined;
	if (renderers?.size) {
		for (const [index, row] of rows.entries()) {
			if (row.kind === "gap" || row.kind === "user" || (row.kind === "answer" && row.final))
				awaitingSummary = undefined;
			if (row.kind === "answer" && open.size) progress.add(row.key);
			if (row.kind !== "entry") continue;
			const { kind, id, data } = row.entry;
			if (summaries.has(kind) && id !== reveal) hidden.add(row);
			const placement = renderers.get(kind)?.value.placement?.(data ?? null);
			if (!placement) continue;
			const key = `${kind}:${placement.key}`;
			const prior = open.get(key);
			if (prior) {
				// A deep link must retain its scroll target without rendering a second copy.
				hidden.add(prior.link.entry.id === reveal ? row : prior.link);
				open.delete(key);
				if (busy && !placement.pending) awaitingSummary = prior.start;
			}
			if (placement.pending) open.set(key, { link: row, start: index });
		}
	}
	for (const { link } of open.values()) {
		if (side && link.entry.id !== reveal) {
			following.push(link);
			hidden.add(link);
		}
	}
	// A tool may open a task midway through a turn or park between runs. Keep the
	// current prompt protected through both the initial request and final synthesis.
	const start = open.values().next().value?.start ?? awaitingSummary ?? (busy ? rows.length : undefined);
	if (start !== undefined) {
		for (let i = rows.length - 1; i >= 0; i--) {
			const row = rows[i]!;
			if (
				i < start &&
				(row.kind === "gap" || (row.kind === "marker" && row.marks !== "compacted") || row.kind === "failed")
			)
				break;
			if (row.kind === "user" && (row.entry.kind === "pi.user" || inputAuthor(row.entry)?.kind === "person")) {
				progress.add(row.key);
				if (i < start) break;
			}
			if (i < start && row.kind === "answer" && row.final) break;
		}
	}
	const committed = hidden.size ? visibleRows(rows, hidden, cache) : rows;
	cache.sweep();
	return {
		committed,
		summaries,
		following,
		progress: progress.size ? progress : undefined,
		active: open.size > 0,
	};
}

/** An invisible report or moved link shouldn't split one line of work into several.
 * Keep the first key for a growing run and the last row's completion state. */
function visibleRows(rows: readonly Row[], hidden: ReadonlySet<Row>, cache: RowCache<Row>): Row[] {
	const visible: Row[] = [];
	for (let i = 0; i < rows.length; i++) {
		const first = rows[i]!;
		if (hidden.has(first)) continue;
		if (first.kind !== "activity") {
			visible.push(first);
			continue;
		}
		const group = [first];
		while (i + 1 < rows.length && hidden.has(rows[i + 1]!)) {
			i++;
			const next = rows[i + 1];
			if (next?.kind === "activity") {
				group.push(next);
				i++;
			}
		}
		visible.push(
			group.length === 1
				? first
				: cache.row(first.key, group, () => ({
						...group.at(-1)!,
						key: first.key,
						steps: group.flatMap((row) => row.steps),
					})),
		);
	}
	return visible;
}

export type ParentWork = {
	entry: EntryRecord;
	activity: Extract<AnyRow, { kind: "activity" }> | undefined;
	elapsed: number | undefined;
};

export type PresentedRow = AnyRow & { work?: ParentWork; progress?: true };

/** Apply presentation only at the list boundary. The steps panel and deep links keep the original rows. */
export function presentedRows(
	rows: readonly AnyRow[],
	side: boolean,
	compact: boolean,
	active: boolean,
	progress: ReadonlySet<string> | undefined,
	cache: RowCache<PresentedRow>,
): readonly PresentedRow[] {
	const result: PresentedRow[] = [];
	for (let index = 0; index < rows.length; index++) {
		const row = rows[index]!;
		if (side && row.kind === "user") {
			const author = inputAuthor(row.entry);
			if (author?.kind === "conversation" && (author.parent ?? author.main)) {
				const next = rows[index + 1];
				const activity = next?.kind === "activity" && next.state === "settled" ? next : undefined;
				const after = activity ? rows[index + 2] : next;
				// Only combine work with a known end. Live work and interrupted steps stay visible.
				const start = entryTime(row.entry);
				const response = after?.kind === "answer" && after.final ? after.entry.model?.[0] : undefined;
				// A model timestamps its answer at request start. Include generation time when recorded.
				const end =
					response?.role === "assistant" && response.stopReason === "stop"
						? response.timestamp + (response.durationMs ?? 0)
						: 0;
				const elapsed = start > 0 && Number.isFinite(end) && end >= start ? end - start : undefined;
				const grouped = elapsed !== undefined && compact ? activity : undefined;
				if (grouped) index++;
				result.push(
					cache.row(row.key, [row, elapsed, grouped], () => ({
						...row,
						work: { entry: row.entry, elapsed, activity: grouped },
					})),
				);
				continue;
			}
		}
		const highlight =
			row.kind === "activity" || row.kind === "working"
				? compact && row.state === "going"
				: row.kind === "streaming"
					? active
					: progress?.has(row.key);
		result.push(highlight ? cache.row(row.key, [row], () => ({ ...row, progress: true })) : row);
	}
	cache.sweep();
	return result;
}
