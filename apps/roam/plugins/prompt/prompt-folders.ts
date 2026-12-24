// Shared by Settings and the worker. Choose a global file by metadata before the worker reads
// its contents. Only a missing file permits fallback, even if the selected file is empty or unreadable.
import type { Context } from "@earendil-works/pi-roam/v1";
import type { ExecutionEnv, FileError, Result } from "@earendil-works/pi-roam/v1/server";

export const PROMPT_DIRS = ["amazme", "pi"] as const;
export const GLOBAL_FOLDERS = PROMPT_DIRS.map((name) => `~/.config/${name}`);
export const NAMES = ["AGENTS.override.md", "AGENTS.md", "AGENTS.MD", "CLAUDE.md", "CLAUDE.MD"];

export type Candidate = { readonly path: string; readonly name: string; readonly size: number };
type Picked = { readonly folder: string; readonly real: string; readonly file: Candidate };

const missing = (error: FileError) => error.code === "not_found" || error.code === "not_directory";

/** Stop before probing the legacy directory if the preferred directory has an instruction file. */
export async function globalInstruction(
	fs: ExecutionEnv,
	context: Context,
): Promise<Result<Picked | undefined, FileError>> {
	for (const root of GLOBAL_FOLDERS) {
		const folder = await fs.absolutePath(root, context);
		if (!folder.ok) return folder;
		const real = await fs.canonicalPath(folder.value, context);
		if (!real.ok) {
			if (missing(real.error)) continue;
			return real;
		}
		const found = await instructionIn(fs, folder.value, context);
		if (!found.ok) return found;
		if (found.value) return { ok: true, value: { folder: folder.value, real: real.value, file: found.value } };
	}
	return { ok: true, value: undefined };
}

/** Ask about the names in parallel, but only an error before the winning name matters. */
export async function instructionIn(
	fs: ExecutionEnv,
	folder: string,
	context: Context,
): Promise<Result<Candidate | undefined, FileError>> {
	const candidates = await Promise.all(
		NAMES.map(async (name) => {
			const path = await fs.joinPath([folder, name], context);
			if (!path.ok) return path;
			let info = await fs.fileInfo(path.value, context);
			if (info.ok && info.value.kind === "symlink") {
				const real = await fs.canonicalPath(path.value, context);
				if (!real.ok) return real;
				info = await fs.fileInfo(real.value, context);
			}
			if (!info.ok) return info;
			return {
				ok: true,
				value: info.value.kind === "file" ? { name, path: path.value, size: info.value.size } : undefined,
			} as const;
		}),
	);
	for (const candidate of candidates) {
		if (!candidate.ok) {
			if (!missing(candidate.error)) return candidate;
		} else if (candidate.value !== undefined) return candidate;
	}
	return { ok: true, value: undefined };
}
