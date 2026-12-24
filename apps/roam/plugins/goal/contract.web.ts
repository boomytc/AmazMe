// The pane follows the session area's conversation, including on phones.
import { plugin } from "@earendil-works/pi-roam/v1/web";
import type { Goal, Policy } from "./contract.ts";

const goal = plugin("pi.goal");
export const GoalPane = goal.sidePart<undefined>("goal");
export const Seen = goal.pageSlot<string>("seen", { initial: "" });

// Keep only the selected id across a page remount. Read the archive again under the current hold.
export const HistorySelection = goal.pageSlot<
	{ id: number; request: string | undefined; focused: number | undefined } | undefined
>("history-selection", { initial: undefined });

// Like the history selection, unsent form input lives on this page only.
export type GoalDraft = {
	mode: "newGoal" | "edit" | "settings";
	text: string;
	policy: Policy;
	guided: boolean;
};
export const EditorDraft = goal.pageSlot<
	| (GoalDraft & {
			request: string | undefined;
			focused: number | undefined;
			revision: number | undefined;
	  })
	| undefined
>("editor-draft", { initial: undefined });

// Optional inline analytics for the goal actually displayed, including a historical selection.
export const GoalDashboard = goal.component<{ goal: Goal }>("dashboard");
