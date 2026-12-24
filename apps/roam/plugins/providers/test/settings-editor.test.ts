// Provider Settings in a disposable Pi. As in the Make tests, only a local fixture key; no provider requests.

import assert from "node:assert/strict";
import { join } from "node:path";
import { describe, it } from "node:test";
import { BACKGROUND_CONTEXT as context, until } from "@earendil-works/pi-roam/v1";
import { flowOf } from "@earendil-works/pi-roam/v1/auth";
import { CredentialSignIns } from "@earendil-works/pi-roam/v1/server/auth";
import { BROWSER_SKIP, DESKTOP, owner, PHONE, SHOTS, within } from "@earendil-works/pi-roam/v1/testing";
import { type CodingWorld, codingWorld } from "../../../test/coding-world.ts";
import { press } from "../../../test/page-tools.ts";
import { BUILT_IN_PROVIDERS, builtInKindOf } from "../contract.ts";

async function makeProvider(w: CodingWorld, provider: "anthropic" | "typesafe" | "deepseek") {
	const kind = builtInKindOf(provider)!;
	const { person } = await owner(w.page.server, context);
	return w.store(async (store, ctx) => {
		const sign = await w.page.server.host.get(CredentialSignIns, { person }, ctx);
		const attempt = await sign.start({ flow: flowOf(kind), method: "api_key" }, ctx);
		const asking = await until(
			sign.attempt,
			(now) => now?.attempt === attempt && now.status === "working" && now.prompt?.type === "secret",
			within("local key question", ctx),
		);
		assert.ok(asking?.status === "working" && asking.prompt);
		await sign.answer({ prompt: asking.prompt.prompt, value: "sk-local-fixture" }, ctx);
		await until(
			sign.attempt,
			(now) => now?.attempt === attempt && now.status === "done",
			within("fixture done", ctx),
		);
		sign.release();
		return store.make(
			{
				workspace: w.pi,
				kind: kind.name,
				name: BUILT_IN_PROVIDERS.find(({ providerType }) => providerType === provider)!.name,
				input: { attempt },
				by: { kind: "person", person },
			},
			ctx,
		);
	});
}

