// Channel and monitor policy without a running model.
import assert from "node:assert/strict";
import { it } from "node:test";
import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import { frame } from "../../../examples/swarm-board/replay.ts";
import { changeChannel, checkOpen, consumeWait, listeners, readPage, rooms } from "../channels.ts";
import { coverage, isolation, readOnlyAssignment, readyForReview, validateDependencies } from "../coordination.ts";
import { diagnose, monitorAt, STALL_MS } from "../stalls.ts";
import { type Board, targetsOf, visiblePosts } from "../swarm.ts";
import { write } from "../swarm-doc.ts";

function fixture(): Board {
	return {
		id: 1,
		phase: "live",
		title: "Checks",
		goal: "Verify",
		coordinator: "1" as ConversationKey,
		posts: [],
		members: ["a", "b"].map((name, i) => ({
			name,
			role: "reader",
			task: "Check",
			conversation: String(i + 2) as ConversationKey,
			channel: i ? "qa" : "main",
			state: "waiting",
			cursor: i + 1,
			last: 0,
			generation: 1,
			notified: false,
		})),
	};
}

it("distinguishes read-only assignments from workers without a declared write plan", () => {
	assert.equal(readOnlyAssignment({}), false);
	assert.equal(readOnlyAssignment({ role: "worker", workspace: "inherit" }), false);
	assert.equal(readOnlyAssignment({ role: "worker", writes: false }), true);
	assert.equal(readOnlyAssignment({ role: "reviewer" }), true);
	assert.equal(readOnlyAssignment({ role: "writer" }), false);
});

it("subscriptions start at the current head, follow multiple areas, retain archive history and never replace main", () => {
	const b = fixture();
	const edit = (op: "subscribe" | "archive" | "unsubscribe", who = "b") =>
		changeChannel(b, who, { op, channel: "api" });
	changeChannel(b, "coordinator", { op: "create", channel: "api", topic: "API review" });
	write(b, "a", "before", "message", 1, "api");
	edit("subscribe");
	edit("subscribe");
	write(b, "a", "after", "message", 2, "api");
	write(b, "a", "main", "message", 3);
	write(b, "a", "checks", "message", 4, "qa");
	assert.deepEqual(
		visiblePosts(b, "b", 0).map((p) => p.text),
		["after", "main", "checks"],
	);
	assert.deepEqual(targetsOf("@#API @#qa", b), ["coordinator", "b"]);
	assert.deepEqual(targetsOf("@#unknown @#main", b), []);
	assert.equal(rooms(b).find((r) => r.name === "api")?.subscribers, 1);
	assert.throws(() => changeChannel(b, "a", { op: "unsubscribe", channel: "api", name: "b" }));
	assert.throws(() => edit("archive"));
	edit("unsubscribe");
	assert.deepEqual(
		visiblePosts(b, "b", 0).map((p) => p.text),
		["main", "checks"],
	);
	edit("archive", "coordinator");
	assert.throws(() => checkOpen(b, "api"), /archived/);
	assert.deepEqual(
		readPage(b, "b", { channel: "api" }, false).posts.map((p) => p.text),
		["before", "after"],
	);
	assert.equal(b.readers?.[0]?.read, 0);
	assert.deepEqual(targetsOf("@#api", b), []);
});

it("paginates by last delivered seq and restores mention versus any-post waits", () => {
	const b = fixture();
	for (let i = 0; i < 123; i++) write(b, "a", "message", "message", i);
	const first = readPage(b, "b", {}, false);
	assert.equal(first.next, 100);
	assert.equal(b.readers?.[0]?.read, 100);
	assert.equal(readPage(b, "b", { since: first.next }, false).posts.length, 23);
	assert.ok(readPage(b, "b", { since: 123 }, true).parked);
	assert.deepEqual(listeners(b, "a", "qa"), []);
	readPage(b, "b", { since: 123, mentions_only: false }, true);
	const restored: Board = JSON.parse(JSON.stringify(b));
	assert.deepEqual(listeners(restored, "a", "qa"), ["b"]);
	assert.deepEqual(listeners(restored, "a", "other"), []);
	consumeWait(restored, "b");
	assert.deepEqual(listeners(restored, "a", "main"), []);
	write(restored, "a", "@b help", "message", 124, "other", ["b"]);
	const page = readPage(restored, "b", { since: 123 }, true);
	assert.equal(page.parked, false);
	assert.equal(page.next, 124);
	assert.throws(() => readPage(b, "a", { since: 999 }, true), /beyond/);
});

it("reads only the requested window even when the channel skips intervening posts", () => {
	const b = fixture();
	for (let i = 0; i < 202; i++) write(b, "a", "post", "message", i, i % 2 ? "qa" : "other");
	// The prefix has been consumed. The final post is beyond the hundredth match.
	for (const index of [0, 200]) Object.defineProperty(b.posts, index, { get: () => assert.fail("outside page") });
	const page = readPage(b, "b", { since: 1, channel: "qa" }, false);
	assert.equal(page.posts.length, 100);
	assert.equal(page.next, 200);
	assert.equal(page.head, 202);
});

