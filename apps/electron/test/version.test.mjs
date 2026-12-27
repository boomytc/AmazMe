import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { prepareVersion } from "../prepare-version.mjs";
import { nextVersion, parseVersion, productVersion, releaseDate, root } from "../version.mjs";

test("calendar dates, Beijing midnight and year rollover are independent of local time", () => {
	for (const invalid of [
		"0.1.0",
		"26.101.1",
		"26.0001.1",
		"26.1301.1",
		"26.0431.1",
		"26.0229.1",
		"26.1227.0",
		"26.1227.01",
		"26.1227.1-beta",
		"26.1227.1+test",
		"v26.1227.1",
	])
		assert.equal(parseVersion(invalid), undefined, invalid);
	assert.equal(releaseDate(new Date("2028-02-28T16:00:00Z")), "2028-02-29");
	assert.equal(releaseDate(new Date("2026-12-31T15:59:59Z")), "2026-12-31");
	assert.equal(releaseDate(new Date("2026-12-31T16:00:00Z")), "2027-01-01");
	assert.equal(nextVersion(parseVersion("26.1231.9"), "2026-12-31").display, "26.1231.10");
	assert.equal(nextVersion(parseVersion("26.1231.10"), "2027-01-01").display, "27.0101.1");
	assert.throws(() => nextVersion(undefined, "2027-02-29"));
	assert.throws(() => nextVersion(parseVersion("27.0101.1"), "2026-12-31"), /precedes/);
});

test("npm and macOS numeric versions are reversible and ordered across old releases and zero-padded dates", () => {
	let previous = [0, 1, 0];
	for (const display of ["26.1227.1", "26.1231.9", "26.1231.10", "27.0101.1", "27.0930.2", "27.1001.1", "28.0229.1"]) {
		const { numeric } = parseVersion(display);
		assert.match(numeric, /^[1-9]\d*\.[1-9]\d*\.[1-9]\d*$/);
		const [yy, mmdd, revision] = numeric.split(".");
		assert.equal(`${yy}.${mmdd.padStart(4, "0")}.${revision}`, display);
		const parts = numeric.split(".").map(Number);
		const changed = parts.findIndex((part, i) => part !== previous[i]);
		assert.ok(parts[changed] > previous[changed]);
		previous = parts;
	}
});

test("only published AmazMe tags allocate revisions and failed preparation leaves local builds usable", (t) => {
	const dir = mkdtempSync(join(tmpdir(), "amazme-version-"));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	// Never inherit the caller's Git directory, index, hooks or remote rewrites.
	t.mock.property(process, "env", {
		PATH: process.env.PATH,
		HOME: dir,
		GIT_CONFIG_NOSYSTEM: "1",
		GIT_ALLOW_PROTOCOL: "file",
	});
	const git = (...args) => execFileSync("git", args, { cwd: dir, encoding: "utf8", stdio: "pipe" }).trim();
	git("init", "-q");
	git("init", "-q", "--bare", "remote.git");
	git("remote", "add", "origin", join(dir, "remote.git"));
	const write = (path, data) => writeFileSync(join(dir, path), data);
	const read = (path) => readFileSync(join(dir, path), "utf8");
	mkdirSync(join(dir, "apps/electron"), { recursive: true });
	mkdirSync(join(dir, "node_modules"));
	const installed = "node_modules/.package-lock.json";
	const files = ["VERSION", "package.json", "apps/electron/package.json", "package-lock.json", installed];
	for (const path of [...files.slice(0, 4), "start.sh", "apps/electron/version.mjs"])
		copyFileSync(join(root, path), join(dir, path));
	const lock = JSON.parse(read("package-lock.json"));
	const { "apps/electron": desktop, "apps/roam": roam } = lock.packages;
	write(installed, JSON.stringify({ name: lock.name, packages: { "apps/electron": desktop, "apps/roam": roam } }));
	const commit = (version) => {
		write("VERSION", `${version}\n`);
		git("add", "VERSION");
		git("-c", "user.name=test", "-c", "user.email=test@example.org", "commit", "--no-gpg-sign", "-qm", version);
	};
	commit("26.1227.1430");
	git("update-ref", "refs/tags/v26.1227.88", "HEAD");
	const prepare = () => prepareVersion(dir, "2026-12-27");
	assert.equal(prepare(), "26.1227.1");
	// Populate only the isolated, on-disk origin. No external repository is involved.
	const remote = (...args) => git("--git-dir=remote.git", ...args);
	remote("fetch", "--no-tags", dir, "HEAD");
	const tag = (name) => remote("update-ref", `refs/tags/${name}`, "FETCH_HEAD");
	for (const name of ["v0.1.0", "v26.1227.1430", "v26.1227.9-rc", "v27.0229.1", "other/v26.1227.5"]) tag(name);
	assert.equal(prepare(), "26.1227.1");
	git("add", "apps/electron/version.mjs");
	const release = (version) => {
		commit(version);
		remote("fetch", "--no-tags", dir, "HEAD");
		tag(`v${version}`);
	};
	release("26.1227.1");
	assert.equal(prepare(), "26.1227.2");
	tag("v26.1227.5");
	assert.throws(prepare, /VERSION.*26\.1227\.5/);
	assert.equal(productVersion(dir).display, "26.1227.2");
	remote("update-ref", "-d", "refs/tags/v26.1227.5");
	release("26.1227.9");
	release("26.1227.10");
	// A stale local tag by the same name must not override the remote object.
	git("update-ref", "refs/tags/v26.1227.10", "HEAD~1");
	assert.equal(prepare(), "26.1227.11");
	// A real four-digit revision has matching release metadata, unlike the time tag above.
	release("26.1227.1000");
	assert.equal(prepare(), "26.1227.1001");
	assert.equal(prepareVersion(dir, "2027-01-01"), "27.0101.1");
	const snapshot = () => files.map((file) => statSync(join(dir, file), { bigint: true }).mtimeNs);
	const before = snapshot();
	assert.equal(prepareVersion(dir, "2027-01-01"), "27.0101.1");
	assert.throws(() => prepareVersion(dir, "2026-12-26"), /precedes/);
	remote(
		"-c",
		"user.name=test",
		"-c",
		"user.email=test@example.org",
		"tag",
		"-a",
		"v26.1227.1001",
		"-m",
		"test",
		"FETCH_HEAD",
	);
	assert.throws(prepare, /ls-tree/);
	remote("update-ref", "-d", "refs/tags/v26.1227.1001");
	process.env.GIT_DIR = join(dir, "remote.git");
	assert.equal(prepareVersion(dir, "2027-01-01"), "27.0101.1");
	delete process.env.GIT_DIR;
	git("remote", "remove", "origin");
	git("init", "-q", "--bare", "origin");
	assert.throws(prepare, /remote get-url origin/);
	git("remote", "add", "origin", join(dir, "missing"));
	assert.throws(prepare, /ls-remote/);
	assert.deepEqual(snapshot(), before);
	assert.equal(productVersion(dir).numeric, "27.101.1");
	assert.equal(JSON.parse(read(installed)).packages["apps/electron"].version, "27.101.1");
	assert.deepEqual(JSON.parse(read("package-lock.json")).packages["apps/roam"], roam);
	assert.equal(execFileSync(join(dir, "start.sh"), ["version"], { encoding: "utf8" }), "27.0101.1\n");
	write("apps/electron/package.json", JSON.stringify({ ...desktop, version: "0.1.0" }));
	assert.throws(() => productVersion(dir), /Expected 27.101.1/);
});
