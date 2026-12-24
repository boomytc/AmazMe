// A replay projects events up to its cursor. Never change the live roster.
import type { Member, Post } from "@earendil-works/pi-roam/v1/swarm";

export function frame(roster: Member[], posts: Post[], cursor: number | null) {
	const index = Math.min(cursor ?? posts.length, posts.length);
	const last = posts[index - 1];
	const next = posts[index];
	const gap = last && next ? Math.max(200, next.time - last.time) : 200;
	const seconds = last ? Math.round(Math.max(0, last.time - posts[0]!.time) / 1000) : 0;
	const targets = new Map<string, string[]>();
	const active = new Map<string, Pick<Member, "channel" | "state">>();
	const replay = cursor !== null;
	if (replay || roster.some((m) => m.state === "waiting" || m.state === "blocked"))
		for (let i = 0; i < index; i++) {
			const p = posts[i]!;
			targets.set(p.agent, p.targets);
			if (!replay || p.kind === "alert") continue;
			const sender = active.get(p.agent);
			if (sender && p.kind === "result") sender.state = p.state ?? "working";
			if (sender && p.kind === "message" && /^\[blocked\]/i.test(p.text)) sender.state = "blocked";
			if (p.kind === "event" && p.agent === "system" && p.text === "resumed")
				for (const m of active.values()) if (m.state === "waiting" || m.state === "blocked") m.state = "working";
			// Results update their authors, but wake their recipients.
			for (const name of p.targets) {
				const m = active.get(name);
				if (p.kind === "assignment") active.set(name, { channel: p.channel, state: "working" });
				else if (m) m.state = p.kind === "event" && p.state === "stopped" ? "stopped" : "working";
			}
		}
	const members = replay
		? roster.flatMap((m) => (active.has(m.name) ? [{ ...m, ...active.get(m.name) }] : []))
		: roster;
	return { index, last, gap, seconds, members, targets };
}
