// Exercise the session worker, real carrier tasks and their persistence across restart.

import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { it } from "node:test";
import { fileURLToPath } from "node:url";
import type { FauxResponseFactory } from "@earendil-works/pi-ai";
import { BACKGROUND_CONTEXT as ctx, until, uuidv7 } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { INPUT_ENTRY, inputMentions } from "@earendil-works/pi-roam/v1/harness";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import {
	ids,
	owner,
	ROOT_CONVERSATION,
	TEST_MODEL_PROVIDER,
	testHarness,
	testServer,
} from "@earendil-works/pi-roam/v1/testing";
import { fauxAssistantMessage, fauxText, fauxToolCall } from "@earendil-works/pi-roam/v1/worker";
import { Expansion } from "@earendil-works/pi-roam/v1/worker/mentions";
import { SubagentRuntime } from "@earendil-works/pi-roam/v1/worker/subagents";
import { eventually } from "../../../test/until.ts";
import { readPage } from "../channels.ts";
import { monitorAt, STALL_MS } from "../stalls.ts";
import { displayState, runStatus, SwarmLink, targetsOf, visiblePosts } from "../swarm.ts";
import { SwarmArchive, SwarmDoc } from "../swarm-doc.ts";
import { monitor, pause, postMessage, resume } from "../swarm-runtime.ts";

const plugins = ["subagents", "swarm", "prompt", "mentions", "environments"].map((name) =>
	fileURLToPath(new URL(`../../${name}/`, import.meta.url)),
);
const say = (text: string) => fauxAssistantMessage([fauxText(text)]);
const swarm = (args: object) =>
	fauxAssistantMessage(
		[fauxToolCall("codemode", { code: `return await tools.pi__subagents__tools__swarm(${JSON.stringify(args)})` })],
		{ stopReason: "toolUse" },
	);
