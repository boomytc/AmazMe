// Skill slash commands in the session and start composers.
// roam-test: server plugins/prompt/test/home-service.ts

import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { DESKTOP, PHONE, type Viewport } from "@earendil-works/pi-roam/v1/testing";
import type { ComponentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { waitFor } from "@testing-library/dom";
import { write } from "../../../test/mentions-page.tsx";
import { present } from "../../../test/world-page.tsx";
import { promptComposer, WORK } from "./prompt-world.tsx";

/** The project skill's file, where the session works. */
const FILES = {
	[`${WORK}/.pi/skills/review/SKILL.md`]: "---\nname: review\ndescription: Reviews code.\n---\nReview it.\n",
};

/** Opens the composer `at` at `viewport` over it. */
const open = (viewport: Viewport, at: "session" | "start") => promptComposer({ viewport, at, files: FILES });

// The template source can replace a skill row while the menu settles. Accept the highlighted command
// with Enter, as in the full-app test, without holding on to a transient element.
async function pickReview(page: ComponentPage) {
	await write(page, "/revi");
	await present('[data-suggestions]:not([data-stale]) [data-suggestion="review"][data-highlighted]');
	await page.user.keyboard("{Enter}");
	await waitFor(() => {
		const chip = document.querySelector('[data-message] [data-mention-type="pi.prompt.skill"]');
		assert.ok(chip);
		assert.ok(chip.querySelector("svg"));
		assert.equal(chip.textContent, "/review");
	});
}

describe("skill commands", () => {
	it("inserts a skill chip and sends it with arguments (phone)", async () => {
		const { page, sent } = await open(PHONE, "session");
		await pickReview(page);
		await write(page, "auth.ts");
		await page.user.click(await present("[data-composer-send]"));
		await waitFor(() => assert.equal(sent.length, 1, "sent"));
		assert.deepEqual(sent[0], [
			{ kind: "mention", type: "pi.prompt.skill", subject: { name: "review" }, label: "review", prefix: "/" },
			" auth.ts",
		]);
	});

	it("leaves skills out of the @ menu", async () => {
		const { page } = await open(DESKTOP, "session");
		await write(page, "@revi");
		await waitFor(() => assert.equal(document.querySelector("[data-suggestions]")?.textContent, "Nothing found"));
	});

	it("keeps an existing template and offers its same-name skill separately", async () => {
		const { page } = await promptComposer({
			viewport: DESKTOP,
			files: { ...FILES, [`${WORK}/.pi/prompts/review.md`]: "Template." },
		});
		await write(page, "/revi");
		for (const name of ["review", "skill:review"]) {
			await waitFor(() =>
				assert.equal(
					document.querySelectorAll(`[data-suggestions]:not([data-stale]) [data-suggestion="${name}"]`).length,
					1,
				),
			);
		}
	});

	for (const viewport of [DESKTOP, PHONE])
		it(`lists skills before a session starts (${viewport.phone ? "phone" : "desktop"})`, async () => {
			const { page } = await open(viewport, "start");
			await pickReview(page);
		});
});
