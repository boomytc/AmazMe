// The real worker and durable generation loop, with a scripted model and no provider credentials.

import assert from "node:assert/strict";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { it } from "node:test";
import type { FauxResponseFactory } from "@earendil-works/pi-ai";
import { BACKGROUND_CONTEXT as ctx, Request, type RequestId, uuidv7, withCancel } from "@earendil-works/pi-roam/v1";
import { inputDraft } from "@earendil-works/pi-roam/v1/harness";
import { owner, ROOT_CONVERSATION } from "@earendil-works/pi-roam/v1/testing";
import { fauxAssistantMessage, fauxText, fauxToolCall, LiveDoc } from "@earendil-works/pi-roam/v1/worker";
import { StopsDoc, stopConversation } from "@earendil-works/pi-roam/v1/worker/sessions";
import { eventually } from "../../../test/until.ts";
import { running } from "../contract.ts";
import { links, teamSource } from "../dependencies.ts";
import { Archive, command, Goals } from "../doc.ts";
import { parse } from "../state.ts";
import { setup } from "./fixture.ts";

const say = (text: string) => fauxAssistantMessage([fauxText(text)]);
const call = (action: string, extra: object = {}) =>
	fauxAssistantMessage([fauxToolCall("goal_update", { action, ...extra })], { stopReason: "toolUse" });
const plan = call("plan", { tasks: [{ title: "Name", check: "Contains sunset" }] });
const record = call("record", { task: 1, summary: "sunset" });
const submit = call("submit");
it("rejects a premature answer, reviews in isolation, repairs a gap and persists completion", async (t) => {
	const { h, send, read } = await setup(t);
	h.respond([
		say("stopping"),
		plan,
		record,
		submit,
		say("sunset"),
		say('{"pass":false,"reason":"Use capitals"}'),
		record,
		submit,
		say("SUNSET"),
		say('{"pass":true,"reason":"All checks passed"}'),
	]);
	await send("/goal Name a sunset --review strict");
	const book = await read();
	assert.equal(book.current?.phase, "complete", JSON.stringify(book));
	assert.equal(book.current.rejections, 1);
	assert.equal(book.current.reviewed, "All checks passed");
	assert.ok(book.current.events.some((e) => e.text === "Reviewing evidence"));
	assert.equal(book.current.turns, 8);
	await h.restart(ctx);
	assert.deepEqual(await read(), book);
	await send("/goal clear");
	assert.equal((await read()).history[0]?.phase, "complete");
	await h.restart(ctx);
	const { durable } = await h.harness(ctx);
	const root = await durable.root(ctx);
	assert.deepEqual((await durable.snapshot(Archive, root.id, ctx))?.items["1"], book.current);
	await assert.rejects(send("/goal focus 1"));
});
it("halts repeated answers, preserves open goals on switch and never resumes a duplicate command", async (t) => {
	const { h, send, read } = await setup(t);
	h.respond([say("idle"), say("idle"), say("stop")]);
	const request = uuidv7();
	await send("/goal original --idle 2", request);
	assert.equal((await read()).current?.phase, "blocked");
	await send("/goal other --rounds 1");
	assert.equal((await read()).current?.phase, "limited");
	await send("/goal focus 1");
	assert.equal((await read()).current?.objective, "original");
	await send("/goal original --idle 2", request);
	assert.equal((await read()).next, 3);
	await send("/goal edit");
	assert.equal((await read()).panel?.tab, "edit");
	await send("/goal clear");
	const cleared = await read();
	assert.equal(cleared.current, undefined);
	assert.equal(cleared.history[0]?.phase, "cancelled");
	assert.equal(cleared.history[0]?.id, 1);
	assert.equal(cleared.history[1]?.id, 2);
	await send("/goal focus 2");
	assert.equal((await read()).current?.objective, "other");
});

