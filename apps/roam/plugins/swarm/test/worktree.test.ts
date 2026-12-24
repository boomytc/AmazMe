// Real repositories exercise the worktree lifecycle without touching the checkout that runs the tests.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { it, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import type { FauxResponseFactory } from "@earendil-works/pi-ai";
import { BACKGROUND_CONTEXT as ctx, until } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import { ids, TEST_MODEL_PROVIDER, testHarness, testServer } from "@earendil-works/pi-roam/v1/testing";
import { fauxAssistantMessage, fauxText, fauxToolCall, NodeExecutionEnv } from "@earendil-works/pi-roam/v1/worker";
import { eventually } from "../../../test/until.ts";
import { targetsOf } from "../swarm.ts";
import { SwarmDoc } from "../swarm-doc.ts";
import { manageWorkspace } from "../swarm-workspaces.ts";
import { createWorkspace, operate, planWorkspace } from "../worktree.ts";

const env = new NodeExecutionEnv({ cwd: tmpdir() });
function git(cwd: string, ...args: string[]) {
	return execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
}
function repo(t: TestContext) {
	const dir = mkdtempSync(join(tmpdir(), "amazme git 'test-"));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	const root = join(dir, "source");
	mkdirSync(root);
	git(root, "init", "-q", "-b", "main");
	git(root, "config", "user.name", "Test");
	git(root, "config", "user.email", "test@example.invalid");
	git(root, "config", "commit.gpgsign", "false");
	mkdirSync(join(root, "lib"));
	writeFileSync(join(root, ".gitignore"), ".env\n");
	git(root, "add", ".gitignore");
	commit(root, "lib/shared", "initial");
	return root;
}
function commit(cwd: string, file: string, content: string) {
	writeFileSync(join(cwd, file), content);
	git(cwd, "add", "--", file);
	git(cwd, "commit", "-qm", "Test");
	return git(cwd, "rev-parse", "HEAD");
}
async function create(root: string, name: string) {
	const w = await planWorkspace(env, "machine", join(root, "lib"), name, ctx);
	await createWorkspace(env, w, ctx);
	return w;
}

it("rejects paths with line breaks instead of selecting a sibling repository", async (t) => {
	const root = repo(t);
	renameSync(root, `${root}\r`);
	await assert.rejects(planWorkspace(env, "machine", `${root}\r`, "owner", ctx), /single-line POSIX/);
});

it("plans and creates in the same repository despite inherited Git selectors", async (t) => {
	const root = repo(t);
	const other = repo(t);
	const local = new NodeExecutionEnv({
		cwd: other,
		shellEnv: {
			GIT_DIR: join(other, ".git"),
			GIT_WORK_TREE: other,
			GIT_INDEX_FILE: join(other, ".git", "index"),
			GIT_CONFIG_COUNT: "1",
			GIT_CONFIG_KEY_0: "core.worktree",
			GIT_CONFIG_VALUE_0: other,
		},
	});
	const deadlines = new Set<number>();
	const exec = local.exec.bind(local);
	local.exec = async (command, opts, context) => {
		deadlines.add(opts!.timeout!);
		return exec(command, opts, context);
	};
	const w = await planWorkspace(local, "machine", root, "worker", ctx);
	assert.equal(w.root, git(root, "rev-parse", "--show-toplevel"));
	await createWorkspace(local, w, ctx);
	assert.ok(existsSync(w.path));
	await operate(local, w, "cleanup", ctx);
	assert.deepEqual(deadlines, new Set([15, 120]));
	assert.equal(git(other, "worktree", "list", "--porcelain").match(/^worktree /gm)?.length, 1);
});

