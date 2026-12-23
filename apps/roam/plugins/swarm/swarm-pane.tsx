// The session side pane for a swarm, including its searchable board and local playback.

import type { Context, SessionId } from "@earendil-works/pi-roam/v1";
import { SearchIcon, useAction, useHeld, useMessages, usePageSlot } from "@earendil-works/pi-roam/v1/web";
import { useSessionAgent } from "@earendil-works/pi-roam/v1/web/sessions";
import type { RosterProps } from "@earendil-works/pi-roam/v1/web/subagents";
import {
	type EntryRendererProps,
	type SidePartProps,
	useOpenConversation,
	useSessionSide,
} from "@earendil-works/pi-roam/v1/web/transcript";
import { useEffect, useEffectEvent, useRef, useState } from "react";
import { Bee, honey } from "./bee.tsx";
import { OverviewDefaults, SwarmOpened, SwarmPane, SwarmSeen } from "./contract.web.ts";
import { messages } from "./labels.ts";
import css from "./swarm.module.css";
import {
	archived,
	type Board,
	canMessage,
	channelNames,
	displayState,
	type LinkData,
	type Member,
	type Post,
	runStatus,
	SwarmSession,
	subscriptions,
	type Workspace,
} from "./swarm.ts";

const en = {
	outcome: "Outcome",
	risk: "Risk",
	decision: "Decision needed",
	saveDefault: "Save as default on this device",
	restore: "Reset default",
	historyOnly: "Archived",
	clone: "Independent clone",
	launch: "Open the Swarm UI",
	inProgress: "Swarm is running",
	wrappingUp: "Waiting for the final summary",
	running: "Running",
	thinking: "Thinking",
	compacting: "Compacting context",
	active: "Active",
	standby: "Standing by",
	moving: "Moving",
	now: "Now",
	remaining: "threads open",
	thread: "thread open",
	from: "From anyone",
	to: "To anyone",
	auto: "Follow",
	filters: "Filters",
	more: "Show more",
	less: "Show less",
	find: "Search members",
	fit: "Fit",
	zoomIn: "Zoom in",
	zoomOut: "Zoom out",
	sent: "Message just sent",
	waitingOn: "Waiting on",
	of: "of",
	history: "Swarm history",
	worktrees: "Git worktrees",
	preparing: "Preparing",
	ready: "Isolated",
	merged: "Integrated",
	removed: "Cleaned",
	inspect: "Inspect",
	cleanup: "Clean up",
	merge: "Merge",
	baseOnly: "Started at HEAD without local changes",
	retained: "Retained",
	unchanged: "No file changes",
	overview: "Overview",
	board: "Board",
	members: "Members",
	graph: "Graph",
	live: "Live",
	paused: "Paused",
	pausing: "Pausing",
	finished: "Finished",
	working: "Working",
	done: "Done",
	waiting: "Waiting",
	blocked: "Blocked",
	failed: "Failed",
	stopped: "Stopped",
	goal: "Goal",
	tasks: "Tasks",
	tasksDone: "tasks done",
	threads: "Threads",
	search: "Search",
	noMatches: "No matches",
	hive: "Hive",
	mentions: "Mentions",
	follow: "Live",
	replay: "Replay",
	pace: "Even pacing",
	original: "Original timing",
	speed: "Speed",
	previous: "Previous post",
	next: "Next post",
	start: "Jump to start",
	all: "All",
	new: "New",
	alert: "No update for 3 min",
	pause: "Pause",
	resume: "Resume",
	placeholder: "Message the coordinator or @member",
	send: "Send",
	empty: "Start a team with /swarm in the conversation.",
	error: "Board unavailable",
	loading: "Loading…",
	coordinator: "Coordinator",
	open: "Open conversation",
	team: "The team",
	messages: "posts",
	latest: "Latest activity",
	resumed: "Resumed",
};
const zh: typeof en = {
	outcome: "结果",
	risk: "风险",
	decision: "待决定",
	saveDefault: "存为本机默认布局",
	restore: "恢复默认布局",
	historyOnly: "已归档",
	clone: "独立克隆",
	launch: "打开 Swarm 面板",
	inProgress: "Swarm 正在运行",
	wrappingUp: "等待最终总结",
	running: "运行中",
	thinking: "思考中",
	compacting: "正在压缩上下文",
	active: "活跃",
	standby: "待命",
	moving: "进行中",
	now: "当前",
	remaining: "个任务组未完成",
	thread: "个任务组未完成",
	from: "所有发送人",
	to: "所有接收人",
	auto: "跟随",
	filters: "筛选",
	more: "展开",
	less: "收起",
	find: "搜索成员",
	fit: "适应窗口",
	zoomIn: "放大",
	zoomOut: "缩小",
	sent: "最近发送",
	waitingOn: "等待依赖",
	of: "/",
	history: "协作历史",
	worktrees: "Git 工作树",
	preparing: "准备中",
	ready: "独立开发",
	merged: "已合入",
	removed: "已清理",
	inspect: "检查",
	cleanup: "清理",
	merge: "合并",
	baseOnly: "基于 HEAD 创建，未复制本地改动",
	retained: "已保留",
	unchanged: "无文件变化",
	overview: "概览",
	board: "消息板",
	members: "成员",
	graph: "关系图",
	live: "进行中",
	paused: "已暂停",
	pausing: "暂停中",
	finished: "已结束",
	working: "执行中",
	done: "已完成",
	waiting: "等待中",
	blocked: "受阻",
	failed: "失败",
	stopped: "已停止",
	goal: "目标",
	tasks: "任务",
	tasksDone: "项任务已完成",
	threads: "任务组",
	search: "搜索",
	noMatches: "无匹配结果",
	hive: "蜂巢",
	mentions: "提及",
	follow: "实时",
	replay: "回放",
	pace: "匀速",
	original: "原始节奏",
	speed: "倍速",
	previous: "上一条",
	next: "下一条",
	start: "回到开头",
	all: "全部",
	new: "新消息",
	alert: "已 3 分钟未更新",
	pause: "暂停",
	resume: "恢复",
	placeholder: "发给协调者，或 @成员",
	send: "发送",
	empty: "在对话中输入 /swarm 启动协作。",
	error: "无法读取协作看板",
	loading: "加载中…",
	coordinator: "协调者",
	open: "打开对话",
	team: "团队",
	messages: "条消息",
	latest: "最新动态",
	resumed: "已恢复",
};
function useWords() {
	return useMessages(messages).locale?.startsWith("zh") ? zh : en;
}
const tabs = ["overview", "board", "members", "graph"] as const;
type Tab = (typeof tabs)[number];
const read = ["board"] as const;
const roster = ["main", "conversations"] as const;