it("swarm persists assignments, reports, targeted messages and group controls", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);

	const h = await testHarness(server, { plugins, settings: "agent thing" }, ctx);
	t.after(async () => {
		await h.close(ctx);
		await server.close(ctx);
	});
	const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
	const running = Promise.withResolvers<void>();
	const stopped = Promise.withResolvers<void>();
	const step: FauxResponseFactory = (request, opts) => {
		const last = request.messages.at(-1)!;
		const text = JSON.stringify(last.content);
		if (text.includes("start-team"))
			return swarm({
				action: "start",
				title: "Test",
				goal: "verify",
				workers: [
					{ name: "check", title: "Test changes", task: "test it" },
					{ name: "review", task: "read it\nInternal instructions", channel: "qa" },
				],
			});
		if (text.includes("you are @check")) return say("[done] checked");
		if (text.includes("you are @review")) return say("Waiting for details.\n\n[waiting] input");
		if (text.includes("Swarm resumed")) return say("[done] resumed");
		if (text.includes("@review slow")) {
			running.resolve();
			return new Promise<never>((_resolve, reject) =>
				opts?.signal?.addEventListener(
					"abort",
					() => {
						stopped.resolve();
						reject(new Error("stopped"));
					},
					{ once: true },
				),
			);
		}
		if (text.includes("@review relay"))
			return fauxAssistantMessage(
				[
					fauxToolCall("codemode", {
						code: 'return await tools.pi__subagents__tools__post_message({text:"@check confirm"})',
					}),
				],
				{ stopReason: "toolUse" },
			);
		if (text.includes("@check confirm")) return say("[done] cross-channel");
		if (text.includes("@review again")) return say("[done] again");
		if (text.includes("add-helper")) return swarm({ action: "add", workers: [{ name: "helper", task: "assist" }] });
		if (text.includes("you are @helper")) return say("[done] assisted");
		if (text.includes("finish-team")) return swarm({ action: "finish", summary: "verified" });
		return say("ack");
	};
	h.respond(Array.from({ length: 40 }, () => step));
	await h.ask("start-team", ctx);
	const first = await eventually(
		read,
		(b) => b?.members.length === 2 && b.members.every((m) => m.state !== "working"),
	);
	assert.equal(first?.posts.filter((p) => p.kind === "result").length, 2);
	await h.restart(ctx);
	const team = (await h.host.registry(SubagentRuntime, ctx)).value!;
	assert.equal((await read())!.members[0]!.state, "done");
	assert.deepEqual(targetsOf("@#qa @review @check example@unknown.com", first!), ["coordinator", "review", "check"]);
	assert.deepEqual(targetsOf("@all", first!), ["coordinator", "check", "review"]);
	assert.equal(
		visiblePosts(first!, "check", 0).some((p) => p.channel === "qa"),
		false,
	);
	assert.equal(visiblePosts(first!, "coordinator", 0, true).length, 2);
	await (await h.harness(ctx)).durable.waitForIdle(ctx);
	const later = Date.now() + 200000;
	await monitor(team, ctx, later);
	await monitor(team, ctx, later + 200000);
	assert.equal((await read())!.posts.filter((p) => p.kind === "alert").length, 1);
	await pause(team, 1, ctx);
	assert.equal((await read())!.phase, "paused");
	assert.equal(
		(await read())!.members.some((m) => m.notified),
		false,
	);
	const author = { kind: "conversation" as const, conversation: first!.coordinator, name: "main" };
	await assert.rejects(postMessage(team, 1, author, "@review again", "main", ctx));
	await resume(team, 1, author, ctx);
	await eventually(read, (b) => b?.members[1]?.state === "done");
	const posted = await postMessage(team, 1, author, "@review again", "main", ctx);
	assert.deepEqual(posted.targets, ["review"]);
	const end = await eventually(read, (b) => b?.posts.at(-1)?.text === "[done] again");
	assert.equal(end?.posts.filter((p) => p.agent === "check").length, 1);
	await postMessage(team, 1, author, "@review relay", "main", ctx);
	const relay = await eventually(
		read,
		(b) =>
			b?.members.every((m) => m.state === "done") === true && b.posts.some((p) => p.text === "[done] cross-channel"),
	);
	const sent = relay!.posts.find((p) => p.agent === "review" && p.kind === "message");
	assert.equal(sent?.channel, "qa");
	assert.deepEqual(sent?.targets, ["check"]);
	assert.equal(visiblePosts(relay!, "check", sent!.seq - 1, true)[0]?.text, "@check confirm");
	await h.ask("add-helper", ctx);
	await eventually(read, (b) => b?.members[2]?.state === "done");
	await h.ask("finish-team", ctx);
	assert.equal((await read())!.phase, "finished");
	await h.ask("start-team", ctx);
	const next = await read();
	assert.equal(next?.id, 2);
	// A tool post has no caller-supplied run. An old member cannot impersonate its replacement.
	await assert.rejects(
		postMessage(
			team,
			undefined,
			{ kind: "conversation", conversation: first!.members[1]!.conversation },
			"stale",
			"qa",
			ctx,
		),
		/Not a member/,
	);
	await eventually(read, (b) => b?.members[1]?.state === "waiting");
	await postMessage(team, 2, author, "@review slow", "main", ctx);
	await running.promise;
	// Active generation can legitimately outlast the board monitor's threshold.
	const beforePoll = (await read())!;
	await monitor(team, ctx, Date.now() + 200000);
	const live = (await read())!;
	assert.equal(
		live.posts.some((p) => p.kind === "alert"),
		false,
	);
	assert.equal(live.members[1]?.notified, false);
	assert.equal(live.members[1]?.last, beforePoll.members[1]?.last);
	const review = { ...author, conversation: live.members[1]!.conversation, name: "review" };
	await postMessage(team, 2, review, "[blocked] still running", "qa", ctx);
	assert.equal((await read())!.members[1]?.state, "blocked");
	await monitor(team, ctx, Date.now() + 200000);
	assert.equal((await read())!.posts.at(-1)?.kind, "message");
	const followup = await postMessage(team, 2, author, "@review continue", "main", ctx);
	const waiting = await (await h.harness(ctx)).durable.commit(
		async (tx) => readPage((await tx.doc(SwarmDoc)).current!, "coordinator", { since: followup.seq }, true),
		ctx,
	);
	assert.equal(waiting.parked, true);
	await pause(team, 2, ctx);
	await stopped.promise;
	const paused = (await read())!;
	assert.equal(runStatus(paused), "paused");
	assert.equal(displayState(paused.phase, paused.members[1]!.state), "paused");
	assert.equal(displayState(paused.phase, paused.members[0]!.state), "done");
	assert.equal(paused.readers?.find((r) => r.name === "coordinator")?.wait, undefined);
	await resume(team, 2, author, ctx);
	const final = await eventually(read, (b) => b?.members[1]?.state === "done");
	assert.equal(final?.posts.filter((p) => p.kind === "result" && p.state === "stopped").length, 0);
	assert.equal(final?.posts.filter((p) => p.agent === "check").length, 1);

	await assert.rejects(postMessage(team, 1, author, "@review again", "main", ctx));
	const archive = await (await h.harness(ctx)).durable.snapshot(SwarmArchive, ctx);
	assert.equal(archive?.runs[0]?.posts.at(-1)?.text, "verified");
	const root = await (await h.harness(ctx)).durable.root(ctx);
	const links = (await root.entries({ order: "ascending" }, 200, undefined, ctx)).items.filter(
		(entry) => entry.kind === SwarmLink.kind,
	);
	const brief = {
		goal: "verify",
		assignments: [
			{ name: "check", title: "Test changes" },
			{ name: "review", title: "read it" },
		],
	};
	assert.deepEqual(
		links.map(({ data }) => data),
		[
			{ id: 1, pending: true, brief },
			{ id: 1, brief },
			{ id: 2, pending: true, brief },
		],
	);
	assert.ok(links.every((entry) => entry.model === undefined));
	assert.deepEqual(h.errors, []);
});