it("keeps literal objectives, validates flags and preserves a user's default and per-goal override", async (t) => {
	assert.equal(parse("/goal -- pause --budget 2").text, "pause --budget 2");
	assert.equal(parse("/goal edit --id 2 -- test --budget 5").text, "test --budget 5");
	assert.throws(() => parse("/goal focus n"));
	assert.throws(() => parse("/goal pause --budget 40"));
	assert.throws(() => parse("/goal hello --idle 0"));
	assert.throws(() => parse("/goal hello --budget -1"));
	const { h, send, read } = await setup(t);
	await send("/goal settings");
	assert.equal((await read()).panel?.tab, "settings");
	await send("/goal settings --review strict --ordered --idle 1");
	await send("/goal history");
	assert.equal((await read()).panel?.tab, "history");
	h.respond([plan, record, submit, say("sunset")]);
	await send("/goal --review quick --rounds 4 -- sunset");
	const b = await read();
	assert.equal(b.defaults.review, "strict");
	assert.equal(b.current?.objective, "sunset");
	assert.equal(b.current.phase, "complete", JSON.stringify(b));
	assert.equal(b.current.policy.ordered, true);
	assert.equal(b.current.policy.review, "quick");
});
it("charges the goal across continuations and requires an explicit increase before resuming", async (t) => {
	const { h, send, read } = await setup(t);
	h.respond([plan]);
	await send("/goal name --budget 1");
	const limited = (await read()).current!;
	assert.ok(limited.used >= 1);
	assert.equal(limited.phase, "limited");
	await assert.rejects(send("/goal resume"));
	h.respond([record, submit, say("sunset")]);
	await send("/goal resume --budget 300000 --review quick");
	const done = (await read()).current!;
	assert.equal(done.phase, "complete");
	assert.ok(done.used > limited.used);
	assert.equal(done.turns, 4);
});
it("rejects fabricated receipts and out-of-order checks, then accepts actual tool evidence", async (t) => {
	const { h, send, read } = await setup(t);
	const tool = fauxAssistantMessage([fauxToolCall("codemode", { code: "return 6*7" })], { stopReason: "toolUse" });
	let seq = 0;
	const proof: FauxResponseFactory = async (request) => {
		const last = request.messages.findLast((m) => m.role === "system");
		assert.equal(last?.sections?.goal, undefined, "the unchanged instructions stay in the prefix");
		const brief = JSON.stringify(last?.sections?.goal_progress);
		assert.match(brief, /42/);
		const open = await h.harness(ctx);
		const root = await open.durable.root(ctx);
		seq = (await open.durable.snapshot(Goals, root.id, ctx))!.current!.receipts[0]!.id;
		return call("record", { task: 1, summary: "6 times 7 = 42", sources: [seq] });
	};
	h.respond([
		call("plan", {
			tasks: [
				{ title: "Compute", check: "Run 6*7", proof: "result" },
				{ title: "State result", check: "42", parent: 1 },
			],
		}),
		call("record", { task: 2, summary: "too early" }),
		call("record", { task: 1, summary: "Missing proof" }),
		call("record", { task: 1, summary: "invented", sources: [789] }),
		tool,
		proof,
		call("status"),
		() => call("record", { task: 2, summary: "42", sources: [seq] }),
		submit,
		say("42"),
	]);
	await send("/goal Evaluate --ordered --review quick");
	const g = (await read()).current!;
	assert.equal(g.phase, "complete", JSON.stringify(g));
	assert.equal(g.tasks[0]!.evidence?.sources[0], seq);
	assert.equal(g.tasks[1]!.parent, 1);
	assert.equal(h.results().filter((r) => r.isError).length, 3);
	const updates = h
		.results()
		.filter((r) => r.tool === "goal_update" && !r.isError)
		.map((r) => JSON.parse(r.text));
	const [planned, first, status, second, submitted] = updates;
	assert.deepEqual(status.checks, [
		[1, "Run 6*7", true],
		[2, "42", false],
	]);
	assert.equal(status.sources[0].id, seq);
	assert.match(status.sources[0].excerpt, /42/);
	for (const update of [planned, first, second, submitted]) {
		assert.equal(update.phase, "active");
		assert.equal(update.revision, g.revision);
		assert.ok(update.instruction);
		assert.ok(!("checks" in update || "sources" in update));
	}
	assert.equal(first.next, 2);
	assert.equal(submitted.instruction, "Give the final answer now.");
});
it("revalidates the bytes of evidence files even if another process writes during independent review", async (t) => {
	const { h, send, read, server } = await setup(t);
	const file = join(server.home, "release.txt");
	await writeFile(file, "sunset");
	const changed: FauxResponseFactory = async (request) => {
		assert.doesNotMatch(JSON.stringify(request), /toolsAdded/);
		await writeFile(file, "change");
		return say('{"pass":true,"reason":"Initially correct"}');
	};
	h.respond([
		call("plan", { tasks: [{ title: "File", check: "Contains sunset", proof: "file" }] }),
		record,
		call("record", { task: 1, summary: "sunset", files: ["release.txt"] }),
		submit,
		say("sunset"),
		changed,
		call("block", { summary: "The file was replaced" }),
	]);
	await send("/goal Verify release.txt --review strict");
	const g = (await read()).current!;
	assert.equal(g.phase, "blocked", JSON.stringify(g));
	assert.equal(h.results().filter((r) => r.isError).length, 1);
	assert.equal(g.rejections, 1);
	assert.equal(g.current, 1);
	assert.ok(g.tasks[0]!.evidence!.revision < g.revision);
});
it("ordinary Stop disarms a live review. Resume after a restart uses the same goal and rejects malformed approval", async (t) => {
	const { h, send, read } = await setup(t);
	const entered = Promise.withResolvers<void>();
	h.respond([
		plan,
		record,
		submit,
		say("sunset"),
		(_r, options) => {
			entered.resolve();
			return new Promise<never>((_resolve, reject) =>
				options?.signal?.addEventListener("abort", () => reject(new Error("cancelled")), { once: true }),
			);
		},
	]);
	await send("/goal Name --review strict");
	await entered.promise;
	await stopConversation(await h.harness(ctx), ROOT_CONVERSATION, ctx);
	assert.equal((await read()).current?.phase, "paused");
	await h.restart(ctx);
	h.respond([submit, say("sunset"), say("sure!")]);
	await send("/goal resume");
	const g = (await read()).current!;
	assert.equal(g.phase, "blocked");
	assert.equal(g.id, 1);
	assert.match(g.note, /review unavailable/i);
});
it("a queued steer supersedes a positive review, and idle chat never rearms the previous goal", async (t) => {
	const { h, send, read } = await setup(t);
	const pass = say('{"pass":true,"reason":"OK"}');
	const interrupt: FauxResponseFactory = async () => {
		await send("Hold on, I need more context");
		return pass;
	};
	h.respond([plan, record, submit, say("sunset"), interrupt, call("block", { summary: "Waiting for feedback" })]);
	await send("/goal Name --review strict");
	assert.equal((await read()).current?.phase, "blocked");
	h.respond([
		(req) => {
			const last = req.messages.findLast((m) => m.role === "system");
			assert.equal(last?.sections?.goal, null);
			assert.equal(last?.sections?.goal_progress, null);
			assert.ok(last?.toolsRemoved?.some((tool) => tool.name === "goal_update"));
			return say("Hello");
		},
	]);
	await send("Hello");
	assert.equal((await read()).current?.phase, "blocked");
});
it("waits on an actual Grill Me question and picks up a delivered answer after restart", async (t) => {
	const { h, send, read, server } = await setup(t, ["swarm", "subagents"]);
	const tool = fauxToolCall("codemode", {
		code: 'return await tools.pi__things__workspace__ask({question:"Which theme?", choices:["sunset","rain"],why:"Choose a theme",interview:true})',
	});
	h.respond([
		say("Already asked in chat."),
		call("wait", { summary: "Waiting for a nonexistent question" }),
		fauxAssistantMessage(
			[
				fauxToolCall("codemode", {
					code: 'return await tools.pi__subagents__tools__swarm({action:"start",goal:"too early",workers:[{name:"alpha",role:"reviewer",task:"no"}]})',
				}),
			],
			{ stopReason: "toolUse" },
		),
		(req) => {
			assert.match(JSON.stringify(req.messages), /No interview card is pending/);
			assert.match(JSON.stringify(req.messages), /Complete the interview/);
			assert.match(JSON.stringify(req.messages), /Ask exactly one short question/);
			return fauxAssistantMessage([tool], { stopReason: "toolUse" });
		},
	]);
	await send("/goal --guided --review strict Choose a theme");
	const pending = (await read()).current!;
	assert.equal(pending.phase, "waiting", JSON.stringify(pending));
	assert.equal(pending.team, undefined);
	assert.equal(pending.turns, 4);
	assert.equal(pending.receipts.at(-1)?.operation, "interview");
	const request = pending.question as RequestId;
	const by = await owner(server, ctx);
	const answer = { text: "sunset" };
	await server.host.root(
		async (root) => {
			const ref = await root.get(Request, { request });
			assert.equal((await ref.answer!({ answer }, root))?.kind, "resolved");
		},
		ctx,
		{ principal: by },
	);
	await h.restart(ctx);
	h.respond([
		plan,
		record,
		submit,
		say("sunset"),
		(req) => {
			const data = req.messages[1];
			assert.ok(data?.role === "user" && typeof data.content === "string");
			assert.partialDeepStrictEqual(JSON.parse(data.content).interviews, [{ request, status: "resolved", answer }]);
			return say('{"pass":true,"reason":"Confirmed choice checked"}');
		},
	]);
	const delivery = await h.deliver(
		{ kind: "settled", conversation: ROOT_CONVERSATION, request, toolCall: tool.id, status: "resolved", answer },
		ctx,
	);
	assert.equal(delivery.kind, "delivered");
	const result = (await read()).current!;
	assert.equal(result.phase, "complete", JSON.stringify(result));
	assert.deepEqual(result.replyEntries, [Number(delivery.entry)]);
});

