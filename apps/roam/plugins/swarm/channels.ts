// A subscription starts at the current board head. An explicit channel read can include earlier history.
import { invalid } from "@earendil-works/pi-roam/v1";
import { archived, type Board, channelNames, type Member, subscriptions, visiblePosts } from "./swarm.ts";

export function checkChannel(channel: string) {
	if (!/^[a-z][a-z0-9_-]{0,39}$/.test(channel)) throw invalid("args", "Use a lowercase channel slug without #");
}

export function checkOpen(b: Board, channel: string) {
	checkChannel(channel);
	if (archived(b, channel)) throw invalid("args", "Channel archived");
}

export function rooms(b: Board) {
	return channelNames(b).map((name) => ({
		name,
		topic: "",
		creator: "coordinator",
		archived: false,
		...b.rooms?.find((r) => r.name === name),
		subscribers: b.members.filter(
			(m) => m.state !== "stopped" && (name === "main" || subscriptions(m).some((s) => s.channel === name)),
		).length,
	}));
}

function update(m: Member, channels: NonNullable<Member["subscriptions"]>) {
	m.subscriptions = channels;
	const primary = channels[0]?.channel ?? "main";
	if (primary !== m.channel) {
		m.channel = primary;
		delete m.thread;
		delete m.description;
	}
}

export function changeChannel(
	b: Board,
	who: string,
	args: {
		op?: "list" | "create" | "subscribe" | "unsubscribe" | "archive";
		name?: string;
		channel?: string;
		topic?: string;
	},
) {
	const { op, channel } = args;
	if (op === "list") return;
	if (!channel) throw invalid("args", "Specify channel");
	checkOpen(b, channel);
	if (who !== "coordinator" && ((args.name && args.name !== who) || (op !== "subscribe" && op !== "unsubscribe")))
		throw invalid("args", "Only change your own subscriptions");
	if (op && channel === "main") throw invalid("args", "Everyone belongs to main");
	const existing = b.rooms?.find((r) => r.name === channel);
	const known = existing || channelNames(b).includes(channel);
	if (op === "create") {
		if (known) throw invalid("args", "Channel already exists");
		b.rooms = [...(b.rooms ?? []), { name: channel, topic: args.topic?.trim() ?? "", creator: who, archived: false }];
		return;
	}
	if (op && !known) throw invalid("args", "Unknown channel");
	if (op === "archive") {
		b.rooms = [
			...(b.rooms ?? []).filter((r) => r.name !== channel),
			{ name: channel, topic: existing?.topic ?? "", creator: existing?.creator ?? "coordinator", archived: true },
		];
		for (const m of b.members)
			update(
				m,
				subscriptions(m).filter((s) => s.channel !== channel),
			);
		for (const reader of b.readers ?? []) if (reader.wait?.channel === channel) delete reader.wait;
		return;
	}
	const member = b.members.find((m) => m.name === (args.name ?? who));
	if (!member || member.state === "stopped") throw invalid("args", "Missing member");
	const prior = subscriptions(member);
	// Keep implicitly created channels addressable even after the last subscriber leaves.
	for (const { channel: room } of prior) {
		if (!b.rooms?.some((r) => r.name === room))
			b.rooms = [...(b.rooms ?? []), { name: room, topic: "", creator: "coordinator", archived: false }];
	}
	const next = prior.filter((s) => s.channel !== channel);
	const sub = prior.find((s) => s.channel === channel) ?? { channel, since: b.posts.length };
	if (op === "subscribe") update(member, prior.some((s) => s.channel === channel) ? prior : [...prior, sub]);
	else if (op === "unsubscribe") update(member, next);
	else update(member, channel === "main" ? [] : [sub]);
}

export function readPage(
	b: Board,
	who: string,
	args: { since?: number; mentions_only?: boolean; channel?: string },
	wait: boolean,
) {
	const { channel } = args;
	if (channel && channel !== "*") checkChannel(channel);
	const since = args.since ?? 0;
	if (since > b.posts.length) throw invalid("args", "Cursor is beyond the board head");
	const mentions = args.mentions_only ?? wait;
	const posts = visiblePosts(b, who, since, mentions, channel, 100);
	const next = posts.length === 100 ? posts.at(-1)!.seq : b.posts.length;
	b.readers ??= [];
	const readers = b.readers;
	let reader = readers.find((r) => r.name === who);
	if (!reader) {
		reader = { name: who, read: 0 };
		readers.push(reader);
		reader = readers.at(-1)!;
	}
	// A filtered read never acknowledges intervening posts from another channel.
	if (!channel && !mentions) reader.read = Math.max(reader.read, next);
	const parked =
		wait &&
		!posts.length &&
		b.phase === "live" &&
		(!channel || !archived(b, channel)) &&
		(who !== "coordinator" || b.members.some((m) => m.state === "working"));
	if (parked) reader.wait = { since: next, mentions, ...(channel ? { channel } : {}) };
	else delete reader.wait;
	return { phase: b.phase, posts, head: b.posts.length, next, parked };
}

export function consumeWait(b: Board, name: string) {
	const reader = b.readers?.find((r) => r.name === name);
	if (reader) delete reader.wait;
}

export function listeners(b: Board, from: string, room: string) {
	return (b.readers ?? [])
		.filter(
			(r) =>
				r.name !== from &&
				r.wait &&
				!r.wait.mentions &&
				(r.wait.channel
					? r.wait.channel === "*" || r.wait.channel === room
					: r.name === "coordinator" ||
						room === "main" ||
						b.members.some((m) => m.name === r.name && subscriptions(m).some((s) => s.channel === room))),
		)
		.map((r) => r.name);
}