it("reserves /swarm once and keeps the local /skill:swarm accessible across restart", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const dir = join(server.home, "project");
	const local = join(dir, ".pi/skills/swarm");
	await mkdir(local, { recursive: true });
	await writeFile(join(local, "SKILL.md"), "---\ndescription: A local skill.\n---\nCustom team");
	const one = await server.host.get(OneThing, { kind: ThisDevice.name }, ctx);
	const machine = (await until(one.thing, (v) => v !== "", ctx)) as MachineId;
	one.release();
	const h = await testHarness(
		server,
		{ plugins, location: { machine, folder: ids.folder(dir) }, settings: "agent thing" },
		ctx,
	);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const { person } = await owner(server, ctx);
	async function send(text: string) {
		h.respond([say("OK")]);
		const harness = await h.harness(ctx);
		await h.host.root(async (context) => {
			const expansion = await context.get(Expansion, {});
			await harness.submit(
				undefined,
				{
					text,
					requestId: uuidv7(),
					author: { kind: "person", person, name: "Tester" },
					mentions: (deadline, c) =>
						expansion.expand({ conversation: ROOT_CONVERSATION, text, mentions: [], deadline }, c),
				},
				context,
			);
		}, ctx);
		await harness.durable.waitForIdle(ctx);
		const root = await harness.durable.root(ctx);
		const entry = (await root.entries({ order: "ascending" }, 100, undefined, ctx)).items
			.filter((e) => e.kind === INPUT_ENTRY)
			.at(-1)!;
		assert.equal(inputMentions(entry).length, 1);
		return JSON.stringify(entry.model);
	}
	const native = await send("/swarm Review");
	assert.equal(native.match(/You coordinate an AmazMe swarm/g)?.length, 1);
	assert.doesNotMatch(native, /Custom team/);
	await h.restart(ctx);
	const custom = await send("/skill:swarm Review");
	assert.match(custom, /Custom team/);
	assert.doesNotMatch(custom, /You coordinate an AmazMe swarm/);
});

it("a launch without Git access leaves no phantom workers or active run and can be retried", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const h = await testHarness(server, { plugins, settings: "agent thing" }, ctx);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const start = (workspace: string) =>
		swarm({ action: "start", goal: "Review", workers: [{ name: "review", task: "Verify", workspace }] });
	h.respond([start("worktree"), say("No checkout.")]);
	await h.ask("Start an isolated run", ctx);
	const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
	const failed = await read();
	assert.equal(failed?.phase, "finished");
	const root = await (await h.harness(ctx)).durable.root(ctx);
	const markers = (await root.entries({ order: "ascending" }, 100, undefined, ctx)).items.filter(
		(item) => item.kind === SwarmLink.kind,
	);
	assert.equal(markers.length, 2);
	assert.ok(
		markers[0]!.data &&
			typeof markers[0]!.data === "object" &&
			"pending" in markers[0]!.data &&
			markers[0]!.data.pending,
	);
	assert.deepEqual(markers[1]!.data, { id: 1 });
	assert.equal(failed?.members.length, 0);
	assert.equal(runStatus({ ...failed!, phase: "live" }), "failed");
	assert.equal(failed?.posts.at(-1)?.kind, "alert");
	assert.match(failed!.posts.at(-1)!.text, /review/);
	await h.restart(ctx);
	h.respond([start("inherit"), say("[done] review"), say("[done] review"), say("ok")]);
	await h.ask("Retry as a reader", ctx);
	const next = await eventually(read, (b) => b?.members[0]?.state === "done");
	assert.equal(next?.id, 2);
	assert.deepEqual(h.errors, []);
});

