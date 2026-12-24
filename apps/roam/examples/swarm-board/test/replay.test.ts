// Playback is a read-only projection of a board's events.
import assert from "node:assert/strict";
import { it } from "node:test";
import type { Member, Post } from "@earendil-works/pi-roam/v1/swarm";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import { frame } from "../replay.ts";

it("replays completion and reviewer wake without changing live state", () => {
	const members: Member[] = ["a", "b"].map((name, i) => ({
		name,
		role: "worker",
		task: "verify",
		conversation: ids.conversation(String(i + 2)),
		channel: i ? "qa" : "main",
		state: "waiting",
		last: 0,
		generation: 1,
		notified: false,
		cursor: 0,
	}));
	const t = 1_800_000_000_000;
	const posts: Post[] = [
		{ agent: "coordinator", text: "Implement", kind: "assignment", seq: 1, time: t, channel: "main", targets: ["a"] },
		{
			agent: "coordinator",
			text: "Verify",
			kind: "assignment",
			seq: 2,
			time: t + 3000,
			channel: "qa",
			targets: ["b"],
		},
		{
			agent: "b",
			text: "[waiting] @a",
			kind: "result",
			seq: 3,
			time: t + 4000,
			channel: "qa",
			targets: ["coordinator"],
			state: "waiting",
		},
		{
			agent: "a",
			text: "[done]",
			kind: "result",
			seq: 4,
			time: t + 5000,
			channel: "main",
			targets: ["coordinator", "b"],
			state: "done",
		},
		{
			agent: "coordinator",
			text: "Stop",
			kind: "event",
			seq: 5,
			time: t + 6000,
			channel: "qa",
			targets: ["b"],
			state: "stopped",
		},
	];
	const at = (cursor: number | null) => frame(members, posts, cursor);
	assert.equal(at(0).gap, 200);
	assert.equal(at(0).seconds, 0);
	assert.equal(at(1).gap, 3000);
	assert.equal(at(1).members.length, 1);
	assert.equal(at(3).members[1]?.state, "waiting");
	assert.deepEqual(
		at(4).members.map((m) => m.state),
		["done", "working"],
	);
	assert.deepEqual(at(4).targets.get("a"), ["coordinator", "b"]);
	assert.equal(at(5).members[1]?.state, "stopped");
	assert.equal(at(null).members, members);
	assert.equal(members[1]?.state, "waiting");
	// A rolled-back launch can leave its assignment before the successful retry.
	const retry = { ...posts[0]!, channel: "other", seq: 2 };
	assert.equal(frame(members, [posts[0]!, retry], 2).members[0]?.channel, "other");
});
