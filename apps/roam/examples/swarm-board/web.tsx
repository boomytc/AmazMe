// Pure web facet. Playback follows the selected snapshot and never posts to the board.
import { defineFacet, Translations } from "@earendil-works/pi-roam/v1";
import type { Board, Member, Post } from "@earendil-works/pi-roam/v1/swarm";
import { Components, componentOf, useMessages, usePageSlot } from "@earendil-works/pi-roam/v1/web";
import {
	type GraphProps,
	OverviewDefaults,
	type OverviewProps,
	SwarmGraph,
	SwarmOverview,
	threads,
} from "@earendil-works/pi-roam/v1/web/swarm";
import { useEffect, useMemo, useState } from "react";
import css from "./board.module.css";
import { panelPlugin } from "./plugin.ts";

export default defineFacet((_host, self) => {
	self.contribute(Translations, messages.translations);
	self.contribute(Components, [componentOf(SwarmGraph, Replay), componentOf(SwarmOverview, Overview)]);
});

type Nodes = Pick<GraphProps, "open" | "Bee">;
const en = {
	saveDefault: "Save as default on this device",
	restore: "Reset default",
	fit: "Fit",
	zoomIn: "Zoom in",
	zoomOut: "Zoom out",
	sent: "Message just sent",
	waitingOn: "Waiting on",
	of: "of",
	done: "Done",
	tasks: "Tasks",
	tasksDone: "tasks done",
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
	coordinator: "Coordinator",
	messages: "posts",
};
const zh: typeof en = {
	saveDefault: "存为本机默认布局",
	restore: "恢复默认布局",
	fit: "适应窗口",
	zoomIn: "放大",
	zoomOut: "缩小",
	sent: "最近发送",
	waitingOn: "等待依赖",
	of: "/",
	done: "已完成",
	tasks: "任务",
	tasksDone: "项任务已完成",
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
	coordinator: "协调者",
	messages: "条消息",
};
const messages = panelPlugin.messages({
	en,
	"zh-Hans": zh,
	"zh-Hant": {
		...zh,
		saveDefault: "設為本機預設版面",
		restore: "重設預設版面",
		fit: "符合視窗",
		zoomOut: "縮小",
		sent: "最近傳送",
		waitingOn: "等待相依項目",
		tasks: "任務",
		tasksDone: "項任務已完成",
		hive: "蜂巢",
		follow: "即時",
		replay: "重播",
		pace: "等速",
		original: "原始節奏",
		previous: "上一則",
		next: "下一則",
		start: "回到開頭",
		coordinator: "協調者",
		messages: "則訊息",
	},
});
function Overview({ layout, render }: OverviewProps) {
	const { t } = useMessages(messages);
	const [defaults, save] = usePageSlot(OverviewDefaults);
	return (
		<>
			{render(layout ?? defaults ?? undefined)}
			{(layout || defaults) && (
				<div className={css.preferences}>
					{layout && JSON.stringify(layout) !== JSON.stringify(defaults) && (
						<button type="button" data-save-default="" onClick={() => save(layout)}>
							{t("saveDefault")}
						</button>
					)}
					{defaults && (
						<button type="button" data-reset-default="" onClick={() => save(null)}>
							{t("restore")}
						</button>
					)}
				</div>
			)}
		</>
	);
}