describe("editing a provider in Settings", { skip: BROWSER_SKIP }, () => {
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

		it(`shows Jev only under decision models (${viewport.width}px)`, async () => {
			const w = await codingWorld(viewport);
			const b = w.page.browser;
			try {
				const chat = await makeProvider(w, "deepseek");
				const made = await makeProvider(w, "typesafe");
				await b.call("Page.addScriptToEvaluateOnNewDocument", {
					source: 'Object.defineProperty(Navigator.prototype, "languages", { get: () => ["zh-CN"] })',
				});
				await w.page.open(`/at/w/${w.pi}/t/${made}/settings`);
				const classifiers = '[data-providers-typed-models="classifier"]';
				await b.settled(classifiers);
				assert.match(await b.text("[data-providers-models-open]"), /聊天模型\s*0$/);
				assert.match(await b.text('[data-providers-typed-models="image"]'), /图像模型\s*0$/);
				assert.match(await b.text(classifiers), /决策模型\s*1$/);
				await b.screenshot(join(SHOTS, `typesafe-settings-${viewport.width}.png`));
				await press(w, classifiers);
				const jev = '[data-providers-models-sheet="classifier"] [data-providers-model="jev-latest"]';
				await b.settled(jev);
				assert.match(await b.text('[data-providers-models-sheet="classifier"]'), /决策模型/);
				assert.match(await b.text(jev), /Jev\s*jev-latest/);
				await b.screenshot(join(SHOTS, `typesafe-classifier-${viewport.width}.png`));
				await b.back();
				await b.wait('document.querySelector("[data-providers-models-sheet]") === null');
				await w.page.open("/");
				if (viewport.phone) await press(w, "[data-home-models]");
				const provider = `[data-home-provider="${made}"]`;
				await b.settled(provider);
				await b.wait(`document.querySelector('${provider}')?.textContent.includes("1 个决策模型")`);
				assert.match(await b.text(provider), /TypeSafe\s*1 个决策模型$/);
				const deepseek = `[data-home-provider="${chat}"]`;
				await b.wait(`document.querySelector('${deepseek}')?.textContent.includes("个聊天模型")`);
				assert.match(await b.text(deepseek), /DeepSeek\s*[1-9]\d* 个聊天模型$/);
				await b.wait('document.querySelector("[data-home-defaults-row]")?.textContent.includes("DeepSeek")');
				await b.screenshot(join(SHOTS, `typesafe-home-${viewport.width}.png`));
				assert.deepEqual(b.errors, []);
				assert.deepEqual(w.page.server.errors, []);
			} finally {
				await w.close();
			}
		});

		it(`keeps the model search and returns to the chosen row (${viewport.width}px)`, async () => {
			const w = await codingWorld(viewport);
			const b = w.page.browser;
			const shot = (name: string) => b.screenshot(join(SHOTS, `anthropic-${name}-${viewport.width}.png`));
			try {
				const made = await makeProvider(w, "anthropic");
				await w.page.open(`/at/w/${w.pi}/t/${made}/settings`);
				await b.wait("document.querySelector('[data-providers-config=\"configure\"]') !== null");
				await b.settled("[data-providers-models-open]");
				const retention = "[data-providers-cache-retention] [role=combobox]";
				await b.settled(retention);
				await shot("settings");
				const before = (await b.history()).index;
				await press(w, retention);
				await b.settled('[data-open] [data-pick-option="long"]');
				assert.equal((await b.history()).index, before);
				await shot("cache");
				await press(w, '[data-open] [data-pick-option="long"]');
				await b.wait('document.querySelector("[data-providers-cache-retention]").textContent.includes("Long")');
				await press(w, "[data-providers-advanced]");
				await b.settled("[data-providers-address-field]");
				await b.evaluate('document.querySelector("[data-providers-json-open]").scrollIntoView({block:"center"})');
				await b.settled("[data-providers-json-open]");
				await shot("advanced");
				for (const [task, trigger, field] of [
					["headers", "[data-providers-headers-open]", "[data-providers-header-name]"],
					["json", "[data-providers-json-open]", "[data-providers-json]"],
					["key", "[data-providers-key-opens]", "[data-providers-key-value]"],
				] as const) {
					await press(w, trigger);
					await b.settled(field);
					assert.equal((await b.history()).index, before + 1);
					await shot(task);
					await b.back();
					await b.wait(`document.querySelector('${field}')===null`);
				}
				await press(w, "[data-providers-advanced]");
				await b.evaluate('document.querySelector("[data-providers-models-open]").scrollIntoView({block:"center"})');
				await press(w, "[data-providers-models-open]");
				const search = '[aria-label="Search models"]';
				await b.settled(search);
				await b.type(search, "sonnet");
				await b.settled("[data-providers-model]");
				await shot("search");
				await press(w, "[data-providers-model]");
				await b.settled("[data-providers-model-reasoning]");
				await shot("detail");
				assert.equal((await b.history()).index, before + 1);
				await b.back();
				await b.wait("document.activeElement?.matches('[data-providers-model]')");
				assert.equal((await b.history()).index, before);
				assert.equal(await b.evaluate(`document.querySelector('${search}').value`), "sonnet");
				await press(w, "[data-providers-add-model]");
				await b.settled("[data-providers-new-model-id]");
				await shot("add");
				await b.back();
				await b.wait('document.querySelector("[data-providers-models-sheet]")===null');
				assert.equal(await b.evaluate(`document.querySelector('${search}').value`), "sonnet");
				await press(w, "[data-providers-models-hide]");
				await w.page.open(w.at([w.pi, w.p3, w.deployFix]));
				if (viewport.phone) {
					await press(w, "[data-coding-rail-open]");
					await b.settled("[data-coding-drawer]");
				}
				const rail = viewport.phone ? "[data-coding-drawer]" : "[data-coding-sidebar]";
				await press(w, `${rail} [data-coding-item="${w.deployFix}"] [data-coding-more]`);
				await press(w, "[data-coding-action='pi.coding.settings']");
				await press(w, `[data-coding-session-settings="things"] [data-things-row="${made}"]`);
				await b.settled("[data-providers-models-open]");
				await b.wait('document.querySelector("[data-providers-cache-retention]")?.textContent.includes("Long")');
				assert.ok(
					await b.evaluate(
						"document.querySelector('[data-providers-sign-in-again], [data-providers-cache-retention] [role=combobox]')===null",
					),
				);
				await shot("session");
				await press(w, "[data-providers-models-open]");
				await b.settled(search);
				assert.equal(await b.evaluate('document.querySelector("[data-providers-add-model]")===null'), true);
				await press(w, "[data-providers-model]");
				await b.settled("[data-providers-models-back]");
				await press(w, "[data-providers-models-back]");
				await b.wait('document.querySelector("[data-providers-models-sheet]")===null');
				await press(w, "[data-providers-models-hide]");
				if (viewport.phone) await b.back();
				else await b.click("[data-coding-session-settings-back]");
				await b.wait("document.querySelector('[data-providers-settings]')===null");
				assert.deepEqual(b.errors, []);
				assert.deepEqual(w.page.server.errors, []);
			} finally {
				await w.close();
			}
		});
	}
});
