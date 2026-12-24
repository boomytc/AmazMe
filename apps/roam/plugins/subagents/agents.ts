// The subagents' order and groups on the page (target §9 "Subagents"), every view's (the summary, the list): the
// running ones first, then by last activity, newest first; grouped by what their runs came to. Over a row of A's own
// subagents lists.

import { NO_TIME } from "@earendil-works/pi-roam/v1";
import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import type { ConversationInfo, SubagentRow } from "@earendil-works/pi-roam/v1/sessions";

/** `rows` (a subagents list's rows) in the page's order: running first, then the newest activity first. */
export function byWork(rows: readonly SubagentRow[]): readonly SubagentRow[] {
	return rows.toSorted((a, b) => {
		const busy = Number(b.run.kind === "busy") - Number(a.run.kind === "busy");
		return busy !== 0 ? busy : b.lastActivityAt - a.lastActivityAt;
	});
}

/**
 * Where a subagent's run puts it on the page: failed; running (busy, or idle before its worker first reported it:
 * starting); done (answered, or stopped).
 */
export type Group = "failed" | "running" | "done";

/** The group of a subagent's `row` (see `Group`). */
export function groupOf(row: ConversationInfo): Group {
	switch (row.run.kind) {
		case "failed":
			return "failed";
		case "busy":
			return "running";
		case "stopped":
			return "done";
		case "idle":
			return row.lastActivityAt === NO_TIME ? "running" : "done";
	}
}

/** A branch follows the identity of its caller, even when another worker later takes the same name. */
export type Branch = { row: SubagentRow; children: Branch[]; group: Group };

/** Promote children whose parent is archived or outside the visible roster. Active descendants keep
 * an idle parent's branch out of Archive all. Siblings retain the supplied activity order. */
export function branches(rows: readonly SubagentRow[]) {
	const byId = new Map<ConversationKey, Branch>();
	for (const row of rows) byId.set(row.conversation, { row, children: [], group: groupOf(row) });
	const roots: Branch[] = [];
	for (const branch of byId.values()) {
		const parent = branch.row.parent && byId.get(branch.row.parent);
		if (parent) parent.children.push(branch);
		else roots.push(branch);
	}
	const groups: Record<Group, Branch[]> = { failed: [], running: [], done: [] };
	const done: SubagentRow[] = [];
	// Bottom-up, without a recursion limit. Parents are always older registered conversations.
	const order = [...roots];
	for (const branch of order) for (const child of branch.children) order.push(child);
	for (const branch of order.reverse()) {
		if (branch.children.some((child) => child.group === "running")) branch.group = "running";
		else if (branch.group === "done" && branch.children.some((child) => child.group === "failed"))
			branch.group = "failed";
	}
	for (const root of roots) groups[root.group].push(root);
	const finished = [...groups.done];
	for (const branch of finished) {
		done.push(branch.row);
		for (const child of branch.children) finished.push(child);
	}
	return { groups, done, roots };
}