it("diagnoses a dependency cycle and cites the orphaned post, retrying an unanswered handoff only once", () => {
	const b = fixture();
	write(b, "a", "[waiting] @b", "result", 1).state = "waiting";
	write(b, "b", "[waiting] @a", "result", 2).state = "waiting";
	write(b, "a", "result without recipient", "message", 3);
	b.members[0]!.dependencies = ["b"];
	const reason = diagnose(b, b.members).reason;
	assert.match(reason!, /Cycle: @a → @b → @a/);
	assert.match(reason!, /Unaddressed: #3/);
	const p = write(b, "a", "@b verify", "message", 4, "main", ["b"]);
	assert.equal(diagnose(b, b.members).source?.seq, p.seq);
	b.members[1]!.retry = 5;
	assert.match(diagnose(b, b.members).reason!, /retry #5/);
});

it("distinguishes reading from answering and scans the board only once across idle members", () => {
	const b = fixture();
	const incoming = write(b, "coordinator", "@b check #1", "message", 1, "main", ["b"]);
	readPage(b, "b", { since: 0 }, false);
	assert.equal(diagnose(b, b.members).source?.seq, incoming.seq);
	write(b, "b", "Acknowledged", "message", 2, "main", ["coordinator"]);
	const posts = b.posts.slice();
	let reads = 0;
	for (const [i, p] of posts.entries())
		Object.defineProperty(b.posts, i, {
			get: () => {
				reads++;
				return p;
			},
		});
	assert.equal(diagnose(b, b.members).retry, undefined);
	assert.equal(reads, posts.length);
});

it("scales verification with the team, isolates authors and wakes a verifier only when all dependencies resolve", () => {
	const b = fixture();
	for (const m of b.members) m.writes = true;
	assert.equal(coverage(b).additionalReviewers, 1);
	const reviewer = { ...b.members[0]!, name: "review", writes: false, role: "verifier", dependencies: ["a", "b"] };
	b.members.push(reviewer);
	assert.equal(coverage(b).additionalReviewers, 0);
	assert.equal(isolation(reviewer, 2), "inherit");
	assert.equal(isolation({ role: "implementer" }, 2), "worktree");
	assert.equal(isolation({ writes: true, workspace: "branch" }, 2), "clone");
	assert.throws(
		() =>
			validateDependencies(
				[
					{ name: "a", dependencies: ["b"] },
					{ name: "b", dependencies: ["a"] },
				],
				new Set(["a", "b"]),
			),
		/Cyclic/,
	);
	b.members[0]!.state = "done";
	assert.equal(readyForReview(b, reviewer, "a"), false);
	b.members[1]!.state = "done";
	assert.ok(readyForReview(b, reviewer, "b"));
});

it("does not retry a verifier just because one of several dependencies is ready", () => {
	const b = fixture();
	b.members.push({ ...b.members[1]!, name: "c", state: "blocked" });
	const [reviewer, author] = b.members;
	reviewer!.dependencies = ["b", "c"];
	author!.state = "done";
	write(b, "a", "[waiting] @b @c", "result", 1).state = "waiting";
	write(b, "b", "[done] patch", "result", 2).state = "done";
	assert.equal(diagnose(b, [reviewer!]).retry, undefined);
});
it("remembers an implicit secondary channel after its last member leaves", () => {
	const b = fixture();
	b.members[0]!.subscriptions = [
		{ channel: "ui", since: 0 },
		{ channel: "api", since: 0 },
	];
	b.members[0]!.channel = "ui";
	changeChannel(b, "a", { op: "unsubscribe", channel: "api" });
	changeChannel(b, "a", { op: "subscribe", channel: "api" });
	assert.equal(b.members[0]!.channel, "ui");
	assert.equal(rooms(b).find((r) => r.name === "api")?.subscribers, 1);
});

it("arms only unresolved deadlines and recovers a pause from its stored state", () => {
	const b = fixture();
	assert.equal(monitorAt(undefined), undefined);
	b.members[0]!.last = 100;
	assert.equal(monitorAt(b), STALL_MS);
	b.members[1]!.notified = true;
	assert.equal(monitorAt(b), 100 + STALL_MS);
	b.members[0]!.state = "done";
	assert.equal(monitorAt(b), undefined);
	write(b, "a", "awaiting reply", "message", 999, "main", []);
	assert.equal(monitorAt(b), 999 + STALL_MS);
	b.lastEscalation = 2000;
	assert.equal(monitorAt(b), undefined);
	b.phase = "pausing";
	assert.equal(monitorAt(b), 0);
	for (const phase of ["finished", "paused"] as const) {
		b.phase = phase;
		assert.equal(monitorAt(b), undefined);
	}
});

it("replays a result as the author's completion and the reviewer's wake, without changing live state", () => {
	const b = fixture();
	const t = 1_800_000_000_000;
	write(b, "coordinator", "Implement", "assignment", t, "main", ["a"]);
	write(b, "coordinator", "Verify", "assignment", t + 3000, "qa", ["b"]);
	write(b, "b", "[waiting] @a", "result", t + 4000, "qa", ["coordinator"]).state = "waiting";
	write(b, "a", "[done]", "result", t + 5000, "main", ["coordinator", "b"]).state = "done";
	write(b, "coordinator", "Stopped @b", "event", t + 6000, "qa", ["b"]).state = "stopped";
	const at = (cursor: number | null) => frame(b.members, b.posts, cursor);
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
	assert.equal(at(null).members, b.members);
	assert.equal(b.members[1]?.state, "waiting");
});
