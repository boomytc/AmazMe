// The profile photo through the real preference store and the desktop and touch browser editors.

import assert from "node:assert/strict";
import { join } from "node:path";
import { describe, it } from "node:test";
import { checkValue, BACKGROUND_CONTEXT as context } from "@earendil-works/pi-roam/v1";
import { MyPreferences } from "@earendil-works/pi-roam/v1/preferences";
import {
	BROWSER_SKIP,
	builtInPlugin,
	DESKTOP,
	ids,
	PHONE,
	pluginFacet,
	SHOTS,
} from "@earendil-works/pi-roam/v1/testing";
import { world } from "../../../test/things/world.ts";
import { Avatar } from "../preferences.ts";
import chrome from "../server.ts";
import { chromePage, meOver } from "./chrome-page.ts";

it("keeps the photo private across a server restart and rejects unbounded or external sources", async () => {
	const facets = [
		await pluginFacet(builtInPlugin("preferences"), "server", context),
		{ name: "pi.chrome", facet: chrome },
	];
	const anna = { kind: "person", person: ids.person("anna"), name: "Anna" } as const;
	const key = Avatar.name;
	const picture = `data:image/jpeg;base64,/9j/${"A".repeat(60_000)}`;
	const first = await world(context, facets);
	try {
		await first.host.root(
			async (ctx) => {
				const mine = await ctx.get(MyPreferences, { key });
				for (const value of [
					"https://example.org/photo.jpg",
					"data:image/svg+xml;base64,AAA",
					picture + "a".repeat(50_000),
				]) {
					await assert.rejects(mine.set({ version: Avatar.version, value }, ctx));
				}
				await mine.set({ version: Avatar.version, value: picture }, ctx);
			},
			context,
			{ principal: anna },
		);
		await first.stop(context);
		const restarted = await world(context, facets, { at: first.path });
		try {
			for (const principal of [anna, { ...anna, person: ids.person("other") }]) {
				await restarted.host.root(
					async (ctx) => {
						const mine = await ctx.get(MyPreferences, { key });
						assert.equal(mine.current.value.value, principal.person === anna.person ? picture : "");
					},
					context,
					{ principal },
				);
			}
		} finally {
			await restarted.close(context);
		}
	} finally {
		await first.close(context);
	}
});

// Exercise the browser's image decoder, native input change event and canvas with a two-colour landscape.
const choose = (picker: string, type = "image/png") => `(async () => {
	const source = document.createElement("canvas");
	source.width = 600;
	source.height = 300;
	const ctx = source.getContext("2d");
	ctx.fillStyle = "red";
	ctx.fillRect(0, 0, 300, 300);
	ctx.fillStyle = "blue";
	ctx.fillRect(300, 0, 300, 300);
	const type = ${JSON.stringify(type)};
	const blob = type === "invalid" ? "broken" : await new Promise(resolve => source.toBlob(resolve, type));
	const transfer = new DataTransfer();
	transfer.items.add(new File([blob], "test", { type: blob.type || "image/jpeg" }));
	const input = document.querySelector('[data-avatar-picker="${picker}"] input');
	input.addEventListener("click", event => {
		event.preventDefault();
		input.files = transfer.files;
		input.dispatchEvent(new Event("change", { bubbles: true }));
	}, { once: true });
	input.parentElement.querySelector("button").click();
})()`;

