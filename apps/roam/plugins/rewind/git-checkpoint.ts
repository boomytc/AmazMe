// Git tree checkpoint helpers for capturing, previewing, pinning, and restoring workspace snapshots.

import { BACKGROUND_CONTEXT, type Context, invalid, pathParts, withAbortSignal } from "@earendil-works/pi-roam/v1";
import type { ExecutionEnv } from "@earendil-works/pi-roam/v1/worker";

import {
	objectId as HASH_RE,
	repository,
	transaction as runShell,
	quote as shQuote,
} from "@earendil-works/pi-roam/v1/worker/git";

export type FileDiffEntry = {
	path: string;
	status: "modified" | "added" | "deleted";
	added: number;
	deleted: number;
};

export const REWIND_REF_PREFIX = "refs/amazme-rewind/";

/** Returns the Git worktree root if `folder` is inside a non-bare Git repository, else null. */
export async function detectGitRoot(env: ExecutionEnv, folder: string, ctx: Context): Promise<string | null> {
	try {
		const root = await repository(env, folder, ctx).root();
		return pathParts(root)?.rules.system === "posix" ? root : null;
	} catch {
		ctx.abortSignal?.throwIfAborted();
		return null;
	}
}

const setup = `test "$(git rev-parse --is-inside-work-tree)" = true
prefix=$(git rev-parse --show-prefix)
test -z "$prefix"
gitdir=$(git rev-parse --absolute-git-dir)
test -n "$gitdir"
`;

/**
 * Single, unique leaf per checkpoint/backup (e.g. cp-<uuid>, undo-<uuid>).
 * Never sanitize into another owner's name, follow symbolic refs or replace an existing pin.
 */
export function pinRef(pin: string): string {
	if (
		typeof pin !== "string" ||
		!/^(cp|undo)-[a-zA-Z0-9_-][a-zA-Z0-9._-]*$/.test(pin) ||
		pin.includes("..") ||
		/(?:\.|\.lock)$/.test(pin)
	)
		throw new Error("Invalid rewind pin");
	return `${REWIND_REF_PREFIX}${pin}`;
}

export async function unpin(
	env: ExecutionEnv,
	repoRoot: string,
	pin: string,
	ctx: Context,
	expectedTree: string,
): Promise<void> {
	if (!HASH_RE.test(expectedTree)) throw new Error("Invalid checkpoint hash");
	const ref = pinRef(pin);
	const git = await atRoot(env, repoRoot, ctx);
	await git.query(["update-ref", "--no-deref", "-d", ref, expectedTree]);
}

/** Seed tracked names (including tracked ignored files), but never reuse cached stat data. */
export async function captureTree(
	env: ExecutionEnv,
	repoRoot: string,
	ctx: Context,
	pinName?: string,
): Promise<string | null> {
	const script = `${setup}tmp=$(mktemp -d "$gitdir/amazme-rewind.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
git ls-files --stage -z > "$tmp/seed"
git ls-files -u > "$tmp/conflicts"
test ! -s "$tmp/conflicts"
git ls-files -t > "$tmp/flags"
if grep -q '^S ' "$tmp/flags"; then exit 1; fi
export GIT_INDEX_FILE="$tmp/index"
git update-index -z --index-info < "$tmp/seed"
git -c core.ignorecase=false add -A -- . >/dev/null
tree=$(git write-tree)
git ls-tree -r "$tree" > "$tmp/list"
if grep -q '^160000 ' "$tmp/list"; then exit 1; fi
${pinName === undefined ? ":" : `git update-ref --no-deref ${shQuote(pinRef(pinName))} "$tree" ''`}
printf '%s' "$tree"`;
	const res = await runShell(env, script, repoRoot, ctx, 12);
	return res.ok && HASH_RE.test(res.stdout) ? res.stdout : null;
}

/** Finish a short critical section even if the triggering tool or page has gone away. */
export const recovery = () => withAbortSignal(AbortSignal.timeout(60_000), BACKGROUND_CONTEXT);