// A name is only a cheap hint. Never hide a regular subagent or open a board solely because of its name.
export function SwarmRoster({ session, rows, open, BuiltIn }: RosterProps) {
	const candidate = rows.some((row) => /^swarm-\d+-/.test(row.name));
	const hold = useHeld(SwarmSession, candidate ? { session } : undefined, read);
	const board = hold.kind === "ready" ? hold.held.data.board : undefined;
	const active = board?.current;
	const ids = new Set(active?.members.map((m) => m.conversation));
	const history = new Set(board?.history.flatMap((run) => run.members ?? []));
	const ordinary = active ? rows.filter((row) => !ids.has(row.conversation) && !history.has(row.conversation)) : rows;
	const id = active && rows.some((row) => ids.has(row.conversation)) ? active.id : 0;
	const side = useSessionSide();
	const [opened, setOpened] = usePageSlot(SwarmOpened, session);
	useEffect(() => {
		if (!side || !id || id <= opened) return;
		setOpened(id);
		if (window.matchMedia("(min-width: 960px)").matches) side.open(SwarmPane);
	}, [id, opened, setOpened, side]);
	if (candidate && hold.kind === "loading") return null;
	return ordinary.length ? <BuiltIn rows={ordinary} session={session} open={open} /> : null;
}
export function Puzzle() {
	return (
		<svg
			data-tab-shape="pill"
			aria-hidden="true"
			viewBox="0 0 24 24"
			width="16"
			height="16"
			fill="none"
			stroke="currentColor"
			strokeWidth="1.7"
			strokeLinejoin="round"
		>
			<path d="M4 5h4a3 3 0 0 1 6 0h4a1 1 0 0 1 1 1v4a3 3 0 0 1 0 6v4a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-4a3 3 0 0 0 0-6V6a1 1 0 0 1 1-1Z" />
		</svg>
	);
}
function RunStatus({ session, id }: { session: SessionId; id: number }) {
	const hold = useHeld(SwarmSession, { session }, read);
	const w = useWords();
	const b = hold.kind === "ready" ? hold.held.data.board.current : undefined;
	if (!b || b.id !== id || b.phase === "finished") return null;
	const status = runStatus(b);
	const moving = status === "inProgress" || status === "wrappingUp";
	return (
		<output className={css.runStatus} data-swarm-status={b.phase} data-animated={moving || undefined}>
			<Bee size={21} flying={moving} sleeping={!moving} />
			<span>{w[status]}</span>
		</output>
	);
}

export function SwarmEntry({ entry, session }: EntryRendererProps<LinkData>) {
	const side = useSessionSide();
	const w = useWords();
	const brief = entry.data.brief;
	const plan = brief && (
		<div className={css.brief} data-swarm-brief={entry.data.id}>
			{brief.goal}
			<ol>
				{brief.assignments.map(({ name, title }) => (
					<li key={name}>
						<code>{name}</code> {title}
					</li>
				))}
			</ol>
		</div>
	);
	if (!side) return plan ?? null;
	return (
		<>
			{plan}
			<button
				type="button"
				data-swarm-open={entry.data.id}
				className={css.shortcut}
				onClick={() => side.open(SwarmPane, entry.data.id)}
			>
				<Puzzle />
				{w.launch}
			</button>
			{entry.data.pending && <RunStatus session={session} id={entry.data.id} />}
		</>
	);
}
export function SwarmPaneView({ session, route }: SidePartProps<number | undefined>) {
	const hold = useHeld(SwarmSession, { session }, read);
	const held = hold.kind === "ready" ? hold.held : undefined;
	const { overlap } = useAction(held);
	const words = useWords();
	const current = held?.data.board.current;
	const [archive, show] = useState<{ session: SessionId; run: Board }>();
	const wanted = route.value;
	const history = wanted !== undefined && current && wanted !== current.id;
	const b = history ? (archive?.session === session && archive.run.id === wanted ? archive.run : undefined) : current;
	const loadArchive = useEffectEvent(async (source: SessionId, id: number, signal: AbortSignal) => {
		const access = held?.can.read;
		if (!access) return;
		const result = await overlap(async (ctx) => {
			const previous = await access.history({ id }, ctx);
			if (!signal.aborted) show({ session: source, run: previous });
			return null;
		});
		if (!signal.aborted && result.kind === "failed") setError(result.error);
	});
	useEffect(() => {
		if (!history || !wanted) return;
		const controller = new AbortController();
		setError("");
		void loadArchive(session, wanted, controller.signal);
		return () => controller.abort();
	}, [history, wanted, session]);
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	async function run(fn: (ctx: Context) => Promise<null>) {
		setBusy(true);
		setError("");
		try {
			const result = await overlap(fn);
			if (result.kind === "failed") {
				setError(result.error);
				return false;
			}
			return true;
		} finally {
			setBusy(false);
		}
	}
	if (history && !b)
		return (
			<div className={css.empty}>
				{error || words.loading}
				<button type="button" onClick={() => route.go(undefined)}>
					{words.latest}
				</button>
			</div>
		);
	if (!b || !held || !current)
		return (
			<div className={css.empty}>
				<Bee />
				{held ? words.empty : hold.kind === "loading" ? words.loading : words.error}
			</div>
		);
	const { send, stop, configure } = held.can;
	const id = b.id;
	return (
		<div className={css.root} data-fill-pane="" data-swarm={b.phase}>
			<header>
				<div className={css.line}>
					{held.data.board.history.length > 0 ? (
						<select
							className={css.history}
							title={b.title}
							value={id}
							aria-label={words.history}
							disabled={busy}
							onChange={(e) =>
								route.go(Number(e.target.value) === current.id ? undefined : Number(e.target.value))
							}
						>
							<option value={current.id}>{current.title}</option>
							{held.data.board.history.toReversed().map((run) => (
								<option key={run.id} value={run.id}>
									{run.title}
								</option>
							))}
						</select>
					) : (
						<strong title={b.title} className={b.title === b.goal ? css.fullGoal : undefined}>
							{b.title}
						</strong>
					)}
					{b.phase === "live" && stop ? (
						<button
							type="button"
							className={css.state}
							data-state={b.phase}
							title={words.pause}
							aria-label={words.pause}
							disabled={busy}
							onClick={() => run((ctx) => stop.pause({ id }, ctx))}
						>
							{words.live}
						</button>
					) : b.phase === "paused" && send ? (
						<button
							type="button"
							className={css.state}
							data-state={b.phase}
							title={words.resume}
							aria-label={words.resume}
							disabled={busy}
							onClick={() => run((ctx) => send.resume({ id }, ctx))}
						>
							{words.paused}
						</button>
					) : (
						<output className={css.state} data-state={b.phase}>
							{words[b.phase]}
						</output>
					)}
				</div>
			</header>
			{error && (
				<div className={css.error} role="alert">
					{error}
				</div>
			)}
			<Views
				key={`${session}:${id}`}
				b={b}
				session={session}
				busy={busy}
				control={
					configure && b.phase !== "finished" && !busy
						? (tree, action) =>
								run((ctx) =>
									configure.worktree(
										{
											id,
											name: tree.name,
											action,
											...(action === "merge" && tree.head ? { head: tree.head } : {}),
										},
										ctx,
									),
								)
						: undefined
				}
				send={
					send && b.phase === "live"
						? (text, channel) => run((ctx) => send.post({ id, text, channel }, ctx))
						: undefined
				}
			/>
		</div>
	);
}