it("isolates sibling authors, fast-forwards then merges, removes exactly the integrated branches", async (t) => {
	const root = repo(t);
	const a = await create(root, "alpha"),
		b = await create(root, "beta");
	assert.equal(a.base, b.base);
	assert.equal(readFileSync(join(a.folder, "shared"), "utf8"), "initial");
	for (const w of [a, b]) commit(w.path, w.name, w.name);
	for (const w of [a, b]) {
		assert.equal(existsSync(join(root, w.name)), false);
		await assert.rejects(operate(env, w, "cleanup", ctx), /Unmerged/);
		const inspected = await operate(env, w, "inspect", ctx);
		assert.equal(inspected.state, "ready");
		w.head = inspected.head!;
		const landed = await operate(env, w, "merge", ctx, w.head);
		assert.equal(landed.state, "merged");
		assert.equal(readFileSync(join(root, w.name), "utf8"), w.name);
		assert.equal((await operate(env, w, "cleanup", ctx)).state, "removed");
		assert.equal((await operate(env, w, "cleanup", ctx)).state, "removed");
		assert.equal(existsSync(w.path), false);
	}
	assert.equal(git(root, "worktree", "list", "--porcelain").match(/^worktree /gm)?.length, 1);
	assert.equal(git(root, "branch", "--format=%(refname:short)"), "main");
	assert.equal(git(root, "status", "--porcelain"), "");
});
it("conflicts preserve both checkouts and a new verified revision can be merged", async (t) => {
	const root = repo(t),
		w = await create(root, "edit");
	w.head = commit(w.path, "lib/shared", "worker");
	const target = commit(root, "lib/shared", "target");
	await assert.rejects(operate(env, w, "merge", ctx, w.head), /Merge conflict/);
	assert.equal(git(root, "rev-parse", "HEAD"), target);
	assert.equal(git(root, "status", "--porcelain"), "");
	assert.equal(git(w.path, "rev-parse", "HEAD"), w.head);
	git(w.path, "merge", "-s", "ours", "--no-edit", target);
	await assert.rejects(operate(env, w, "merge", ctx, w.head), /changed/);
	w.head = (await operate(env, w, "inspect", ctx)).head!;
	await operate(env, w, "merge", ctx, w.head);
	await operate(env, w, "cleanup", ctx);
	assert.equal(readFileSync(join(root, "lib/shared"), "utf8"), "worker");
});
it("recovers a removal interrupted before ref deletion and refuses a moved checkout", async (t) => {
	const root = repo(t);
	const w = await create(root, "writer");
	const moved = join(root, "..", "moved");
	git(root, "worktree", "move", w.path, moved);
	await assert.rejects(operate(env, w, "cleanup", ctx), /missing or moved/);
	assert.equal(git(moved, "branch", "--show-current"), w.branch);
	git(root, "worktree", "remove", moved);
	assert.equal((await operate(env, w, "cleanup", ctx)).state, "removed");
	assert.equal(git(root, "branch", "--format=%(refname:short)"), "main");
});
it("keeps a branch that was also checked out in a different directory", async (t) => {
	const root = repo(t);
	const w = await create(root, "writer");
	const other = join(root, "..", "other");
	git(root, "worktree", "add", "--force", other, w.branch);
	await assert.rejects(operate(env, w, "cleanup", ctx), /checked out elsewhere|missing or moved/);
	assert.equal(git(other, "rev-parse", "HEAD"), w.base);
	assert.equal(git(w.path, "rev-parse", "HEAD"), w.base);
	git(root, "worktree", "remove", other);
	assert.equal((await operate(env, w, "cleanup", ctx)).state, "removed");
});

it("refuses a merge that would overwrite an ignored local file", async (t) => {
	const root = repo(t);
	const w = await create(root, "writer");
	writeFileSync(join(root, ".env"), "mine");
	writeFileSync(join(w.path, ".env"), "sample");
	git(w.path, "add", "-f", ".env");
	git(w.path, "commit", "-qm", "Sample");
	w.head = (await operate(env, w, "inspect", ctx)).head!;
	await assert.rejects(operate(env, w, "merge", ctx, w.head));
	assert.equal(readFileSync(join(root, ".env"), "utf8"), "mine");
	assert.equal(git(root, "rev-parse", "HEAD"), w.base);
});
it("dirty files, ignored secrets and a changed target are preserved", async (t) => {
	const root = repo(t);
	writeFileSync(join(root, "untracked"), "mine");
	const w = await create(root, "edit");
	assert.equal(w.dirtyBase, true);
	assert.equal(existsSync(join(w.path, "untracked")), false);
	w.head = commit(w.path, "result", "value");
	await assert.rejects(operate(env, w, "merge", ctx, w.head), /Coordinator has uncommitted/);
	git(root, "switch", "-qc", "other");
	await assert.rejects(operate(env, w, "merge", ctx, w.head), /original coordinator/);
	git(root, "switch", "-q", "main");
	commit(root, "untracked", "mine");
	await operate(env, w, "merge", ctx, w.head);
	writeFileSync(join(w.path, ".env"), "local");
	await assert.rejects(operate(env, w, "cleanup", ctx), /ignored/);
	writeFileSync(join(w.path, "untracked"), "edit");
	await assert.rejects(operate(env, w, "cleanup", ctx), /uncommitted/);
	assert.equal(readFileSync(join(w.path, ".env"), "utf8"), "local");
});