/** Keep an acknowledged pin, and verify the durable record before compensating a failed acknowledgement. */
export async function saveCheckpoint<T>(
	env: ExecutionEnv,
	root: string,
	id: string,
	ctx: Context,
	save: (tree: string, context: Context) => Promise<T>,
	registered: (context: Context) => Promise<boolean>,
): Promise<T | undefined> {
	ctx.abortSignal?.throwIfAborted();
	const tree = await captureTree(env, root, recovery(), id);
	if (!tree) return;
	try {
		ctx.abortSignal?.throwIfAborted();
		return await save(tree, recovery());
	} catch (error) {
		// When the store is unavailable, leave the pin intact rather than invalidate a possibly committed snapshot.
		const check = recovery();
		if (!(await registered(check))) await unpin(env, root, id, check, tree);
		throw error;
	}
}

function records(s: string): string[] {
	if (!s || !s.endsWith("\0") || s.includes("\ufffd")) throw new Error("Incomplete or unsupported Git diff");
	return s.slice(0, -1).split("\0");
}

export async function diffTrees(
	env: ExecutionEnv,
	repoRoot: string,
	currentTree: string,
	targetTree: string,
	ctx: Context,
): Promise<FileDiffEntry[]> {
	if (!HASH_RE.test(currentTree) || !HASH_RE.test(targetTree) || currentTree.length !== targetTree.length)
		throw new Error("Invalid checkpoint hash");
	const git = await atRoot(env, repoRoot, ctx);
	for (const tree of new Set([currentTree, targetTree]))
		if ((await git.line("cat-file", "-t", tree)) !== "tree") throw new Error("Checkpoint unavailable");
	if (currentTree === targetTree) return [];
	const diff = (format: string) =>
		git.query(
			[
				"diff-tree",
				"-r",
				"--no-renames",
				"--no-ext-diff",
				"--no-textconv",
				"--ignore-submodules=none",
				"-z",
				`--${format}`,
				currentTree,
				targetTree,
				"--",
			],
			16 * 1024 * 1024,
		);
	const [raw, num] = await Promise.all([diff("raw"), diff("numstat")]);
	const tokens = records(raw);
	const stats = records(num);
	if (tokens.length !== stats.length * 2) throw new Error("Incomplete checkpoint diff");
	return stats.map((line, i) => {
		const meta = /^:(000000|100644|100755|120000) (000000|100644|100755|120000) [a-f0-9]+ [a-f0-9]+ ([ADMT])$/.exec(
			tokens[i * 2]!,
		);
		const path = tokens[i * 2 + 1]!;
		const stat = /^(\d+|-)\t(\d+|-)\t([\s\S]+)$/.exec(line);
		// machine-paths: Git diff-tree always emits forward-slash repo-relative paths.
		const segments = path.split("/");
		if (!meta || !stat || stat[3] !== path || segments.some((p) => !p || /^\.{1,2}$|^\.git$/i.test(p)))
			throw new Error("Unsupported or inconsistent checkpoint path");
		return {
			path,
			status: meta[3] === "A" ? "added" : meta[3] === "D" ? "deleted" : "modified",
			added: Number(stat[1]) || 0,
			deleted: Number(stat[2]) || 0,
		};
	});
}

// Never follow a symlink into another directory. Reject directory/file swaps rather
// than removing a directory that could contain ignored or otherwise invisible data.
function guard(file: FileDiffEntry, parentsOnly = false): string {
	// machine-paths: Git repo-relative path (always forward-slash separated).
	const parts = file.path.split("/");
	const checks = parts.slice(1).map((_, i) => {
		const dir = shQuote(`./${parts.slice(0, i + 1).join("/")}`);
		return `test ! -L ${dir}; if test -e ${dir}; then test -d ${dir}; fi`;
	});
	if (parentsOnly) return checks.join("\n");
	const path = shQuote(`./${file.path}`);
	checks.push(file.status === "added" ? `test ! -e ${path}; test ! -L ${path}` : `test -L ${path} || test -f ${path}`);
	return checks.join("\n");
}

async function chunks(
	files: FileDiffEntry[],
	run: (script: string) => Promise<void>,
	render: (file: FileDiffEntry, i: number) => string,
	separator = "\n",
) {
	let script = "";
	for (const [i, file] of files.entries()) {
		script += render(file, i) + separator;
		if (script.length > 20000) {
			await run(script);
			script = "";
		}
	}
	if (script) await run(script);
}