type WorktreeControl = ((tree: Workspace, action: "inspect" | "merge" | "cleanup") => Promise<boolean>) | undefined;
function WorktreeCard({ b, tree, control }: { b: Board; tree: Workspace; control: WorktreeControl }) {
	const w = useWords();
	const target = tree.target.replace(/^refs\/heads\//, "");
	const member = b.members.find((m) => m.name === tree.name);
	const disabled = member?.state === "working" || b.phase === "pausing";
	const canClean = member?.state !== "waiting" && member?.state !== "blocked";
	const canMerge = tree.head && tree.state === "ready" && (member?.state === "done" || member?.state === "stopped");
	return (
		<details className={css.tree} data-worktree={tree.state}>
			<summary title={tree.branch}>
				<span>
					{tree.kind === "clone" && `${w.clone} · `}
					{tree.branch.slice(0, -28)} → {target}
				</span>
				<small>{tree.error ? w.retained : w[tree.state]}</small>
			</summary>
			<div>
				<details>
					<summary>{w.worktrees}</summary>
					<small>{tree.branch}</small>
					<small>{tree.folder}</small>
				</details>
				<small>
					{tree.base.slice(0, 9)}
					{tree.head && tree.head !== tree.base ? ` → ${tree.head.slice(0, 9)}` : ""}
					{tree.dirtyBase ? ` · ${w.baseOnly}` : ""}
				</small>
				{tree.head && <code>{tree.summary || w.unchanged}</code>}
				{tree.error && <div className={css.error}>{tree.error}</div>}
				{control && tree.state !== "removed" && (
					<div className={css.actions}>
						<button
							type="button"
							data-tree-action="inspect"
							disabled={disabled}
							onClick={() => control(tree, "inspect")}
						>
							{w.inspect}
						</button>
						{canMerge && (
							<button
								type="button"
								data-tree-action="merge"
								disabled={disabled}
								onClick={() => control(tree, "merge")}
							>
								{w.merge} → {target}
							</button>
						)}
						{canClean && (tree.state === "merged" || !member || tree.operation === "cleanup") && (
							<button
								type="button"
								data-tree-action="cleanup"
								disabled={disabled}
								onClick={() => control(tree, "cleanup")}
							>
								{w.cleanup}
							</button>
						)}
					</div>
				)}
			</div>
		</details>
	);
}

type ViewsProps = {
	control: WorktreeControl;
	b: Board;
	session: SessionId;
	busy: boolean;
	send: ((text: string, channel: string) => Promise<boolean>) | undefined;
};
function Views({ b, session, send, busy, control }: ViewsProps) {
	const w = useWords();
	const [tab, select] = useState<Tab>("overview");
	const [channel, filter] = useState("");
	const [filters, toggle] = useState(false);
	const [from, setFrom] = useState("");
	const [to, setTo] = useState("");
	const [follow, setFollow] = useState(true);
	const [draft, setDraft] = useState<string>();
	const [seen, mark] = usePageSlot(SwarmSeen, `${session}:${b.id}`);
	const [divider, setDivider] = useState(0);
	const scroll = useRef<HTMLDivElement>(null);
	const pinned = useRef(true);
	const open = useOpenConversation();
	const agent = useSessionAgent(session, roster);
	const data = agent.kind === "ready" ? agent.held.data : undefined;
	function describe(m: Member) {
		const run = data?.conversations.rows.find((r) => r.conversation === m.conversation)?.run;
		const step = b.phase === "live" && m.state === "working" && run?.kind === "busy" ? run.work?.step : undefined;
		if (step) return step.kind === "tools" ? step.names.join(" · ") || w.working : w[step.kind];
		return activity(b, m);
	}
	const main = data?.conversations.rows.find((row) => row.conversation === data.main);
	const channels = channelNames(b);
	const [query, search] = useState("");
	const q = query.trim().toLowerCase();
	const [focused, focus] = useState(0);
	const matches = (...parts: string[]) => !q || parts.join(" ").toLowerCase().includes(q);

	const matchesMember = (m: Member) =>
		matches(`@${m.name}`, m.task, m.role, m.title ?? "", "#main", ...subscriptions(m).map((s) => `#${s.channel}`));
	const authorCounts = new Map<string, number>();
	if (tab === "board" && filters)
		for (const post of b.posts) authorCounts.set(post.agent, (authorCounts.get(post.agent) ?? 0) + 1);
	const unfiltered = !channel && !from && !to && !q;
	const unread = b.posts.length - seen;
	const posts =
		tab !== "board"
			? []
			: b.posts.filter(
					(p) =>
						(!channel || p.channel === channel) &&
						(!from || p.agent === from) &&
						(!to || p.targets.includes(to)) &&
						matches(p.text, `@${p.agent}`, `#${p.seq}`, `#${p.channel}`, ...p.targets.map((t) => `@${t}`)),
				);
	const firstNew = divider > 0 ? posts.find((p) => p.seq > divider)?.seq : undefined;
	function jump(seq: number) {
		if (seq < 1 || seq > b.posts.length) return;
		search("");
		filter("");
		setFrom("");
		setTo("");
		pinned.current = false;
		setFocusedPost(seq);
	}
	function setFocusedPost(seq: number) {
		focus(seq);
		requestAnimationFrame(() =>
			scroll.current?.querySelector(`[data-swarm-seq="${seq}"]`)?.scrollIntoView({ block: "center" }),
		);
	}
	function go(next: Tab, room = "") {
		if (next === "board") {
			setDivider(seen);
			toggle(false);
			setFrom("");
			setTo("");
			filter(room);
		}
		pinned.current = true;
		search("");
		focus(0);
		select(next);
		if (scroll.current) scroll.current.scrollTop = 0;
	}
	useEffect(() => {
		if (tab !== "board" || !scroll.current || !follow || !pinned.current) return;
		const el = scroll.current;
		el.scrollTop = el.scrollHeight;
		if (unfiltered && seen < b.posts.length) mark(b.posts.length);
	}, [tab, unfiltered, follow, b.posts.length, mark, seen]);
	const submit = async () => {
		if (!send || busy || archived(b, channel) || !draft?.trim()) return;
		pinned.current = true;
		if (await send(draft, channel || "main")) setDraft(undefined);
	};
	return (
		<>
			<nav className={css.tabs}>
				{tabs.map((t) => (
					<button key={t} type="button" data-swarm-tab={t} aria-pressed={tab === t} onClick={() => go(t)}>
						{w[t]}
						{t === "board" && <b data-unread={unread > 0}>{b.posts.length}</b>}
						{t === "members" && <b>{b.members.length + 1}</b>}
					</button>
				))}
			</nav>
			{(tab === "board" || tab === "members") && (
				<div className={css.search}>
					<label>
						<SearchIcon />
						<input
							type="search"
							value={query}
							aria-label={tab === "board" ? w.search : w.find}
							placeholder={tab === "board" ? w.search : w.find}
							onChange={(e) => {
								pinned.current = false;
								search(e.target.value);
							}}
						/>
					</label>
					{tab === "board" && (
						<button
							type="button"
							title={w.filters}
							data-filters=""
							aria-expanded={filters}
							aria-pressed={!!(from || to || channel)}
							onClick={() => toggle(!filters)}
						>
							<svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true">
								<path d="M3 5h12M5 9h8m-6 4h4" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
							</svg>
						</button>
					)}
				</div>
			)}
			{tab === "board" && filters && (
				<div className={css.filters}>
					<select aria-label={w.to} value={to} onChange={(e) => setTo(e.target.value)}>
						<option value="">{w.to}</option>
						{[...new Set(b.posts.flatMap((p) => p.targets))].map((n) => (
							<option value={n} key={n}>
								@{n}
							</option>
						))}
					</select>
					<label>
						<input
							type="checkbox"
							checked={follow}
							onChange={(e) => {
								pinned.current = e.target.checked;
								setFollow(e.target.checked);
							}}
						/>
						{w.auto}
					</label>
					<div>
						{channels.length > 1 &&
							["", ...channels].map((c) => (
								<button type="button" key={c} aria-pressed={channel === c} onClick={() => filter(c)}>
									{c ? `#${c}` : w.all}
									{archived(b, c) && ` · ${w.historyOnly}`}
								</button>
							))}
					</div>
					<div>
						<span>{w.from}</span>
						{Array.from(authorCounts, ([n, count]) => (
							<button
								type="button"
								key={n}
								data-author={n}
								aria-pressed={from === n}
								onClick={() => setFrom(from === n ? "" : n)}
							>
								@{n} {count}
							</button>
						))}
					</div>
				</div>
			)}
			<div
				className={css.body}
				data-swarm-view={tab}
				ref={scroll}
				onScroll={(e) => {
					if (tab !== "board") return;
					const el = e.currentTarget;
					pinned.current = el.scrollHeight - el.clientHeight - el.scrollTop < 24;
					if (pinned.current && unfiltered && unread > 0) mark(b.posts.length);
				}}
			>
				{tab === "overview" && (
					<Overview
						jump={(seq) => {
							go("board");
							jump(seq);
						}}
						describe={describe}
						b={b}
						open={open}
					/>
				)}
				{tab === "board" && posts.length === 0 && <p>{w.noMatches}</p>}
				{tab === "board" &&
					posts.map((p) => (
						<div key={p.seq} data-focused={focused === p.seq} data-new={divider > 0 && p.seq > divider}>
							{p.seq === firstNew && <div className={css.divider}>{w.new}</div>}
							<Message p={p} jump={jump} />
						</div>
					))}
				{tab === "members" && (
					<>
						{matches("@coordinator", w.coordinator, b.goal) && (
							<div className={css.lead}>
								<MemberRow b={b} model={main?.model?.model} />
							</div>
						)}
						{[true, false].map((active) => {
							const workers = b.members
								.filter((m) => matchesMember(m) && (m.state === "working" && b.phase === "live") === active)
								.sort((a, c) => c.last - a.last);
							if (!workers.length) return null;
							return (
								<section key={String(active)}>
									<div className={css.label}>
										{active ? w.active : w.standby} {workers.length}
									</div>
									{workers.map((m) => {
										const row = data?.conversations.rows.find((r) => r.conversation === m.conversation);
										const tree = b.worktrees?.find((t) => t.name === m.name);
										return (
											<div key={m.conversation} className={css.person}>
												<MemberRow
													b={b}
													member={m}
													current={describe(m)}
													model={row?.model?.model ?? main?.model?.model}
													open={row ? open : undefined}
												/>
												{tree && <WorktreeCard b={b} tree={tree} control={control} />}
												{send && canMessage(b, m) && row && (
													<button
														type="button"
														title={`${w.send} @${m.name}`}
														data-message-member={m.name}
														className={css.mention}
														onClick={() => {
															setDraft(`@${m.name} `);
															go("board", m.channel);
															requestAnimationFrame(() =>
																scroll.current?.parentElement?.querySelector("textarea")?.focus(),
															);
														}}
													>
														@
													</button>
												)}
											</div>
										);
									})}
								</section>
							);
						})}
						{b.worktrees
							?.filter((t) => !b.members.some((m) => m.name === t.name) && matches(t.name))
							.map((tree) => (
								<WorktreeCard key={tree.branch} b={b} tree={tree} control={control} />
							))}
						{q && !matches("@coordinator", w.coordinator, b.goal) && !b.members.some(matchesMember) && (
							<p>{w.noMatches}</p>
						)}
					</>
				)}
				{tab === "graph" && <Replay b={b} open={open} />}
			</div>
			{tab === "board" && send && draft !== undefined && (
				<footer>
					<textarea
						aria-label={w.placeholder}
						disabled={busy}
						maxLength={12000}
						value={draft}
						placeholder={w.placeholder}
						rows={1}
						onChange={(e) => setDraft(e.target.value)}
						onKeyDown={(e) => {
							if (e.key === "Escape" && !e.nativeEvent.isComposing) {
								setDraft(undefined);
								return;
							}
							if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
								e.preventDefault();
								void submit();
							}
						}}
					/>
					<button disabled={busy || archived(b, channel) || !draft.trim()} type="button" onClick={submit}>
						{w.send}
					</button>
				</footer>
			)}
		</>
	);
}

