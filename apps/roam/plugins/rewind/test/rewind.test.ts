// Unit and git integration tests for pi.rewind manifest and git tree checkpoint lifecycle.

import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdir, mkdtemp, readdir, readFile, rename, rm, symlink, unlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, it } from "node:test";
import { promisify } from "node:util";
import { BACKGROUND_CONTEXT as ctx, withCancel } from "@earendil-works/pi-roam/v1";
import { NodeExecutionEnv } from "@earendil-works/pi-roam/v1/worker";
import {
	captureTree,
	detectGitRoot,
	pinRef,
	previewTreeRestore,
	REWIND_REF_PREFIX,
	restoreTree,
	saveCheckpoint,
	unpin,
} from "../git-checkpoint.ts";
import { rewindPlugin } from "../plugin.ts";

const execFileAsync = promisify(execFile);

describe("pi.rewind manifest & maker", () => {
	it("omits version in shipped plugin.json and matches plugin.ts name", async () => {
		const manifestText = await readFile(new URL("../plugin.json", import.meta.url), "utf8");
		const parsed = JSON.parse(manifestText) as Record<string, unknown>;
		assert.equal("version" in parsed, false, "shipped plugin.json must omit version");
		assert.equal(parsed.name, "pi.rewind");
		assert.equal(typeof parsed.title, "string");
		assert.equal(typeof parsed.description, "string");
		assert.ok(Array.isArray(parsed.requires));
		assert.equal(rewindPlugin.name, "pi.rewind");
	});
});