const swarm = (args: object) =>
	fauxAssistantMessage(
		[
			fauxToolCall("codemode", {
				code: `return await tools.pi__subagents__tools__swarm(${JSON.stringify(args)})`,
			}),
		],
		{ stopReason: "toolUse" },
	);

it("treats a mention of /swarm in an ordinary objective as text throughout the goal", async (t) => {
	const { h, send, read } = await setup(t, ["subagents", "swarm"]);
	let prompt = "";
	h.respond([
		(req) => {
			prompt = JSON.stringify(req.messages);
			return plan;
		},
		record,
		submit,
		say("sunset"),
	]);
	await send("/goal --review quick Explain the /swarm command without starting a team");
	assert.equal((await read()).current?.phase, "complete");
	assert.match(prompt, /Explain the/);
	assert.doesNotMatch(prompt, /You coordinate an AmazMe swarm/);
});

it("honors a requested interview before either direct or scripted delegation", async (t) => {
	const { h, send, read } = await setup(t, ["subagents", "swarm"]);
	const spawn = "pi__subagents__tools__spawn";
	const args = { name: "early", task: "Inspect data" };

	h.respond([
		fauxAssistantMessage(
			[
				fauxToolCall(spawn, args),
				fauxToolCall("codemode", { code: `return await tools.${spawn}(${JSON.stringify(args)})` }),
			],
			{ stopReason: "toolUse" },
		),
		call("block", { summary: "Clarification needed" }),
	]);
	await send("/goal --guided Inspect data");
	const receipts = (await read()).current!.receipts;
	assert.deepEqual(receipts.map((r) => r.tool).sort(), ["codemode", spawn]);
	for (const row of receipts) {
		assert.equal(row.ok, false);
		assert.match(row.summary, /Complete the interview/);
	}
});

