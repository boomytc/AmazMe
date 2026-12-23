import { createWriteStream } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, parse } from "node:path";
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

// Only materialize bytes authorized by the server. Never accept a local path from a web facet.
export async function stageFiles(items: { name: string; url: string }[], origin: string, signal: AbortSignal) {
	const urls = items.map((i) => dragAddress(i.url, origin));
	const names = dragNames(items.map((i) => i.name));
	signal.throwIfAborted();
	const dir = await mkdtemp(join(tmpdir(), "amazme-export-"));
	const dispose = () => rm(dir, { recursive: true, force: true });
	const paths: string[] = [];
	try {
		for (const [index, url] of urls.entries()) {
			const name = names[index];
			if (!name) throw new Error("Missing filename");
			const file = join(dir, name);
			const result = await fetch(url, { signal, redirect: "error" });
			if (!result.ok || !result.body) throw new Error("Cannot download file");
			await pipeline(result.body, createWriteStream(file, { flags: "wx", mode: 0o600 }), { signal });
			paths.push(file);
		}
		signal.throwIfAborted();
		return { paths, dispose };
	} catch (error) {
		await dispose();
		throw error;
	}
}
