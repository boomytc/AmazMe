// The pane follows the session area's conversation, including on phones.
import { plugin } from "@earendil-works/pi-roam/v1/web";
import type { Goal } from "./contract.ts";

const goal = plugin("pi.goal");
export const GoalPane = goal.sidePart<undefined>("goal");
export const Seen = goal.pageSlot<string>("seen", { initial: "" });

// Keep only the selected id across a page remount. Read the archive again under the current hold.
export const HistorySelection = goal.pageSlot<
	{ id: number; request: string | undefined; focused: number | undefined } | undefined
>("history-selection", { initial: undefined });

// Optional inline analytics for the goal actually displayed, including a historical selection.
export const GoalDashboard = goal.component<{ goal: Goal }>("dashboard");
