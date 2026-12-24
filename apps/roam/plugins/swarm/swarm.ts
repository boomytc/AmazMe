// Wire format, addressing and channel visibility of a session’s swarm.

import {
	arr,
	bool,
	int,
	method,
	nul,
	obj,
	oneOf,
	opt,
	Session,
	SessionId,
	type Static,
	str,
} from "@earendil-works/pi-roam/v1";
import { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import { persisted } from "./compat.ts";

// An entry without a model message keeps the board link in history without adding a turn.
export const SwarmResult = persisted.id("swarm-result");
export type LinkData = {
	id: number;
	pending?: boolean;
	brief?: { goal: string; assignments: { name: string; title: string }[] };
};
export const SwarmLink = persisted.entry<LinkData>("swarm-link");
export const MemberState = oneOf("working", "waiting", "blocked", "done", "failed", "stopped");
export const Member = obj({
	name: str(),
	conversation: ConversationKey,
	role: str(),
	task: str(),
	thread: opt(str()),
	description: opt(str()),
	title: opt(str()),
	channel: str(),
	subscriptions: opt(arr(obj({ channel: str(), since: int() }))),
	fork: opt(str()),
	writes: opt(bool()),
	dependencies: opt(arr(str())),
	retry: opt(int()),
	state: MemberState,
	last: int(),
	notified: bool(),
	generation: int(),
	cursor: int(),
});
export type Member = Static<typeof Member>;
export const Post = obj({
	seq: int(),
	state: opt(MemberState),
	time: int(),
	agent: str(),
	channel: str(),
	text: str(),
	targets: arr(str()),
	kind: oneOf("message", "result", "event", "assignment", "alert"),
});
export type Post = Static<typeof Post>;
// Only the worker creates these coordinates. A tool request can name a member, never a path or ref to remove.
export const Workspace = obj({
	kind: opt(oneOf("clone", "worktree")),
	name: str(),
	machine: str(),
	root: str(),
	folder: str(),
	path: str(),
	branch: str(),
	target: str(),
	base: str(),
	state: oneOf("preparing", "ready", "merged", "removed"),
	head: opt(str()),
	summary: opt(str()),
	error: opt(str()),
	dirtyBase: bool(),
	operation: opt(oneOf("create", "inspect", "merge", "cleanup")),
});
export type Workspace = Static<typeof Workspace>;
export const Layout = obj({
	sections: arr(oneOf("summary", "progress", "threads", "team")),
	fields: opt(arr(oneOf("result", "risk", "decision"))),
	compact: bool(),
	focus: opt(str({ max: 240 })),
});
export type Layout = Static<typeof Layout>;
export const Highlights = obj({
	result: opt(str({ max: 600 })),
	risk: opt(str({ max: 400 })),
	decision: opt(str({ max: 400 })),
	sources: arr(int({ min: 1 })),
});
export const Board = obj({
	rooms: opt(arr(obj({ name: str(), topic: str(), creator: str(), archived: bool() }))),
	readers: opt(
		arr(obj({ name: str(), read: int(), wait: opt(obj({ since: int(), mentions: bool(), channel: opt(str()) })) })),
	),
	highlights: opt(Highlights),
	layout: opt(Layout),
	lastEscalation: opt(int()),
	worktrees: opt(arr(Workspace)),
	id: int(),
	coordinator: ConversationKey,
	title: str(),
	goal: str(),
	phase: oneOf("live", "pausing", "paused", "finished"),
	initialSize: opt(int()),
	members: arr(Member),
	posts: arr(Post),
});
export type Board = Static<typeof Board>;
export const Channel = str({ min: 1, max: 40 });
export const Message = str({ min: 1, max: 12000 });
export const SwarmSession = persisted.remote("swarm", {
	version: 1,
	params: { session: SessionId },
	hostAddress: ({ session }) => Session({ session }),
	admission: obj({}),
	state: {
		board: obj({
			current: opt(Board),
			history: arr(obj({ id: int(), title: str(), members: opt(arr(ConversationKey)) })),
		}),
	},
	methods: {
		worktree: method(
			obj({ id: int(), name: Channel, action: oneOf("inspect", "merge", "cleanup"), head: opt(str()) }),
			nul(),
		),
		history: method(obj({ id: int({ min: 1 }) }), Board),
		post: method(obj({ id: int(), text: Message, channel: Channel }), nul()),
		pause: method(obj({ id: int() }), nul()),
		resume: method(obj({ id: int() }), nul()),
	},
	ticks: {
		configure: { gives: ["worktree"] },
		read: { gives: ["board", "history"] },
		send: { gives: ["post", "resume"] },
		stop: { gives: ["pause"] },
	},
});

export function displayState(phase: Board["phase"], state: Member["state"]) {
	return phase !== "live" && state === "working" ? phase : state;
}

export function runStatus(b: Board) {
	if (b.phase !== "live") return b.phase;
	if (!b.members.length) return b.posts.some((post) => post.kind === "alert") ? "failed" : "inProgress";
	if (b.members.some((m) => m.state === "working" && !m.notified)) return "inProgress";
	if (b.members.some((m) => m.notified)) return "waiting";
	return (
		(["blocked", "waiting", "failed", "stopped"] as const).find((state) =>
			b.members.some((m) => m.state === state),
		) ?? "wrappingUp"
	);
}

export function agentName(id: number, alias: string) {
	return `swarm-${id}-${alias}`;
}

export function canMessage(board: Board, member: Member) {
	const tree = board.worktrees?.find((w) => w.name === member.name);
	return (
		member.state !== "stopped" && (!tree || (!tree.operation && (tree.state === "ready" || tree.state === "merged")))
	);
}

export function subscriptions(m: Member) {
	return m.subscriptions ?? (m.channel === "main" ? [] : [{ channel: m.channel, since: 0 }]);
}
export function channelNames(b: Board) {
	const names = new Set(["main"]);
	for (const room of b.rooms ?? []) names.add(room.name);
	for (const member of b.members) for (const sub of subscriptions(member)) names.add(sub.channel);
	for (const post of b.posts) names.add(post.channel);
	return [...names];
}
export function archived(b: Board, channel: string) {
	return !!b.rooms?.some((r) => r.name === channel && r.archived);
}
export function targetsOf(text: string, board: Board): string[] {
	const names = new Set<string>();
	for (const match of text.matchAll(/(?:^|[^\p{L}\p{N}_.+-])@(#?[a-z][a-z0-9_-]*)(?![a-z0-9_-])/giu)) {
		const key = match[1]!.toLowerCase();
		if (key.startsWith("#")) {
			const room = key.slice(1);
			if (room === "main" || archived(board, room)) continue;
			if (
				board.members.some((m) => subscriptions(m).some((s) => s.channel === room)) ||
				board.rooms?.some((r) => r.name === room)
			)
				names.add("coordinator");
		}
		if (key === "coordinator" || key === "all") names.add("coordinator");
		for (const m of board.members) {
			// A broadcast can still reach the rest of the team after one worker has been cleaned up.
			// Keep an explicit address so wake can reject an unavailable recipient instead of silently redirecting it.
			if (key !== m.name && !canMessage(board, m)) continue;
			if (
				key === "all" ||
				subscriptions(m).some((s) => key === `#${s.channel}`) ||
				key === m.name ||
				m.name.replace(/-?\d+$/, "") === key
			)
				names.add(m.name);
		}
	}
	return [...names];
}

// Positions are one-based sequence numbers. Skip the acknowledged prefix and stop at the requested page.
export function visiblePosts(
	board: Board,
	agent: string,
	since: number,
	mentionsOnly = false,
	channel?: string,
	limit = Infinity,
) {
	const member = board.members.find((m) => m.name === agent);
	const rooms = member ? subscriptions(member) : [];
	const posts: Post[] = [];
	for (let i = since; i < board.posts.length && posts.length < limit; i++) {
		const p = board.posts[i]!;
		const addressed = p.targets.includes(agent);
		if (mentionsOnly && !addressed) continue;
		if (
			channel
				? channel === "*" || channel === p.channel
				: addressed ||
					agent === "coordinator" ||
					p.channel === "main" ||
					p.agent === agent ||
					rooms.some((s) => s.channel === p.channel && s.since < p.seq)
		)
			posts.push(p);
	}
	return posts;
}
