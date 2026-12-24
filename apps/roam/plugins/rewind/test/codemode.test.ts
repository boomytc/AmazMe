// Real sandbox, nested ToolTasks and a disposable Git worktree. Only the model responses are scripted.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { it, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { BACKGROUND_CONTEXT as ctx, until, withTicks } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import {
	ROOT_CONVERSATION as conversation,
	ids,
	owner,
	TEST_MODEL_PROVIDER,
	testHarness,
	testServer,
} from "@earendil-works/pi-roam/v1/testing";
import { fauxAssistantMessage, fauxText, fauxToolCall } from "@earendil-works/pi-roam/v1/worker";
import { RewindSession } from "../contract.ts";
import { REWIND_REF_PREFIX } from "../git-checkpoint.ts";

async function fixture(t: TestContext, extra: string[] = []) {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER, ...extra] }, ctx);
	t.after(() => server.close(ctx));
	const folder = join(server.home, "work");
	await mkdir(folder);
	const git = async (...args: string[]) => (await promisify(execFile)("git", args, { cwd: folder })).stdout.trim();
	await git("init", "-q");
	const path = join(folder, "note.txt");
	await writeFile(path, "before");
	const one = await server.host.get(OneThing, { kind: ThisDevice.name }, ctx);
	const machine = (await until(one.thing, (v) => v !== "", ctx)) as MachineId;
	one.release();
	const h = await testHarness(
		server,
		{
			plugins: [
				fileURLToPath(new URL("../../rewind/", import.meta.url)),
				fileURLToPath(new URL("../../environments/", import.meta.url)),
				...(extra.length ? extra : [fileURLToPath(new URL("../../tools/", import.meta.url))]),
			],
			location: { machine, folder: ids.folder(folder) },
			settings: "agent thing",
		},
		ctx,
	);
	t.after(() => h.close(ctx));
	async function ask(code: string, isError = false) {
		h.respond([
			fauxAssistantMessage([fauxToolCall("codemode", { code })], { stopReason: "toolUse" }),
			fauxAssistantMessage([fauxText("done")]),
		]);
		await h.ask(code, ctx);
		const result = h.results().at(-1);
		assert.equal(result?.tool, "codemode");
		assert.equal(result.isError, isError, result.text);
	}
	return { h, ask, path, git, server };
}

it("does not trust a different plugin's tool named read", async (t) => {
	const replacement = fileURLToPath(new URL("../../../test/plugins/rewind-read/", import.meta.url));
	const { ask, git, h, server } = await fixture(t, [replacement]);
	await ask("return await tools.read({})");
	assert.match(await git("for-each-ref", REWIND_REF_PREFIX), /refs\/amazme-rewind\/cp-/);
	await h.host.root(
		async (context) => {
			const rewind = withTicks(await context.get(RewindSession, { session: h.session }), "configure")!;
			const { turns } = await rewind.snapshot({ conversation }, context);
			assert.equal(turns[0]?.fileBarrier, true);
		},
		ctx,
		{ principal: await owner(server, ctx) },
	);
});

