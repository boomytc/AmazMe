// Worker-side Git queries. Never let inherited GIT_DIR, GIT_WORK_TREE or GIT_INDEX_FILE redirect a checkpoint.
import { type Context, invalid, pathParts } from "@earendil-works/pi-roam/v1";
import type { ExecutionEnv } from "@earendil-works/pi-roam/v1/worker";
import { Git } from "./git-run.ts";

export const objectId = /^[0-9a-f]{40}(?:[0-9a-f]{24})?$/;

export function repository(env: ExecutionEnv, folder: string, ctx: Context) {
	const git = new Git(env, folder, true);
	async function query(args: readonly string[], limit = 8192) {
		const result = await git.must(args, limit, ctx);
		if (result.cut || result.stdout.includes("\ufffd")) throw invalid("args", "Incomplete or unsupported Git output");
		return result.stdout;
	}
	async function line(...args: string[]) {
		const out = (await query(args)).replace(/\r?\n$/, "");
		if (/[\r\n]/.test(out)) throw invalid("args", "Unexpected multiline Git result");
		return out;
	}
	return { line, query, root: () => line("rev-parse", "--show-toplevel") };
}

// Keep a lock, temporary index or ownership checks and the mutation they guard in one remote operation.
export function quote(value: string) {
	return `'${value.replaceAll("'", "'\\''")}'`;
}

const setup = `set -eu
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
export GIT_NO_REPLACE_OBJECTS=1 GIT_TERMINAL_PROMPT=0 GIT_MERGE_AUTOEDIT=no
`;
export async function transaction(env: ExecutionEnv, command: string, cwd: string, ctx: Context, timeout = 4000) {
	if (pathParts(cwd)?.rules.system !== "posix") throw invalid("args", "This Git operation needs a POSIX workspace.");
	let stdout = "",
		stderr = "",
		overflow = false;
	const result = await env.exec(
		setup + command,
		{
			cwd,
			timeout,
			onOutput: (chunk, _ctx, info) => {
				if (info.stream === "stderr") stderr = (stderr + chunk).slice(-2048);
				else if (!overflow) {
					stdout += chunk;
					overflow = stdout.length > 8192;
				}
			},
		},
		ctx,
	);
	ctx.abortSignal?.throwIfAborted();
	return { ok: result.ok && result.value.exitCode === 0 && !overflow, stdout, stderr };
}