describe("profile photo", { skip: BROWSER_SKIP }, () => {
	for (const [width, viewport] of [
		["desktop", DESKTOP],
		["phone", PHONE],
	] as const) {
		it(`crops, saves, reloads, rejects broken images and restores initials on ${width}`, async () => {
			await chromePage(
				"anna",
				async (page) => {
					const { browser } = page;
					await page.open(meOver("/", "profile"));
					const picker = width === "desktop" ? "head" : "profile";
					const photo = "document.querySelector('[data-avatar-picker=\"profile\"] img')";
					const preview = 'document.querySelector("[data-sheet-frame] canvas")';
					await browser.wait('document.querySelector("[data-me-name]") !== null');
					await browser.screenshot(join(SHOTS, `avatar-profile-${width}.png`));
					await browser.evaluate(choose(picker, width === "phone" ? "image/webp" : "image/png"));
					await browser.wait(`${preview} != null`);
					await browser.settled("[data-sheet-frame]");
					await browser.click('[data-sheet-frame] input[type="range"]');
					await browser.click("[data-sheet-frame] canvas");
					await browser.screenshot(join(SHOTS, `avatar-crop-${width}.png`));
					const box = await browser.box("[data-sheet-frame] canvas");
					const y = box.y + box.height / 2;
					const end = box.x + box.width * 0.1;
					if (width === "phone") await browser.swipe(box.x + box.width / 2, y, end, y);
					else await browser.drag("[data-sheet-frame] canvas", end, y);
					// Lossy WebP can shift each channel slightly. The left sample has moved from red to blue.
					const pixel = (x: number) =>
						browser.evaluate<[number, number, number, number]>(
							`Array.from(${preview}.getContext("2d").getImageData(${x},128,1,1).data)`,
						);
					const left = await pixel(80);
					assert.ok(left[2] > 245 && left[0] < 10, "dragged left");
					await browser.evaluate(
						`for(let i=0;i<10;i++) ${preview}.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowRight",shiftKey:true,bubbles:true}))`,
					);
					const expected = await browser.evaluate<string>(`${preview}.toDataURL("image/jpeg",0.85)`);
					assert.equal(checkValue(Avatar.schema, expected), undefined);
					const right = await pixel(240);
					assert.ok(right[0] > 245 && right[2] < 10, "moved right with the keyboard");
					await browser.click("[data-avatar-save]");
					await browser.wait(`${photo}?.naturalWidth === 256 && !${preview}`);
					assert.equal(await browser.evaluate(`${photo}.src`), expected);
					if (width === "desktop")
						assert.equal(
							await browser.evaluate(`document.querySelector('[data-avatar-picker="head"] img')?.src`),
							expected,
						);
					await browser.screenshot(join(SHOTS, `avatar-saved-${width}.png`));
					await browser.reload();
					await browser.wait(`${photo}?.naturalWidth === 256`);
					assert.equal(await browser.evaluate(`${photo}.src`), expected);
					// Another sign-in changes the same preference while this profile stays open.
					const elsewhere = (value: string) =>
						page.server.host.root(
							async (ctx) => {
								const pref = await ctx.get(MyPreferences, { key: Avatar.name });
								await pref.set({ version: Avatar.version, value }, ctx);
							},
							context,
							{ principal: page.as },
						);
					await elsewhere("");
					await browser.wait(`!${photo}`);
					await elsewhere(expected);
					await browser.wait(`${photo}?.naturalWidth === 256`);
					await browser.evaluate(choose("profile", "image/jpeg"));
					await browser.wait(`${preview} != null`);
					await browser.escape();
					await browser.wait(`!${preview}`);
					assert.equal(await browser.evaluate(`${photo}.src`), expected);
					await browser.evaluate(choose("profile", "invalid"));
					await browser.wait('document.querySelector("[data-sheet-frame] [data-error-line]") !== null');
					await browser.escape();
					await browser.wait('!document.querySelector("[data-sheet-frame]")');
					assert.equal(await browser.evaluate(`${photo}.src`), expected);
					await browser.click("[data-avatar-remove]");
					await browser.click("[data-avatar-confirm] [data-things-confirm-go]");
					await browser.wait(`!${photo} && !document.querySelector("[data-avatar-confirm]")`);
					await page.server.host.root(
						async (ctx) => {
							const pref = await ctx.get(MyPreferences, { key: Avatar.name });
							assert.equal(pref.current.value.value, "");
						},
						context,
						{ principal: page.as },
					);
					assert.equal(await browser.text('[data-avatar-picker="profile"] [data-person-initial]'), "A");
				},
				{ viewport },
			);
		});
	}
});
