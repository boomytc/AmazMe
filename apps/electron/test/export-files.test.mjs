import assert from "node:assert/strict";
import { once } from "node:events";
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { test } from "node:test";
import { dragAddress, dragNames, stageFiles } from "../export-files.ts";

test("export names cannot escape the temporary directory or overwrite a sibling", () => {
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
test("drag streams multiple files, refuses redirects, honours cancellation and cleans up", async (t) => {
	const server = createServer((req, res) => {
		if (req.url.includes("redirect")) res.writeHead(302, { location: "/" });
		res.end("file bytes");
	});
	server.listen(0, "127.0.0.1");
	await once(server, "listening");
	t.after(() => server.close());
	const origin = `http://127.0.0.1:${server.address().port}`;
	const url = `${origin}/x/pi.files/download/a/b/note?key=one`;
	const item = { name: "笔记.md", url };
	const batch = await stageFiles([item, item], origin, new AbortController().signal);
	try {
		assert.equal(batch.paths.length, 2);
		assert.notEqual(batch.paths[0], batch.paths[1]);
		for (const file of batch.paths) assert.equal(readFileSync(file, "utf8"), "file bytes");
	} finally {
		await batch.dispose();
	}
	assert.ok(!existsSync(batch.paths[0]));
	await assert.rejects(stageFiles([{ ...item, url: `${url}redirect` }], origin, new AbortController().signal));
	await assert.rejects(stageFiles([item], origin, AbortSignal.abort()));
});