type Open = ReturnType<typeof useOpenConversation>;
function MemberLine({ m, open, phase }: { m: Member; open: Open; phase: Board["phase"] }) {
	const w = useWords();
	const state = displayState(phase, m.state);
	return (
		<div className={css.line}>
			<button type="button" disabled={!open} title={w.open} onClick={() => open?.(m.conversation)}>
				<Avatar name={m.name} />
				{m.name}
			</button>
			<span className={css.state} data-state={state}>
				{w[state]}
			</span>
		</div>
	);
}
function Avatar({
	name,
	active = false,
	rest = false,
	size = 34,
}: {
	name: string;
	active?: boolean;
	rest?: boolean;
	size?: number;
}) {
	return (
		<span
			className={css.avatar}
			data-queen={name === "coordinator"}
			data-active={active}
			style={{ color: honey(name), width: size, height: size === 49 ? size : Math.round(size * 0.9) }}
		>
			<Bee name={name} size={Math.round(size * 0.82)} flying={active} sleeping={rest} />
		</span>
	);
}
function activity(b: Board, m: Member) {
	const post = b.posts.findLast((p) => p.agent === m.name && p.seq >= m.cursor);
	return post?.text ?? b.posts[m.cursor - 1]?.text ?? m.task;
}
function MemberRow({
	b,
	member: m,
	current,
	model,
	open,
}: {
	b: Board;
	member?: Member;
	current?: string;
	model: string | undefined;
	open?: Open;
}) {
	const w = useWords();
	const name = m?.name ?? "coordinator";
	const post = b.posts.findLast((p) => p.agent === name && p.kind !== "assignment");
	const state = m && displayState(b.phase, m.state);
	const active = state === "working";
	const body = current ?? post?.text ?? b.goal;
	return (
		<button
			type="button"
			className={css.row}
			disabled={!open || !m}
			title={m ? m.task : b.goal}
			onClick={() => m && open?.(m.conversation)}
		>
			<Avatar name={name} size={54} active={active} rest={!!m && !active} />
			<span className={css.column}>
				<span className={css.line}>
					<strong>@{name}</strong>
					<span className={css.role} data-state={state}>
						{!m || !state ? w.coordinator : state === "done" ? m.role : w[state]}
					</span>
					<small className={css.meta}>
						{model}
						{m && subscriptions(m).map((s) => ` · #${s.channel}`)}
						{m?.fork && ` · ↳ @${m.fork}`}
						{post && ` · #${post.seq}`}
					</small>
				</span>
				{active && m && <small className={css.clip}>{m.title ?? m.task}</small>}
				{(!active || !m || body !== (m.title ?? m.task)) && (
					<span className={m ? css.clip : css.excerpt}>{body}</span>
				)}
			</span>
		</button>
	);
}
function Message({ p, jump }: { p: Post; jump?: (seq: number) => void }) {
	const w = useWords();
	const text =
		p.kind === "event" && (p.text === "paused" || p.text === "resumed" || p.text === "finished") ? w[p.text] : p.text;
	const ref = useRef<HTMLDivElement>(null);
	const [long, measure] = useState(false);
	const [expanded, expand] = useState(false);
	useEffect(() => {
		const el = ref.current;
		if (!el) return;
		const observer = new ResizeObserver(() => measure(el.scrollHeight > 111));
		observer.observe(el);
		return () => observer.disconnect();
	}, []);
	return (
		<article className={css.post} data-swarm-seq={p.seq}>
			<Avatar name={p.agent} />
			<div className={css.column}>
				<div className={css.line}>
					<strong>@{p.agent}</strong>
					{p.targets.length > 0 && (
						<span className={css.role} title={p.targets.join(", ")}>
							→ {p.targets.map((n) => `@${n}`).join(" ")}
						</span>
					)}
					<small className={css.meta}>
						#{p.seq} ·{" "}
						{new Date(p.time).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}
					</small>
				</div>
				<div className={css.content} data-fold={long && !expanded}>
					<div ref={ref}>
						{p.kind === "alert" && p.targets.includes("coordinator") ? `${w.alert} · ` : ""}
						{text.split(/(\x60[^\x60\n]+\x60|\*\*[^*\n]+\*\*|#\d+)/g).map((part, i) => {
							if (i % 2 === 0) return part;
							const key = `${p.seq}-${i}`;
							if (part.startsWith("\x60")) return <code key={key}>{part.slice(1, -1)}</code>;
							if (part.startsWith("**")) return <strong key={key}>{part.slice(2, -2)}</strong>;
							const seq = Number(part.slice(1));
							return jump && seq > 0 && seq < p.seq ? (
								<button key={key} type="button" className={css.link} onClick={() => jump(seq)}>
									{part}
								</button>
							) : (
								part
							);
						})}
					</div>
				</div>
				{long && (
					<button type="button" className={css.more} aria-expanded={expanded} onClick={() => expand(!expanded)}>
						{expanded ? w.less : w.more}
					</button>
				)}
			</div>
		</article>
	);
}
function threads(workers: Member[], w: typeof en, phase: Board["phase"] = "live") {
	return Array.from(
		Map.groupBy(workers, (m) => m.channel),
		([room, team]) => {
			const done = team.filter((m) => m.state === "done").length;
			const running = team.find((m) => m.state === "working");
			const state = running?.state ?? team.find((m) => m.state !== "done")?.state ?? "done";
			const title = team.find((m) => m.thread)?.thread ?? (room === "main" ? w.tasks : room.replaceAll("-", " "));
			const description = team.find((m) => m.description)?.description;
			return { room, team, done, running, state: displayState(phase, state), title, description };
		},
	);
}
function TaskLine({ m, b, open, body }: { m: Member; b: Board; open: Open; body: string }) {
	const w = useWords();
	const state = displayState(b.phase, m.state);
	const title = m.title ?? m.task;
	const status = state !== m.state ? w[state] : body.replace(/^\[done\]\s*/i, "").trim();

	return (
		<button
			type="button"
			className={css.assignment}
			disabled={!open}
			title={m.task}
			onClick={() => open?.(m.conversation)}
		>
			{m.state === "done" ? (
				<span className={css.tick}>✓</span>
			) : state === "working" ? (
				<span className={css.spinner} />
			) : (
				<span className={css.state} data-state={state} />
			)}
			<span className={css.column}>
				<strong className={css.excerpt}>{title}</strong>
				<small className={css.clip}>{status && status !== title ? status : w[state]}</small>
			</span>
			<span className={css.pill}>
				<Bee name={m.name} size={22} />
				<span className={css.clip}>{m.name}</span>
			</span>
		</button>
	);
}
function Overview({
	b,
	open,
	describe,
	jump,
}: {
	jump: (seq: number) => void;
	b: Board;
	open: Open;
	describe: (member: Member) => string;
}) {
	const w = useWords();
	const [filter, choose] = useState("");
	const [defaults, save] = usePageSlot(OverviewDefaults);
	const layout = b.layout ?? defaults;
	const highlights = b.highlights;
	const fields = (layout?.fields ?? (["result", "risk", "decision"] as const)).filter((key) => highlights?.[key]);
	if (!b.members.length) {
		const failure = b.posts.findLast((post) => post.kind === "alert");
		return failure ? (
			<p role="alert" className={css.error}>
				{failure.text}
			</p>
		) : (
			<p>{b.phase === "finished" ? w.empty : w.loading}</p>
		);
	}
	const workers = b.members.filter((m) => !filter || m.name === filter);
	const done = workers.filter((m) => m.state === "done").length;
	const paused = b.phase !== "live";
	const running = paused ? [] : workers.filter((m) => m.state === "working");
	const groups = threads(workers, w, b.phase).sort(
		(a, c) => Number(!!c.running) - Number(!!a.running) || Number(a.state === "done") - Number(c.state === "done"),
	);
	// A lone channel slug adds no context to the expandable task summary.
	const showGroups = groups.length > 1 || workers.some((m) => m.thread?.trim() || m.description?.trim());
	const remaining = groups.filter((g) => g.state !== "done").length;
	const ordered = b.members.toSorted(
		(a, c) => Number(c.state === "working") - Number(a.state === "working") || c.last - a.last,
	);
	const lead = b.posts.findLast((p) => p.agent === "coordinator" && p.kind !== "assignment");
	const blocks = {
		summary: (
			<>
				{(b.title !== b.goal || (layout?.sections.length === 1 && !fields.length)) && (
					<section className={css.goal}>
						<div className={css.label}>{w.goal}</div>
						<p>{b.goal}</p>
					</section>
				)}

				{highlights && fields.length > 0 && (
					<section className={css.goal} data-highlights="">
						{fields.map((key) => (
							<p key={key}>
								<strong>{key === "result" ? w.outcome : w[key]}</strong> {highlights[key]}
							</p>
						))}
						{highlights.sources.map((seq) => (
							<button type="button" key={seq} onClick={() => jump(seq)}>
								#{seq}
							</button>
						))}
					</section>
				)}
			</>
		),
		progress: (
			<>
				{running.length > 0 && (
					<section className={css.running}>
						<div className={css.line}>
							<span className={css.state} data-state="working" />
							<strong>{w.running}</strong> {running.length}
						</div>
						{running.map((m) => (
							<TaskLine body={describe(m)} key={m.name} b={b} m={m} open={open} />
						))}
					</section>
				)}
				<details data-tasks="" className={css.summary}>
					<summary>
						{workers.length > 0 && done === workers.length ? (
							<span className={css.tick}>✓</span>
						) : (
							<span
								className={css.check}
								style={{
									background:
										"conic-gradient(var(--green) " +
										(100 * done) / Math.max(1, workers.length) +
										"%,var(--amber) 0)",
								}}
							/>
						)}
						<strong>
							{done} {w.of} {workers.length}
						</strong>{" "}
						{w.tasksDone}
						<small>
							{groups.length > 1 && remaining > 0 && `${remaining} ${remaining === 1 ? w.thread : w.remaining}`}
						</small>
					</summary>
					{workers
						.toSorted((a, c) => c.last - a.last)
						.map((m) => (
							<TaskLine body={describe(m)} key={m.name} b={b} m={m} open={open} />
						))}
				</details>
			</>
		),
		threads: (
			<>
				{showGroups && <h3 data-swarm-threads="">{w.threads}</h3>}
				{showGroups &&
					groups.map(({ room, team, done: n, state, title, description, running: current }) => (
						<details key={room} className={css.thread} data-state={state}>
							<summary>
								<span className={css.line}>
									<span className={css.state} data-state={state} />
									<strong title={title}>{title}</strong>
									<small>{state === "working" ? w.moving : w[state]}</small>
									<span className={css.progress}>
										<span style={{ width: `${(100 * n) / team.length}%` }} />
									</span>
									<small>
										{n}/{team.length}
									</small>
								</span>
								{description && description !== title && <span className={css.excerpt}>{description}</span>}
								{current && !paused && groups.length > 1 && (
									<span className={css.clip}>
										<b>{w.now}</b> {describe(current)}
									</span>
								)}
							</summary>
							{team.map((m) => (
								<div key={m.name} className={css.task}>
									<MemberLine m={m} open={open} phase={b.phase} />
									<p>{m.task}</p>
									{activity(b, m) !== m.task && <p>{activity(b, m)}</p>}
								</div>
							))}
						</details>
					))}
			</>
		),
		team: (
			<>
				<h3>{w.team}</h3>
				<div className={css.queen}>
					<Avatar name="coordinator" size={78} rest={paused || !running.length} />
					<div className={css.column}>
						<strong>{w.coordinator}</strong>
						{lead && (!highlights || lead.kind !== "event") && lead.text !== highlights?.result && (
							<span className={css.clip}>{lead.text}</span>
						)}
					</div>
				</div>
				<div className={css.team}>
					<button type="button" data-worker="" onClick={() => choose("")} aria-pressed={!filter}>
						<span>
							{ordered.slice(0, 3).map((m) => (
								<Bee key={m.name} name={m.name} size={23} />
							))}
						</span>
						<small>{w.all}</small>
					</button>
					{ordered.map((m) => {
						const rest = paused || m.state !== "working";
						return (
							<button
								key={m.name}
								type="button"
								data-worker={m.name}
								title={`@${m.name} · ${activity(b, m)}`}
								onClick={() => choose(m.name === filter ? "" : m.name)}
								aria-pressed={m.name === filter}
							>
								<Avatar name={m.name} size={49} active={!rest} rest={rest} />
								<small>@{m.name}</small>
							</button>
						);
					})}
				</div>
			</>
		),
	};
	const order = layout?.sections ?? (["summary", "progress", "threads", "team"] as const);
	const visible = order.length === 1 && order[0] === "threads" && !showGroups ? ["progress" as const] : order;
	return (
		<>
			{workers
				.filter((m) => (m.notified && b.phase === "live") || m.state === "blocked" || m.state === "failed")
				.map((m) => (
					<p key={m.name} className={css.error}>
						@{m.name} · {m.notified ? w.alert : w[m.state]}
					</p>
				))}

			{visible.map((section) => (
				<div key={section} data-overview-section={section} data-compact={layout?.compact || undefined}>
					{blocks[section]}
				</div>
			))}
			{layout && (
				<div className={css.preferences}>
					{layout.focus && <span>{layout.focus}</span>}
					{b.layout && JSON.stringify(b.layout) !== JSON.stringify(defaults) && (
						<button type="button" data-save-default="" onClick={() => save(b.layout!)}>
							{w.saveDefault}
						</button>
					)}
					{defaults && (
						<button type="button" data-reset-default="" onClick={() => save(null)}>
							{w.restore}
						</button>
					)}
				</div>
			)}
		</>
	);
}
// Only connect actual senders and targets. Labels and actions stay with their nodes.
function Graph({ b, open }: { b: Board; open: Open }) {
	const w = useWords();
	const rows = Math.ceil(b.members.length / 2);
	const gap = rows > 4 ? 58 : 94;
	const height = Math.max(180, rows * gap);
	const last = b.posts.at(-1);
	const nodes = [
		{ name: "coordinator", x: 232, y: height / 2 },
		...b.members.map((m, i) => ({
			name: m.name,
			x: i % 2 ? 395 : 69,
			y: height / 2 + (Math.floor(i / 2) - (Math.floor((b.members.length + 1 - (i % 2)) / 2) - 1) / 2) * gap,
		})),
	];
	const edges = new Map<string, { a: (typeof nodes)[number]; b: (typeof nodes)[number]; count: number }>();
	for (const post of b.posts)
		for (const target of post.targets) {
			const a = nodes.find((p) => p.name === post.agent),
				to = nodes.find((p) => p.name === target);
			if (!a || !to) continue;
			const key = [a.name, to.name].sort().join(":");
			const edge = edges.get(key);
			if (edge) edge.count++;
			else edges.set(key, { a, b: to, count: 1 });
		}
	return (
		<svg className={css.graph} viewBox={`0 0 464 ${height}`} aria-label={w.mentions}>
			<title>{w.mentions}</title>
			{Array.from(edges, ([key, { a, b: to, count }]) => (
				<line key={key} x1={a.x} x2={to.x} y1={a.y} y2={to.y} strokeWidth={Math.min(5, 1 + Math.log2(count))}>
					<title>
						{a.name} ↔ {to.name} · {count}
					</title>
				</line>
			))}
			{nodes.map(({ name, x, y }, i) => {
				const m = b.members[i - 1];
				return (
					<foreignObject key={name} x={x - 66} y={y - 18} width="132" height="36">
						<button
							type="button"
							data-hot={last?.agent === name || last?.targets.includes(name)}
							disabled={!m || !open}
							title={`${name} · ${b.posts.filter((p) => p.agent === name).length} ${w.messages}`}
							onClick={() => m && open?.(m.conversation)}
						>
							<Bee name={name} size={25} />
							{m && <span className={css.state} data-state={m.state} />}
							<span className={css.clip}>{name}</span>
						</button>
					</foreignObject>
				);
			})}
		</svg>
	);
}

