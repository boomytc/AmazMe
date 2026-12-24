// Forked side transcripts can show the same answer entry as the active main conversation.
import assert from "node:assert/strict";
import { it } from "node:test";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import type { TurnInfo } from "../contract.ts";
import { getRewindState, turnForMessage } from "../store.ts";

it("resolves message actions only for the current branch, session, entry and permission", () => {
	const session = ids.session("project");
	const conversation = ids.conversation("1");
	const source = { session, conversation, entry: ids.entry(7) };
	const first = { userEntryId: 1, answerEntryId: 4, answerKey: "a:100:4", answerPreview: "Identical" } as TurnInfo;
	const second = { ...first, userEntryId: 5, answerEntryId: 7, answerKey: "a:100:7" };
	const snapshot = {
		conversation,
		turns: [first, second],
		branches: [],
		hasUndoBackup: false,
		gitRepo: false,
		busy: false,
	};
	const state = { ...getRewindState(), session, conversation, snapshot, canConfigure: true };
	for (const kind of ["user", "answer"] as const) {
		const shown = kind === "user" ? { ...source, entry: ids.entry(5) } : source;
		assert.equal(turnForMessage(state, shown, kind), second);
		assert.equal(turnForMessage(state, { ...shown, conversation: ids.conversation("2") }, kind), undefined);
		assert.equal(turnForMessage(state, { ...shown, session: ids.session("other") }, kind), undefined);
		assert.equal(turnForMessage({ ...state, canConfigure: false }, shown, kind), undefined);
		assert.equal(turnForMessage({ ...state, snapshot: null }, shown, kind), undefined);
		assert.equal(turnForMessage(state, undefined, kind), undefined);
	}
	assert.equal(turnForMessage(state, source, "user"), undefined);
});
