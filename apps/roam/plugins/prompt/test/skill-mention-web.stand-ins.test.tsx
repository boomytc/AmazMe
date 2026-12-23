// Skill commands in the session and start composers, including the phone layout.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import { BACKGROUND_CONTEXT as context } from "@earendil-works/pi-roam/v1";
import { DESKTOP, PHONE, type Viewport } from "@earendil-works/pi-roam/v1/testing";
import { insertText, type PageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { waitFor } from "@testing-library/dom";
import type { FoundSkills } from "../skills-list.ts";
import { byLocation, promptComposer, WORK } from "./composer-stand-ins.tsx";

/** The project skill, found where the session works; nothing at the home. */
const REVIEW = {
	name: "review",
	description: "Reviews code.",
	path: `${WORK}/.pi/skills/review/SKILL.md`,
	source: "project",
	disableModelInvocation: false,
} as const;
const SKILLS = byLocation<FoundSkills>(
	{ kind: "found", skills: [REVIEW], skipped: [] },
	{ kind: "found", skills: [], skipped: [] },
);

let page: PageStandIns | undefined;

afterEach(async () => {
	const opened = page;
	page = undefined;
	if (opened === undefined) return;
	try {
		assert.deepEqual(opened.errors, []);
	} finally {
		await opened.close(context);
	}
});

/** Opens the composer `at` at `viewport` over the world's skills. */
async function open(viewport: Viewport, at: "session" | "start") {
	return promptComposer(viewport, { skills: SKILLS }, at, context, (each) => {
		page = each;
	});
}

/** The composer's field. */
const field = () => document.querySelector<HTMLElement>("[data-message]")!;

/** Writes `text` at the field's caret in one input, focusing it first, then picks suggestion `label` by a press. */
async function typeAndPick(p: PageStandIns, text: string, label: string): Promise<void> {
	await p.user.click(field());
	insertText(field(), text);
	const item = `[data-suggestions]:not([data-stale]) [data-suggestion="${label}"]`;
	await waitFor(() => assert.ok(document.querySelector(item) !== null, `${label} offered`));
	await p.user.click(document.querySelector<HTMLElement>(item)!);
}

const command = () =>
	waitFor(() => {
		const chip = field().querySelector('[data-mention-type="pi.prompt.skill"]');
		assert.ok(chip);
		assert.ok(chip.querySelector("svg"));
		assert.equal(chip.textContent, "/review");
	});

describe("skill commands on stand-ins", () => {
	it("inserts a skill chip and sends it with arguments (phone)", async () => {
		const { page: p, sent } = await open(PHONE, "session");
		await typeAndPick(p, "/revi", "review");
		await command();
		insertText(field(), "auth.ts");
		await p.user.click(document.querySelector<HTMLElement>("[data-composer-send]")!);
		await waitFor(() => assert.equal(sent.length, 1, "sent"));
		assert.deepEqual(sent[0]!.parts, [
			{ kind: "mention", type: "pi.prompt.skill", subject: { name: "review" }, label: "review", prefix: "/" },
			" auth.ts",
		]);
	});

	it("leaves skills out of the @ menu", async () => {
		const { page: p } = await open(DESKTOP, "session");
		await p.user.click(field());
		insertText(field(), "@revi");
		await waitFor(() => assert.equal(document.querySelector("[data-suggestions]")?.textContent, "Nothing found"));
	});

	it("keeps an existing template and offers its same-name skill separately", async () => {
		const { page: p } = await promptComposer(
			DESKTOP,
			{
				skills: SKILLS,
				templates: () => ({
					kind: "found",
					templates: [
						{ name: "review", description: "Template", source: "project", path: `${WORK}/.pi/prompts/review.md` },
					],
				}),
			},
			"session",
			context,
			(each) => {
				page = each;
			},
		);
		await p.user.click(field());
		insertText(field(), "/revi");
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
			const { page: p } = await open(viewport, "start");
			await typeAndPick(p, "/revi", "review");
			await command();
		});
});
