// Preserve the tab route in existing sessions.

import { plugin } from "@earendil-works/pi-roam/v1/web";

const subagentsWeb = plugin("pi.subagents");
export const SwarmPane = subagentsWeb.sidePart<number | undefined>("swarm");
export const SwarmOpened = subagentsWeb.pageSlot<number>("swarm-opened", { initial: 0 });
export const SwarmSeen = subagentsWeb.pageSlot<number>("swarm-seen", { initial: 0 });
