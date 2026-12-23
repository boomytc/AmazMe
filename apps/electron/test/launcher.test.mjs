import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";

test(
	"the desktop cold start forwards the selected port and blocks Pi Roam before launch",
	{ skip: process.platform !== "darwin" },
	(t) => {
		const home = mkdtempSync(join(tmpdir(), "amazme-launch-"));
		t.after(() => rmSync(home, { recursive: true, force: true }));
		const node = join(home, "node");
		// Report the exact server arguments without starting any service or contacting a real profile.
		writeFileSync(node, '#!/bin/sh\nif [ "$1" = "--version" ]; then echo v26.15.1; else printf "%s\\n" "$@"; fi\n', {
			mode: 0o700,
		});
		const launch = (port) =>
			spawnSync(resolve(import.meta.dirname, "../../../start.sh"), ["server", "start"], {
				encoding: "utf8",
				env: { ...process.env, HOME: home, AMAZME_NODE: node, AMAZME_PORT: port },
			});
		const result = launch("19836");
		assert.equal(result.status, 0, result.stderr);
		assert.deepEqual(result.stdout.trim().split("\n").slice(-5), ["start", "--pi", "default", "--port", "19836"]);
		for (const invalid of ["8799", "08799", "65536", "0", "-1"]) {
			const blocked = launch(invalid);
			assert.equal(blocked.status, 2);
			assert.equal(blocked.stdout, "");
		}
	},
);