// Only connect actual senders and targets. Labels and actions stay with their nodes.
function Graph({ b, open, Bee }: { b: Board } & Nodes) {
	const { t } = useMessages(messages);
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
	const named = new Map(nodes.map((node) => [node.name, { ...node, sent: 0 }]));
	const edges = new Map<string, { a: (typeof nodes)[number]; b: (typeof nodes)[number]; count: number }>();
	for (const post of b.posts) {
		const a = named.get(post.agent);
		if (!a) continue;
		a.sent++;
		for (const target of post.targets) {
			const to = named.get(target);
			if (!to) continue;
			const key = a.name < target ? `${a.name}:${target}` : `${target}:${a.name}`;
			const edge = edges.get(key);
			if (edge) edge.count++;
			else edges.set(key, { a, b: to, count: 1 });
		}
	}
	return (
		<svg className={css.graph} viewBox={`0 0 464 ${height}`} aria-label={t("mentions")}>
			<title>{t("mentions")}</title>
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
							title={`${name} · ${named.get(name)!.sent} ${t("messages")}`}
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

// Flat-top hexagons, in staggered columns around the coordinator. A thread keeps its cell as its tasks finish.
function Hive({ members, posts, live, open, Bee }: { members: Member[]; posts: Post[]; live: boolean } & Nodes) {
	const { t } = useMessages(messages);
	const [zoom, scale] = useState(1);
	const groups = threads(members, t("tasks"));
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
	const pending = new Set(members.filter((m) => m.state !== "done").map((m) => m.name));
	for (const m of members) {
		if (m.state !== "waiting" && m.state !== "blocked") continue;
		const needs = m.dependencies?.filter((name) => pending.has(name));
		const targets = needs?.length ? needs : posts.findLast((p) => p.agent === m.name)?.targets;
		for (const to of new Set(targets)) routes.push({ from: m.name, to, waiting: true });
	}
	const total = members.length - pending.size;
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
				<button type="button" title={t("zoomOut")} disabled={zoom <= 1} onClick={() => scale(zoom - 0.5)}>
					−
				</button>
				<button type="button" title={t("zoomIn")} disabled={zoom >= 4} onClick={() => scale(zoom + 0.5)}>
					+
				</button>
				<button type="button" title={t("fit")} onClick={() => scale(1)}>
					⛶
				</button>
			</div>
			<div className={css.canvas}>
				<svg
					className={css.hive}
					aria-label={t("hive")}
					viewBox={[left, top, width, height].join(" ")}
					style={{ width: `${zoom * 100}%` }}
				>
					<g>
						<title>{t("hive")}</title>
						{outline(total, members.length)}
						<g transform="translate(-33,-34)">
							<Bee size={66} flying={live && members.some((m) => m.state === "working")} />
						</g>
						<text y={39}>{t("coordinator")}</text>
						<text y={56} className={css.caption}>
							{total} {t("of")} {members.length} {t("done")}
						</text>
					</g>
					{cells.map(({ x, y, key, title, done, team }) => {
						const chars = Array.from(title);
						const limit = /[^\u0020-\u007e]/.test(title) ? 7 : 13;
						const space = chars.slice(0, limit + 1).lastIndexOf(" ");
						const cut = chars.length > limit && space > 0 ? space : limit;
						const lines = [
							chars.slice(0, cut).join(""),
							chars.slice(cut, cut + limit).join("") + (chars.length > cut + limit ? "…" : ""),
						].filter(Boolean);
						return (
							<g key={key} transform={`translate(${x} ${y})`}>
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
				<span>{t("tasksDone")}</span>
				<span>{t("sent")}</span>
				<span>{t("waitingOn")}</span>
			</div>
		</>
	);
}
// Replay only reads the recorded posts. Moving the playhead must never send work again.
function Replay({ board: b, open, Bee, Message }: GraphProps) {
	const { t } = useMessages(messages);
	const [cursor, seek] = useState<number | null>(null);
	const [playing, play] = useState(false);
	const [hive, mode] = useState(true);
	const [speed, setSpeed] = useState(1);
	const [even, pace] = useState(true);
	const end = b.posts.length;
	const index = Math.min(cursor ?? end, end);
	const posts = useMemo(() => (index === b.posts.length ? b.posts : b.posts.slice(0, index)), [b.posts, index]);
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
	const members = useMemo(() => {
		if (cursor === null) return b.members;
		// Reconstruct each member's first assignment and latest delivery in one pass over the visible prefix.
		const assigned = new Map<string, string>();
		const state = new Map<string, Member["state"]>();
		for (const p of posts) {
			if (p.kind === "alert") continue;
			if (p.kind === "result") state.set(p.agent, p.state ?? "working");
			for (const name of p.targets) {
				if (p.kind === "assignment" && !assigned.has(name)) assigned.set(name, p.channel);
				state.set(name, p.state ?? "working");
			}
		}
		return b.members.flatMap((m) => {
			const channel = assigned.get(m.name);
			return channel === undefined ? [] : [{ ...m, channel, state: state.get(m.name)! }];
		});
	}, [b.members, cursor, posts]);
	const seconds = Math.round(((last?.time ?? 0) - (posts[0]?.time ?? 0)) / 1000);
	return (
		<>
			<div className={css.controls}>
				<button type="button" title={t("start")} onClick={() => step(0)}>
					⏮
				</button>
				<button type="button" title={t("previous")} disabled={!index} onClick={() => step(index - 1)}>
					‹
				</button>
				<button
					type="button"
					data-replay=""
					title={t("replay")}
					disabled={!end}
					onClick={() => {
						if (index === end) seek(0);
						play(!playing);
					}}
				>
					{playing ? "Ⅱ" : "▶"}
				</button>
				<button type="button" title={t("next")} disabled={index === end} onClick={() => step(index + 1)}>
					›
				</button>
				<input
					aria-label={t("replay")}
					type="range"
					value={index}
					max={end}
					min={0}
					onChange={(e) => step(Number(e.target.value))}
				/>
				<button type="button" aria-pressed={cursor === null} onClick={() => step(null)}>
					● {t("follow")}
				</button>
			</div>
			<div className={css.options}>
				<span>
					<strong>
						{cursor === null ? end : `${index}/${end}`} {t("messages")}
					</strong>{" "}
					· {Math.floor(seconds / 60)}m {seconds % 60}s
				</span>
				<div className={css.segment}>
					<button type="button" data-hive="" aria-pressed={hive} onClick={() => mode(true)}>
						{t("hive")}
					</button>
					<button type="button" data-mentions="" aria-pressed={!hive} onClick={() => mode(false)}>
						{t("mentions")}
					</button>
				</div>
				<select
					aria-label={t("pace")}
					value={even ? "even" : "original"}
					onChange={(e) => pace(e.target.value === "even")}
				>
					<option value="even">{t("pace")}</option>
					<option value="original">{t("original")}</option>
				</select>
				<select aria-label={t("speed")} value={speed} onChange={(e) => setSpeed(Number(e.target.value))}>
					{[0.5, 1, 2, 4].map((v) => (
						<option key={v} value={v}>
							{v}×
						</option>
					))}
				</select>
			</div>
			{hive ? (
				<Hive
					Bee={Bee}
					members={members}
					posts={posts}
					open={open}
					live={playing || (cursor === null && b.phase === "live")}
				/>
			) : (
				<Graph Bee={Bee} b={{ ...b, members, posts }} open={open} />
			)}
			{last && cursor !== null && <Message key={last.seq} p={last} />}
		</>
	);
}