for (const workspace of ["share", "branch"] as const)
	it(`worker runs in its ${workspace} checkout and the coordinator can land and finish after restart`, async (t) => {
		const root = repo(t);
		const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
		const one = await server.host.get(OneThing, { kind: ThisDevice.name }, ctx);
		const machine = (await until(one.thing, (v) => v !== "", ctx)) as MachineId;
		one.release();
		const plugins = ["swarm", "subagents", "tools", "prompt", "mentions", "environments"].map((name) =>
			fileURLToPath(new URL(`../../${name}/`, import.meta.url)),
		);
		const h = await testHarness(
			server,
			{ plugins, location: { machine, folder: ids.folder(join(root, "lib")) }, settings: "agent thing" },
			ctx,
		);
		t.after(async () => {
			try {
				await h.close(ctx);
			} finally {
				await server.close(ctx);
			}
		});
		const read = async () => (await (await h.harness(ctx)).durable.snapshot(SwarmDoc, ctx))?.current;
		let command: object = {
			action: "start",
			goal: "Write a file",
			workers: [{ name: "writer", task: "Change the file", workspace }],
		};
		const step: FauxResponseFactory = (req) => {
			const last = req.messages.at(-1)!;
			const text = JSON.stringify(last.content);
			if (text.includes("run-management"))
				return fauxAssistantMessage(
					[
						fauxToolCall("codemode", {
							code: `return await tools.pi__subagents__tools__swarm(${JSON.stringify(command)})`,
						}),
					],
					{ stopReason: "toolUse" },
				);
			if (text.includes("you are @writer"))
				return fauxAssistantMessage(
					[
						fauxToolCall("bash", {
							command:
								"test -f shared && printf written > authored && git add authored && git commit -qm authored",
						}),
					],
					{ stopReason: "toolUse" },
				);
			return fauxAssistantMessage([fauxText("[done] ok")]);
		};
		h.respond(Array.from({ length: 40 }, () => step));
		const ask = async (args: object) => {
			command = args;
			await h.ask("run-management", ctx);
			return h.results().findLast((r) => r.tool === "codemode");
		};
		const start = await ask(command);
		const tree = (await read())?.worktrees?.[0];
		assert.ok(tree, start?.text);
		assert.equal(tree.kind, workspace === "branch" ? "clone" : "worktree");
		assert.equal(tree.error, undefined, start?.text);
		const current = await eventually(read, (b) => b?.members[0]?.state === "done");
		assert.ok(current);
		assert.equal(existsSync(join(root, "lib/authored")), false);
		assert.equal(readFileSync(join(tree.folder, "authored"), "utf8"), "written");
		await h.restart(ctx);
		const early = await ask({ action: "finish" });
		assert.match(early!.text, /Unmerged/);
		assert.equal((await read())?.phase, "live");
		const inspected = await ask({ action: "inspect", name: "writer" });
		const head = (await read())?.worktrees?.[0]?.head;
		assert.equal(head, git(tree.path, "rev-parse", "HEAD"), inspected?.text);
		const merged = await ask({ action: "merge", name: "writer", head });
		assert.equal((await read())?.worktrees?.[0]?.state, "merged", merged?.text);
		// Simulate losing Archive between the permission check and the write on the session.
		const open = await h.harness(ctx);
		const interrupted = Object.create(open, {
			objects: {
				value: {
					agent: {
						granted: new Set(["archive"]),
						archiveAgent: async () => {
							throw new Error("archive interrupted");
						},
					},
				},
			},
		});
		await assert.rejects(
			h.host.root(
				async (scope) => manageWorkspace({ open: interrupted, ctx, scope }, (await read())!, "writer", "cleanup"),
				ctx,
			),
			/archive interrupted/,
		);
		assert.equal(existsSync(tree.path), false);
		const pending = (await read())!;
		assert.equal(pending.worktrees?.[0]?.operation, "cleanup");
		assert.deepEqual(targetsOf("@all", pending), ["coordinator"]);
		assert.deepEqual(targetsOf("@writer", pending), ["writer"]);
		await h.restart(ctx);
		const finish = await ask({ action: "finish", summary: "verified" });
		assert.equal((await read())?.phase, "finished", finish?.text);
		const finished = (await read())!;
		assert.equal(finished.worktrees?.[0]?.state, "removed");
		assert.deepEqual(targetsOf("@all", finished), ["coordinator"]);
		assert.equal(readFileSync(join(root, "lib/authored"), "utf8"), "written");
		assert.equal(existsSync(tree.path), false);
		assert.equal(git(root, "branch", "--format=%(refname:short)"), "main");
		assert.deepEqual(h.errors, []);
	});

