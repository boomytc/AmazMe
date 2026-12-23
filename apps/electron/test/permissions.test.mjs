import assert from "node:assert/strict";
import { test } from "node:test";
import { blockedDevice, PagePermissions } from "../permission-state.ts";

test("permission gestures expire, are consumed once and cannot cross windows or a blur", async () => {
	const page = new PagePermissions();
	const other = new PagePermissions();
	const yes = async () => true;
	assert.ok(page.allowed("clipboard-sanitized-write"));
	assert.ok(!page.allowed("notifications"));
	page.input(0);
	assert.ok(!(await other.request("media", 10, yes)));
	assert.ok(!(await page.request("media", 5001, yes)));
	page.input(6000);
	page.blur();
	assert.ok(!(await page.request("media", 6020, yes)));
	page.input(7000);
	assert.ok(await page.request("clipboard-read", 7001, yes));
	assert.ok(!page.allowed("clipboard-read"));
	assert.ok(!(await page.request("media", 7002, yes)));
});
test("a pending request cannot authorize its successor or survive navigation", async () => {
	const page = new PagePermissions();
	const answer = Promise.withResolvers();
	page.input(100);
	const first = page.request("notifications", 110, () => answer.promise);
	page.input(120);
	assert.ok(!(await page.request("notifications", 130, async () => true)));
	page.close();
	answer.resolve(true);
	assert.ok(!(await first));
	assert.ok(!page.allowed("notifications"));
});
test("notification approval is document scoped, denial and system errors fail closed", async () => {
	const page = new PagePermissions();
	page.input(10);
	assert.ok(!(await page.request("notifications", 11, async () => false)));
	page.input(12);
	assert.ok(
		!(await page.request("media", 13, async () => {
			throw Error("denied");
		})),
	);
	page.input(14);
	assert.ok(await page.request("notifications", 15, async () => true));
	assert.ok(page.allowed("notifications"));
	page.close();
	assert.ok(!page.allowed("notifications"));
	assert.match(blockedDevice("denied", true), /摄像头/);
	assert.match(blockedDevice("restricted", false), /麦克风/);
	assert.equal(blockedDevice("not-determined", true), undefined);
});
