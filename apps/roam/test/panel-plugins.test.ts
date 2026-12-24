// Install the actual opt-in folders through the owner's page in a disposable personal instance.
import assert from "node:assert/strict";
import { join } from "node:path";
import { it } from "node:test";
import { fileURLToPath } from "node:url";
import { buildFacet } from "@earendil-works/chord/plugins";
import { BACKGROUND_CONTEXT as context } from "@earendil-works/pi-roam/v1";
import { BROWSER_SKIP, DESKTOP, openPage, owner, SHOTS } from "@earendil-works/pi-roam/v1/testing";
import { KINDS } from "../src/app.ts";
import { PLUGIN_API, version } from "../src/install.ts";
import { checkPluginRepository } from "../src/plugin-kit/check.ts";
import { discoverOneRepository } from "../src/repository-discovery.ts";

const panels = [
	["goal-dashboard", "Goal Dashboard"],
	["swarm-board", "Swarm Board"],
] as const;
const directory = (name: string) => fileURLToPath(new URL(`../examples/${name}`, import.meta.url));

for (const [folder, title] of panels) {
	it(`${title} passes Pi's repository check and builds with only a web facet`, async () => {
		const dir = directory(folder);
		assert.deepEqual(await checkPluginRepository(dir, version(), context), []);
		const { plugins, problems } = await discoverOneRepository(dir, Object.keys(KINDS), context);
		assert.deepEqual(problems, []);
		assert.deepEqual(
			plugins.map((p) => Object.keys(p.facets)),
			[["web"]],
		);
		const built = await buildFacet(plugins[0]!, "web", { ...KINDS.web, api: PLUGIN_API }, context);
		assert.equal(built.kind, "script", built.kind === "failed" ? built.errors.join("\n") : undefined);
	});
}

it(
	"the personal Plugins page lists the four AmazMe providers separately and installs optional views in Yours",
	{ skip: BROWSER_SKIP },
	async () => {
		const page = await openPage(
			{ plugins: [], personal: true, language: "zh-CN", as: owner, viewport: DESKTOP },
			context,
		);
		const { browser } = page;
		try {
			await page.open("/?app=pi.chrome.plugins");
			await browser.wait('!!document.querySelector("[data-chrome-plugins-group=amazme]")');
			assert.deepEqual(
				await browser.evaluate(
					'Array.from(document.querySelectorAll("[data-chrome-plugins-group=amazme] [data-chrome-plugin]"),e=>e.dataset.chromePlugin).sort()',
				),
				["artifacts", "goal", "rewind", "swarm"],
			);
			for (const [folder, title] of panels) {
				const source = directory(folder);
				await browser.click("[data-chrome-add-plugin]");
				await browser.click("[data-chrome-add-plugin-source]");
				await browser.call("Input.insertText", { text: source });
				await browser.click("[data-chrome-add-plugin-look]");
				await browser.click("[data-chrome-add-plugin-install]");
				await browser.wait(
					`!document.querySelector("[data-chrome-add-plugin-sheet]") && document.querySelector("[data-chrome-plugins-group=yours]")?.textContent.includes("${title}")`,
				);
			}
			assert.match(await browser.text("[data-chrome-plugins-group=yours]"), /我的插件/);
			await browser.screenshot(join(SHOTS, "panel-plugins.png"));
			assert.deepEqual(browser.errors, []);
			assert.deepEqual(page.server.errors, []);
		} finally {
			await page.close(context);
		}
	},
);