it("parks on Swarm delivery, joins the result, closes the board and verifies the parent separately", async (t) => {
	const { h, send, read } = await setup(t, ["subagents", "swarm"]);
	const release = Promise.withResolvers<void>();
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	let turns = 0;
	let delivery = "";
	const step: FauxResponseFactory = async (req) => {
		const last = JSON.stringify(req.messages.findLast((m) => m.role === "user"));
		if (last.includes("you are @alpha")) {
			await release.promise;
			return say("sunset (report 731)\n\n[done]");
		}
		turns++;
		if (turns === 1) return record;
		if (turns === 2)
			return swarm({
				action: "start",
				goal: "choose name",
				workers: [{ name: "alpha", task: "suggest a name", role: "reviewer" }],
			});
		if (turns === 3) return say("Waiting on alpha.");
		if (turns === 4) {
			delivery = last;
			return swarm({ action: "finish", summary: "alpha picked sunset" });
		}
		if (turns === 5 || turns === 9) {
			const g = (await open.durable.snapshot(Goals, root.id, ctx))!.current!;
			assert.equal(g.revision, turns === 5 ? 2 : 3);
			const ids = g.receipts.map((r) => r.id);
			const progress = req.messages.findLast((m) => m.role === "system" && m.sections?.goal_progress);
			assert.ok(progress?.role === "system" && progress.sections?.goal_progress);
			assert.deepEqual(
				JSON.parse(progress.sections.goal_progress.match(/\{[\s\S]*\}/)![0]).sources.map(
					(r: { id: number }) => r.id,
				),
				ids,
			);
			return call("record", { task: 1, summary: "alpha's report and closure", sources: ids });
		}
		if (turns === 6 || turns === 10) return submit;
		if (turns === 7 || turns === 11) return say(turns === 7 ? "wrong" : "sunset");
		if (turns === 8 || turns === 12) {
			const evidence = req.messages[1];
			assert.ok(evidence?.role === "user" && typeof evidence.content === "string");
			const team = JSON.parse(evidence.content).swarm;
			assert.equal(team.run, 1);
			assert.equal(team.reports[0]?.agent, "alpha");
			assert.match(team.reports[0]?.text, /report 731/);
			if (turns === 8) return say('{"pass":false,"reason":"Use the member result"}');
			return say('{"pass":true,"reason":"checked"}');
		}
		return call("block", { summary: "unexpected turn" });
	};
	h.respond([
		(req) => {
			assert.match(JSON.stringify(req.messages), /You coordinate an AmazMe swarm/);
			return plan;
		},
		...Array.from({ length: 14 }, () => step),
	]);
	await send("/goal --review standard -- /swarm choose a name");
	try {
		const waiting = await eventually(
			() => open.durable.snapshot(Goals, root.id, ctx),
			(doc) => doc?.current?.phase === "waiting" || turns > 3,
		);
		assert.equal(waiting?.current?.phase, "waiting", JSON.stringify(waiting));
		assert.equal(waiting.current.team, 1);
		// A reviewer inherits tools. Its launch cannot vouch for the earlier task check.
		assert.equal(waiting.current.tasks[0]!.evidence?.revision, 1);
		assert.equal(waiting.current.revision, 2);
	} finally {
		release.resolve();
	}
	// Idle ignores background carriers. Wait for the member's delivery and the resulting main conversation run.
	const done = (await eventually(read, (b) => !!b.current && !running(b.current))).current!;
	assert.equal(done.phase, "complete", JSON.stringify(done));
	assert.match(delivery, /sunset \(report 731\)/);
	assert.equal(done.reviewed, "checked");
	assert.equal(done.revision, 3);
	assert.deepEqual(
		done.receipts.map((r) => r.operation),
		["swarm.start", "swarm.finish"],
	);
	assert.equal(turns, 12);
	assert.deepEqual(h.errors, []);
	// The prior closed board must never count as a second goal's collaboration.
	h.respond([
		plan,
		record,
		submit,
		say("pretend team completed"),
		(req) => {
			assert.match(JSON.stringify(req.messages.at(-1)), /Start the requested Swarm/);
			return call("block", { summary: "no new member" });
		},
	]);
	await send("/goal --review quick -- /swarm another task");
	const again = (await read()).current!;
	assert.equal(again.phase, "blocked");
	assert.equal(again.team, undefined);
});
it("pause is immediate, edits invalidate checks, stale controls fail and prompts survive a handoff", async (t) => {
	const { h, send, read } = await setup(t, ["context"]);
	const entered = Promise.withResolvers<void>();
	h.respond([
		plan,
		record,
		(_r, options) => {
			entered.resolve();
			return new Promise<never>((_resolve, reject) =>
				options?.signal?.addEventListener("abort", () => reject(new Error("stopped")), { once: true }),
			);
		},
	]);
	await send("/goal original");
	await entered.promise;
	await send("/goal pause");
	const before = (await read()).current!;
	assert.equal(before.phase, "paused");
	assert.equal(before.tasks[0]?.evidence?.summary, "sunset");
	await assert.rejects(send("/goal resume --id 2"));
	h.respond([
		plan,
		fauxAssistantMessage([fauxToolCall("handoff", { text: "continue writing" })], { stopReason: "toolUse" }),
		(req) => {
			const first = JSON.stringify(req.messages.findLast((m) => m.role === "system" && m.sections?.goal));
			assert.match(first, /revised objective/);
			assert.match(first, /Contains sunset/);
			return record;
		},
		submit,
		say("sunset"),
	]);
	await send("/goal edit --review quick -- revised objective");
	const revised = (await read()).current!;
	assert.equal(revised.phase, "complete", JSON.stringify(revised));
	assert.equal(revised.revision, 2);
	assert.equal(revised.id, before.id);
	assert.equal(revised.receipts[0]?.tool, "handoff");
});

