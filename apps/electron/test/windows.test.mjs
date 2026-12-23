import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { layoutOf, openLink, readLayout, routeOf, saveLayout, visibleBounds } from "../windows.ts";

const scheme = "app.amazingboom.amazme.dev";
test("links and saved windows accept local routes, never credentials or private endpoints", () => {
	for (const route of [
		"/",
		"/?app=pi.coding.app",
		"/w/abc/def?from=pi.coding.app",
		"/-/plugin/demo.tools?app=pi.chrome.plugins",
	]) {
		assert.equal(routeOf(route), route);
		assert.equal(openLink(`${scheme}://open${route}`, scheme), route);
	}
	for (const route of [
		"https://example.org",
		"//example.org",
		"/_pi-roam/sign-in",
		"/w/%2fsecret",
		"/w/%2e%2e",
		"/w/abc#secret",
		"/w/x?token=t",
		"/x/pi.files/download/file",
		"/_p4",
		"/w/%00",
		"/w/%",
	]) {
		assert.equal(routeOf(route), undefined, route);
	}
	assert.equal(openLink("app.amazingboom.amazme://open/", scheme), undefined);
	assert.equal(openLink(`${scheme}://open.evil/`, scheme), undefined);
});
test("restore distinct windows and tolerate corrupted records without loading arbitrary options", (t) => {
	const dir = mkdtempSync(join(tmpdir(), "amz-state-"));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	const path = join(dir, "windows.json");
	const saved = layoutOf({
		windows: [
			{ route: "/w/a", bounds: { x: 1, y: 2, width: 820, height: 510, webPreferences: {} } },
			{ route: "/?app=pi.coding.app", maximized: true },
		],
		tray: true,
	});
	saveLayout(path, saved);
	assert.deepEqual(readLayout(path), saved);
	assert.ok(!readFileSync(path, "utf8").includes("webPreferences"));
	writeFileSync(path, "{");
	assert.deepEqual(readLayout(path), { windows: [{ route: "/" }], tray: false });
	assert.equal(layoutOf({ windows: [null, { route: "/unknown" }] }).windows[0]?.route, "/");
});
test("window from a detached display stays fully in view", () => {
	assert.deepEqual(
		visibleBounds({ x: 5000, y: -2000, width: 1800, height: 720 }, { x: 0, y: 30, width: 1400, height: 860 }),
		{ x: 0, y: 30, width: 1400, height: 720 },
	);
});
