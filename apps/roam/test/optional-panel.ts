// Exercise the same folder install, switch and removal as Plugins, without navigating away from the live session.
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { BACKGROUND_CONTEXT as context, type JsonValue } from "@earendil-works/pi-roam/v1";
import { ServerCommands } from "@earendil-works/pi-roam/v1/server";
import type { CodingWorld } from "./coding-world.ts";

export async function installPanel(w: CodingWorld, name: "goal-dashboard" | "swarm-board", selector: string) {
	const { server, browser } = w.page;
	const source = fileURLToPath(new URL(`../examples/${name}`, import.meta.url));
	const worker = async () => (await server.workers(context))[w.deployFix];
	const before = await worker();
	assert.equal(before?.status, "running");
	const present = `!!document.querySelector('${selector}')`;
	assert.equal(await browser.evaluate(present), false);
	async function command(key: string, args: JsonValue, on: boolean) {
		const cmd = (await server.host.registry(ServerCommands, context)).value.get(key);
		assert.ok(cmd);
		const result = await cmd.run(context, args);
		assert.ok(
			result && typeof result === "object" && ("ok" in result ? result.ok : "failed" in result && !result.failed),
			JSON.stringify(result),
		);
		await browser.wait(`(${present})===${on}`);
		assert.equal(await browser.evaluate(`document.querySelectorAll('${selector}').length`), on ? 1 : 0, key);
		assert.deepEqual(await worker(), before, "a page-only change must not restart the session worker");
	}
	await command("plugin-install", { kind: "source", source, turnOn: [] }, true);
	return async (beforeRemove?: () => Promise<void>) => {
		const plugins = [`amazme.${name.replace("-", ".")}`];
		await command("plugin-switch", { plugins, on: false }, false);
		await command("plugin-switch", { plugins, on: true }, true);
		await beforeRemove?.();
		// An editor may already hide the extension. Wait for Pi's new page generation in that case too.
		await browser.evaluate('document.querySelector("[data-coding-session]").setAttribute("data-before-remove","")');
		await command("plugin-remove", { source }, false);
		await browser.wait('!!document.querySelector("[data-coding-session]:not([data-before-remove])")');
	};
}
