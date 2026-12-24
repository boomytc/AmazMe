// Real layout of the personal tour with native title bar space and a session composer.
import assert from "node:assert/strict";
import { join } from "node:path";
import { it } from "node:test";
import { BACKGROUND_CONTEXT as context, until } from "@earendil-works/pi-roam/v1";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import { SessionDefaultsKind } from "@earendil-works/pi-roam/v1/sessions";
import {
	BROWSER_SKIP,
	ids,
	openPage,
	owner,
	SHOTS,
	TEST_MODEL_PROVIDER,
	testModelProvider,
	thingsStore,
} from "@earendil-works/pi-roam/v1/testing";
import { Onboarding } from "../contract.ts";

it("scrolls the tour only when its visible content outgrows the window", { skip: BROWSER_SKIP }, async () => {
	const viewport = { width: 1261, height: 767, phone: false };
	const page = await openPage(
		{ plugins: [TEST_MODEL_PROVIDER], as: owner, viewport, personal: true, language: "zh-CN" },
		context,
	);
	const { browser, server, as: by } = page;
	try {
		const workspace = (await thingsStore(server.host, context)).pi;
		const provider = await testModelProvider(server, { workspace, by }, context);
		const thing = await server.host.root(async (ctx) => {
			const one = await ctx.get(OneThing, { kind: SessionDefaultsKind.name });
			return ids.thing(await until(one.thing, (id) => id !== "", ctx), SessionDefaultsKind);
		}, context);
		await server.host.root(
			async (ctx) => {
				const defaults = await ctx.get(SessionDefaultsKind.contract, { workspace, thing });
				await defaults.setFields!({ model: { provider, model: ids.model("faux-1"), thinking: "off" } }, ctx);
				await (await ctx.get(Onboarding, {})).open({ track: "coding" }, ctx);
			},
			context,
			{ principal: by },
		);

		const measure = () =>
			browser.evaluate<{ extra: number; top: number; bottom: number; bar: number; scroll: number }>(`(async () => {
			await document.fonts.ready;
			await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
			const frame = document.querySelector("[data-tour-frame]");
			const content = frame.querySelector("[data-tour-chat], [data-tour-card]").getBoundingClientRect();
			return {extra: frame.scrollHeight - frame.clientHeight, top: content.top, bottom: content.bottom,
				bar: frame.querySelector("[data-tour-end]").getBoundingClientRect().top, scroll: frame.scrollTop};
		})()`);
		for (const step of ["agents", "skills"]) {
			await page.open(`/-/coding/${step}?app=pi.onboarding.app`);
			const rows = `[data-tour-rows="${step}"]`;
			await browser.wait(`document.querySelector('${rows} [data-tour-switch]')`);
			assert.equal(
				await browser.evaluate<number>(`document.querySelectorAll('${rows} label').length`),
				step === "agents" ? 3 : 2,
			);
			for (const size of [viewport, { ...viewport, width: 390 }]) {
				await browser.size(size);
				await browser.settled("[data-tour-end]");
				const bounds = await measure();
				assert.ok(bounds.bottom <= bounds.bar, `${step} fits above the navigation`);
				assert.ok(
					await browser.evaluate<boolean>(`[...document.querySelectorAll('${rows} label')].every(node =>
					node.scrollWidth <= node.clientWidth && node.getBoundingClientRect().right <= innerWidth)`),
				);
				await browser.screenshot(join(SHOTS, `onboarding-${step}-${size.width}.png`));
			}
			await browser.size(viewport);
		}

		for (const step of ["things", "make"]) {
			await page.open(`/-/coding/${step}?app=pi.onboarding.app`);
			await browser.wait(
				step === "make"
					? 'document.querySelector("[data-tour-chat] [data-message]")'
					: 'document.querySelector("[data-tour-card=things]")',
			);
			await browser.evaluate("document.documentElement.style.setProperty('--safe-area-inset-top','52px')");
			await browser.settled("[data-tour-end]");
			const normal = await measure();
			assert.equal(normal.extra, 0, step);
			assert.ok(normal.top >= 52 && normal.bottom <= normal.bar, step);
		}

		await browser.size({ ...viewport, width: 390, height: 520 });
		assert.equal((await measure()).extra, 0, "narrow window");
		await browser.size({ ...viewport, width: 390, height: 300 });
		assert.ok((await measure()).extra > 0, "short window needs scrolling");
		await browser.evaluate('document.querySelector("[data-tour-frame]").scrollTop = 10000');
		const end = await measure();
		assert.ok(end.scroll > 0 && end.bottom <= end.bar, "the composer can be scrolled above the bar");
		await browser.size(viewport);
		assert.equal((await measure()).extra, 0, "resizing back removes the scroll range");
		assert.deepEqual(browser.errors, []);
		assert.deepEqual(server.errors, []);
	} finally {
		await page.close(context);
	}
});