it("forks a settled member, preserves subscriptions across restart and wakes any-post listeners once", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const h = await testHarness(server, { plugins, settings: "agent thing" }, ctx);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
	const initial = (await h.host.registry(SubagentRuntime, ctx)).value!;
	const settings = await until(initial.sources.settings, (value) => value?.known === true, ctx);
	assert.ok(settings?.known && settings.model);
	const memberModel = { ...settings.model, model: ids.model("faux-thinking") };
	assert.notEqual(settings.model.model, memberModel.model);
	let inherited = false;
	const step: FauxResponseFactory = (req) => {
		const text = JSON.stringify(req.messages.at(-1)?.content);
		if (text.includes("begin review"))
			return swarm({
				action: "start",
				goal: "Review",
				workers: [{ name: "alpha", task: "Review", channel: "qa", model: memberModel }],
			});
		if (text.includes("you are @alpha")) return say("[done] marker-from-first-review");
		if (text.includes("test-channels"))
			return fauxAssistantMessage(
				[
					fauxToolCall("codemode", {
						code: `
 const channel=(op)=>tools.pi__subagents__tools__swarm({action:"channel",op,channel:"docs",name:"beta"});
 await channel("create");
 await channel("subscribe");
 const members=await tools.pi__subagents__tools__read_board({status:true});
 await channel("unsubscribe");
 const archived=await channel("archive");
 return {members,archived};`,
					}),
				],
				{ stopReason: "toolUse" },
			);
		if (text.includes("copy review"))
			return swarm({
				action: "add",
				workers: [{ name: "beta", task: "Continue", channels: ["qa", "api"], fork: "alpha" }],
			});
		if (text.includes("you are @beta")) {
			inherited = JSON.stringify(req.messages.slice(0, -1)).includes("marker-from-first-review");
			return fauxAssistantMessage(
				[
					fauxToolCall("codemode", {
						code: "const a=await tools.pi__subagents__tools__read_board({since:0});return await tools.pi__subagents__tools__swarm_wait({since:a.next,mentions_only:false})",
					}),
				],
				{ stopReason: "toolUse" },
			);
		}
		if (text.includes("new finding")) return say("[done] handled");
		if (text.includes("parked")) return say("[waiting] next finding");
		return say("OK");
	};
	h.respond(Array.from({ length: 24 }, () => step));
	await h.ask("begin review", ctx);
	await eventually(read, (b) => b?.members[0]?.state === "done");
	await (await h.harness(ctx)).durable.waitForIdle(ctx);
	await h.ask("copy review", ctx);
	await (await h.harness(ctx)).durable.waitForIdle(ctx);
	const b = await eventually(read, (b) => !!b?.members[1] && b.members[1].state !== "working");
	assert.equal(b?.members[1]?.fork, "alpha", JSON.stringify(b?.posts.slice(-2)));
	assert.ok(inherited);
	assert.equal(b.readers?.find((r) => r.name === "beta")?.wait?.mentions, false, JSON.stringify(b));
	await h.restart(ctx);
	const team = (await h.host.registry(SubagentRuntime, ctx)).value!;
	const restored = await until(team.sources.settings, (value) => value?.known === true, ctx);
	assert.ok(restored?.known);
	assert.deepEqual(restored.conversations.get(b.members[1]!.conversation)?.model, memberModel);
	const author = { kind: "conversation" as const, conversation: b.coordinator, name: "main" };
	await assert.rejects(postMessage(team, 1, author, "@#main hi", "main", ctx), /@all/);
	assert.deepEqual((await postMessage(team, 1, author, "not relevant", "other", ctx)).targets, []);
	assert.deepEqual((await postMessage(team, 1, author, "new finding", "api", ctx)).targets, ["beta"]);
	assert.deepEqual((await postMessage(team, 1, author, "extra", "api", ctx)).targets, []);
	const end = await eventually(read, (b) => b?.posts.some((p) => p.text === "[done] handled") === true);
	assert.equal(end?.posts.filter((p) => p.text === "[done] handled").length, 1);
	await (await h.harness(ctx)).durable.waitForIdle(ctx);
	await h.ask("test-channels", ctx);
	const result = h.results().at(-1);
	assert.ok(result && !result.isError, result?.text);
	assert.match(result.text, /"channels":\["qa","api","docs"\]/);
	assert.ok((await read())?.rooms?.some((r) => r.name === "docs" && r.archived));
	await assert.rejects(postMessage(team, 1, author, "invalid", "docs", ctx), /archived/);
	assert.deepEqual(h.errors, []);
});

