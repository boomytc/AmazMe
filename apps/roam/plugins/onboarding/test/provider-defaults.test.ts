// A non-chat provider completes setup before the separate chat model selection step.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { BROWSER_SKIP, DESKTOP, PHONE } from "@earendil-works/pi-roam/v1/testing";
import { makeProvider } from "../../../test/api-key-provider.node.ts";
import { codingWorld } from "../../../test/coding-world.ts";
import { press } from "../../../test/page-tools.ts";

describe("connecting providers in onboarding", { skip: BROWSER_SKIP }, () => {
	for (const viewport of [PHONE, DESKTOP]) {
		it(`counts TypeSafe in onboarding and waits for a chat model only in defaults (${viewport.width}px)`, async () => {
			const w = await codingWorld(viewport);
			const b = w.page.browser;
			try {
				const made = await makeProvider(w, "typesafe");
				await b.call("Page.addScriptToEvaluateOnNewDocument", {
					source: 'Object.defineProperty(Navigator.prototype, "languages", { get: () => ["zh-CN"] })',
				});
				await w.page.open("/-/coding/provider?app=pi.onboarding.app");
				const row = `[data-tour-provider="${made}"]`;
				await b.wait(`document.querySelector('${row}')?.textContent.includes("1 个决策模型")`);
				assert.equal(await b.evaluate('document.querySelector("[data-providers-picker]") === null'), true);
				const next = "[data-tour-next]:enabled";
				await press(w, next);
				await b.wait('document.querySelector(`[data-tour-frame="machine"] [data-tour-slot="placed"]`)');
				await press(w, next);
				await b.settled("[data-tour-no-chat] [data-tour-sign-in]");
				assert.equal(await b.evaluate('document.querySelector("[data-tour-next]").disabled'), true);
				await press(w, "[data-tour-no-chat] [data-tour-sign-in]");
				await b.wait('document.querySelector("[data-things-add-thing] [data-things-make]")');
				await b.back();
				await b.wait('!document.querySelector("[data-things-add-thing]")');
				const chat = await makeProvider(w, "deepseek");
				await press(w, "[data-providers-model-trigger]");
				const option = `[data-providers-group="${chat}"] [data-providers-model]`;
				await b.settled(option);
				assert.equal(await b.evaluate(`document.querySelector('[data-providers-group="${made}"]') === null`), true);
				await press(w, option);
				await b.settled(next);
				assert.deepEqual(b.errors, []);
				assert.deepEqual(w.page.server.errors, []);
			} finally {
				await w.close();
			}
		});
	}
});
