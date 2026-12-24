// Evidence references actual results of this conversation. A file reference is only a version check within its work folder.
import { type Context, invalid, pathBelow } from "@earendil-works/pi-roam/v1";
import type { ExecutionEnv } from "@earendil-works/pi-roam/v1/worker";
import { type FileVersion, type Goal, valid } from "./contract.ts";
import type { Runtime } from "./runtime.ts";
export async function fingerprint(env: ExecutionEnv | undefined, path: string, ctx: Context): Promise<FileVersion> {
	if (!env) throw invalid("args", "No working folder");
	const absolute = await env.absolutePath(path, ctx);
	if (!absolute.ok || !pathBelow(env.cwd, absolute.value)?.length)
		throw invalid("args", "Use a file inside the working folder");
	const [base, real] = await Promise.all([env.canonicalPath(env.cwd, ctx), env.canonicalPath(absolute.value, ctx)]);
	if (!base.ok || !real.ok || !pathBelow(base.value, real.value)?.length)
		throw invalid("args", "Evidence must stay inside the working folder");
	const opened = await env.openBinaryReader(absolute.value, { noFollow: true }, ctx);
	if (!opened.ok) throw invalid("args", `Cannot verify file: ${path}`);
	const reader = opened.value;
	try {
		const info = await reader.info(ctx);
		if (!info.ok || info.value.size > 8 * 1024 * 1024)
			throw invalid("args", "Use a regular evidence file up to 8 MiB");
		const { size, mtimeMs } = info.value;
		const data = new Uint8Array(size);
		for (let offset = 0; offset < size; ) {
			const chunk = await reader.read(offset, Math.min(65536, size - offset), ctx);
			if (!chunk.ok || !chunk.value.length) throw invalid("args", "File changed while reading");
			data.set(chunk.value, offset);
			offset += chunk.value.length;
		}
		const after = await reader.info(ctx);
		if (!after.ok || after.value.size !== size || after.value.mtimeMs !== mtimeMs)
			throw invalid("args", "File changed while reading");
		const digest = await crypto.subtle.digest("SHA-256", data);
		return {
			path,
			version: [
				env.id,
				real.value,
				mtimeMs,
				Array.from(new Uint8Array(digest), (n) => n.toString(16).padStart(2, "0")).join(""),
			].join(":"),
		};
	} finally {
		await reader.close(ctx);
	}
}
export async function staleFile(
	g: Pick<Goal, "tasks">,
	env: ExecutionEnv | undefined,
	ctx: Context,
	seen = new Map<string, string>(),
) {
	for (const task of g.tasks)
		for (const file of task.evidence?.files ?? []) {
			if (!seen.has(file.path)) {
				try {
					seen.set(file.path, (await fingerprint(env, file.path, ctx)).version);
				} catch {
					ctx.abortSignal?.throwIfAborted();
					return file.path;
				}
			}
			if (seen.get(file.path) !== file.version) return file.path;
		}
	return undefined;
}

// A confirmed file edit may preserve independent file-only checks, never execution receipts or ordered checks.
// Compare actual bytes and identity, including through aliases. Final submission checks them again.
export async function recheckedFiles(g: Goal, rt: Runtime, ctx: Context) {
	if (g.policy.ordered) return;
	const indices: number[] = [];
	const seen = new Map<string, string>();
	const parents = new Set(g.tasks.map((item) => item.parent));
	let env: ExecutionEnv | undefined;
	for (const [index, step] of g.tasks.entries()) {
		if (
			!valid(g, step) ||
			step.proof !== "file" ||
			!step.evidence?.files.length ||
			step.evidence.sources.length ||
			step.parent !== undefined ||
			parents.has(index + 1)
		)
			continue;
		try {
			env ??= await rt.env(ctx);
			if (!(await staleFile({ tasks: [step] }, env, ctx, seen))) indices.push(index);
		} catch {
			ctx.abortSignal?.throwIfAborted();
			return;
		}
	}
	return { id: g.id, revision: g.revision, indices };
}
