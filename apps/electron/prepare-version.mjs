import { execFileSync } from "node:child_process";
import { existsSync, lstatSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { manifests, nextVersion, parseVersion, releaseDate, root } from "./version.mjs";

function publishedVersion(directory) {
	// Pin the checkout even when called from a Git hook or inside another repository.
	const git = (...args) =>
		execFileSync("git", ["--git-dir=.git", ...args], { cwd: directory, encoding: "utf8", stdio: "pipe" }).trim();
	// Without a configured remote, ls-remote can silently use a directory named origin.
	git("remote", "get-url", "origin");
	const refs = git("ls-remote", "--tags", "--refs", "origin", "refs/tags/v*");
	const candidates = [];
	for (const line of refs.split("\n")) {
		if (!line) continue;
		const ref = /^([a-f0-9]+)\s+refs\/tags\/v(.+)$/.exec(line);
		if (!ref) throw new Error(`Unexpected tag from origin: ${line}`);
		const [, oid, label] = ref;
		const version = parseVersion(label);
		if (version) candidates.push({ oid, version });
	}
	candidates.sort((a, b) => b.version.date.localeCompare(a.version.date) || b.version.revision - a.version.revision);
	for (const { oid, version } of candidates) {
		// Old HHmm tags may even match their own VERSION. Check for the date
		// versioning code in the tagged source, using origin's object, not a local tag.
		const files = git("ls-tree", "--name-only", oid, "--", "VERSION", "apps/electron/version.mjs");
		if (!files || (/\.\d{4}$/.test(version.display) && !files.includes("apps/electron/version.mjs"))) continue;
		if (git("show", `${oid}:VERSION`) !== version.display)
			throw new Error(`Tagged VERSION differs from origin tag v${version.display}`);
		return version;
	}
}

export function prepareVersion(directory = root, date) {
	const { display, numeric } = nextVersion(publishedVersion(directory), date ?? releaseDate());
	const { workspace, desktop, lock, entries } = manifests(directory);
	const files = new Map([
		["package.json", workspace],
		["apps/electron/package.json", desktop],
		["package-lock.json", lock],
	]);
	// Roam checks installed workspace versions against the lock on startup.
	const installedPath = "node_modules/.package-lock.json";
	if (
		lstatSync(join(directory, "node_modules"), { throwIfNoEntry: false })?.isDirectory() &&
		lstatSync(join(directory, installedPath), { throwIfNoEntry: false })?.isFile()
	) {
		const installed = JSON.parse(readFileSync(join(directory, installedPath), "utf8"));
		const app = installed.packages?.["apps/electron"];
		if (installed.name === workspace.name && app?.name === desktop.name) {
			entries.push(installed, app);
			files.set(installedPath, installed);
		}
	}
	for (const entry of entries) entry.version = numeric;

	const update = (path, content) => {
		const file = join(directory, path);
		if (!existsSync(file) || readFileSync(file, "utf8") !== content) writeFileSync(file, content);
	};
	for (const [path, data] of files) update(path, `${JSON.stringify(data, null, "\t")}\n`);
	update("VERSION", `${display}\n`);
	return display;
}

if (import.meta.main) {
	try {
		console.log(prepareVersion());
	} catch (error) {
		console.error(`Cannot prepare AmazMe version: ${error.message}`);
		process.exitCode = 1;
	}
}