export async function previewTreeRestore(
	env: ExecutionEnv,
	repoRoot: string,
	targetTree: string,
	ctx: Context,
	restore?: { expectedTree: string },
): Promise<{ currentTree: string; files: FileDiffEntry[] }> {
	const currentTree = await captureTree(env, repoRoot, ctx);
	if (!currentTree) throw new Error("Unable to snapshot current working tree");
	if (restore && currentTree !== restore.expectedTree) throw invalid("args", "文件已变化，请重新预览");
	const files = await diffTrees(env, repoRoot, currentTree, targetTree, ctx);
	await chunks(
		files,
		async (script) => {
			if (!(await runShell(env, setup + script, repoRoot, ctx)).ok)
				throw new Error("Ignored file or unsafe path conflicts with checkpoint");
		},
		(file) => guard(file),
	);
	return { currentTree, files };
}

// Record both inode and content before the no-clobber move. A failed move
// leaves the source present; never treat the competing destination as ours.
const fingerprint = `fingerprint() {
  row=$(LC_ALL=C ls -di "$1")
  inode=$(printf '%s' "$row" | awk 'NR == 1 {print $1}')
  test -n "$inode"
  printf '%s:' "$inode"
  if test -L "$1"; then readlink "$1"; else test -f "$1"; git hash-object --no-filters -- "$1"; fi
}
`;

