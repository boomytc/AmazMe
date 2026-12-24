// Which AGENTS.md files there are for one location, found on the server by asking the machines, never reading one.
// A folder reached twice on one machine (the global folder again, or through a link) is listed at each place, marked as
// one file (`same`): the holder applies the switches first, then keeps the first, as the prompt's read does, and the
// file is asked about once.
// This answers as the prompt's read does but for two files nobody writes on purpose: one that can't be read and one
// holding only a byte-order mark are listed here, left out of the prompt. Only an absence means "no file": any other
// failure fails the whole look, so a machine that can't answer never shows as one with fewer files.

import type { Context } from "@earendil-works/pi-roam/v1";
import type { ExecutionEnv } from "@earendil-works/pi-roam/v1/server";
import type { FoundFile } from "./agents-files-list.ts";
import { answered, fromRoot, present } from "./machine-paths.ts";
import type { WatchTarget } from "./project-context.ts";
import { type Candidate, GLOBAL_FOLDERS, globalInstruction, instructionIn, NAMES } from "./prompt-folders.ts";

/** Where to look: the server's machine and the location's, and the location's folder. */
export type Where = {
	readonly server: ExecutionEnv;
	readonly machine: ExecutionEnv;
	/** Whether the location's machine is the server's (This device): its global file is the server's then. */
	readonly ownMachine: boolean;
	/** A full path on the location's machine. */
	readonly folder: string;
};

/** The files at `at`, in prompt order (see the file's head); rejects when a machine can't answer. */
export async function foundFiles(at: Where, context: Context): Promise<readonly FoundFile[]> {
	const globalOn = async (fs: ExecutionEnv, source: "serverGlobal" | "machineGlobal") => {
		const picked = answered(await globalInstruction(fs, context));
		return picked ? [{ fs, source, ...picked }] : [];
	};
	const working = async () => {
		const paths = await fromRoot(at.machine, at.folder, context);
		return Promise.all(
			paths.map(async (folder) => ({
				fs: at.machine,
				source: "workingFolder" as const,
				folder,
				real: present(await at.machine.canonicalPath(folder, context)),
				file: undefined,
			})),
		);
	};
	const [server, machine, project] = await Promise.all([
		globalOn(at.server, "serverGlobal"),
		at.ownMachine ? [] : globalOn(at.machine, "machineGlobal"),
		working(),
	]);
	// Resolve each real folder once. A linked folder still has its own display path and switch.
	type Match = { same: number; folder: string; file: Promise<Candidate | undefined> };
	const seen = new Map<string, Map<string, Match>>();
	const found = await Promise.all(
		[...server, ...machine, ...project].map(async ({ fs, source, folder, real, file }, index) => {
			if (real === undefined) return undefined;
			const byPath = seen.get(fs.id) ?? new Map<string, Match>();
			seen.set(fs.id, byPath);
			const match = byPath.get(real) ?? {
				same: index,
				folder,
				file: file ? Promise.resolve(file) : instructionIn(fs, folder, context).then(present),
			};
			byPath.set(real, match);
			const selected = await match.file;
			if (!selected || selected.size === 0) return undefined;
			const path =
				match.folder === folder ? selected.path : answered(await fs.joinPath([folder, selected.name], context));
			return { path, source, same: match.same };
		}),
	);
	return found.filter((file) => file !== undefined);
}

/** Watch both global roots, including paths that could become active after creation or removal. */
export async function watchTargets(
	at: Where,
	context: Context,
): Promise<{ readonly server: readonly WatchTarget[]; readonly machine: readonly WatchTarget[] }> {
	const targetsOn = async (fs: ExecutionEnv, global: boolean, working: boolean) => {
		const folders = global
			? await Promise.all(GLOBAL_FOLDERS.map(async (path) => answered(await fs.absolutePath(path, context))))
			: [];
		if (working) folders.push(...(await fromRoot(fs, at.folder, context)));
		const targets: WatchTarget[] = [];
		for (const folder of new Set(folders)) {
			for (const name of NAMES) targets.push({ path: answered(await fs.joinPath([folder, name], context)) });
		}
		return targets;
	};
	const [server, machine] = await Promise.all([
		targetsOn(at.server, true, false),
		targetsOn(at.machine, !at.ownMachine, true),
	]);
	return { server, machine };
}
