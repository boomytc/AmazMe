// The full timeline and the loaded transcript share a scroll target, even across a gap.
import assert from "node:assert/strict";
import { it } from "node:test";
import { BACKGROUND_CONTEXT as context, Question, Request, SessionRequestWrites } from "@earendil-works/pi-roam/v1";
import { BROWSER_SKIP, DESKTOP, ROOT_CONVERSATION, SHOTS } from "@earendil-works/pi-roam/v1/testing";
import { codingWorld } from "../../../test/coding-world.ts";
import { TranscriptAnswer } from "../../../test/plugins/transcript-answer/contract.ts";
import { eventually } from "../../../test/until.ts";

it(
	"jumps to an unloaded turn with both Copy and Rewind, preserving the interview reply",
	{ skip: BROWSER_SKIP, timeout: 40_000 },
	async (test) => {
		const w = await codingWorld(DESKTOP, "dark", "owner", ["test/plugins/transcript-answer"]);
		test.after(() => w.close());
		const { browser, server, as } = w.page;
		const session = w.deployFix;
		await server.host.root(async (ctx) => {
			const probe = await ctx.get(TranscriptAnswer, { session });
			const author = { kind: "person", person: as.person, name: as.name } as const;
			for (let i = 0; i < 80; i++) {
				await probe.input({ author, text: `Message ${i}: Which quota applies?` }, ctx);
				await probe.answer({ text: `Reply ${i}: The current quota is per account.` }, ctx);
			}
		}, context);
		const { request } = await server.host.root(
			async (ctx) =>
				(await ctx.get(SessionRequestWrites, { session })).raise(
					{
						type: Question.name,
						to: [as.person],
						why: "The current quota is per account.",
						input: {
							question:
								"Which limit should apply to the `bookmarks` API when multiple people share the same workspace?",
							choices: ["Per account, so one user cannot block another", "Per workspace", "Per application"],
							interview: true,
						},
						origin: { conversation: ROOT_CONVERSATION, toolCall: "ask" },
						invocation: "1",
					},
					ctx,
				),
			context,
			{ principal: { kind: "worker", session } },
		);
		await w.page.open(w.at([w.pi, w.p3, session]));
		await browser.wait('document.querySelector("[data-transcript] textarea") !== null');
		await browser.wait('document.querySelector("[data-transcript] .pi-rewind-icon-btn") !== null');
		await browser.screenshot(`${SHOTS}/interview-card.png`);
		const field = "[data-interview] textarea";
		const submit = "[data-interview] [type=submit]";
		const before = await browser.box(submit);
		const answer = "Per team\nFor projects\nAcross regions\nExcept local\n";
		await browser.type(field, answer.slice(0, -1));
		const newline = { key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, modifiers: 8 };
		await browser.call("Input.dispatchKeyEvent", { type: "keyDown", ...newline, text: "\r" });
		await browser.call("Input.dispatchKeyEvent", { type: "keyUp", ...newline });
		await browser.wait('document.querySelector("[data-interview] textarea").clientHeight >= 100');
		await browser.screenshot(`${SHOTS}/interview-multiline.png`);
		const grown = await browser.box(field);
		const button = await browser.box(submit);
		assert.ok(button.y > grown.y + 60, "Submit stays at the bottom");
		assert.ok(Math.abs(before.y - button.y) < 3, "The card grows upward");
		await browser.call("Input.insertText", { text: "Line five\nLine six\nLine seven" });
		await browser.wait(`(() => {
			const field = document.querySelector("[data-interview] textarea");
			return field.scrollHeight > field.clientHeight && field.scrollTop > 0;
		})()`);
		assert.equal((await browser.box(field)).height, grown.height, "Only five lines are visible");
		assert.equal((await browser.box(submit)).y, button.y, "Overflow scrolls inside the field");
		await browser.evaluate('document.querySelector("[data-interview] textarea").select()');
		await browser.call("Input.insertText", { text: "Short" });
		await browser.wait('document.querySelector("[data-interview] textarea").clientHeight === 20');
		await browser.evaluate('document.querySelector("[data-interview] textarea").select()');
		await browser.call("Input.insertText", { text: answer });
		await browser.evaluate('document.querySelector("[data-transcript-scroller]").scrollTop -= 250');
		assert.equal((await browser.box(submit)).y, button.y, "The interview stays by the composer");
		await browser.click(submit);
		await eventually(async () =>
			server.host.root(
				async (ctx) => {
					const view = await (await ctx.get(Request, { request })).read!({}, ctx);
					assert.partialDeepStrictEqual(view.outcome, { kind: "resolved", result: { text: answer } });
				},
				context,
				{ principal: as },
			),
		);
		const first = '[data-turn][aria-label^="Message 0:"]';
		await browser.wait('document.querySelector("[data-interview]") === null');
		await browser.wait('document.querySelector("[data-turn][aria-label^=Per]") !== null');
		await browser.wait(`document.querySelector('${first}') !== null`);
		assert.ok(
			await browser.evaluate(
				'![...document.querySelectorAll("[data-transcript-user] p")].some(p => p.textContent.startsWith("Message 0:"))',
			),
		);
		await browser.click(first);
		await browser.wait('document.querySelector("[data-reveal-entry] p")?.textContent.startsWith("Message 0:")');
		await browser.wait('document.querySelector("[data-reveal-entry] .pi-rewind-icon-btn") !== null');
		await browser.wait("document.querySelector('[data-reveal-entry] [aria-label=\"Copy message\"]') !== null");
		await browser.wait('document.querySelector("[data-reveal-entry]").getBoundingClientRect().top > 0');
		const bar = 'document.querySelector("[data-reveal-entry] [data-transcript-actions]")';
		const opacity = `getComputedStyle(${bar}).opacity`;
		await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: 1, y: 1 });
		await browser.wait(`${opacity} === "0"`);
		await browser.evaluate(`${bar}.querySelector("button").focus()`);
		await browser.wait(`${opacity} === "1"`);
		await browser.evaluate("document.activeElement.blur()");
		const box = await browser.box("[data-reveal-entry] p");
		await browser.call("Input.dispatchMouseEvent", { type: "mouseMoved", x: box.x + 4, y: box.y + 4 });
		await browser.wait(`${opacity} === "1"`);
		await browser.click("[data-reveal-entry] .pi-rewind-icon-btn");
		await browser.wait('document.querySelector(".pi-rewind-dialog") !== null');

		assert.deepEqual(browser.errors, []);
	},
);