it("restores checks and later instructions from the goal after actual compaction, then verifies independently on request", async (t) => {
	const { h, send, read } = await setup(t);
	h.respond([plan, call("block", { summary: "Need another detail" })]);
	await send("/goal original phrase --review quick");
	assert.equal((await read()).current?.phase, "blocked");
	h.respond([call("block", { summary: "Hold" })]);
	await send("/goal resume Use a single word");
	assert.equal((await read()).current?.phase, "blocked");
	const { durable } = await h.harness(ctx);
	const root = await durable.root(ctx);
	await root.configure({ compaction: { keepRecentTokens: 1 } }, ctx);
	h.respond([say("Summary omitting the objective and checks")]);
	const compacted = await durable.waitForTask(await root.compact(undefined, ctx), ctx);
	assert.equal(compacted.state.outcome.status, "completed");
	assert.ok((await root.entries({}, 30, undefined, ctx)).items.some((e) => e.kind === "pi.compaction" && e.head));
	h.respond([
		(request) => {
			const current = request.messages.findLast((m) => m.role === "system" && m.sections?.goal);
			assert.match(JSON.stringify(current), /original phrase/);
			assert.match(JSON.stringify(current), /Use a single word/);
			assert.match(JSON.stringify(current), /Contains sunset/);
			return record;
		},
		submit,
		say("sunset"),
	]);
	await send("/goal resume");
	assert.equal((await read()).current?.phase, "complete");
	h.respond([
		say("sunset"),
		(request) => {
			assert.doesNotMatch(JSON.stringify(request), /toolsAdded/);
			assert.match(JSON.stringify(request), /Use a single word/);
			return say('{"pass":true,"reason":"One word with the right theme"}');
		},
	]);
	await send("/goal verify");
	const checked = (await read()).current!;
	assert.equal(checked.phase, "complete");
	assert.equal(checked.reviewed, "One word with the right theme");
});
it("ignores a simulated request in script output and blocks waits with no real wake source", async (t) => {
	const { h, send, read } = await setup(t);
	h.respond([
		fauxAssistantMessage([fauxToolCall("codemode", { code: 'return {request:"fake", status:"open"}' })], {
			stopReason: "toolUse",
		}),
		call("wait", { summary: "wait indefinitely" }),
	]);
	await send("/goal test waiting");
	const result = (await read()).current!;
	assert.equal(result.phase, "blocked");
	assert.equal(result.turns, 2);
	assert.match(result.note, /No active dependency/);
});

it("a single read-only result satisfies standard review without another model call", async (t) => {
	const { h, send, read, server } = await setup(t, ["tools"]);
	await writeFile(join(server.home, "theme.txt"), "sunset");
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	let extra = false;
	h.respond([
		call("plan", { tasks: [{ title: "Read theme", check: "Report the word in theme.txt", proof: "result" }] }),
		fauxAssistantMessage([fauxToolCall("read", { path: "theme.txt" })], { stopReason: "toolUse" }),
		async () => {
			const proof = (await open.durable.snapshot(Goals, root.id, ctx))!.current!.receipts[0]!;
			assert.equal(proof.tool, "read");
			assert.equal(proof.ok, true, proof.summary);
			assert.match(proof.summary, /sunset/);
			return call("record", { task: 1, summary: "theme.txt contains sunset", sources: [proof.id] });
		},
		submit,
		say("sunset"),
		() => {
			extra = true;
			return say("unexpected request");
		},
	]);
	await send("/goal --review standard What is the word in theme.txt?");
	const result = (await read()).current!;
	assert.equal(result.phase, "complete", JSON.stringify(result));
	assert.equal(result.reviewed, undefined);
	assert.equal(extra, false);
});

it("allows one plan repair after rejection, preserving original requirements and mandatory re-review across a limit", async (t) => {
	const { h, send, read } = await setup(t);
	const revised = call("plan", {
		tasks: [
			{ title: "Name", check: "Contains sunset" },
			{ title: "Color", check: "Contains red" },
		],
	});
	h.respond([plan, record, submit, say("sunset"), say('{"pass":false,"reason":"Missing color"}')]);
	await send("/goal Name a sunset and color --review strict --rounds 4");
	const blocked = (await read()).current!;
	assert.equal(blocked.phase, "limited");
	assert.equal(blocked.canReplan, true);
	await h.restart(ctx);
	h.respond([
		revised,
		plan,
		record,
		call("record", { task: 2, summary: "red" }),
		submit,
		say("red sunset"),
		(req) => {
			assert.match(JSON.stringify(req.messages), /Name a sunset and color/);
			return say('{"pass":true,"reason":"Both checked"}');
		},
	]);
	await send("/goal resume --rounds 14");
	const done = (await read()).current!;
	assert.equal(done.phase, "complete");
	assert.equal(done.tasks.length, 2);
	assert.equal(done.reviewed, "Both checked");
	assert.equal(done.canReplan, undefined);
	assert.equal(h.results().filter((r) => r.isError).length, 1);
});

it("does not charge a queued correction to a goal that exhausted its final round during review", async (t) => {
	const { h, send, read } = await setup(t);
	let activeAfter: boolean | undefined;
	h.respond([
		plan,
		record,
		submit,
		say("sunset"),
		async () => {
			await send("Wait, consider another detail");
			return say('{"pass":true,"reason":"obsolete approval"}');
		},
		(req) => {
			activeAfter = req.messages.findLast((m) => m.role === "system")?.sections?.goal !== null;
			return say("I heard the correction");
		},
	]);
	await send("/goal Name a sunset --review strict --rounds 4");
	const result = (await read()).current!;
	assert.equal(result.phase, "limited");
	assert.equal(result.turns, 4);
	assert.equal(result.reviewed, undefined);
	assert.equal(activeAfter, false);
	h.respond([say("ok")]);
	await send("An unrelated conversation while paused");
	await read();
	await h.restart(ctx);
	h.respond([record, submit, say("sunset"), say('{"pass":true,"reason":"updated"}')]);
	await send("/goal resume --rounds 12");
	const resumed = (await read()).current!;
	assert.deepEqual(resumed.amendments, ["Wait, consider another detail"]);
	assert.equal(resumed.phase, "complete");
});

