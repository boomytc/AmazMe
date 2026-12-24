// The entry a session worker gives its script threads (`codemodeWorker`, `src/worker.ts`): scripts run from it, their
// code kept in the worker's compile cache, though the thread's environment names none.

import assert from "node:assert/strict";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { it } from "node:test";
import { CodemodeSandbox } from "@earendil-works/pi-roam/v1/worker";
import { codemodeWorker } from "../src/worker.ts";

it("keeps a script thread's code in the worker's compile cache, which its environment doesn't name", async (t) => {
	// As in a worker, which took the variable out of its environment.
	const before = process.env.NODE_COMPILE_CACHE;
	delete process.env.NODE_COMPILE_CACHE;
	// A name the entry has to quote.
	const cache = await mkdtemp(join(tmpdir(), "pi-roam-script's cache #1 %20-"));
	let exited: Promise<void> | undefined;
	t.after(async () => {
		if (before !== undefined) process.env.NODE_COMPILE_CACHE = before;
		await exited;
		await rm(cache, { recursive: true, force: true });
	});
	const result = await new CodemodeSandbox({
		workerUrl: codemodeWorker(cache),
		onWorkerStarted(done) {
			exited = done;
		},
	}).execute("return 1 + 1");
	assert.deepEqual(result.ok && result.value, 2);
	// The version directory can exist before the thread has flushed its bytecode on exit.
	assert.ok(exited);
	await exited;
	const entries = await readdir(cache, { recursive: true, withFileTypes: true });
	assert.ok(
		entries.some((entry) => entry.isFile()),
		"no compiled code was kept",
	);
});