it(
	"keeps the source draft, fills the new branch and keeps actions and shortcuts after switching",
	{ skip: BROWSER_SKIP, timeout: 40_000 },
	async (test) => {
		const w = await codingWorld(DESKTOP, "dark", "owner", [
			"test/plugins/transcript-answer",
			"test/plugins/transcript-footer-replaced",
		]);
		test.after(() => w.close());
		const { browser, server, as } = w.page;
		const session = w.deployFix;
		await server.host.root(async (ctx) => {
			const probe = await ctx.get(TranscriptAnswer, { session });
			const author = { kind: "person", person: as.person, name: as.name } as const;
			for (const text of ["First prompt", "Second prompt"]) {
				await probe.input({ author, text }, ctx);
				await probe.answer({ text: "Reply" }, ctx);
			}
		}, context);
		await w.page.open(w.at([w.pi, w.p3, session]));
		const field = "[data-composer-field] [data-message][contenteditable=true]";
		const buttons = "[data-transcript-user=own] .pi-rewind-user-controls";
		async function key(key: string) {
			for (const type of ["keyDown", "keyUp"])
				await browser.call("Input.dispatchKeyEvent", { type, key, code: key });
		}
		await browser.wait(`document.querySelectorAll('${buttons}').length === 2`);
		await browser.wait('document.querySelector("[data-test-my-footer]") !== null');
		await browser.click(field);
		await key("ArrowUp");
		await browser.wait('document.querySelector(".pi-rewind-textarea")?.value==="Second prompt"');
		await key("Escape");
		await browser.wait('!document.querySelector(".pi-rewind-dialog")');
		await browser.type(field, "Unsent draft");
		await browser.evaluate(`document.querySelectorAll('${buttons}')[1].click()`);
		await browser.wait('document.querySelector(".pi-rewind-quote")?.textContent==="Second prompt"');
		await browser.click(".pi-rewind-dialog [data-primary]");
		await browser.wait(`document.querySelector('${field}')?.textContent==="Second prompt"`);
		await browser.wait(`document.querySelectorAll('${buttons}').length === 1`);
		await browser.click(field);
		await key("ArrowUp");
		assert.equal(await browser.evaluate('document.querySelector(".pi-rewind-dialog") === null'), true);
		await browser.evaluate(`const el=document.querySelector('${field}');window.getSelection().selectAllChildren(el)`);
		await browser.call("Input.dispatchKeyEvent", {
			type: "keyDown",
			key: "Backspace",
			code: "Backspace",
			windowsVirtualKeyCode: 8,
		});
		await browser.call("Input.dispatchKeyEvent", {
			type: "keyUp",
			key: "Backspace",
			code: "Backspace",
			windowsVirtualKeyCode: 8,
		});
		await browser.wait(`!document.querySelector('${field}').textContent`);
		await key("Escape");
		await key("Escape");
		await browser.wait('document.querySelector(".pi-rewind-tab:last-child")?.textContent==="Versions (2)"');
		await browser.click(".pi-rewind-tab:last-child");
		await browser.wait('document.querySelectorAll(".pi-rewind-list-item").length===2');
		await browser.click(".pi-rewind-list-item:not([data-current]) .pi-rewind-btn");
		await browser.wait(`document.querySelector('${field}')?.textContent==="Unsent draft"`);
		await browser.wait(`document.querySelectorAll('${buttons}').length === 2`);
		assert.deepEqual(browser.errors, []);
	},
);