it("automatically retries a missed handoff once and escalates the still-blocked chain after restart", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const h = await testHarness(server, { plugins, settings: "agent thing" }, ctx);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
	let retries = 0;
	const step: FauxResponseFactory = (req) => {
		const text = JSON.stringify(req.messages.at(-1)?.content);
		if (text.includes("review-test"))
			return swarm({
				action: "start",
				goal: "Review",
				workers: [
					{ name: "check", task: "Review @author" },
					{ name: "author", task: "Report" },
				],
			});
		if (text.includes("you are @author")) return say("[done] Verified");
		if (text.includes("you are @check")) return say("[waiting] @author");
		if (text.includes("Check handoff #")) {
			retries++;
			return say("[waiting] @author");
		}
		return say("OK");
	};
	h.respond(Array.from({ length: 28 }, () => step));
	await h.ask("review-test", ctx);
	await eventually(read, (b) => b?.members.length === 2 && b.members.every((m) => m.state !== "working"));
	// Move only the durable deadline. The live observer must arm its own timer, including
	// after the worker reopens the board without another start command.
	const expireCheck = async () => {
		const { durable } = await h.harness(ctx);
		await durable.waitForIdle(ctx);
		await durable.commit(async (tx) => {
			const board = (await tx.doc(SwarmDoc)).current!;
			const check = board.members.find((m) => m.name === "check")!;
			assert.equal(check.state, "waiting");
			check.last = Date.now() - STALL_MS - 1;
		}, ctx);
	};
	assert.ok((await read())?.posts.some((p) => p.agent === "author" && p.state === "done"));
	await expireCheck();
	await eventually(
		read,
		(b) => b?.members.some((m) => m.name === "check" && !!m.retry && m.state === "waiting") === true,
	);
	await (await h.harness(ctx)).durable.waitForIdle(ctx);
	await h.restart(ctx);
	await expireCheck();
	await eventually(read, (b) => b?.posts.some((p) => p.kind === "alert") === true);
	await (await h.harness(ctx)).durable.waitForIdle(ctx);
	assert.equal(monitorAt(await read()), undefined, "no automatic check remains after escalation");
	assert.equal(retries, 1);
	const alerts = (await read())!.posts.filter((p) => p.kind === "alert");
	assert.equal(alerts.length, 1);
	assert.match(alerts[0]!.text, /@check.*@author.*retry #/);
	assert.deepEqual(h.errors, []);
});

it("two parked listeners stay asleep until actual news, including after restart", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const h = await testHarness(server, { plugins, settings: "agent thing" }, ctx);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
	let unexpected = 0;
	const step: FauxResponseFactory = (req) => {
		const text = JSON.stringify(req.messages.at(-1)?.content);
		if (text.includes("start-watch"))
			return swarm({ action: "start", goal: "Observe", workers: [{ name: "red", task: "Watch" }] });
		if (text.includes("add-watch")) return swarm({ action: "add", workers: [{ name: "blue", task: "Watch" }] });
		if (text.includes("report-watch"))
			return swarm({ action: "add", workers: [{ name: "reporter", task: "Finish" }] });
		if (text.includes("you are @reporter")) return say("[done] Complete");
		if (text.includes("you are @"))
			return fauxAssistantMessage(
				[
					fauxToolCall("codemode", {
						code: "const page=await tools.pi__subagents__tools__read_board({});return await tools.pi__subagents__tools__swarm_wait({since:page.next,mentions_only:false})",
					}),
				],
				{ stopReason: "toolUse" },
			);
		if (text.includes("Swarm result #")) {
			if (!text.includes("@reporter")) unexpected++;
			return say("[done] received");
		}
		if (text.includes("parked")) return say("[waiting] watching");
		if (text.includes("deliver now")) return say("[done] received");
		return say("OK");
	};
	h.respond(Array.from({ length: 25 }, () => step));
	for (const [i, command] of ["start-watch", "add-watch"].entries()) {
		await h.ask(command, ctx);
		await eventually(read, (b) => b?.members[i]?.state === "waiting");
		await (await h.harness(ctx)).durable.waitForIdle(ctx);
	}
	await h.restart(ctx);
	const b = (await read())!;
	assert.equal(unexpected, 0);
	assert.deepEqual(
		b.readers?.filter((r) => r.wait).map((r) => r.name),
		["red", "blue"],
	);
	const team = (await h.host.registry(SubagentRuntime, ctx)).value!;
	await h.ask("report-watch", ctx);
	const completed = await eventually(
		read,
		(b) => b?.members.length === 3 && b.members.every((m) => m.state === "done"),
	);
	assert.equal(unexpected, 0);
	assert.equal(completed?.posts.filter((p) => p.text === "[done] received").length, 2);
	const author = { kind: "conversation" as const, conversation: b.members[0]!.conversation, name: "red" };
	const post = await postMessage(team, undefined, author, "@all deliver now", "main", ctx);
	assert.deepEqual(post.targets, ["coordinator", "blue", "reporter"]);
	const durable = (await h.harness(ctx)).durable;
	const root = await durable.root(ctx);
	assert.ok(await durable.commit((tx) => tx.submissionByRequest(root.id, `swarm:${b.id}:${post.seq}`), ctx));
	await eventually(read, (b) => b?.posts.filter((p) => p.text === "[done] received").length === 4);
	assert.deepEqual(h.errors, []);
});