it("protects against reciting an earlier read after an actual write", async (t) => {
	const { h, send, read, server } = await setup(t, ["tools"]);
	await writeFile(join(server.home, "theme.txt"), "sunset");
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	const readProof = async () => {
		const g = (await open.durable.snapshot(Goals, root.id, ctx))!.current!;
		return call("record", { task: 1, summary: "old value", sources: [g.receipts[0]!.id] });
	};
	h.respond([
		plan,
		fauxAssistantMessage([fauxToolCall("read", { path: "theme.txt" })], { stopReason: "toolUse" }),
		readProof,
		fauxAssistantMessage([fauxToolCall("write", { path: "theme.txt", content: "rain" })], { stopReason: "toolUse" }),
		readProof,
		call("block", { summary: "Need another read" }),
	]);
	await send("/goal read then update --review quick");
	const result = (await read()).current!;
	assert.equal(result.phase, "blocked");
	assert.equal(result.revision, 2);
	assert.equal(result.current, 1);
	assert.deepEqual(
		result.receipts.map((r) => [r.tool, r.ok]),
		[
			["read", true],
			["write", true],
		],
	);
	assert.ok(h.results().some((r) => r.isError && r.text.includes("obsolete receipt")));
});

it("reaches the round limit instead of rearming a goal on a late member report", async (t) => {
	const { h, send, read } = await setup(t, ["subagents", "swarm"]);
	const release = Promise.withResolvers<void>();
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	let turns = 0,
		offered = false;
	const step: FauxResponseFactory = async (req) => {
		const last = JSON.stringify(req.messages.findLast((m) => m.role === "user"));
		if (last.includes("you are @alpha")) {
			await release.promise;
			return say("[done] member result 9801");
		}
		turns++;
		if (turns === 1) return plan;
		if (turns === 2)
			return swarm({
				action: "start",
				goal: "name",
				workers: [{ name: "alpha", task: "choose a name", role: "reviewer" }],
			});
		if (turns === 3) return say("Working");
		const section = req.messages.findLast((m) => m.role === "system" && m.sections?.goal !== undefined);
		offered = section?.role !== "system" || section.sections?.goal !== null;
		return say("Report received.");
	};
	h.respond(Array.from({ length: 6 }, () => step));
	await send("/goal /swarm Name --rounds 3");
	try {
		const initial = await eventually(
			() => open.durable.snapshot(Goals, root.id, ctx),
			(b) => b?.current?.phase === "limited" || b?.current?.phase === "waiting",
		);
		assert.equal(initial?.current?.phase, "limited");
	} finally {
		release.resolve();
	}
	const result = (await eventually(read, () => turns >= 4)).current!;
	assert.equal(offered, false);
	assert.equal(result.phase, "limited");
	assert.equal(result.turns, 3);
});

it("the live fixture permits sandbox arithmetic but refuses a nested writer before dispatch", async (t) => {
	const { send, h, read } = await setup(t, ["swarm", "subagents"], true);
	h.respond([
		fauxAssistantMessage([fauxToolCall("codemode", { code: "return 37*13" })], { stopReason: "toolUse" }),
		swarm({
			action: "start",
			goal: "fixture guard",
			workers: [{ name: "alpha", role: "implementer", task: "do nothing", writes: true }],
		}),
		call("block", { summary: "end fixture" }),
	]);
	await send("/goal /swarm check the test policy");
	const item = (await read()).current!;
	assert.equal(item.team, undefined);
	assert.equal(item.receipts[0]?.ok, true);
	assert.match(item.receipts[0]!.summary, /481/);
	assert.equal(item.receipts[1]?.ok, false);
	assert.match(item.receipts[1]!.summary, /Blocked by the live goal fixture/);
});

it("new default checks complete plans without a separate request, even for multiple steps", async (t) => {
	const { h, send, read } = await setup(t);
	let extra = false;
	h.respond([
		call("plan", {
			tasks: [
				{ title: "First", check: "sun" },
				{ title: "Second", check: "set" },
			],
		}),
		record,
		call("record", { task: 2, summary: "set" }),
		submit,
		say("sunset"),
		() => {
			extra = true;
			return say("unexpected review");
		},
	]);
	await send("/goal Explain the sunset");
	const result = (await read()).current!;
	assert.equal(result.policy.review, "quick");
	assert.ok(result.answer);
	assert.ok(!result.events.some((e) => e.text === "Reviewing evidence"), "no second phase for local acceptance");
	assert.equal(result.phase, "complete");
	assert.equal(extra, false);
});
it("a requested team cannot be silently skipped if its plugin is absent", async (t) => {
	const { h, send, read } = await setup(t);
	h.respond([plan, record, submit, say("sunset")]);
	await send("/goal /swarm Find a name");
	const result = (await read()).current!;
	assert.equal(result.phase, "blocked");
	assert.match(result.note, /unavailable/);
});

