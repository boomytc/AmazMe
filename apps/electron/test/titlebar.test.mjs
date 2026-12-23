import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { buildSync } from "esbuild";

test(
	"Electron resolves native drag regions without capturing title bar controls or pane content",
	{
		skip: process.platform !== "darwin",
	},
	async (t) => {
		const dir = mkdtempSync(join(tmpdir(), "amazme-titlebar-"));
		t.after(() => rmSync(dir, { recursive: true, force: true }));
		const preload = join(dir, "preload.cjs");
		buildSync({
			entryPoints: [join(import.meta.dirname, "../preload.ts")],
			bundle: true,
			platform: "node",
			conditions: ["source"],
			external: ["electron"],
			outfile: preload,
		});
		const { default: electron } = await import("electron");
		const result = spawnSync(electron, [join(import.meta.dirname, "titlebar-window.mjs"), preload], {
			encoding: "utf8",
			env: { ...process.env, HOME: dir },
			timeout: 30000,
		});
		assert.equal(result.status, 0, result.error?.message ?? result.stderr);
		assert.match(result.stdout, /titlebar verified/);
	},
);
