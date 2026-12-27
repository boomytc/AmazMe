import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

export const root = resolve(import.meta.dirname, "../..");

export function releaseDate(now = new Date()) {
	return new Intl.DateTimeFormat("sv-SE", {
		timeZone: "Asia/Shanghai",
		year: "numeric",
		month: "2-digit",
		day: "2-digit",
	}).format(now);
}

export function parseVersion(value) {
	const match = /^(\d{2})\.(\d{2})(\d{2})\.([1-9]\d*)$/.exec(value);
	if (!match) return;
	const [, year, month, day, revision] = match;
	const date = `20${year}-${month}-${day}`;
	const parsed = new Date(date);
	if (!Number.isFinite(parsed.valueOf()) || !parsed.toISOString().startsWith(date)) return;
	if (!Number.isSafeInteger(Number(revision))) return;
	return {
		display: value,
		date,
		revision: Number(revision),
		numeric: `${Number(year)}.${Number(month + day)}.${revision}`,
	};
}

export function nextVersion(previous, date) {
	if (previous && previous.date > date) throw new Error(`Release date ${date} precedes ${previous.display}`);
	const revision = previous?.date === date ? previous.revision + 1 : 1;
	const result = parseVersion(`${date.slice(2, 4)}.${date.slice(5, 7)}${date.slice(8)}.${revision}`);
	assert.ok(result && result.date === date, `Invalid release date or revision: ${date} #${revision}`);
	return result;
}

export function manifests(directory) {
	const read = (path) => JSON.parse(readFileSync(join(directory, path), "utf8"));
	const desktop = read("apps/electron/package.json");
	const workspace = read("package.json");
	const lock = read("package-lock.json");
	return {
		desktop,
		workspace,
		lock,
		entries: [workspace, desktop, lock, lock.packages[""], lock.packages["apps/electron"]],
	};
}

// Builds and launches never consult Git or the clock.
export function productVersion(directory = root) {
	const version = parseVersion(readFileSync(join(directory, "VERSION"), "utf8").trim());
	assert.ok(version, "Expected a valid YY.MMDD.R in VERSION");
	const { entries } = manifests(directory);
	for (const entry of entries) {
		assert.equal(
			entry.version,
			version.numeric,
			`Expected ${version.numeric} in ${entry.name}. Run ./start.sh prepare-version`,
		);
	}
	return version;
}

if (import.meta.main) console.log(productVersion().display);