it("rechecks independent file proofs after an edit and invalidates the file that changed", async (t) => {
	const { h, send, read, server } = await setup(t, ["tools"]);
	for (const path of ["a", "b"]) await writeFile(join(server.home, path), "old");
	h.respond([
		call("plan", { tasks: ["a", "b"].map((title) => ({ title, proof: "file", check: "old" })) }),
		call("record", { task: 1, summary: "old", files: ["a"] }),
		call("record", { task: 2, summary: "old", files: ["b"] }),
		fauxAssistantMessage([fauxToolCall("write", { path: "b", content: "changed" })], { stopReason: "toolUse" }),
		call("block", { summary: "b no longer matches" }),
	]);
	await send("/goal Check two files");
	const g = (await read()).current!;
	assert.equal(g.phase, "blocked");
	assert.equal(g.current, 2);
	assert.equal(g.tasks[0]?.evidence?.revision, g.revision);
	assert.notEqual(g.tasks[1]?.evidence?.revision, g.revision);
});

it("cannot cite a read that raced a write in the same tool round", async (t) => {
	const { h, send, read, server } = await setup(t, ["tools"]);
	await writeFile(join(server.home, "theme.txt"), "sunset");
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	h.respond([
		call("plan", { tasks: [{ title: "Theme", check: "Report the final value", proof: "result" }] }),
		fauxAssistantMessage(
			[fauxToolCall("read", { path: "theme.txt" }), fauxToolCall("write", { path: "theme.txt", content: "rain" })],
			{ stopReason: "toolUse" },
		),
		async () => {
			const g = (await open.durable.snapshot(Goals, root.id, ctx))!.current!;
			const proof = g.receipts.find((r) => r.tool === "read");
			assert.ok(proof?.ok);
			return call("record", { task: 1, summary: "old value", sources: [proof.id] });
		},
		call("block", { summary: "Recheck after the edit" }),
	]);
	await send("/goal Report theme");
	const result = (await read()).current!;
	assert.equal(result.phase, "blocked");
	assert.equal(result.current, 1);
	assert.ok(h.results().some((row) => row.isError));
});

const script = (code: string) => fauxAssistantMessage([fauxToolCall("codemode", { code })], { stopReason: "toolUse" });
const readTheme = 'await tools.read({path:"theme.txt"})';

it("keeps results from separate read-only scripts available together", async (t) => {
	const { h, send, read, server } = await setup(t, ["tools"]);
	await writeFile(join(server.home, "theme.txt"), "sunset");
	await writeFile(join(server.home, "font.txt"), "serif");
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	h.respond([
		call("plan", { tasks: [{ title: "Style", check: "Read both files", proof: "result" }] }),
		script(`return ${readTheme}`),
		script('return await tools.read({path:"font.txt"})'),
		async () => {
			const g = (await open.durable.snapshot(Goals, root.id, ctx))!.current!;
			return call("record", { task: 1, summary: "sunset, serif", sources: g.receipts.map((r) => r.id) });
		},
		submit,
		say("sunset, serif"),
	]);
	await send("/goal Report both style settings");
	const g = (await read()).current!;
	assert.equal(g.phase, "complete");
	assert.equal(g.tasks[0]?.evidence?.sources.length, 2);
});

for (const [kind, action, next] of [
	["a file write", 'await tools.write({path:"theme.txt",content:"rain"})', 2],
	["an unclassified command", 'await tools.bash({command:"echo rain"})', 1],
] as const) {
	it(`cannot cite a nested read followed by ${kind} in one script`, async (t) => {
		const { h, send, read, server } = await setup(t, ["tools"]);
		await writeFile(join(server.home, "theme.txt"), "sunset");
		await writeFile(join(server.home, "font.txt"), "serif");
		const open = await h.harness(ctx);
		const root = await open.durable.root(ctx);
		h.respond([
			call("plan", {
				tasks: [
					{ title: "Font", check: "Unchanged font", proof: "file" },
					{ title: "Theme", check: "Current theme", proof: "result" },
				],
			}),
			call("record", { task: 1, summary: "serif", files: ["font.txt"] }),
			script(`const old = ${readTheme}; ${action}; return old`),
			async () => {
				const g = (await open.durable.snapshot(Goals, root.id, ctx))!.current!;
				return call("record", { task: 2, summary: "sunset", sources: [g.receipts[0]!.id] });
			},
			call("block", { summary: "Need a fresh read" }),
		]);
		await send("/goal Check style after a script");
		const g = (await read()).current!;
		assert.equal(g.receipts[0]?.ok, true);
		assert.match(g.receipts[0]!.summary, /sunset/);
		assert.equal(g.tasks[1]?.evidence, undefined);
		assert.equal(g.current, next, "only a known file edit can preserve the unrelated font proof");
		assert.equal(h.results().filter((r) => r.isError).length, 1);
	});
}

it("uses only the requested team provider and fails closed for a duplicate command", () => {
	const source = (command: string) => ({
		name: command,
		team: { command, receipt: () => undefined },
		read: async () => undefined,
	});
	const team = source("swarm"),
		other = source("other");
	assert.equal(teamSource([team, other]), team);
	assert.equal(teamSource([other, team]), team);
	assert.equal(teamSource([other]), undefined);
	assert.equal(teamSource([team, source("swarm")]), undefined);
});

