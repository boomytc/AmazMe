import assert from "node:assert/strict";
import { test } from "node:test";
import { readHostMessage } from "../../roam/plugins/host-bridge/spec/schemas.ts";
import {
	areas,
	downloadAllowed,
	external,
	fileRequest,
	localOrigin,
	ownerSecret,
	page,
	permissionPrompt,
	trusted,
} from "../policy.ts";
import { NARROW, titlebar } from "../titlebar.ts";

const origin = localOrigin(8899);
test("use only the local service, excluding Pi Roam", () => {
	for (const port of [8799, 0, -1, NaN, 1.3, 65536, "8899"]) assert.throws(() => localOrigin(port));
	assert.equal(origin, "http://127.0.0.1:8899");
});
test("a sign-in only applies to the issuing service", () => {
	const path = "/_pi-roam/sign-in/owner/";
	assert.equal(ownerSecret(`${origin + path}#once`, origin), "once");
	for (const link of [
		origin + path,
		`${origin}/#secret`,
		`${origin + path}?token=value#x`,
		`http://127.0.0.1:8799${path}#x`,
		`https://example.com${path}#x`,
		null,
	])
		assert.throws(() => ownerSecret(link, origin));
});
test("sign-in document cannot call page APIs and pages cannot request credentials", () => {
	const doc = { origin, url: `${origin}/_pi-roam/signed-in` };
	const home = { origin, url: `${origin}/?app=pi.home.app` };
	assert.ok(trusted(doc, origin, true));
	assert.ok(!trusted(doc, origin));
	assert.ok(!trusted(home, origin, true));
	assert.ok(trusted(home, origin));
	assert.ok(!trusted(null, origin));
	assert.ok(!trusted({ ...home, origin: "null" }, origin));
	assert.ok(!trusted({ ...doc, url: `${doc.url}?extra` }, origin, true));
});
test("history cannot leave the service or revisit private endpoints", () => {
	assert.ok(page(`${origin}/w/my-session?app=pi.coding.app`, origin));
	for (const url of [
		"",
		"file:///etc/passwd",
		`blob:${origin}/1`,
		"http://127.0.0.1:8799/",
		"http://127.0.0.1:8899@evil.example",
		`${origin}/_p4/login`,
		`${origin}/a/../_pi-roam/signed-in`,
	])
		assert.ok(!page(url, origin));
});
test("open only ordinary external links", () => {
	for (const link of ["https://example.com", "mailto:example@example.org", "http://localhost/"])
		assert.ok(external(link));
	for (const link of [
		"file:///tmp/test",
		"javascript:alert()",
		"data:text/html,test",
		"other-app://launch",
		"https://user:pw@example.org/",
	])
		assert.ok(!external(link));
});
test("file actions require known verbs and absolute local paths", () => {
	for (const value of [
		{ action: "file" },
		{ action: "folder", path: "/tmp" },
		{ action: "save", path: "/tmp/foo" },
		{ action: "preview", path: "/tmp/foo" },
		{ action: "reveal", path: "/tmp/foo" },
	])
		assert.equal(fileRequest(value)?.action, value.action);
	for (const value of [
		null,
		{},
		{ action: "open", path: "/tmp" },
		{ action: "save" },
		{ action: "reveal", path: "a" },
		{ action: "preview", path: "/tmp/a\0b" },
		{ action: "folder", path: "/a/../b" },
	])
		assert.equal(fileRequest(value), undefined);
});
test("the window reserves one row and sends valid geometry to the shared plugin host", () => {
	assert.ok(areas(460).titlebarArea.width >= 256);
	assert.equal(areas(1409).titlebarArea.x, 228);
	for (const width of [460, NARROW, NARROW + 1, 800, 1409]) {
		const bar = titlebar(width);
		assert.ok(bar.arrow >= 32 && bar.home >= 32);
		assert.equal(bar.left + bar.buttons + 8, areas(width).titlebarArea.x);
		const values = areas(width);
		assert.equal(values.titlebarArea.x + values.titlebarArea.width, width);
		for (const region of values.regions) assert.ok(region.x + region.width <= values.titlebarArea.x);
		assert.equal(readHostMessage({ kind: "values", version: 1, sequence: 1, values }).kind, "take");
	}
});

test("downloads stay within the app through every redirect, including blob URLs", () => {
	const file = `${origin}/x/pi.files/download/book?ticket=one`;
	assert.ok(downloadAllowed([file, `blob:${origin}/doc`], origin));
	for (const chain of [
		[],
		[file, "https://example.com/file"],
		["blob:http://127.0.0.1:8799/book"],
		[`${origin}/_pi-roam/signed-in`],
		["file:///tmp/note"],
	])
		assert.ok(!downloadAllowed(chain, origin));
});
test("permission prompts describe exactly the requested device or operation", () => {
	assert.equal(permissionPrompt("clipboard-read"), "读取剪贴板");
	assert.equal(permissionPrompt("notifications"), "发送通知");
	assert.equal(permissionPrompt("media", ["audio", "video"]), "使用麦克风和使用摄像头");
	assert.equal(permissionPrompt("media", []), undefined);
	assert.equal(permissionPrompt("media", ["screen"]), undefined);
	assert.equal(permissionPrompt("geolocation"), undefined);
});
