// The prompt templates' `/` completion in a page of its own (`template-completion.tsx`; `prompt-world.tsx`: the
// session working in `WORK`, holding the project template `review` (argument hint `[focus]`), the user's template
// `revise` in This device's home; the browser's `template-completion.test.ts`, ERNDL-1768): `/` at the start or after whitespace
// lists it with its hint and description. Inside a word no list opens. A pick
// inserts `/review ` as plain text, the caret after it; the start screen, before any session, offers it too, where
// new sessions there start; with the project switch off it is not offered; with no prompt templates thing in effect
// nothing is. The browser keeps the phone's runs of the list, the pick and the
// project switch.
// roam-test: server plugins/prompt/test/home-service.ts

import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { DESKTOP, PHONE, type Viewport } from "@earendil-works/pi-roam/v1/testing";
import type { ComponentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { waitFor } from "@testing-library/dom";
import { field, write as type } from "../../../test/mentions-page.tsx";
import { TemplatesKind } from "../contract.ts";
import { promptComposer, turned, WORK } from "./prompt-world.tsx";

/** The project's template where the session works, and the user's in This device's home. */
const FILES = {
	[`${WORK}/.pi/prompts/review.md`]:
		'---\ndescription: Review the staged changes.\nargument-hint: "[focus]"\n---\nReview the staged changes.\n',
	".config/pi/prompts/revise.md": "---\ndescription: Revise the last answer.\n---\nRevise the last answer.\n",
};

/** Opens the composer `at` at `viewport` over them; `hidden`: the Pi's templates in effect nowhere below it. */
const open = (viewport: Viewport, at: "session" | "start" = "session", hidden = false) =>
	promptComposer({ viewport, at, files: FILES }, async ({ pi, project, things }) => {
		if (!hidden) return {};
		const thing = (await things.placesIn(pi)).find(({ kind }) => kind === TemplatesKind.name)!.thing;
		await things.setSwitch({ workspace: project, item: { kind: "thing", thing }, shown: false });
		return {};
	});

/** The field's text as the person sees it (the editor's zero-width characters and no-break spaces made plain). */
const fieldText = () => (field().textContent ?? "").replaceAll("\u200b", "").replaceAll("\u00a0", " ");

/** The suggestion `label` answering the current query. */
const item = (label: string) =>
	document.querySelector<HTMLElement>(`[data-suggestions]:not([data-stale]) [data-suggestion="${label}"]`);

/** Narrow the slash list by typing into the field as the reader does. */
async function query(page: ComponentPage, prefix = "") {
	await type(page, `${prefix}/`);
	await page.user.keyboard("rev");
	await waitFor(() => assert.equal(fieldText(), `${prefix}/rev`));
}

/** Types `text` and asserts no list opened for it (the trigger's match is read in the render that shows the text). */
async function offersNothing(page: ComponentPage, text: string): Promise<void> {
	await type(page, text);
	await waitFor(() => assert.equal(fieldText(), text));
	await page.loaded();
	assert.ok(document.querySelector("[data-suggestions]") === null, "no list");
}

describe("the prompt templates' `/` completion", () => {
	// The phone's run stays in the browser: the list at the very start of a phone's field.
	it("lists the templates at the very start of a message, with hint and description (desktop)", async () => {
		const { page } = await open(DESKTOP);
		await query(page);
		await waitFor(() => assert.ok(item("review") !== null, "review offered"));
		assert.match(item("review")?.textContent ?? "", /\[focus\] · Review the staged changes/);
	});

	for (const symbol of ["@", "/"]) {
		for (const prefix of ["xxx", "中文", "!"]) {
			it(`does not open for ${prefix}${symbol} with or without a query`, async () => {
				const { page: p } = await open(DESKTOP);
				await offersNothing(p, prefix + symbol);
				await type(p, "xx");
				await waitFor(() => assert.equal(fieldText(), `${prefix}${symbol}xx`));
				assert.ok(document.querySelector("[data-suggestions]") === null);
			});
		}
		for (const prefix of ["", "xxx ", "上行\n"]) {
			it(`opens for ${symbol} following ${JSON.stringify(prefix)}`, async () => {
				const { page: p } = await open(DESKTOP);
				if (prefix.endsWith("\n")) {
					await type(p, prefix.slice(0, -1));
					await p.user.keyboard("{Shift>}{Enter}{/Shift}");
					await type(p, symbol);
				} else await type(p, prefix + symbol);
				await waitFor(() => assert.ok(document.querySelector("[data-suggestions]")));
			});
		}
	}

	for (const viewport of [DESKTOP, PHONE]) {
		const look = viewport.phone ? "phone" : "desktop";

		it(`offers a / after a space and preserves the prefix on pick (${look})`, async () => {
			const { page: p } = await open(viewport);
			await type(p, "请看 /");
			await waitFor(() => assert.ok(item("review")));
			await p.user.click(item("review")!);
			await waitFor(() => assert.equal(fieldText(), "请看 /review "));
		});

		it(`offers a / after a leading space (${look})`, async () => {
			const { page: p } = await open(viewport);
			await query(p, " ");
			await waitFor(() => assert.ok(item("review")));
		});

		it(`lists the templates on the start screen, before any session (${look})`, async () => {
			const { page } = await open(viewport, "start");
			await query(page);
			await waitFor(() => assert.ok(item("review") !== null, "review offered where new sessions start"));
		});

		it(`offers no templates where no prompt templates setting is in effect (${look})`, async () => {
			const { page } = await open(viewport, "session", true);
			await query(page);
			await waitFor(() => assert.ok(document.querySelector("[data-suggestions]:not([data-stale])")));
			assert.ok(item("review") === null && item("revise") === null);
		});
	}

	// The phone's run stays in the browser: the caret after a pick and typing on.
	it("inserts the template's name and a space when picked, the caret after them (desktop)", async () => {
		const { page } = await open(DESKTOP);
		await query(page);
		await waitFor(() => assert.ok(item("review") !== null, "review offered"));
		await page.user.click(item("review")!);
		await waitFor(() => assert.equal(fieldText(), "/review "));
		await type(page, "auth.ts");
		await waitFor(() => assert.equal(fieldText(), "/review auth.ts"));
		assert.ok(field().querySelector("[data-chip-id]") === null, "plain text, no chip");
	});

	// The phone's run stays in the browser: the switch turned on the real server.
	it("leaves out the project's templates while the project switch is off (desktop)", async () => {
		const { page } = await open(DESKTOP);
		await turned(page, TemplatesKind, "project", false);
		await type(page, "/re");
		// The user's template comes in the same report: the source answered without the project's.
		await waitFor(() => assert.ok(item("revise") !== null, "revise offered"));
		assert.ok(item("review") === null, "the project's template left out");
	});
});
