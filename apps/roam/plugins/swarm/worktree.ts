// Git operations run on the coordinator's machine through its execution environment.
// External operations may outlive a cancelled turn. Re-read Git on retry, including a partially completed removal.
import { type Context, invalid, pathOf, pathParts } from "@earendil-works/pi-roam/v1";
import type { ExecutionEnv } from "@earendil-works/pi-roam/v1/worker";
import type { Workspace } from "./swarm.ts";

const quote = (word: string) => `'${word.replaceAll("'", "'\\''")}'`;
const oid = /^[0-9a-f]{40}(?:[0-9a-f]{24})?$/;
const setup = `set -eu
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
export GIT_NO_REPLACE_OBJECTS=1 GIT_TERMINAL_PROMPT=0 GIT_MERGE_AUTOEDIT=no
fail() { printf '%s\\n' "$1" >&2; exit 1; }
`;

async function run(env: ExecutionEnv, folder: string, script: string, ctx: Context) {
	let output = "",
		errors = "";
	const result = await env.exec(
		setup + script,
		{
			cwd: folder,
			timeout: 120000,
			onOutput: (chunk, _ctx, info) => {
				if (info.stream === "stdout") output = (output + chunk).slice(-8192);
				else errors = (errors + chunk).slice(-2048);
			},
		},
		ctx,
	);
	if (!result.ok || result.value.exitCode !== 0)
		throw invalid(
			"args",
			errors.trim() || "Git worktree operation failed. Check Git and the workspace, then inspect again.",
		);
	return output.replace(/\r?\n$/, "").split(/\r?\n/);
}

export async function assertRepository(env: ExecutionEnv, folder: string, w: Workspace, ctx: Context) {
	const [root] = await run(env, folder, "git rev-parse --show-toplevel", ctx);
	if (root !== w.root)
		throw invalid("args", "Return the coordinator to the original Git checkout before managing worktrees.");
}

export async function planWorkspace(
	env: ExecutionEnv,
	machine: string,
	folder: string,
	name: string,
	ctx: Context,
	kind: "worktree" | "clone" = "worktree",
): Promise<Workspace> {
	const [root, prefix, target, base, dirty, ...extra] = await run(
		env,
		folder,
		`
git rev-parse --show-toplevel
git rev-parse --show-prefix
git symbolic-ref -q HEAD || fail 'Switch the coordinator to a local branch before using worktrees.'
git rev-parse --verify HEAD
changes=$(git status --porcelain --untracked-files=normal)
if test -n "$changes"; then echo dirty; else echo clean; fi`,
		ctx,
	);
	if (
		!root ||
		pathParts(root)?.rules.system !== "posix" ||
		root === "/" ||
		prefix === undefined ||
		!target?.startsWith("refs/heads/") ||
		!base ||
		!oid.test(base) ||
		extra.length ||
		!["dirty", "clean"].includes(dirty ?? "")
	)
		throw invalid("args", "Expected a Git working copy on a local branch with a commit and POSIX paths");
	const nonce = crypto.randomUUID();
	const path = `${root}.amazme-${nonce}`;
	return {
		kind,
		name,
		machine,
		root,
		path,
		folder: pathOf(pathParts(path, prefix)!),
		branch: `amazme/swarm/${name}-${nonce}`,
		target,
		base,
		dirtyBase: dirty === "dirty",
		state: "preparing",
		operation: "create",
	};
}

function coordinates(w: Workspace) {
	const suffix = w.path.slice(w.root.length);
	if (
		!w.path.startsWith(w.root) ||
		!/^\.amazme-[0-9a-f-]{36}$/.test(suffix) ||
		w.branch !== `amazme/swarm/${w.name}-${suffix.slice(8)}` ||
		!oid.test(w.base)
	)
		throw invalid("args", "Unrecognised worktree ownership");
	return `
root=${quote(w.root)}
wt=${quote(w.path)}
ref=${quote(`refs/heads/${w.branch}`)}
base=${quote(w.base)}
target=${quote(w.target)}
worker=${quote(w.name)}
isolated=${w.kind === "clone" ? "yes" : "no"}
test "$(git rev-parse --show-toplevel)" = "$root" || fail 'Coordinator repository changed'
test "$(git symbolic-ref -q HEAD)" = "$target" || fail 'Switch back to the original coordinator branch'
targetHead=$(git rev-parse --verify HEAD)
git merge-base --is-ancestor "$base" "$targetHead" || fail 'Coordinator history changed since creation'
`;
}

