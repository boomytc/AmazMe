import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { dragAddress, dragNames, writePromise } from "../export-files.ts";

test("export names cannot escape the destination or overwrite a sibling", () => {
	for (const name of ["", ".", "..", "/file", "a/b", "a\\b", "a:b", "file\0", "\n"])
		assert.throws(() => dragNames([name]));
	assert.deepEqual(dragNames(["A.txt", "a.txt", "a.txt"]), ["A.txt", "a 2.txt", "a 3.txt"]);
});
test("only same-origin signed download addresses may provide bytes", () => {
	const origin = "http://127.0.0.1:8899";
	for (const path of [
		"/_pi-roam/sign-in/owner/?key=1",
		"/x/pi.files/download/abc",
		"/x/pi.files/download/../page/x?x=1",
	])
		assert.throws(() => dragAddress(origin + path, origin));
	assert.throws(() => dragAddress("http://127.0.0.1:8799/x/pi.files/download/abc?x=1", origin));
});
test("promised drag streams multiple files, refuses redirects, honours cancellation and cleans up", async (t) => {
	const server = createServer((req, res) => {
		if (req.url.includes("redirect")) res.writeHead(302, { location: "/" });
		res.end("file bytes");
	});
	server.listen(0, "127.0.0.1");
	await once(server, "listening");
	t.after(() => server.close());
	const origin = `http://127.0.0.1:${server.address().port}`;
	const url = `${origin}/x/pi.files/download/a/b/note?key=one`;
	const dir = await mkdtemp(join(tmpdir(), "amazme-test-"));
	t.after(() => rm(dir, { recursive: true, force: true }));
	const paths = dragNames(["笔记.md", "笔记.md"]).map((name) => join(dir, name));
	const signal = new AbortController().signal;
	await Promise.all(paths.map((file) => writePromise(file, url, origin, signal)));
	assert.notEqual(paths[0], paths[1]);
	await assert.rejects(writePromise(paths[0], url, origin, signal), { code: "EEXIST" });
	for (const path of paths) assert.equal(await readFile(path, "utf8"), "file bytes");
	await assert.rejects(writePromise(join(dir, "redirect"), `${url}redirect`, origin, signal));
	await assert.rejects(writePromise(join(dir, "cancel"), url, origin, AbortSignal.abort()));
	assert.equal((await readdir(dir)).length, 2);
});

test("partial and cancelled transfers leave no destination or temporary files", async (t) => {
	const dir = await mkdtemp(join(tmpdir(), "amazme-partial-"));
	t.after(() => rm(dir, { recursive: true, force: true }));
	const server = createServer((req, res) => {
		if (req.url.includes("forbidden")) {
			res.writeHead(403);
			res.end();
			return;
		}
		res.write("first");
	});
	server.listen(0, "127.0.0.1");
	await once(server, "listening");
	t.after(() => {
		server.closeAllConnections();
		server.close();
	});
	const origin = `http://127.0.0.1:${server.address().port}`;
	const url = `${origin}/x/pi.files/download/a/b/file?key=one`;
	const dest = join(dir, "file");
	await assert.rejects(writePromise(dest, `${url}forbidden`, origin, new AbortController().signal));
	const control = new AbortController();
	const transfer = writePromise(dest, url, origin, control.signal);
	const failure = assert.rejects(transfer, { name: "AbortError" });
	try {
		for (let i = 0; i < 100 && !(await readdir(dir)).length; i++)
			await new Promise((resolve) => setTimeout(resolve, 10));
		assert.equal((await readdir(dir)).length, 1);
	} finally {
		control.abort();
	}
	await failure;
	assert.deepEqual(await readdir(dir), []);
});