it("defers script checkpoints to the first possible write and restores across read-only turns after restart", async (t) => {
	const { h, ask, path, git, server } = await fixture(t);
	await ask('throw new Error("interrupted")', true);
	await ask('return "tools.write, tools.bash"');
	await ask('return await tools.read({path:"note.txt"})');
	assert.equal(await git("for-each-ref", REWIND_REF_PREFIX), "");
	await ask(`await tools.read({path:"note.txt"});
		await Promise.all([
			tools["wri"+"te"]({path:"note.txt", content:"after"}),
			tools.write({path:"extra.txt", content:"another"})
		])`);
	assert.equal(await readFile(path, "utf8"), "after");
	assert.equal((await git("for-each-ref", REWIND_REF_PREFIX)).split("\n").length, 1);
	await ask('return await tools.bash({command:"echo ok"})');
	await h.restart(ctx);
	await h.host.root(
		async (context) => {
			const rewind = withTicks(await context.get(RewindSession, { session: h.session }), "configure")!;
			const { turns } = await rewind.snapshot({ conversation }, context);
			assert.deepEqual(
				turns.map((t) => t.fileBarrier),
				[true, false, false, true, true],
			);
			assert.deepEqual(
				turns.map((t) => t.checkpoint?.toolName),
				[undefined, undefined, undefined, "write", "bash"],
			);
			const checkpointId = turns[3]!.checkpoint!.id;
			const preview = await rewind.previewRestore({ checkpointId }, context);
			assert.deepEqual(
				preview.files.map((f) => f.path),
				["extra.txt", "note.txt"],
			);
			const restore = (turn: (typeof turns)[number], expectedTree = preview.currentTree) =>
				rewind.prepareBranch(
					{
						conversation,
						atEntryId: turn.beforeEntryId,
						userEntryId: turn.userEntryId,
						restoreCheckpointId: checkpointId,
						expectedTree,
					},
					context,
				);
			await assert.rejects(restore(turns[0]!), /快照已变化/);
			await writeFile(path, "concurrent change");
			await assert.rejects(restore(turns[1]!), /文件已变化/);
			assert.equal((await rewind.snapshot({ conversation }, context)).branches.length, 1);
			await writeFile(path, "after");
			const branch = await restore(turns[1]!);
			assert.notEqual(branch.conversation, conversation);
			assert.equal(await readFile(path, "utf8"), "before");
			const clean = await rewind.previewRestore({ checkpointId }, context);
			assert.equal(clean.clean, true);
			await writeFile(path, "later change");
			await assert.rejects(restore(turns[1]!, clean.currentTree), /文件已变化/);
			const full = await rewind.snapshot({ conversation }, context);
			assert.equal(full.branches.length, 2);
			assert.deepEqual(full.turns[1]!.forkGroup?.conversations, [conversation, branch.conversation]);
			const compact = await rewind.snapshot({ conversation, turnsOnly: true }, context);
			assert.deepEqual(compact.branches, []);
			assert.deepEqual(
				compact.turns,
				full.turns.map((turn) => ({ ...turn, forkGroup: null })),
			);
			assert.equal(compact.hasUndoBackup, true);
			assert.equal(compact.gitRepo, true);
			assert.equal(await readFile(path, "utf8"), "later change");
			await writeFile(path, "before");
			await rewind.undoFileRestore({}, context);
			assert.equal(await readFile(path, "utf8"), "after");
		},
		ctx,
		{ principal: await owner(server, ctx) },
	);
});

it("does not stop a new run or publish a branch if the original run ends during stop readiness", async (t) => {
	const { h, server } = await fixture(t);
	const open = await h.harness(ctx);
	const entered = Promise.withResolvers<void>();
	const finish = Promise.withResolvers<void>();
	const next = Promise.withResolvers<void>();
	const release = Promise.withResolvers<void>();
	let aborted = false;
	h.respond([
		async () => {
			entered.resolve();
			await finish.promise;
			return fauxAssistantMessage([fauxText("first")]);
		},
		async (_request, opts) => {
			next.resolve();
			opts?.signal?.addEventListener("abort", () => {
				aborted = true;
				release.resolve();
			});
			await release.promise;
			return fauxAssistantMessage([fauxText("second")]);
		},
	]);
	const first = h.ask("first", ctx);
	await entered.promise;
	await h.host.root(
		async (context) => {
			const rewind = withTicks(await context.get(RewindSession, { session: h.session }), "configure", "stop")!;
			const turn = (await rewind.snapshot({ conversation }, context)).turns[0]!;
			const ready = open.ready.bind(open);
			const waiting = Promise.withResolvers<void>();
			const resume = Promise.withResolvers<void>();
			open.ready = async (c) => {
				open.ready = ready;
				waiting.resolve();
				await resume.promise;
				await ready(c);
			};
			try {
				const rewindCall = rewind.prepareBranch(
					{ conversation, userEntryId: turn.userEntryId, atEntryId: turn.beforeEntryId },
					context,
				);
				await Promise.race([waiting.promise, rewindCall.then(() => assert.fail("did not wait for stop"))]);
				finish.resolve();
				await first;
				const second = h.ask("second", ctx);
				await next.promise;
				resume.resolve();
				await assert.rejects(rewindCall, /会话正在运行/);
				assert.equal(aborted, false);
				release.resolve();
				await second;
				assert.equal((await rewind.snapshot({ conversation }, context)).branches.length, 1);
			} finally {
				open.ready = ready;
				resume.resolve();
				finish.resolve();
				release.resolve();
			}
		},
		ctx,
		{ principal: await owner(server, ctx) },
	);
});
