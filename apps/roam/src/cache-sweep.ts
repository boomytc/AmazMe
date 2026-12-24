// Retire only Node version directories in AmazMe's old node/ cache and stale versions in workers/.
// A custom --dir may contain unrelated files. Never descend through a linked cache or version directory.
// Yield regularly so a large old cache does not delay session work.

import { lstat, opendir, readdir, rmdir, unlink } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

/** How many files go before a rest, and how long it is: about 2,000 files a second. */
const FEW = 100;
const REST_MS = 50;

/** Clears `cacheDir` as this file's head says, until done or `signal` aborts. It never fails: a cache is no one's data. */
export async function sweepCache(cacheDir: string, signal: AbortSignal | undefined): Promise<void> {
	if (!(await isFolder(cacheDir))) return;
	const removed = { files: 0 };
	for (const name of ["node", "workers"]) {
		const root = join(cacheDir, name);
		if (!(await isFolder(root))) continue;
		const versions = await readdir(root).catch((): string[] => []);
		for (const version of versions) {
			if (signal?.aborted) return;
			if (!/^v\d+\.\d+\.\d+-[\w]+-[\da-f]+(?:-\d+)?$/.test(version)) continue;
			if (name === "workers" && version.startsWith(`${process.version}-`)) continue;
			const path = join(root, version);
			try {
				if (await isFolder(path)) await remove(path, removed, signal);
			} catch {
				// A close, an inaccessible folder or another process removing the same files can interrupt a sweep.
			}
		}
		if (name === "node" && versions.length > 0 && !signal?.aborted) await rmdir(root).catch(() => {});
	}
}

/** Whether `path` is a folder itself, no link to one. */
async function isFolder(path: string): Promise<boolean> {
	return (await lstat(path).catch(() => undefined))?.isDirectory() === true;
}

/** Removes the folder `path` with all in it, a link in it as a link; `removed` counts the files for the rests. */
async function remove(path: string, removed: { files: number }, signal: AbortSignal | undefined): Promise<void> {
	for await (const entry of await opendir(path, { bufferSize: FEW })) {
		signal?.throwIfAborted();
		const at = join(path, entry.name);
		if (entry.isDirectory()) await remove(at, removed, signal);
		else await unlink(at);
		if (++removed.files % FEW === 0) await sleep(REST_MS, undefined, { signal, ref: false });
	}
	await rmdir(path);
}