describe("pi.rewind git checkpoints", () => {
	const tempDirs: string[] = [];
	const env = new NodeExecutionEnv({ cwd: tmpdir() });

	afterEach(async () => {
		for (const dir of tempDirs.splice(0)) {
			await rm(dir, { recursive: true, force: true });
		}
	});

	it("validates pin names and namespaces under refs/amazme-rewind/", () => {
		assert.equal(pinRef("cp-abc123"), `${REWIND_REF_PREFIX}cp-abc123`);
		assert.equal(pinRef("undo-abc_123"), `${REWIND_REF_PREFIX}undo-abc_123`);
		assert.throws(() => pinRef("bad-prefix"), /Invalid rewind pin/);
		assert.throws(() => pinRef("cp-a..b"), /Invalid rewind pin/);
		assert.throws(() => pinRef("cp-foo.lock"), /Invalid rewind pin/);
		assert.throws(() => pinRef("cp-foo."), /Invalid rewind pin/);
	});

	it("rejects a worktree name ending in CR even through a clean symlink", async () => {
		const dir = await mkdtemp(join(tmpdir(), "amazme-rewind-name-"));
		tempDirs.push(dir);
		const base = join(dir, "root");
		const alias = join(dir, "current");
		for (const root of [base, `${base}\r`]) await execFileAsync("git", ["init", "-q", root]);
		await symlink(`${base}\r`, alias);
		assert.equal(await detectGitRoot(env, alias, ctx), null);
	});

	async function changed() {
		const root = await mkdtemp(join(tmpdir(), "amazme-rewind-cancel-"));
		tempDirs.push(root);
		await execFileAsync("git", ["init", "-q"], { cwd: root });
		const file = join(root, "value.txt");
		await writeFile(file, "target");
		const tree = await captureTree(env, root, ctx, "cp-cancel");
		assert.ok(tree);
		await writeFile(file, "local edit");
		const expectedTree = await captureTree(env, root, ctx);
		assert.ok(expectedTree);
		return {
			root,
			file,
			tree,
			lock: join(root, ".git", "amazme-rewind.lock"),
			options: { expectedTree, backupPin: "undo-cancel" },
		};
	}

	for (const phase of ["preparation", "installation"])
		it(`restores the worktree and releases its own lock on cancellation during ${phase}`, async () => {
			const { root, file, tree, lock, options } = await changed();
			const job = withCancel(ctx);
			const local = new NodeExecutionEnv({ cwd: root });
			const exec = local.exec.bind(local);
			const deadlines = new Set<number>();
			let writing = false;
			local.exec = async (command, opts, context) => {
				deadlines.add(opts!.timeout!);
				const result = await exec(command, opts, context);
				if (writing && !job.context.abortSignal!.aborted && (await readFile(file, "utf8")) === "target")
					job.cancel(new Error("cancel during installation"));
				return result;
			};
			let reverted = false;
			await assert.rejects(
				restoreTree(local, root, tree, job.context, {
					...options,
					beforeWrite: async () => {
						if (phase === "preparation") job.cancel(new Error("cancel during preparation"));
						writing = true;
					},
					rolledBack: async (recovery) => {
						recovery.abortSignal!.throwIfAborted();
						assert.equal(await readFile(file, "utf8"), "local edit");
						reverted = true;
					},
				}),
				new RegExp(`cancel during ${phase}`),
			);
			assert.ok(reverted);
			assert.deepEqual(deadlines, new Set([4, 12, 15]));
			await assert.rejects(readdir(lock), { code: "ENOENT" });
			await assert.rejects(
				execFileAsync("git", ["rev-parse", "--verify", pinRef(options.backupPin)], { cwd: root }),
			);
			await restoreTree(local, root, tree, ctx, { ...options, beforeWrite: async () => {} });
			assert.equal(await readFile(file, "utf8"), "target");
		});

	it("only removes an unregistered checkpoint if recording fails or the caller disappears", async () => {
		const { root, options } = await changed();
		for (const saved of [false, true]) {
			const job = withCancel(ctx);
			const id = saved ? "cp-saved" : "cp-absent";
			await assert.rejects(
				saveCheckpoint(
					env,
					root,
					id,
					job.context,
					async (tree, context) => {
						assert.equal(tree, options.expectedTree);
						job.cancel();
						context.abortSignal!.throwIfAborted();
						throw new Error("lost reply");
					},
					async (context) => {
						context.abortSignal!.throwIfAborted();
						return saved;
					},
				),
				/lost reply/,
			);
			const ref = execFileAsync("git", ["rev-parse", "--verify", pinRef(id)], { cwd: root });
			if (saved) assert.equal((await ref).stdout.trim(), options.expectedTree);
			else await assert.rejects(ref);
		}
	});

	it("refuses to retire a checkpoint replaced with another tree", async () => {
		const { root, tree, options } = await changed();
		const ref = pinRef("cp-cancel");
		await execFileAsync("git", ["update-ref", ref, options.expectedTree, tree], { cwd: root });
		await assert.rejects(unpin(env, root, "cp-cancel", ctx, tree), /update-ref/);
		assert.equal(
			(await execFileAsync("git", ["rev-parse", "--verify", ref], { cwd: root })).stdout.trim(),
			options.expectedTree,
		);
	});

	it("publishes only verified restores, rolling the files back if publication fails", async () => {
		const { root, tree, file, options, lock } = await changed();
		const job = withCancel(ctx);
		let commits = 0;
		const restore = () =>
			restoreTree(env, root, tree, job.context, {
				...options,
				beforeWrite: async () => {},
				commit: async (context) => {
					assert.equal(await readFile(file, "utf8"), "target");
					commits++;
					job.cancel();
					context.abortSignal!.throwIfAborted();
					throw new Error("branch refused");
				},
			});
		await mkdir(lock);
		await assert.rejects(restore(), /another restore/);
		assert.equal(commits, 0);
		await rm(lock, { recursive: true });
		await assert.rejects(restore(), /branch refused/);
		assert.equal(commits, 1);
		assert.equal(await readFile(file, "utf8"), "local edit");
		await assert.rejects(execFileAsync("git", ["rev-parse", "--verify", pinRef(options.backupPin)], { cwd: root }));
	});

	it("keeps a backup pin concurrently reassigned during cancellation", async () => {
		const { root, file, tree, lock, options } = await changed();
		const job = withCancel(ctx);
		const ref = pinRef(options.backupPin);
		await assert.rejects(
			restoreTree(env, root, tree, job.context, {
				...options,
				beforeWrite: async (backup) => {
					await execFileAsync("git", ["update-ref", ref, tree, backup], { cwd: root });
					job.cancel();
				},
			}),
			/update-ref/,
		);
		assert.equal((await execFileAsync("git", ["rev-parse", "--verify", ref], { cwd: root })).stdout.trim(), tree);
		await assert.rejects(readdir(lock), { code: "ENOENT" });
		assert.equal(await readFile(file, "utf8"), "local edit");
	});

	it("does not clear another restorer's lock after a replacement", async () => {
		const { root, file, tree, lock, options } = await changed();
		const job = withCancel(ctx);
		await assert.rejects(
			restoreTree(env, root, tree, job.context, {
				...options,
				beforeWrite: async () => {
					await rename(lock, `${lock}.moved`);
					await mkdir(lock);
					await writeFile(join(lock, "owner"), "different operation");
					job.cancel();
				},
			}),
			/ownership or contents changed/,
		);
		assert.equal(await readFile(join(lock, "owner"), "utf8"), "different operation");
		assert.equal(await readFile(file, "utf8"), "local edit");
	});

	it("keeps other sessions' edits when a restore preview expires or another restore holds the lock", async () => {
		const root = await mkdtemp(join(tmpdir(), "amazme-rewind-race-"));
		tempDirs.push(root);
		await execFileAsync("git", ["init", "-q"], { cwd: root });
		const file = join(root, "draft.txt");
		await writeFile(file, "before");
		const tree = await captureTree(env, root, ctx, "cp-race");
		assert.ok(tree);
		await writeFile(file, "first edit");
		const preview = await previewTreeRestore(env, root, tree, ctx);
		await writeFile(file, "another session");
		const restore = () =>
			restoreTree(env, root, tree, ctx, {
				expectedTree: preview.currentTree,
				backupPin: "undo-race",
				beforeWrite: async () => assert.fail("stale preview must not write"),
			});
		await assert.rejects(restore(), /preview expired/);
		const lock = join(root, ".git", "amazme-rewind.lock");
		await mkdir(lock);
		await assert.rejects(restore(), /another restore/);
		assert.equal(await readFile(file, "utf8"), "another session");
		await assert.rejects(
			execFileAsync("git", ["rev-parse", "--verify", `${REWIND_REF_PREFIX}undo-race`], { cwd: root }),
		);
	});

	it("captures, previews, restores, undoes, and unpins a real Git worktree", async () => {
		const root = await mkdtemp(join(tmpdir(), "amazme-rewind-test-"));
		tempDirs.push(root);
		const nonRepo = await mkdtemp(join(tmpdir(), "amazme-rewind-nonrepo-"));
		tempDirs.push(nonRepo);

		await execFileAsync("git", ["init", "-q"], { cwd: root });
		await execFileAsync("git", ["config", "user.name", "Test User"], { cwd: root });
		await execFileAsync("git", ["config", "user.email", "test@example.com"], { cwd: root });

		await mkdir(join(root, "src"), { recursive: true });
		await writeFile(join(root, "src", "keep.txt"), "initial-keep\n");
		await writeFile(join(root, "src", "remove-me.txt"), "initial-remove\n");
		await execFileAsync("git", ["add", "."], { cwd: root });
		await execFileAsync("git", ["commit", "-q", "-m", "initial"], { cwd: root });

		const detected = await detectGitRoot(env, join(root, "src"), ctx);
		assert.ok(detected !== null);
		assert.equal(await detectGitRoot(env, nonRepo, ctx), null);

		const cpPin = "cp-turn-1";
		const cpTree = await captureTree(env, detected, ctx, cpPin);
		assert.ok(cpTree && /^[0-9a-f]{40}$/.test(cpTree), "captured initial tree hash");

		const refHash = (
			await execFileAsync("git", ["rev-parse", "--verify", `${REWIND_REF_PREFIX}${cpPin}`], { cwd: detected })
		).stdout.trim();
		assert.equal(refHash, cpTree);

		// Simulate agent mutating files: modify keep.txt, delete remove-me.txt, add extra.txt
		await writeFile(join(detected, "src", "keep.txt"), "mutated-keep\n");
		await unlink(join(detected, "src", "remove-me.txt"));
		await writeFile(join(detected, "src", "extra.txt"), "brand-new\n");

		const preview = await previewTreeRestore(env, detected, cpTree, ctx);
		assert.notEqual(preview.currentTree, cpTree);
		const byPath = new Map(preview.files.map((f) => [f.path, f.status]));
		assert.equal(byPath.get("src/keep.txt"), "modified");
		assert.equal(byPath.get("src/remove-me.txt"), "added");
		assert.equal(byPath.get("src/extra.txt"), "deleted");

		let recordedBackupTree = "";
		const undoPin = "undo-turn-1";
		const restored = await restoreTree(env, detected, cpTree, ctx, {
			expectedTree: preview.currentTree,
			backupPin: undoPin,
			beforeWrite: async (backupTree) => {
				recordedBackupTree = backupTree;
			},
		});
		assert.equal(restored.restoredFiles, 3);
		assert.equal(recordedBackupTree, preview.currentTree);
		assert.equal(await readFile(join(detected, "src", "keep.txt"), "utf8"), "initial-keep\n");
		assert.equal(await readFile(join(detected, "src", "remove-me.txt"), "utf8"), "initial-remove\n");
		await assert.rejects(readFile(join(detected, "src", "extra.txt"), "utf8"));

		// 1-click Undo restore brings back the mutated state
		const undoRestore = await restoreTree(env, detected, recordedBackupTree, ctx, {
			expectedTree: cpTree,
			backupPin: "undo-turn-2",
			beforeWrite: async () => {},
		});
		assert.equal(undoRestore.restoredFiles, 3);
		assert.equal(await readFile(join(detected, "src", "keep.txt"), "utf8"), "mutated-keep\n");
		assert.equal(await readFile(join(detected, "src", "extra.txt"), "utf8"), "brand-new\n");
		await assert.rejects(readFile(join(detected, "src", "remove-me.txt"), "utf8"));

		await unpin(env, detected, cpPin, ctx, cpTree);
		await assert.rejects(
			execFileAsync("git", ["rev-parse", "--verify", `${REWIND_REF_PREFIX}${cpPin}`], { cwd: detected }),
		);
	});
});
