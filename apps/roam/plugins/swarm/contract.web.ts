// Preserve the tab route and stored layout key in existing sessions.
import { nullable } from "@earendil-works/pi-roam/v1";
import { plugin } from "@earendil-works/pi-roam/v1/web";
import type { OpenConversation } from "@earendil-works/pi-roam/v1/web/transcript";
import type { ComponentType, ReactNode } from "react";
import { type Board, displayState, Layout, type Member, type Post } from "./swarm.ts";

const subagentsWeb = plugin("pi.subagents");
export const SwarmPane = subagentsWeb.sidePart<number | undefined>("swarm");
export const SwarmOpened = subagentsWeb.pageSlot<number>("swarm-opened", { initial: 0 });
export const SwarmSeen = subagentsWeb.pageSlot<number>("swarm-seen", { initial: 0 });

const swarm = plugin("pi.swarm");
// A filter can change independently of a pending message's destination.
export const SwarmDraft = swarm.pageSlot<{ text: string; channel: string } | undefined>("post-draft", {
	initial: undefined,
});
export const OverviewDefaults = swarm.pageSlot<Layout | null>("overview-defaults", {
	initial: null,
	stored: { version: 1, schema: nullable(Layout) },
});

// Optional views receive the selected run, including on an archived route. No worker controls.
export type GraphProps = {
	board: Board;
	open: OpenConversation | undefined;
	Bee: ComponentType<{ name?: string; size?: number; flying?: boolean }>;
	Message: ComponentType<{ p: Post }>;
};
export const SwarmGraph = swarm.component<GraphProps>("graph");
export type OverviewProps = { layout: Layout | undefined; render: (layout?: Layout) => ReactNode };
export const SwarmOverview = swarm.component<OverviewProps>("overview");

export function threads(workers: Member[], tasks: string, phase: Board["phase"] = "live") {
	// A channel controls delivery. Multiple outcomes can share its audience without new subscriptions.
	const groups = Map.groupBy(workers, (m) => `${m.channel}:${m.thread?.trim() ?? ""}`);
	return Array.from(groups, ([key, team]) => {
		const { channel: room, thread } = team[0]!;
		const running = team.find((m) => m.state === "working");
		const state = running?.state ?? team.find((m) => m.state !== "done")?.state ?? "done";
		const done = team.reduce((n, m) => n + Number(m.state === "done"), 0);
		const title = thread?.trim() || (room === "main" ? tasks : room.replaceAll("-", " "));
		const description = team.find((m) => m.description)?.description;
		return { key, room, team, done, running, state: displayState(phase, state), title, description };
	});
}
