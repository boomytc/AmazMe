// Durable conversation entry copier that remaps entry and head references into a fresh forked session.

import { type Context, invalid } from "@earendil-works/pi-roam/v1";
import type { ConversationId, EntryId, EntryRecord } from "@earendil-works/pi-roam/v1/worker";
import type { OpenHarness } from "@earendil-works/pi-roam/v1/worker/harness";

// Only entries are copied. Never resume another session's tasks, queued sends or tool jobs.
export async function copyHistory(
	durable: OpenHarness["durable"],
	target: ConversationId,
	entries: EntryRecord[],
	ctx: Context,
) {
	await durable.commit(async (tx) => {
		if ((await tx.scanEntries({ conversationId: target }, 1)).items.length)
			throw invalid("args", "新会话已有消息，已取消导入");
		const ids = new Map<EntryId, EntryId>();
		const mapped = (id: EntryId) => {
			const value = ids.get(id);
			if (value === undefined) throw invalid("args", "历史引用缺失");
			return value;
		};
		for (const e of entries) {
			const saved = await tx.appendEntry(target, {
				kind: e.kind,
				...(e.data !== undefined ? { data: e.data } : {}),
				...(e.model ? { model: e.model } : {}),
				...(e.head !== undefined ? { head: e.head === e.id ? ("self" as const) : mapped(e.head) } : {}),
				...(e.edits
					? {
							edits: e.edits.map((edit) => ({
								...edit,
								target: mapped(edit.target),
							})),
						}
					: {}),
			});
			ids.set(e.id, saved.id);
		}
	}, ctx);
}