export async function createWorkspace(env: ExecutionEnv, w: Workspace, ctx: Context) {
	await run(
		env,
		w.root,
		coordinates(w) +
			`
test ! -e "$wt" && test ! -L "$wt" || fail 'Workspace path already exists'
if test "$isolated" = yes; then
 git clone --no-local --no-checkout --no-tags --single-branch -- "$root" "$wt" >&2
 git -C "$wt" remote set-head origin -d
 git -C "$wt" remote remove origin
 test "$(git -C "$wt" rev-parse HEAD)" = "$base" || fail 'Source changed during clone'
 git -C "$wt" branch -m "\${ref#refs/heads/}"
 git -C "$wt" checkout --quiet "\${ref#refs/heads/}"
 git -C "$wt" config --local amazme.swarm-owner "$ref"
 for key in user.name user.email; do
  if value=$(git config --get "$key"); then git -C "$wt" config --local "$key" "$value"; fi
 done
else
 git worktree add --no-track -b ${quote(w.branch)} -- "$wt" "$base"
fi
test "$(cd ${quote(w.folder)} && git rev-parse --show-toplevel)" = "$wt" || fail 'The session subfolder is missing at HEAD'
`,
		ctx,
	);
}

// No force, stash, reset, prune, or unverified branch deletion. In particular, "clean" must also
// account for ignored files: Git would otherwise happily remove an ignored local .env.
export async function operate(
	env: ExecutionEnv,
	w: Workspace,
	action: "inspect" | "merge" | "cleanup",
	ctx: Context,
	expected?: string,
) {
	if (action === "merge" && (!expected || !oid.test(expected) || expected !== w.head))
		throw invalid("args", "Inspect first and pass the verified worker head to merge");
	const [state, head, ...summary] = await run(
		env,
		w.root,
		coordinates(w) +
			`
action=${quote(action)}
expected=${quote(expected ?? "")}
child() { git -C "$wt" "$@"; }
idle() {
 for flag in MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD REBASE_HEAD rebase-merge rebase-apply sequencer BISECT_START index.lock; do
  marker=$(git -C "$1" rev-parse --git-path "$flag")
  case "$marker" in /*) ;; *) marker="$1/$marker";; esac
  test ! -e "$marker" || fail 'Git operation in progress. Finish it before continuing.'
 done
}
if test -e "$wt" || test -L "$wt"; then
 test -d "$wt" && test ! -L "$wt" && test ! -L "$wt/.git" || fail 'Unexpected workspace path'
 test "$(child rev-parse --show-toplevel)" = "$wt" || fail 'Workspace moved'
 if test "$isolated" = yes; then
  test -d "$wt/.git" && test "$(child rev-parse --path-format=absolute --git-common-dir)" = "$wt/.git" && test "$(child config --local --get amazme.swarm-owner)" = "$ref" || fail 'Clone ownership changed'
 else
  test -f "$wt/.git" && test "$(child rev-parse --path-format=absolute --git-common-dir)" = "$(git rev-parse --path-format=absolute --git-common-dir)" || fail 'Workspace repository changed'
 fi
 test "$(child symbolic-ref -q HEAD)" = "$ref" || fail 'Worker branch changed or detached'
 idle "$wt"
 changes=$(child status --porcelain --untracked-files=all --ignore-submodules=none)
 test -z "$changes" || fail 'Worker has uncommitted files. Commit or review them in the worktree first.'
else
 test "$action" = cleanup || fail 'Workspace directory missing'
 if test "$isolated" = yes; then
  ${w.operation === "cleanup" || w.state === "preparing" ? "echo removed; exit 0" : "fail 'Clone missing or moved. Restore it before cleanup.'"}
 fi
 list=$(git worktree list --porcelain)
 if printf '%s\\n' "$list" | grep -Fx -e "worktree $wt" -e "branch $ref" >/dev/null; then fail 'Workspace missing or moved. Check git worktree list.'; fi
 if ! git show-ref --verify --quiet "$ref"; then echo removed;exit 0;fi
fi
workerGit() { if test "$isolated" = yes; then child "$@"; else git "$@"; fi; }
if workerGit symbolic-ref -q "$ref" >/dev/null; then fail 'Worker ref is symbolic'; fi
tip=$(workerGit rev-parse --verify "$ref")
if test "$isolated" = yes; then
 git fetch --no-tags --no-write-fetch-head --no-recurse-submodules -- "$wt" "$tip" >&2
fi
git merge-base --is-ancestor "$base" "$tip" || fail 'Worker history no longer contains the assigned base'
state=ready
if git merge-base --is-ancestor "$tip" "$targetHead"; then state=merged; fi
if test "$action" = merge; then
 test "$tip" = "$expected" || fail 'Worker head changed. Inspect and verify again.'
 if test "$state" != merged; then
  idle "$root"
  changes=$(git status --porcelain --untracked-files=all --ignore-submodules=none)
  test -z "$changes" || fail 'Coordinator has uncommitted files. Preserve them and retry after the checkout is clean.'
  landing="$tip"
  if ! git merge-base --is-ancestor "$targetHead" "$tip"; then
   tree=$(git merge-tree --write-tree "$targetHead" "$tip") || { printf '%s\\n' "$tree" >&2; fail 'Merge conflict or unsupported merge-tree. Resolve on the worker branch and inspect again.'; }
   landing=$(git commit-tree "$tree" -p "$targetHead" -p "$tip" -m "Merge swarm worker $worker into \${target#refs/heads/}")
  fi
  test "$(git symbolic-ref -q HEAD)" = "$target" && test "$(git rev-parse HEAD)" = "$targetHead" && test "$(workerGit rev-parse "$ref")" = "$tip" || fail 'Branch changed during merge'
  git merge --ff-only --no-autostash --no-overwrite-ignore "$landing" >&2
  git merge-base --is-ancestor "$tip" HEAD || fail 'Could not verify landed commit'
  state=merged
 fi
fi
if test "$action" = cleanup; then
 test "$state" = merged || fail 'Unmerged commits retained. Inspect and merge before cleanup.'
 if test -d "$wt"; then
  if test "$isolated" = yes; then
   test "$(child for-each-ref --format='%(refname)')" = "$ref" || fail 'Extra clone refs retained'
   test "$(child worktree list --porcelain | grep -c '^worktree ')" = 1 || fail 'Clone has other worktrees'
   test ! -e "$wt/.git/modules" && test ! -e "$wt/.git/worktrees" || fail 'Clone contains nested repositories'
   # Git status does not report empty directories. Check before removing any indexed files.
   empty=$(find "$wt" -path "$wt/.git" -prune -o -type d -empty -print)
   test -z "$empty" || fail 'Extra clone directories retained'
   objects=$(child fsck --no-progress --unreachable --no-reflogs) || fail 'Clone verification failed'
   test -z "$objects" || fail 'Unreachable clone objects retained'
  else
   list=$(git worktree list --porcelain)
   test "$(printf '%s\\n' "$list" | grep -Fxc -e "branch $ref")" -eq 1 || fail 'Worker branch still checked out elsewhere.'
  fi
  files=$(child status --porcelain --ignored=matching --untracked-files=all --ignore-submodules=none)
  test -z "$files" || fail 'Worker has local or ignored files. Review them before cleanup.'
  test "$(child rev-parse HEAD)" = "$tip" && test "$(child symbolic-ref -q HEAD)" = "$ref" || fail 'Worker changed during cleanup'
  if test "$isolated" = yes; then
   git merge-base --is-ancestor "$tip" "$target" || fail 'Target changed during cleanup'
   test "$(child config --local --get amazme.swarm-owner)" = "$ref" && test ! -L "$wt" || fail 'Clone changed during cleanup'
   # Only indexed files may be removed. Preserve any unexpected content beside .git.
   child rm -q -r --ignore-unmatch -- .
   test -z "$(find "$wt" -mindepth 1 -maxdepth 1 ! -name .git -print)" || fail 'Extra clone files retained'
   rm -rf -- "$wt/.git"
   rmdir "$wt"
  else
   git worktree remove -- "$wt" >&2
  fi
 fi
 if test "$isolated" = no; then
  list=$(git worktree list --porcelain)
  if printf '%s\\n' "$list" | grep -Fx -e "branch $ref" >/dev/null; then fail 'Worker branch still checked out elsewhere.'; fi
  git merge-base --is-ancestor "$tip" "$target" || fail 'Target changed during cleanup'
  git update-ref --no-deref -d "$ref" "$tip"
 fi
 state=removed
fi
printf '%s\\n' "$state" "$tip"
git diff --no-ext-diff --no-textconv --no-color --stat=76,52,12 "$base" "$tip" --
`,
		ctx,
	);
	if (!["ready", "merged", "removed"].includes(state ?? "") || (head && !oid.test(head)))
		throw invalid("args", "Unexpected Git output");
	return { state: state as "ready" | "merged" | "removed", head, summary: summary.join("\n").trim() };
}
