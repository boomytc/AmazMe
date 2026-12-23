// Preserve the tab route in existing sessions.

import { nullable } from "@earendil-works/pi-roam/v1";
import { plugin } from "@earendil-works/pi-roam/v1/web";
import { Layout } from "./swarm.ts";

const subagentsWeb = plugin("pi.subagents");
export const SwarmPane = subagentsWeb.sidePart<number | undefined>("swarm");
export const SwarmOpened = subagentsWeb.pageSlot<number>("swarm-opened", { initial: 0 });
export const SwarmSeen = subagentsWeb.pageSlot<number>("swarm-seen", { initial: 0 });

export const OverviewDefaults = plugin("pi.swarm").pageSlot<Layout | null>("overview-defaults", {
	initial: null,
	stored: { version: 1, schema: nullable(Layout) },
});
