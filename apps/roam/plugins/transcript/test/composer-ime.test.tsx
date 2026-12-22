// Native CJK / macOS IME Enter guard (`composer.tsx`): pure helper unit tests (`isImeEnterGuarded`) and live
// `<MessageComposer>` stand-in tests proving active composition, `keyCode === 229`, the 40ms post-`compositionend`
// trailing guard, and held key-repeat never prematurely submit or queue a prompt, while normal Enter sends cleanly.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import { BACKGROUND_CONTEXT as context } from "@earendil-works/pi-roam/v1";
import type { SendPart, WhenBusy } from "@earendil-works/pi-roam/v1/sessions";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import { insertText, type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { fireEvent, waitFor } from "@testing-library/dom";
import { onPlatform } from "../../../test/platform.ts";
import {
	clearImeKeyUp,
	createImeGuardState,
	IME_TRAILING_GUARD_MS,
	type ImeEnterInput,
	isImeEnterGuarded,
	MessageComposer,
	markImeCompositionEnd,
	markImeCompositionStart,
	resetImeGuardState,
} from "../composer.tsx";

const pi = ids.workspace("pi");

function enterInput(overrides: Partial<ImeEnterInput> = {}): ImeEnterInput {
	return {
		key: "Enter",
		code: "Enter",
		keyCode: 13,
		isComposing: false,
		repeat: false,
		shiftKey: false,
		metaKey: false,
		ctrlKey: false,
		altKey: false,
		dataComposing: false,
		...overrides,
	};
}

describe("isImeEnterGuarded (pure helper)", () => {
	it("allows ordinary Enter outside composition", () => {
		const state = createImeGuardState();
		assert.deepEqual(isImeEnterGuarded(enterInput(), state, 100), { guarded: false, preventDefault: false });
	});

	it("guards active composition via isComposing, keyCode 229, compositionstart, or data-composing without preventing IME default", () => {
		for (const [label, setup, input] of [
			["native isComposing", () => createImeGuardState(), enterInput({ isComposing: true })],
			["keyCode 229", () => createImeGuardState(), enterInput({ keyCode: 229 })],
			[
				"tracked compositionstart",
				() => {
					const s = createImeGuardState();
					markImeCompositionStart(s);
					return s;
				},
				enterInput(),
			],
			["data-composing attribute", () => createImeGuardState(), enterInput({ dataComposing: true })],
		] as const) {
			const state = setup();
			assert.deepEqual(isImeEnterGuarded(input, state, 100), { guarded: true, preventDefault: false }, label);
			assert.equal(state.held, true, `${label} marks held`);
		}
	});

	it("guards unmodified trailing Enter within 40ms of compositionend and prevents stray newline insertion", () => {
		const state = createImeGuardState();
		markImeCompositionStart(state);
		markImeCompositionEnd(state, 1000);
		assert.deepEqual(isImeEnterGuarded(enterInput(), state, 1000 + IME_TRAILING_GUARD_MS), {
			guarded: true,
			preventDefault: true,
		});
		// Consuming the trailing window means a fresh non-repeat Enter after keyup submits normally.
		clearImeKeyUp(state);
		assert.deepEqual(isImeEnterGuarded(enterInput(), state, 1020), { guarded: false, preventDefault: false });
	});

	it("does not guard Enter once the 40ms post-composition trailing window expires", () => {
		const state = createImeGuardState();
		markImeCompositionEnd(state, 1000);
		assert.deepEqual(isImeEnterGuarded(enterInput(), state, 1000 + IME_TRAILING_GUARD_MS + 1), {
			guarded: false,
			preventDefault: false,
		});
	});

	it("does not guard modified Enter (Shift/Alt/Meta/Ctrl) during trailing window", () => {
		for (const mod of [{ shiftKey: true }, { altKey: true }, { metaKey: true }, { ctrlKey: true }] as const) {
			const state = createImeGuardState();
			markImeCompositionEnd(state, 1000);
			assert.deepEqual(isImeEnterGuarded(enterInput(mod), state, 1010), { guarded: false, preventDefault: false });
		}
	});

	it("consumes trailing window on an intervening non-Enter keydown", () => {
		const state = createImeGuardState();
		markImeCompositionEnd(state, 1000);
		assert.deepEqual(isImeEnterGuarded(enterInput({ key: "a", code: "KeyA", keyCode: 65 }), state, 1005), {
			guarded: false,
			preventDefault: false,
		});
		assert.deepEqual(isImeEnterGuarded(enterInput(), state, 1010), { guarded: false, preventDefault: false });
	});

	it("guards held key-repeat after an IME-guarded Enter until keyup or blur reset", () => {
		const state = createImeGuardState();
		assert.deepEqual(isImeEnterGuarded(enterInput({ keyCode: 229 }), state, 100), {
			guarded: true,
			preventDefault: false,
		});
		assert.deepEqual(isImeEnterGuarded(enterInput({ repeat: true }), state, 160), {
			guarded: true,
			preventDefault: true,
		});
		clearImeKeyUp(state);
		assert.deepEqual(isImeEnterGuarded(enterInput({ repeat: true }), state, 200), {
			guarded: false,
			preventDefault: false,
		});

		markImeCompositionStart(state);
		resetImeGuardState(state);
		assert.deepEqual(isImeEnterGuarded(enterInput(), state, 210), { guarded: false, preventDefault: false });
	});
});

describe("MessageComposer native IME Enter guard", () => {
	onPlatform("MacIntel");
	let page: PageStandIns | undefined;

	afterEach(async () => {
		const done = page;
		page = undefined;
		if (done === undefined) return;
		try {
			assert.deepEqual(done.errors, []);
		} finally {
			await done.close(context);
		}
	});

	async function mountComposer() {
		page = await pageStandIns(
			{
				tree: { workspace: pi, kind: ids.kind("pi.things.pi"), name: "Root" },
				as: { person: ids.person("anna"), name: "Anna" },
				builtIns: ["transcript", "preferences"],
			},
			context,
		);
		Element.prototype.getAnimations = () => [];
		const sent: [readonly SendPart[], WhenBusy][] = [];
		page.render(
			<MessageComposer
				draft="ime-test"
				send={async (parts, { whenBusy }) => {
					sent.push([parts, whenBusy]);
					return null;
				}}
				where={{ workspace: pi, session: ids.session("deploy") }}
			/>,
		);
		await page.screen.findByRole("textbox", { name: "Message" });
		const prompt = document.querySelector<HTMLElement>("[data-message]")!;
		await page.user.click(prompt);
		return { prompt, sent };
	}

	it("blocks Enter submission during composition, keyCode 229, trailing 40ms post-compositionend, and repeat, then sends on clean Enter", async () => {
		const { prompt, sent } = await mountComposer();
		insertText(prompt, "你好");
		await waitFor(() => assert.equal(prompt.textContent, "你好"));

		// 1. Active composition (compositionstart -> Enter) must NOT send.
		fireEvent.compositionStart(prompt);
		fireEvent.keyDown(prompt, { key: "Enter", code: "Enter", keyCode: 13 });
		assert.equal(sent.length, 0, "active compositionstart blocks Enter");

		// 2. Trailing Enter immediately after compositionend (macOS WebKit order) must NOT send.
		fireEvent.compositionEnd(prompt);
		const trailing = new KeyboardEvent("keydown", {
			key: "Enter",
			code: "Enter",
			keyCode: 13,
			bubbles: true,
			cancelable: true,
		});
		prompt.dispatchEvent(trailing);
		assert.equal(sent.length, 0, "trailing Enter within 40ms of compositionend blocks send");
		assert.equal(trailing.defaultPrevented, true, "trailing Enter suppresses stray newline");

		// 3. Held repeat Enter right after IME commit must NOT send.
		fireEvent.keyDown(prompt, { key: "Enter", code: "Enter", keyCode: 13, repeat: true });
		assert.equal(sent.length, 0, "repeat Enter while held blocks send");

		// 4. keyCode 229 (even after keyup) must NOT send or queue.
		fireEvent.keyUp(prompt, { key: "Enter", code: "Enter", keyCode: 13 });
		fireEvent.keyDown(prompt, { key: "Enter", code: "Enter", keyCode: 229 });
		fireEvent.keyDown(prompt, { key: "Enter", code: "Enter", keyCode: 229, altKey: true });
		assert.equal(sent.length, 0, "keyCode 229 blocks send and queue");

		// 5. After keyup clears held state, a clean Enter submits normally.
		fireEvent.keyUp(prompt, { key: "Enter", code: "Enter", keyCode: 13 });
		await page!.user.keyboard("{Enter}");
		await waitFor(() => assert.deepEqual(sent, [[["你好"], "steer"]]));
	});

	it("keeps the 40ms post-compositionend trailing Enter guard armed across non-Enter keyups", async () => {
		const { prompt, sent } = await mountComposer();
		insertText(prompt, "世界");
		await waitFor(() => assert.equal(prompt.textContent, "世界"));

		fireEvent.compositionStart(prompt);
		fireEvent.compositionEnd(prompt);
		// Releasing a non-Enter key (e.g. Digit1 / Shift) within 40ms must NOT disarm the trailing Enter guard.
		fireEvent.keyUp(prompt, { key: "1", code: "Digit1", keyCode: 49 });
		fireEvent.keyUp(prompt, { key: "Shift", code: "ShiftLeft", keyCode: 16 });
		const trailing = new KeyboardEvent("keydown", {
			key: "Enter",
			code: "Enter",
			keyCode: 13,
			bubbles: true,
			cancelable: true,
		});
		prompt.dispatchEvent(trailing);
		assert.equal(sent.length, 0, "trailing Enter stays guarded after non-Enter keyups");
		assert.equal(trailing.defaultPrevented, true, "trailing Enter still suppresses stray newline");

		// Enter keyup disarms the guard so a subsequent intentional Enter sends cleanly.
		fireEvent.keyUp(prompt, { key: "Enter", code: "Enter", keyCode: 13 });
		await page!.user.keyboard("{Enter}");
		await waitFor(() => assert.deepEqual(sent, [[["世界"], "steer"]]));
	});
});
