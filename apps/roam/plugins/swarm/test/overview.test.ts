// Check the evidence and outstanding decisions on a live and completed Swarm overview.
import assert from "node:assert/strict";
import { it } from "node:test";
import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import { closingHighlights, updateOverview } from "../overview.ts";
import type { Board } from "../swarm.ts";
import { write } from "../swarm-doc.ts";

it("retains open risks and decisions at finish and only cites actual board entries", () => {
	const b: Board = {
		id: 1,
		phase: "live",
		title: "Test",
		goal: "Assess",
		coordinator: "1" as ConversationKey,
		posts: [],
		members: [],
	};
	write(b, "coordinator", "Need a decision", "message", 1);
	write(b, "review", "[waiting]", "result", 2).state = "waiting";
	write(b, "author", "[done]", "result", 3).state = "done";
	const facts = { risk: "No rollback plan", decision: "Deploy?", sources: [1] };
	for (const sources of [[], [1, 1], [5]])
		assert.throws(() => updateOverview(b, { highlights: { ...facts, sources } }), /Cite/);
	assert.throws(() => updateOverview(b, { layout: { sections: ["team", "team"], compact: true } }), /distinct/);
	updateOverview(b, { highlights: facts });
	assert.deepEqual(closingHighlights(b, "Ready for review"), {
		...facts,
		result: "Ready for review",
		sources: [1, 3],
	});
	updateOverview(b, { highlights: { result: "Approved", sources: [3] } });
	assert.deepEqual(closingHighlights(b, "Closed"), { result: "Closed", sources: [3] });
	b.phase = "finished";
	assert.throws(() => updateOverview(b, { highlights: facts }), /completed/);
	updateOverview(b, { layout: { sections: ["team"], compact: true } });
	assert.equal(b.layout?.compact, true);
});
