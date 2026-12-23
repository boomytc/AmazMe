// The pane follows the session area's conversation, including on phones.
import { plugin } from "@earendil-works/pi-roam/v1/web";

const goal = plugin("pi.goal");
export const GoalPane = goal.sidePart<undefined>("goal");
export const Seen = goal.pageSlot<string>("seen", { initial: "" });