// Flat-top hexagons, in staggered columns around the coordinator. A channel keeps its cell as its tasks finish.
function Hive({ members, posts, live, open }: { members: Member[]; posts: Post[]; live: boolean; open: Open }) {
	const w = useWords();
	const [zoom, scale] = useState(1);
	const groups = threads(members, w);
	const slots = [
		[-1, -1],
		[1, -1],
		[0, 2],
		[0, -2],
		[-1, 1],
		[1, 1],
	];
	for (let ring = 2; slots.length < groups.length; ring++) {
		for (let col = -ring; col <= ring; col++) {
			for (let row = -2 * ring + Math.abs(col); row <= 2 * ring - Math.abs(col); row += 2) {
				if (Math.abs(col) === ring || Math.abs(row) + Math.abs(col) === 2 * ring) slots.push([col, row]);
			}
		}
	}
	const cells = groups.map((group, i) => ({ ...group, x: 140 * slots[i]![0]!, y: 81 * slots[i]![1]! }));
	const xs = cells.map((c) => c.x),
		ys = cells.map((c) => c.y);
	const left = Math.min(...xs, 0) - 94,
		top = Math.min(...ys, 0) - 82;
	const width = Math.max(...xs, 0) + 94 - left,
		height = Math.max(...ys, 0) + 82 - top;
	const bees = cells.flatMap(({ team, x, y }) => {
		const columns = Math.ceil(Math.sqrt(team.length));
		const rows = Math.ceil(team.length / columns);
		const size = Math.min(44, 128 / columns, 89 / rows);
		return team.map((m, i) => {
			const row = Math.floor(i / columns),
				count = Math.min(columns, team.length - row * columns);
			return {
				m,
				size,
				x: x + ((i % columns) - (count - 1) / 2) * Math.min(64, 122 / columns),
				y: y + 24 + (row - (rows - 1) / 2) * Math.min(46, 86 / rows),
			};
		});
	});
	const last = posts.at(-1);
	const positions = new Map(bees.map((bee) => [bee.m.name, { x: bee.x, y: bee.y }]));
	positions.set("coordinator", { x: 0, y: -8 });
	const routes = last ? last.targets.map((to) => ({ from: last.agent, to, waiting: false })) : [];
	for (const m of members) {
		if (m.state !== "waiting" && m.state !== "blocked") continue;
		const message = posts.findLast((p) => p.agent === m.name);
		const needs = m.dependencies?.filter((name) =>
			members.some((peer) => peer.name === name && peer.state !== "done"),
		);
		for (const to of new Set(needs?.length ? needs : message?.targets))
			routes.push({ from: m.name, to, waiting: true });
	}
	const total = members.filter((m) => m.state === "done").length;
	function outline(count: number, all: number) {
		const points = "-88,0 -44,-76 44,-76 88,0 44,76 -44,76";
		return (
			<>
				<polygon points={points} data-complete={all > 0 && count === all} />
				{count > 0 && (
					<polygon
						points={points}
						pathLength="100"
						data-progress=""
						strokeDasharray={`${(100 * count) / all} 100`}
					/>
				)}
			</>
		);
	}
	return (
		<>
			<div className={css.zoom}>
				<button type="button" title={w.zoomOut} disabled={zoom <= 1} onClick={() => scale(zoom - 0.5)}>
					−
				</button>
				<button type="button" title={w.zoomIn} disabled={zoom >= 4} onClick={() => scale(zoom + 0.5)}>
					+
				</button>
				<button type="button" title={w.fit} onClick={() => scale(1)}>
					⛶
				</button>
			</div>
			<div className={css.canvas}>
				<svg
					className={css.hive}
					aria-label={w.hive}
					viewBox={[left, top, width, height].join(" ")}
					style={{ width: `${zoom * 100}%` }}
				>
					<g>
						<title>{w.hive}</title>
						{outline(total, members.length)}
						<g transform="translate(-33,-34)">
							<Bee size={66} flying={live && members.some((m) => m.state === "working")} />
						</g>
						<text y={39}>{w.coordinator}</text>
						<text y={56} className={css.caption}>
							{total} {w.of} {members.length} {w.done}
						</text>
					</g>
					{cells.map(({ x, y, room, title, done, team }) => {
						const chars = Array.from(title);
						const limit = /[^\u0020-\u007e]/.test(title) ? 7 : 13;
						const space = chars.slice(0, limit + 1).lastIndexOf(" ");
						const cut = chars.length > limit && space >= 5 ? space : limit;
						const lines = [
							chars.slice(0, cut).join(""),
							chars.slice(cut, cut + limit).join("") + (chars.length > cut + limit ? "…" : ""),
						].filter(Boolean);
						return (
							<g key={room} transform={`translate(${x} ${y})`}>
								<title>{title}</title>
								{outline(done, team.length)}
								{lines.map((line, i) => (
									<text key={i === 0 ? "first" : "second"} y={-39 - 15 * (lines.length - 1 - i)}>
										{line.trim()}
									</text>
								))}
								<text y={-23} className={css.caption}>
									{done}/{team.length}
								</text>
							</g>
						);
					})}
					{routes.map(({ from, to, waiting }) => {
						const a = positions.get(from),
							b = positions.get(to);
						if (!a || !b || a === b) return null;
						const dx = b.x - a.x,
							dy = b.y - a.y,
							d = Math.hypot(dx, dy);
						const x = b.x - dx * 0.25,
							y = b.y - dy * 0.25;
						return (
							<g key={`${from}:${to}:${waiting}`} data-waiting={waiting}>
								<title>
									{from} → {to}
								</title>
								<path
									d={["M", a.x, a.y, "Q", a.x + dx * 0.5 - dy * 0.22, a.y + dy * 0.5 + dx * 0.22, x, y].join(
										" ",
									)}
									fill="none"
									stroke="currentColor"
									strokeWidth={1.6}
									strokeDasharray={waiting ? "4 3" : undefined}
								/>
								{waiting ? (
									<path
										transform={`translate(${x} ${y}) rotate(${(Math.atan2(dy, dx) * 180) / Math.PI})`}
										d="M-6 -4L3 0L-6 4Z"
										fill="currentColor"
									/>
								) : (
									<circle cx={x} cy={y} r={Math.min(3, d / 20)} fill="currentColor" />
								)}
							</g>
						);
					})}
					{bees.map(({ m, size, x, y }) => (
						<foreignObject key={m.name} x={x - size / 2} y={y - size / 2} width={size} height={size}>
							<button
								type="button"
								title={`@${m.name} · ${m.task}`}
								aria-label={`@${m.name}`}
								disabled={!open}
								onClick={() => open?.(m.conversation)}
								data-done={m.state === "done"}
							>
								<Bee size={size} name={m.name} flying={live && m.state === "working"} />
							</button>
						</foreignObject>
					))}
				</svg>
			</div>
			<div className={css.legend}>
				<span>{w.tasksDone}</span>
				<span>{w.sent}</span>
				<span>{w.waitingOn}</span>
			</div>
		</>
	);
}
// Replay only reads the recorded posts. Moving the playhead must never send work again.
function Replay({ b, open }: { b: Board; open: Open }) {
	const w = useWords();
	const [cursor, seek] = useState<number | null>(null);
	const [playing, play] = useState(false);
	const [hive, mode] = useState(true);
	const [speed, setSpeed] = useState(1);
	const [even, pace] = useState(true);
	const end = b.posts.length;
	const index = cursor ?? end;
	const posts = b.posts.slice(0, index);
	const last = posts.at(-1);
	const gap = (b.posts[index]?.time ?? 0) - (last?.time ?? 0);
	useEffect(() => {
		if (!playing) return;
		if (index >= end) {
			play(false);
			seek(null);
			return;
		}
		const timer = setTimeout(() => seek(index + 1), (even ? 1000 : Math.max(200, gap)) / speed);
		return () => clearTimeout(timer);
	}, [playing, index, end, speed, even, gap]);
	function step(value: number | null) {
		play(false);
		seek(value);
	}
	const members =
		cursor === null
			? b.members
			: b.members.flatMap((m) => {
					const task = posts.find((p) => p.kind === "assignment" && p.targets.includes(m.name));
					if (!task) return [];
					const recent = posts.findLast(
						(p) =>
							(p.agent === m.name && p.kind === "result") || (p.kind !== "alert" && p.targets.includes(m.name)),
					);
					return [{ ...m, channel: task.channel, state: recent?.state ?? ("working" as const) }];
				});
	const seconds = Math.round(((last?.time ?? 0) - (posts[0]?.time ?? 0)) / 1000);
	return (
		<>
			<div className={css.controls}>
				<button type="button" title={w.start} onClick={() => step(0)}>
					⏮
				</button>
				<button type="button" title={w.previous} disabled={!index} onClick={() => step(index - 1)}>
					‹
				</button>
				<button
					type="button"
					data-replay=""
					title={w.replay}
					disabled={!end}
					onClick={() => {
						if (index === end) seek(0);
						play(!playing);
					}}
				>
					{playing ? "Ⅱ" : "▶"}
				</button>
				<button type="button" title={w.next} disabled={index === end} onClick={() => step(index + 1)}>
					›
				</button>
				<input
					aria-label={w.replay}
					type="range"
					value={index}
					max={end}
					min={0}
					onChange={(e) => step(Number(e.target.value))}
				/>
				<button type="button" aria-pressed={cursor === null} onClick={() => step(null)}>
					● {w.follow}
				</button>
			</div>
			<div className={css.options}>
				<span>
					<strong>
						{cursor === null ? end : `${index}/${end}`} {w.messages}
					</strong>{" "}
					· {Math.floor(seconds / 60)}m {seconds % 60}s
				</span>
				<div className={css.segment}>
					<button type="button" data-hive="" aria-pressed={hive} onClick={() => mode(true)}>
						{w.hive}
					</button>
					<button type="button" data-mentions="" aria-pressed={!hive} onClick={() => mode(false)}>
						{w.mentions}
					</button>
				</div>
				<select
					aria-label={w.pace}
					value={even ? "even" : "original"}
					onChange={(e) => pace(e.target.value === "even")}
				>
					<option value="even">{w.pace}</option>
					<option value="original">{w.original}</option>
				</select>
				<select aria-label={w.speed} value={speed} onChange={(e) => setSpeed(Number(e.target.value))}>
					{[0.5, 1, 2, 4].map((v) => (
						<option key={v} value={v}>
							{v}×
						</option>
					))}
				</select>
			</div>
			{hive ? (
				<Hive
					members={members}
					posts={posts}
					open={open}
					live={playing || (cursor === null && b.phase === "live")}
				/>
			) : (
				<Graph b={{ ...b, members, posts }} open={open} />
			)}
			{last && cursor !== null && <Message key={last.seq} p={last} />}
		</>
	);
}
