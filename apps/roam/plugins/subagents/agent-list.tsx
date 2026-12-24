// The popover groups the session's visible subagents by status. Reading the list stays on the server.
// Only an explicit Stop or opening a conversation needs the session worker.

import { Button, Collapsible, IconButton, type IconButtonProps, Tooltip } from "@earendil-works/elanor-react";
import { matchesWords, type SessionId } from "@earendil-works/pi-roam/v1";
import type { ConversationKey, ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import type { ProviderRows } from "@earendil-works/pi-roam/v1/providers";
import { AgentConversation, type ConversationInfo, type SubagentRow } from "@earendil-works/pi-roam/v1/sessions";
import {
	ArchiveIcon,
	CallSplitIcon,
	ChevronRightIcon,
	ErrorLine,
	NotAvailable,
	SearchField,
	StopCircleIcon,
	UnarchiveIcon,
	useAction,
	useHost,
	useMessages,
} from "@earendil-works/pi-roam/v1/web";
import { useSessionModels } from "@earendil-works/pi-roam/v1/web/providers";
import { type SessionAgent, TimeAgo, useSessionAgent } from "@earendil-works/pi-roam/v1/web/sessions";
import {
	cloneElement,
	memo,
	type ReactElement,
	type ReactNode,
	useId,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { AgentMark, stateOf } from "./agent-mark.tsx";
import { type Branch, branches, byWork, type Group, groupOf } from "./agents.ts";
import { Elapsed } from "./elapsed.tsx";
import { messages } from "./messages.ts";
import styles from "./subagents.module.css";

/**
 * How many subagents the list shows before it offers a name filter: about the rows that fit without scrolling in the
 * popover above a laptop's composer, and a phone's first screen of it; past them a name is quicker to type than to
 * find.
 */
const FILTER_FROM = 8;

/** The groups in the order the list shows them: what needs the reader first. */
const GROUPS: readonly Group[] = ["failed", "running", "done"];

/** A subagent's model in words where it differs from the main conversation's, else nothing (`Listed`). */
type ModelWords = (choice: ModelChoice | null) => string | undefined;

/** What the list reads of A: its subagents, its conversations (the main one's row) and which one is main. */
const LIST_READ = ["subagents", "conversations", "main"] as const;

/** Opens a subagent from the list: in its tab. */
type Open = (conversation: ConversationKey) => void;

/**
 * The list: the subagents by group, the archived ones' fold; a row's press opens its subagent (`onOpen`). A's refusal
 * or failure says why.
 */
export function AgentList({
	session,
	onOpen,
	visible,
}: {
	readonly session: SessionId;
	readonly onOpen: Open;
	visible?: readonly SubagentRow[];
}) {
	const hold = useSessionAgent(session, LIST_READ);
	switch (hold.kind) {
		case "loading":
			return null;
		case "unavailable":
			return <NotAvailable />;
		case "failed":
			return <ErrorLine text={hold.error} />;
		case "ready":
			return <Listed visible={visible} held={hold.held} onOpen={onOpen} session={session} />;
	}
}

/** The list over A as it reads it (see `AgentList`). */
function Listed({
	visible,
	session,
	held,
	onOpen,
}: {
	readonly session: SessionId;
	readonly held: SessionAgent<typeof LIST_READ>;
	visible: readonly SubagentRow[] | undefined;
	readonly onOpen: Open;
}) {
	const { t } = useMessages(messages);
	const action = useAction(held);
	const { run } = action;
	// Archive's snapshot: one object while the grant stays.
	const archiver = held.can.archive;
	// Archives or restores a subagent, refusals on the list's error line; none without the reader's Archive. One
	// function while Archive and the action stay, so the memo rows don't render for a list change not theirs.
	const archive = useMemo(
		() =>
			archiver &&
			((conversation: ConversationKey, archived: boolean) =>
				void run((ctx) => archiver.archiveAgent({ conversation, archived }, ctx))),
		[archiver, run],
	);
	const host = useHost();
	const stop = useMemo(
		() =>
			held.can.stop &&
			((conversation: ConversationKey) =>
				void run(async (ctx) => {
					const feed = await host.get(AgentConversation, { session, conversation }, ctx);
					try {
						if (!feed.abort) throw new Error(t("unavailable"));
						await feed.abort(ctx);
					} finally {
						feed.release();
					}
				})),
		[held.can.stop, host, run, session, t],
	);
	const { subagents, conversations, main } = held.data;
	const ordered = useMemo(() => {
		if (!visible || visible === subagents.rows) return byWork(subagents.rows);
		const ids = new Set(visible.map((row) => row.conversation));
		return byWork(subagents.rows.filter((row) => ids.has(row.conversation)));
	}, [subagents, visible]);
	const mainRow = useMemo(() => conversations.rows.find((row) => row.conversation === main), [conversations, main]);
	const [query, setQuery] = useState("");
	// Status changes move entire branches between groups. Keep their disclosures by identity
	// here so a completion or a name search never loses the reader's place.
	const [expanded, setExpanded] = useState<ReadonlySet<ConversationKey>>(() => new Set());
	const disclosure = {
		expanded,
		filtering: query !== "",
		toggle(key: ConversationKey) {
			setExpanded((before) => {
				const next = new Set(before);
				if (next.has(key)) next.delete(key);
				else next.add(key);
				return next;
			});
		},
	};
	const { groups, done, roots } = useMemo(
		() => branches(query === "" ? ordered : ordered.filter(({ name }) => matchesWords(name, query))),
		[ordered, query],
	);
	// Every done one, in one call out whose pending state holds the controls until the last is in; not while a name is
	// typed, as it would archive only those shown.
	const archiveDone = useMemo(
		() =>
			archiver === undefined || done.length < 2 || query !== ""
				? undefined
				: () =>
						void run(async (ctx) => {
							for (const row of done)
								await archiver.archiveAgent({ conversation: row.conversation, archived: true }, ctx);
						}),
		[archiver, run, done, query],
	);
	const modelWords = useModelWords(session, mainRow?.model ?? null);
	const element = useRef<HTMLDivElement>(null);
	// A row archived takes its focused button with it: the focus stays in the list, so Escape still closes it.
	// biome-ignore lint/correctness/useExhaustiveDependencies: runs at each change of the rows, which take the focus away.
	useLayoutEffect(() => {
		const list = element.current;
		if (list !== null && (document.activeElement === document.body || document.activeElement === null)) list.focus();
	}, [subagents]);
	return (
		<div className={styles.list} ref={element} tabIndex={-1}>
			{/* Shown while a name is typed too: a filter that filters is never hidden. */}
			{ordered.length > FILTER_FROM || query !== "" ? (
				<SearchField
					data={{ "data-subagents-filter": "" }}
					onChange={setQuery}
					placeholder={t("filter")}
					value={query}
				/>
			) : null}
			<div className={styles.groups} data-subagents-rows="">
				{GROUPS.map((group) => (
					<GroupRows
						action={
							group === "done" && archiveDone !== undefined ? (
								<Button
									data-subagents-archive-done=""
									density="compact"
									hierarchy="tertiary"
									onClick={archiveDone}
									pending={action.pending}
								>
									{t("archiveDone")}
								</Button>
							) : null
						}
						count={group === "done" ? done.length : groups[group].length}
						filtering={query !== ""}
						single={roots.length === 1 && !archiveDone}
						group={group}
						key={group}
					>
						{groups[group].map((branch) => (
							<AgentBranch
								branch={branch}
								disclosure={disclosure}
								stop={stop}
								archive={archive}
								key={branch.row.conversation}
								modelWords={modelWords}
								onOpen={onOpen}
								pending={action.pending}
							/>
						))}
					</GroupRows>
				))}
				<Collapsible.Root className={styles.archivedFold}>
					<Collapsible.Trigger className={styles.fold} data-subagents-archived-fold="">
						{/* The word first, on the list's line as every section's; the chevron after it. */}
						{t("archived")}
						<ChevronRightIcon className={styles.chevron} />
					</Collapsible.Trigger>
					{/* Its content mounts only while open. */}
					<Collapsible.Panel>
						<ArchivedRows
							archive={archive}
							modelWords={modelWords}
							onOpen={onOpen}
							pending={action.pending}
							session={session}
						/>
					</Collapsible.Panel>
				</Collapsible.Root>
			</div>
			<ErrorLine text={action.error} />
		</div>
	);
}

/**
 * A model's words for a row where it differs from `main` (the main conversation's): there it says something. One
 * function while the main model and the session's model names stay, so the memo rows render not at the main one's
 * reports.
 */
function useModelWords(session: SessionId, main: ModelChoice | null): ModelWords {
	// The model names: none while the models load, are refused or fail (a row then shows the model's id).
	const offered = useSessionModels(session, "own");
	const models = offered.kind === "ready" ? offered.rows : undefined;
	const provider = main?.provider;
	const model = main?.model;
	return useMemo(
		() => (choice) =>
			choice === null || (choice.provider === provider && choice.model === model)
				? undefined
				: modelName(choice, models),
		[provider, model, models],
	);
}

/** The heading of each group (see `Group`). */
const GROUP_TITLES = { failed: "groupFailed", running: "groupRunning", done: "groupDone" } as const;

/** A search reveals all matches without changing the reader's folds when the search clears. */
function GroupRows({
	group,
	count,
	single,
	filtering,
	action,
	children,
}: {
	readonly group: Group;
	readonly count: number;
	readonly single: boolean;
	readonly filtering: boolean;
	readonly action: ReactNode;
	readonly children: ReactNode;
}) {
	const { t } = useMessages(messages);
	const id = useId();
	const [folded, setFolded] = useState(false);
	if (!count) return null;
	const expanded = single || filtering || !folded;
	const title = t(GROUP_TITLES[group]);
	return (
		<section aria-label={title} className={styles.group} data-subagents-group={group}>
			{single ? null : (
				<div className={styles.groupHead}>
					<button
						type="button"
						className={styles.disclosure}
						aria-controls={id}
						aria-expanded={expanded}
						disabled={filtering}
						onClick={() => setFolded(!folded)}
					>
						<ChevronRightIcon aria-hidden className={styles.chevron} />
						{title} <span>{t("allCount", count)}</span>
					</button>
					{expanded ? action : null}
				</div>
			)}
			<ul className={styles.rows} id={id} hidden={!expanded}>
				{children}
			</ul>
		</section>
	);
}

/** Archives (`archived`) or restores a subagent: the list's, with the reader's Archive. */
type Archive = (conversation: ConversationKey, archived: boolean) => void;

type RowActions = {
	readonly modelWords: ModelWords;
	readonly onOpen: Open;
	readonly archive: Archive | undefined;
	readonly stop: ((conversation: ConversationKey) => void) | undefined;
	readonly pending: boolean;
};

type Disclosure = {
	expanded: ReadonlySet<ConversationKey>;
	filtering: boolean;
	toggle(key: ConversationKey): void;
};

function AgentBranch({ branch, disclosure, ...actions }: RowActions & { branch: Branch; disclosure: Disclosure }) {
	const { row, children } = branch;
	const { filtering } = disclosure;
	const id = useId();
	const { t } = useMessages(messages);
	const expanded = filtering || disclosure.expanded.has(row.conversation);
	const count = t("childCount", children.length);
	return (
		<li>
			<div className={styles.row} data-subagents-row={row.name} data-subagents-state={row.run.kind}>
				<AgentRow key={row.conversation} row={row} {...actions}>
					{children.length ? (
						<button
							type="button"
							className={styles.disclosure}
							data-subagents-children={row.name}
							aria-label={t("summaryLabel", row.name, [count])}
							title={count}
							aria-controls={id}
							aria-expanded={expanded}
							disabled={filtering}
							onClick={() => disclosure.toggle(row.conversation)}
						>
							{branch.group !== groupOf(row) ? <AgentMark state={branch.group} /> : null}
							<span className={styles.childCount}>{count}</span>
							<span className={styles.shortCount}>{t("allCount", children.length)}</span>
							<ChevronRightIcon aria-hidden className={styles.chevron} />
						</button>
					) : null}
				</AgentRow>
			</div>
			{children.length ? (
				<ul id={id} hidden={!expanded} className={styles.rows} data-subagents-branch={row.name}>
					{expanded &&
						children.map((child) => (
							<AgentBranch key={child.row.conversation} branch={child} disclosure={disclosure} {...actions} />
						))}
				</ul>
			) : null}
		</li>
	);
}

/** Only a changed report or action updates a row. */
const AgentRow = memo(function AgentRow({
	children,
	stop,
	row,
	modelWords,
	onOpen,
	archive,
	pending,
}: RowActions & { readonly row: SubagentRow; readonly children: ReactNode }) {
	const { t } = useMessages(messages);
	const { run, name } = row;
	const stoppable = run.kind === "busy" && stop !== undefined;
	const model = modelWords(row.model);
	return (
		<>
			<button className={styles.open} onClick={() => onOpen(row.conversation)} type="button" title={name}>
				<span className={styles.name}>
					<AgentMark state={stateOf(row)} />
					<span className={styles.cut}>{name}</span>
					{row.forked ? (
						<CallSplitIcon aria-label={t("forked")} className={styles.forked}>
							<title>{t("forked")}</title>
						</CallSplitIcon>
					) : null}
					{model === undefined ? null : <span className={styles.model}>{model}</span>}
				</span>
				<RowTime row={row} />
				{/* A failure's reason is the one state worth a line: the group says the rest. */}
				{run.kind === "failed" ? (
					<span className={styles.what} title={row.location?.folder}>
						<span className={styles.failed}>{run.reason}</span>
					</span>
				) : null}
			</button>
			{children}
			{stoppable ? (
				<span className={styles.stopAction}>
					<RowAction
						button={
							<IconButton
								data-subagents-stop={name}
								disabled={pending}
								focusableWhenDisabled
								onClick={() => stop(row.conversation)}
							/>
						}
						label={t("stopOne", name)}
					>
						<StopCircleIcon />
					</RowAction>
				</span>
			) : null}
			{archive === undefined ? null : (
				<span className={styles.rowActions}>
					<RowAction
						button={
							<IconButton
								data-subagents-archive={name}
								disabled={pending}
								focusableWhenDisabled
								onClick={() => archive(row.conversation, true)}
							/>
						}
						label={t("archiveOne", name)}
					>
						<ArchiveIcon />
					</RowAction>
				</span>
			)}
		</>
	);
});

/**
 * One of a row's icon actions: Elanor's tertiary icon button (`button`, its press and hooks), named by `label`, which
 * its tooltip shows too, so a pointer tells it from the row's own press.
 */
function RowAction({
	label,
	button,
	children,
}: {
	readonly label: string;
	readonly button: ReactElement<IconButtonProps>;
	readonly children: ReactNode;
}) {
	return (
		<Tooltip.Root>
			<Tooltip.Trigger render={cloneElement(button, { "aria-label": label, hierarchy: "tertiary" })}>
				{children}
			</Tooltip.Trigger>
			<Tooltip.Portal>
				<Tooltip.Positioner>
					<Tooltip.Popup>{label}</Tooltip.Popup>
				</Tooltip.Positioner>
			</Tooltip.Portal>
		</Tooltip.Root>
	);
}

/** Elapsed time while busy, no time before the first report, last activity otherwise. */
function RowTime({ row }: { readonly row: ConversationInfo }) {
	const { run } = row;
	if (groupOf(row) !== "running") return <TimeAgo at={row.lastActivityAt} className={styles.when} />;
	return (
		<span className={styles.when}>
			{run.kind === "busy" && run.work !== undefined ? <Elapsed from={run.work.startedAt} /> : null}
		</span>
	);
}

/** What the fold reads of A: the archived subagents. */
const ARCHIVED = ["archivedSubagents"] as const;

/**
 * The archived subagents (A's `archivedSubagents`), each opening and with Restore; a list that can't be read says why.
 */
function ArchivedRows({
	session,
	modelWords,
	onOpen,
	archive,
	pending,
}: {
	readonly session: SessionId;
	readonly modelWords: ModelWords;
	readonly onOpen: (conversation: ConversationKey) => void;
	readonly archive: Archive | undefined;
	readonly pending: boolean;
}) {
	const { t } = useMessages(messages);
	const hold = useSessionAgent(session, ARCHIVED);
	switch (hold.kind) {
		case "loading":
			return null;
		case "unavailable":
			return <p className={styles.empty}>{hold.why ?? t("unavailable")}</p>;
		case "failed":
			return <ErrorLine text={hold.error} />;
	}
	const archived = hold.held.data.archivedSubagents;
	if (archived.rows.length === 0) return <p className={styles.empty}>{t("noArchived")}</p>;
	return (
		<ul className={styles.rows} data-subagents-archived="">
			{archived.rows.map((row) => (
				<ArchivedRow
					archive={archive}
					key={row.conversation}
					modelWords={modelWords}
					onOpen={onOpen}
					pending={pending}
					row={row}
				/>
			))}
		</ul>
	);
}

/** One archived subagent: its press opens it, Restore with the reader's Archive. A memo row, as `AgentRow`. */
const ArchivedRow = memo(function ArchivedRow({
	row,
	modelWords,
	onOpen,
	archive,
	pending,
}: {
	readonly row: SubagentRow;
	readonly modelWords: ModelWords;
	readonly onOpen: (conversation: ConversationKey) => void;
	readonly archive: Archive | undefined;
	readonly pending: boolean;
}) {
	const { t } = useMessages(messages);
	const { name } = row;
	const model = modelWords(row.model);
	return (
		<li className={styles.row} data-subagents-row={name}>
			<button className={styles.open} onClick={() => onOpen(row.conversation)} type="button" title={name}>
				<span className={styles.name}>
					<span className={styles.cut}>{name}</span>
					{model === undefined ? null : <span className={styles.model}>{model}</span>}
				</span>
				<TimeAgo at={row.lastActivityAt} className={styles.when} />
			</button>
			{archive === undefined ? null : (
				<span className={styles.rowActions}>
					<RowAction
						button={
							<IconButton
								data-subagents-restore={name}
								disabled={pending}
								focusableWhenDisabled
								onClick={() => archive(row.conversation, false)}
							/>
						}
						label={t("restoreOne", name)}
					>
						<UnarchiveIcon />
					</RowAction>
				</span>
			)}
		</li>
	);
});

/**
 * A model's name as the session's providers list it, else its id (a model no provider here offers): short, as a row
 * shows it.
 */
function modelName(choice: ModelChoice, models: readonly ProviderRows[] | undefined): string {
	const offered = models
		?.find((row) => row.provider === choice.provider)
		?.models.find((m) => m.model === choice.model);
	return offered?.name ?? choice.model;
}
