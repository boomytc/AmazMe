import { createWriteStream } from "node:fs";
import { constants, copyFile, link, mkdtemp, rm } from "node:fs/promises";
import { dirname, join, parse } from "node:path";
import { pipeline } from "node:stream/promises";

export function dragAddress(raw: string, origin: string) {
	const url = new URL(raw);
	if (
		url.origin !== origin ||
		url.username ||
		url.password ||
		url.hash ||
		!url.search ||
		!url.pathname.startsWith("/x/pi.files/download/")
	)
		throw new Error("Invalid download");
	return url.href;
}
export function dragNames(names: string[]) {
	const used = new Set<string>();
	return names.map((name) => {
		if (
			!name ||
			name === "." ||
			name === ".." ||
			/[/\\:]/.test(name) ||
			Array.from(name).some((c) => c.charCodeAt(0) < 32)
		)
			throw new Error("Invalid file");
		const base = parse(name);
		let result = name;
		let index = 2;
		while (used.has(result.normalize().toLowerCase())) result = `${base.name} ${index++}${base.ext}`;
		used.add(result.normalize().toLowerCase());
		return result;
	});
}

// AppKit chooses the destination. Publish the complete file atomically, never replace an existing file.
export async function writePromise(destination: string, raw: string, origin: string, signal: AbortSignal) {
	const url = dragAddress(raw, origin);
	signal.throwIfAborted();
	const dir = await mkdtemp(join(dirname(destination), ".amazme-"));
	try {
		const result = await fetch(url, { signal, redirect: "error" });
		if (result.status !== 200 || !result.body) {
			await result.body?.cancel();
			throw new Error("Cannot download file");
		}
		const part = join(dir, "part");
		await pipeline(result.body, createWriteStream(part, { flags: "wx", mode: 0o600 }), { signal });
		signal.throwIfAborted();
		try {
			await link(part, destination);
		} catch (error) {
			// Removable media may not support hard links. Preserve no-overwrite semantics there too.
			if (
				!(error instanceof Error && "code" in error && ["ENOTSUP", "EPERM", "EOPNOTSUPP"].includes(String(error.code)))
			)
				throw error;
			await copyFile(part, destination, constants.COPYFILE_EXCL);
		}
	} finally {
		await rm(dir, { recursive: true, force: true });
	}
}