it("delivers a dependency that finished between the reviewer's initial read and its waiting report", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const h = await testHarness(server, { plugins, settings: "agent thing" }, ctx);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
	const release = Promise.withResolvers<void>();
	let reviews = 0;
	const step: FauxResponseFactory = async (req) => {
		const text = JSON.stringify(req.messages.at(-1)?.content);
		if (text.includes("race-start"))
			return swarm({
				action: "start",
				goal: "Check",
				workers: [
					{ name: "audit", role: "verifier", task: "Inspect", dependencies: ["author"] },
					{ name: "author", task: "Deliver" },
				],
			});
		if (text.includes("you are @audit")) {
			await release.promise;
			return say("[waiting] @author");
		}
		if (text.includes("you are @author")) return say("[done] complete");
		if (text.includes("Dependencies ready at #")) {
			reviews++;
			return say("[done] verified");
		}
		return say("OK");
	};
	h.respond(Array.from({ length: 15 }, () => step));
	const begin = h.ask("race-start", ctx);
	await eventually(read, (b) => b?.members[1]?.state === "done");
	release.resolve();
	await begin;
	const finished = await eventually(read, (b) => b?.members[0]?.state === "done");
	assert.equal(reviews, 1);
	assert.equal(finished?.posts.filter((p) => p.text === "[done] verified").length, 1);
	assert.deepEqual(h.errors, []);
});

it("keeps nested work within the member's brief and publishes only the member's verified result", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const h = await testHarness(server, { plugins, settings: "agent thing" }, ctx);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
	let childInput = "";
	let memberReceived = false;
	const step: FauxResponseFactory = (req) => {
		const last = req.messages.at(-1)!;
		const text = JSON.stringify(last.content);
		if (text.includes("start-nested-swarm"))
			return swarm({
				action: "start",
				goal: "Validate the import contract",
				workers: [{ name: "audit", role: "verifier", task: "Review import errors" }],
			});
		if (text.includes("you are @audit"))
			return fauxAssistantMessage(
				[
					fauxToolCall("pi__subagents__tools__spawn", {
						name: "probe",
						task: "Inspect malformed input",
						wait: true,
					}),
				],
				{ stopReason: "toolUse" },
			);
		if (last.role === "user" && text.includes("Inspect malformed input")) {
			childInput = text;
			return say("duplicate-row counterexample");
		}
		if (last.role === "toolResult" && text.includes("duplicate-row counterexample")) {
			memberReceived = true;
			return say("[done] verified the rejection");
		}
		return say("ack");
	};
	h.respond(Array.from({ length: 12 }, () => step));
	await h.ask("start-nested-swarm", ctx);
	const board = await eventually(read, (b) => b?.members[0]?.state === "done");
	assert.ok(memberReceived);
	assert.match(childInput, /Validate the import contract/);
	assert.match(childInput, /Read-only assignment/);
	assert.doesNotMatch(childInput, /Review import errors|post_message|swarm_wait/);
	assert.deepEqual(
		board!.members.map((m) => m.name),
		["audit"],
	);
	assert.deepEqual(
		board!.posts.filter((p) => p.kind === "result").map((p) => p.text),
		["[done] verified the rejection"],
	);
	assert.deepEqual(h.errors, []);
});