export async function restoreTree(
	env: ExecutionEnv,
	repoRoot: string,
	targetTree: string,
	ctx: Context,
	options: {
		rolledBack?: (recovery: Context) => Promise<void>;
		/** Publish the branch or consume the undo record only after verification, while rollback is still possible. */
		commit?: (context: Context) => Promise<void>;
		expectedTree: string;
		backupPin: string;
		beforeWrite: (backupTree: string) => Promise<void>;
	},
): Promise<{ backupTree: string; restoredFiles: number }> {
	pinRef(options.backupPin);
	ctx.abortSignal?.throwIfAborted();
	// A fresh private journal is our proof of ownership. Never recursively remove the shared lock path.
	const owner = crypto.randomUUID();
	const paths = `${setup}guard="$gitdir/amazme-rewind.lock"
lock="$guard/${owner}"
`;
	const owned = `${paths}test ! -L "$guard" && test -d "$guard" && test ! -L "$lock" && test -d "$lock" || exit 1
`;
	// Acquire and release are short critical sections. A cancelled caller must not strand the lock.
	const run = async (script: string, message: string, context = ctx) => {
		if (!(await runShell(env, owned + script, repoRoot, context, 15)).ok) throw new Error(message);
	};
	const acquired = await runShell(
		env,
		`${paths}mkdir -m 700 "$guard"
cd "$guard"
test "$guard" -ef .
mkdir -m 700 "./${owner}" || { if test "$guard" -ef .; then rmdir "$guard"; fi; exit 1; }`,
		repoRoot,
		recovery(),
	);
	if (!acquired.ok) throw new Error("Cannot acquire amazme-rewind.lock; another restore may be running");
	let retainJournal = false;
	try {
		const { currentTree: backupTree, files } = await previewTreeRestore(env, repoRoot, targetTree, ctx, options);
		const stage = 'export GIT_INDEX_FILE="$lock/index"\n';
		await run(
			`${stage}mkdir "$lock/new"
git read-tree ${targetTree}`,
			"Cannot load checkpoint",
		);
		await chunks(
			files.filter((f) => f.status !== "deleted"),
			(script) =>
				run(`${stage}git checkout-index --prefix="$lock/new/" -- ${script}`, "Cannot materialize checkpoint"),
			(f) => shQuote(f.path),
			" ",
		);
		ctx.abortSignal?.throwIfAborted();
		await run(
			`git update-ref --no-deref ${shQuote(pinRef(options.backupPin))} ${backupTree} ''`,
			"Cannot pin safety backup",
			recovery(),
		);
		const cancel = async (context: Context) => {
			await options.rolledBack?.(context);
			await unpin(env, repoRoot, options.backupPin, context, backupTree);
		};
		try {
			ctx.abortSignal?.throwIfAborted();
			await options.beforeWrite(backupTree);
			if ((await captureTree(env, repoRoot, ctx)) !== backupTree)
				throw new Error("Worktree changed during restore preparation");
		} catch (error) {
			await cancel(recovery());
			throw error;
		}
		try {
			// Journal original bytes, not just clean-filtered blobs. No recursive removal in the worktree.
			await chunks(
				files,
				async (script) => {
					ctx.abortSignal?.throwIfAborted();
					// Finish this bounded journal operation before honouring a cancellation.
					await run(fingerprint + script, "Failed to apply checkpoint", recovery());
					ctx.abortSignal?.throwIfAborted();
				},
				(f, i) => {
					const p = shQuote(`./${f.path}`);
					const src = `"$lock/new/"${shQuote(f.path)}`;
					// machine-paths: Git repo-relative path (always forward-slash separated).
					const parentDir = f.path.slice(0, f.path.lastIndexOf("/") + 1);
					const save = f.status === "added" ? `mkdir -p ${shQuote(`./${parentDir}`)}` : `mv ${p} "$lock/old-${i}"`;
					const install =
						f.status === "deleted"
							? ""
							: `fingerprint ${src} > "$lock/id-${i}"
mv -n ${src} ${p}
test ! -e ${src}; test ! -L ${src}
fingerprint ${p} > "$lock/actual"
cmp -s "$lock/id-${i}" "$lock/actual"`;
					return `${guard(f)}\n${save}\n${install}`;
				},
			);
			if ((await captureTree(env, repoRoot, ctx)) !== targetTree)
				throw new Error("Restored tree failed verification");
			ctx.abortSignal?.throwIfAborted();
			await options.commit?.(recovery());
		} catch (error) {
			const rollback = recovery();
			try {
				await chunks(
					files,
					(script) => run(fingerprint + script, "Cannot revert checkpoint", rollback),
					(f, i) => {
						const p = shQuote(`./${f.path}`);
						const old = `"$lock/old-${i}"`;
						const src = `"$lock/new/"${shQuote(f.path)}`;
						const removeInstalled =
							f.status === "deleted"
								? ""
								: `if test -f "$lock/id-${i}" && test ! -e ${src} && test ! -L ${src}; then
  fingerprint ${p} > "$lock/actual"
  cmp -s "$lock/id-${i}" "$lock/actual"
  mv -n ${p} ${src}
fi`;
						const putBack =
							f.status === "added"
								? ""
								: `if test -e ${old} || test -L ${old}; then
  test ! -e ${p}; test ! -L ${p}
  mv -n ${old} ${p}
  test ! -e ${old}; test ! -L ${old}
fi`;
						return `${guard(f, true)}\n${removeInstalled}\n${putBack}`;
					},
				);
				if ((await captureTree(env, repoRoot, rollback)) !== backupTree)
					throw new Error("Rollback verification failed");
			} catch (rollbackError) {
				retainJournal = true;
				throw new AggregateError(
					[error, rollbackError],
					`Restore and rollback failed; retained amazme-rewind.lock and backup ${backupTree}`,
				);
			}
			await cancel(rollback);
			throw error;
		}
		return { backupTree, restoredFiles: files.length };
	} finally {
		if (!retainJournal)
			await run(
				`cd "$guard"
test "$guard" -ef .
test -d "./${owner}" && test ! -L "./${owner}" || exit 1
rm -rf "./${owner}"
test "$guard" -ef .
rmdir "$guard"`,
				"Cannot release amazme-rewind.lock: ownership or contents changed",
				recovery(),
			);
	}
}

async function atRoot(env: ExecutionEnv, repoRoot: string, ctx: Context) {
	const git = repository(env, repoRoot, ctx);
	if (
		(await git.line("rev-parse", "--show-prefix")) !== "" ||
		(await git.line("rev-parse", "--is-inside-work-tree")) !== "true"
	)
		throw new Error("Checkpoint repository changed");
	return git;
}