it("a delivered correction invalidates a read even before it was recorded as evidence", async (t) => {
	const { h, send, read, server } = await setup(t, ["tools"]);
	const file = join(server.home, "theme.txt");
	await writeFile(file, "sunset");
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	const correction = "I changed theme.txt. Read it again before answering.";
	h.respond([
		call("plan", { tasks: [{ title: "Read", check: "Current theme", proof: "result" }] }),
		fauxAssistantMessage([fauxToolCall("read", { path: "theme.txt" })], { stopReason: "toolUse" }),
		async () => {
			await writeFile(file, "rain");
			await send(correction);
			return say("I will check");
		},
		async () => {
			const g = (await open.durable.snapshot(Goals, root.id, ctx))!.current!;
			return call("record", { task: 1, summary: "sunset", sources: [g.receipts[0]!.id] });
		},
		call("block", { summary: "Need new proof" }),
	]);
	await send("/goal Check the current theme");
	const g = (await read()).current!;
	assert.ok(g.amendments.includes(correction), JSON.stringify(g));
	assert.equal(g.current, 1);
	assert.equal(g.tasks[0]?.evidence, undefined);
	assert.ok(h.results().some((r) => r.isError));
});

it("a delayed goal stop cannot cancel a replacement run or withdraw its pending input", async (t) => {
	const { h, send, read, server } = await setup(t);
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	const first = Promise.withResolvers<void>();
	const second = Promise.withResolvers<void>();
	const finish = Promise.withResolvers<void>();
	const answer = Promise.withResolvers<void>();
	h.respond([
		async () => {
			first.resolve();
			await finish.promise;
			return say("first");
		},
		async (_request, options) => {
			second.resolve();
			options?.signal?.addEventListener("abort", () => answer.reject(new Error("wrong run stopped")));
			await answer.promise;
			return say("second");
		},
		say("follow-up"),
	]);
	await send("/goal First --rounds 1");
	await first.promise;
	const author = { kind: "person", name: "Tester", person: (await owner(server, ctx)).person } as const;
	const text = "/goal clear --id 1";
	const lookup = open.durable.conversation.bind(open.durable);
	const stopping = Promise.withResolvers<void>();
	const resume = Promise.withResolvers<void>();
	// The command has committed. Hold the stop just before it obtains the conversation to abort.
	open.durable.conversation = async (...args) => {
		open.durable.conversation = lookup;
		stopping.resolve();
		await resume.promise;
		return lookup(...args);
	};
	const clear = command.run(open, root, text, { ...inputDraft(author, text, []), requestId: uuidv7() }, ctx);
	try {
		await stopping.promise;
		finish.resolve();
		await root.waitForIdle(ctx);
		await send("/goal Second --rounds 1");
		await second.promise;
		const queued = await root.submit({ type: "input", content: "queued", whenBusy: "followUp" }, ctx);
		resume.resolve();
		await clear;
		assert.equal((await open.durable.snapshot(StopsDoc, root.id, ctx))?.count ?? 0, 0);
		assert.equal((await open.durable.snapshot(Goals, root.id, ctx))?.current?.phase, "active");
		answer.resolve();
		assert.equal((await queued.wait(ctx)).status, "done");
		assert.equal((await read()).current?.phase, "limited");
	} finally {
		open.durable.conversation = lookup;
		resume.resolve();
		answer.resolve();
		finish.resolve();
	}
});

it("finishes a committed cancellation after the caller leaves, and never repeats it on retry", async (t) => {
	const { h, send, read, server } = await setup(t);
	const entered = Promise.withResolvers<void>();
	const stopped = Promise.withResolvers<void>();
	h.respond([
		(_r, options) => {
			entered.resolve();
			return new Promise<never>((_resolve, reject) =>
				options?.signal?.addEventListener(
					"abort",
					() => {
						stopped.resolve();
						reject(new Error("cancelled"));
					},
					{ once: true },
				),
			);
		},
	]);
	await send("/goal First");
	await entered.promise;
	const open = await h.harness(ctx);
	const root = await open.durable.root(ctx);
	const run = (await open.durable.snapshot(LiveDoc, root.id, ctx))!.run!;
	const caller = withCancel(ctx);
	const text = "/goal clear --id 1";
	const author = { kind: "person", name: "Tester", person: (await owner(server, ctx)).person } as const;
	const draft = { ...inputDraft(author, text, []), requestId: uuidv7() };
	let stops = 0;
	const harness = {
		...open,
		ready: async (context: typeof ctx) => {
			stops++;
			caller.cancel();
			await open.ready(context);
		},
	};
	const first = await command.run(harness, root, text, draft, caller.context);
	await stopped.promise;
	assert.equal((await read()).history[0]?.phase, "cancelled");
	assert.equal(await command.run(harness, root, text, draft, ctx), first);
	assert.equal(stops, 1);
	const next = Promise.withResolvers<void>();
	const finish = Promise.withResolvers<void>();
	h.respond([
		async () => {
			next.resolve();
			await finish.promise;
			return say("second");
		},
	]);
	await send("/goal Second --rounds 1");
	await next.promise;
	try {
		await stopConversation(open, ROOT_CONVERSATION, ctx, { first: run.inputs[0], taskId: run.taskId });
		assert.equal((await open.durable.snapshot(Goals, root.id, ctx))?.current?.phase, "active");
	} finally {
		finish.resolve();
	}
	assert.equal((await read()).current?.phase, "limited");
});

it("preserves the team receiver when decoding a provider's receipt", () => {
	const team = {
		command: "swarm",
		receipt() {
			return { operation: this.command };
		},
	};
	const service = links([{ name: "provider", team, read: async () => undefined }]);
	assert.equal(service.team?.receipt("start", {}, true)?.operation, "swarm");
});