it("isolates Git metadata and refs and integrates only the inspected clone commit", async (t) => {
	const root = repo(t);
	const w = await planWorkspace(env, "machine", root, "writer", ctx, "clone");
	await createWorkspace(env, w, ctx);
	assert.equal(git(w.path, "remote"), "");
	assert.equal(git(w.path, "rev-parse", "--absolute-git-dir"), join(w.path, ".git"));
	assert.equal(existsSync(join(w.path, ".git/objects/info/alternates")), false);
	w.head = commit(w.path, "proof", "independent");
	assert.equal(git(root, "branch", "--list", w.branch), "");
	await assert.rejects(operate(env, w, "cleanup", ctx), /Unmerged/);
	assert.equal((await operate(env, w, "inspect", ctx)).head, w.head);
	const changed = commit(w.path, "proof", "again");
	await assert.rejects(operate(env, w, "merge", ctx, w.head), /changed/);
	w.head = (await operate(env, w, "inspect", ctx)).head!;
	assert.equal(w.head, changed);
	assert.equal((await operate(env, w, "merge", ctx, w.head)).state, "merged");
	git(w.path, "branch", "keep");
	await assert.rejects(operate(env, w, "cleanup", ctx), /refs retained/);
	git(w.path, "branch", "-d", "keep");
	writeFileSync(join(w.path, ".env"), "preserved");
	await assert.rejects(operate(env, w, "cleanup", ctx), /ignored/);
	rmSync(join(w.path, ".env"));
	assert.equal((await operate(env, w, "cleanup", ctx)).state, "removed");
	assert.equal(existsSync(w.path), false);
	assert.equal(readFileSync(join(root, "proof"), "utf8"), "again");
	assert.equal(git(root, "branch", "--format=%(refname:short)"), "main");
});

it("a moved clone is not mistaken for a completed cleanup", async (t) => {
	const root = repo(t);
	const w = await planWorkspace(env, "machine", root, "writer", ctx, "clone");
	await createWorkspace(env, w, ctx);
	const moved = join(root, "..", "moved");
	renameSync(w.path, moved);
	await assert.rejects(operate(env, { ...w, state: "ready" }, "cleanup", ctx), /missing or moved/);
	assert.equal(git(moved, "rev-parse", "HEAD"), w.base);
	renameSync(moved, w.path);
	mkdirSync(join(w.path, "scratch"));
	await assert.rejects(operate(env, w, "cleanup", ctx), /retained/);
	assert.equal(git(w.path, "status", "--porcelain"), "");
	assert.equal(readFileSync(join(w.path, "lib/shared"), "utf8"), "initial");
	rmSync(join(w.path, "scratch"), { recursive: true });
	assert.equal((await operate(env, w, "cleanup", ctx)).state, "removed");
});
