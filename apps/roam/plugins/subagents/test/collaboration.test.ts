// The example documents the optional handoff without selecting a waiting policy or model.
import assert from "node:assert/strict";
import { it } from "node:test";
import { spawnExample } from "../tool.ts";

it("shows a self-contained assignment while leaving execution choices to the caller", () => {
	const example = JSON.parse(spawnExample);
	assert.ok(example.task && example.name);
	assert.ok(example.handoff.objective && example.handoff.constraints && example.handoff.validation);
	assert.ok(example.handoff.priorAttempt);
	for (const option of ["wait", "once", "tools", "model"]) assert.equal(example[option], undefined);
});
