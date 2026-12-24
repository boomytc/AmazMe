// Forked side transcripts can show the same answer entry as the active main conversation.
import assert from "node:assert/strict";
import { it } from "node:test";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import type { TurnInfo } from "../contract.ts";
import { getRewindState, turnForAnswer } from "../store.ts";

it("offers a fork only for the displayed answer in the active session's main conversation", () => {
	const session = ids.session("project");
	const conversation = ids.conversation("1");
	const source = { session, conversation, entry: ids.entry(7) };
	const first = { answerEntryId: 4, answerKey: "a:100:4", answerPreview: "Identical" } as TurnInfo;
	const second = { ...first, answerEntryId: 7, answerKey: "a:100:7" };
	const snapshot = {
		conversation,
		turns: [first, second],
		branches: [],
		hasUndoBackup: false,
		gitRepo: false,
		busy: false,
	};
	const state = { ...getRewindState(), session, conversation, snapshot, canConfigure: true };
	assert.equal(turnForAnswer(state, source), second);
	assert.equal(turnForAnswer(state, { ...source, conversation: ids.conversation("2") }), undefined);
	assert.equal(turnForAnswer(state, { ...source, session: ids.session("other") }), undefined);
	assert.equal(turnForAnswer({ ...state, canConfigure: false }, source), undefined);
	assert.equal(turnForAnswer({ ...state, snapshot: null }, source), undefined);
	assert.equal(turnForAnswer(state, undefined), undefined);
});
