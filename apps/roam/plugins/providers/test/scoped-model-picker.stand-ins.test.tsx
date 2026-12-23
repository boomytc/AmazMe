// Native scoped model picker & per-model thinking level memory stand-in tests (`model-picker.tsx`):
// - Starts with empty favorites (showing All models), zero hardcoded presets.
// - Edit mode displays clickable ★/☆ toggles and toggles favorites in-place WITHOUT closing the popover.
// - Done exits Edit mode and shows Favorites view; persisted per person across remounts.
// - Typing in the search box always searches ALL models regardless of Favorites tab.
// - Keyboard ArrowDown/ArrowUp/Enter navigates only currently visible rows.
// - Switching models restores and clamps per-model remembered thinking levels (defaulting to "high").

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import { BACKGROUND_CONTEXT as context } from "@earendil-works/pi-roam/v1";
import { type ModelChoice, THINKING_LEVELS, type ThinkingLevel } from "@earendil-works/pi-roam/v1/harness";
import { DESKTOP, ids } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { waitFor } from "@testing-library/dom";
import { useState } from "react";
import { anna, Known, remount } from "../../../test/slot-pages.tsx";
import type { ModelId, ModelInfo, ProviderId, ProviderRows } from "../contract.ts";
import { ModelPickerView } from "../model-picker.tsx";
import {
	MODEL_THINKING_STORAGE_PREFIX,
	SCOPED_MODELS_STORAGE_PREFIX,
	scopedModelKey,
	scopedStorageKey,
} from "../scoped-models.ts";

const providerA = "prov-a" as ProviderId;
const providerB = "prov-b" as ProviderId;

const model = (
	id: string,
	name: string,
	reasoning: boolean,
	thinkingLevels: readonly ThinkingLevel[] = reasoning ? THINKING_LEVELS : ["off"],
): ModelInfo => ({
	model: id as ModelId,
	name,
	reasoning,
	thinkingLevels: [...thinkingLevels],
	contextWindow: 128_000,
	cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
});

const ROWS: readonly ProviderRows[] = [
	{
		provider: providerA,
		name: "Anthropic",
		providerName: "Anthropic",
		models: [model("sonnet", "Claude Sonnet", true, THINKING_LEVELS), model("haiku", "Claude Haiku", false, ["off"])],
	},
	{
		provider: providerB,
		name: "OpenAI",
		providerName: "OpenAI",
		models: [
			model("gpt-pro", "GPT Pro", true, ["low", "medium"]),
			model("gpt-mini", "GPT Mini", true, ["low", "high", "max"]),
		],
	},
];

const at = (selector: string) => document.querySelector<HTMLElement>(selector)!;
const visibleModels = () =>
	[...document.querySelectorAll<HTMLElement>("[data-providers-models] [data-providers-model]")].map(
		(el) => el.dataset.providersModel,
	);

function Harness({ initial = null, mount = 1 }: { readonly initial?: ModelChoice | null; readonly mount?: number }) {
	const [value, setValue] = useState<ModelChoice | null>(initial);
	return (
		<Known>
			<div data-mount={mount}>
				<ModelPickerView models={ROWS} onChange={setValue} value={value} />
				<output data-choice="">{value === null ? "" : `${value.provider}/${value.model}/${value.thinking}`}</output>
			</div>
		</Known>
	);
}

describe("scoped model picker & per-model thinking memory", () => {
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

	it("manages Favorites / All / Edit mode in-place, searches ALL models, persists per person, and navigates visible rows via keyboard", async () => {
		page = await pageStandIns(
			{
				as: { person: anna, name: "Anna" },
				tree: { workspace: ids.workspace("pi"), kind: ids.kind("pi.things.pi"), name: "Root" },
				viewport: DESKTOP,
			},
			context,
		);
		page.render(<Harness />);
		await waitFor(() => assert.ok(document.querySelector("[data-providers-model-trigger]") !== null));

		// Open picker: new user starts with 0 favorites and sees All 4 models.
		await page.user.click(at("[data-providers-model-trigger]"));
		await waitFor(() => assert.equal(visibleModels().length, 4));
		assert.equal(at('[data-scoped-tab="favorites"]').textContent, "Favorites 0");
		assert.equal(at('[data-scoped-tab="all"]').textContent, "All 4");
		assert.equal(at('[data-scoped-tab="all"]').getAttribute("aria-pressed"), "true");
		assert.equal(at("[data-scoped-edit]").textContent, "Edit");

		// Enter Edit mode: all 4 models show ☆; clicking stars toggles in-place WITHOUT closing picker.
		await page.user.click(at("[data-scoped-edit]"));
		await waitFor(() => assert.equal(at("[data-scoped-edit]").textContent, "Done"));
		assert.equal(document.querySelectorAll('[data-scoped-favorite="false"]').length, 4);

		await page.user.click(at('[data-providers-model="sonnet"]'));
		await waitFor(() => assert.equal(at('[data-providers-model="sonnet"]').dataset.scopedFavorite, "true"));
		assert.ok(document.querySelector("[data-providers-models]") !== null, "Edit toggle keeps picker open");
		assert.equal(at('[data-scoped-tab="favorites"]').textContent, "Favorites 1");

		// Click Done: exits Edit mode and defaults to Favorites view showing only Claude Sonnet.
		await page.user.click(at("[data-scoped-edit]"));
		await waitFor(() => assert.deepEqual(visibleModels(), ["sonnet"]));
		assert.equal(at('[data-scoped-tab="favorites"]').getAttribute("aria-pressed"), "true");

		// Persisted in per-person localStorage key.
		const savedRaw = localStorage.getItem(scopedStorageKey(SCOPED_MODELS_STORAGE_PREFIX, anna));
		assert.ok(savedRaw !== null);
		assert.deepEqual(JSON.parse(savedRaw).favorites, [scopedModelKey(providerA, "sonnet" as ModelId)]);

		// Typing in search ALWAYS searches ALL models, even while Favorites tab is active!
		const search = at("[data-providers-search]");
		await page.user.type(search, "gpt-mini");
		await waitFor(() => assert.deepEqual(visibleModels(), ["gpt-mini"]));
		assert.ok(document.querySelector("[data-scoped-bar]") === null, "scoped bar hidden while searching");

		// Clearing search returns cleanly to Favorites view.
		await page.user.clear(search);
		await waitFor(() => assert.deepEqual(visibleModels(), ["sonnet"]));

		// Keyboard Enter picks the visible favorited row cleanly (and applies default "high" thinking!).
		await page.user.keyboard("{ArrowDown}{Enter}");
		await waitFor(() => assert.equal(at("[data-choice]").textContent, `${providerA}/sonnet/high`));
		await waitFor(() => assert.ok(document.querySelector("[data-providers-models]") === null));

		// Re-open, enter Edit mode, and toggle the currently selected model's star in place without closing.
		await page.user.click(at("[data-providers-model-trigger]"));
		await waitFor(() => assert.deepEqual(visibleModels(), ["sonnet"]));
		await page.user.click(at("[data-scoped-edit]"));
		await waitFor(() => assert.equal(at('[data-providers-model="sonnet"]').dataset.scopedFavorite, "true"));
		await page.user.click(at('[data-providers-model="sonnet"]'));
		await waitFor(() => assert.equal(at('[data-providers-model="sonnet"]').dataset.scopedFavorite, "false"));
		assert.ok(
			document.querySelector("[data-providers-models]") !== null,
			"unstarring selected model keeps picker open",
		);
		// Re-star sonnet so Favorites stays non-empty for the remount check.
		await page.user.click(at('[data-providers-model="sonnet"]'));
		await waitFor(() => assert.equal(at('[data-providers-model="sonnet"]').dataset.scopedFavorite, "true"));
		await page.user.click(at("[data-scoped-edit]"));
		await waitFor(() => assert.deepEqual(visibleModels(), ["sonnet"]));

		// Remount restores Favorites view by default.
		await remount(page, <Harness mount={2} />);
		await waitFor(() => assert.ok(document.querySelector("[data-providers-model-trigger]") !== null));
		await page.user.click(at("[data-providers-model-trigger]"));
		await waitFor(() => assert.deepEqual(visibleModels(), ["sonnet"]));

		// Clicking All switches cleanly to all 4 models.
		await page.user.click(at('[data-scoped-tab="all"]'));
		await waitFor(() => assert.equal(visibleModels().length, 4));
	});

	it("remembers per-model thinking level in localStorage and clamps via levelRunAt on switch", async (testContext) => {
		page = await pageStandIns(
			{
				as: { person: anna, name: "Anna" },
				tree: { workspace: ids.workspace("pi"), kind: ids.kind("pi.things.pi"), name: "Root" },
				viewport: DESKTOP,
			},
			context,
		);
		// A Mac host must keep the same application menus as the browser.
		const previous = Object.getOwnPropertyDescriptor(window, "webkit");
		Object.defineProperty(window, "webkit", {
			configurable: true,
			value: { messageHandlers: { piHost: { postMessage() {} } } },
		});
		testContext.after(() => {
			if (previous) Object.defineProperty(window, "webkit", previous);
			else Reflect.deleteProperty(window, "webkit");
		});
		page.render(<Harness />);
		await waitFor(() => assert.ok(document.querySelector("[data-providers-model-trigger]") !== null));

		// 1. Pick sonnet (unseen reasoning model) -> defaults to "high".
		await page.user.click(at("[data-providers-model-trigger]"));
		await waitFor(() =>
			assert.ok(
				document.querySelector('[data-providers-models][data-open] [data-providers-model="sonnet"]') !== null,
			),
		);
		await page.user.click(at('[data-providers-models][data-open] [data-providers-model="sonnet"]'));
		await waitFor(() => assert.equal(at("[data-choice]").textContent, `${providerA}/sonnet/high`));

		// 2. Manually change sonnet thinking level to "xhigh" -> persisted per model.
		await page.user.click(at("[data-providers-thinking]"));
		await waitFor(() =>
			assert.ok(
				document.querySelector('[data-providers-levels][data-open] [data-providers-level="xhigh"]') !== null,
			),
		);
		await page.user.click(at('[data-providers-levels][data-open] [data-providers-level="xhigh"]'));
		await waitFor(() => assert.equal(at("[data-choice]").textContent, `${providerA}/sonnet/xhigh`));
		const savedThinking = JSON.parse(
			localStorage.getItem(scopedStorageKey(MODEL_THINKING_STORAGE_PREFIX, anna)) ?? "{}",
		);
		assert.equal(savedThinking[scopedModelKey(providerA, "sonnet" as ModelId)], "xhigh");

		// 3. Switch to gpt-pro (supports only ["low", "medium"], unseen -> default "high" clamps to "medium").
		await page.user.click(at("[data-providers-model-trigger]"));
		await waitFor(() =>
			assert.ok(
				document.querySelector('[data-providers-models][data-open] [data-providers-model="gpt-pro"]') !== null,
			),
		);
		await page.user.click(at('[data-providers-models][data-open] [data-providers-model="gpt-pro"]'));
		await waitFor(() => assert.equal(at("[data-choice]").textContent, `${providerB}/gpt-pro/medium`));

		// 4. Switch back to sonnet -> restores remembered "xhigh"!
		await page.user.click(at("[data-providers-model-trigger]"));
		await waitFor(() =>
			assert.ok(
				document.querySelector('[data-providers-models][data-open] [data-providers-model="sonnet"]') !== null,
			),
		);
		await page.user.click(at('[data-providers-models][data-open] [data-providers-model="sonnet"]'));
		await waitFor(() => assert.equal(at("[data-choice]").textContent, `${providerA}/sonnet/xhigh`));
	});

	it("preserves consecutive favorite toggles in memory when localStorage.setItem throws", async () => {
		page = await pageStandIns(
			{
				as: { person: anna, name: "Anna" },
				tree: { workspace: ids.workspace("pi"), kind: ids.kind("pi.things.pi"), name: "Root" },
				viewport: DESKTOP,
			},
			context,
		);
		const originalSetItem = Storage.prototype.setItem;
		Storage.prototype.setItem = () => {
			throw new Error("QuotaExceededError");
		};
		try {
			page.render(<Harness />);
			await waitFor(() => assert.ok(document.querySelector("[data-providers-model-trigger]") !== null));
			await page.user.click(at("[data-providers-model-trigger]"));
			await waitFor(() => assert.ok(document.querySelector("[data-scoped-edit]") !== null));
			await page.user.click(at("[data-scoped-edit]"));
			await page.user.click(at('[data-providers-model="sonnet"]'));
			await waitFor(() => assert.equal(at('[data-providers-model="sonnet"]').dataset.scopedFavorite, "true"));
			await page.user.click(at('[data-providers-model="gpt-pro"]'));
			await waitFor(() => assert.equal(at('[data-providers-model="gpt-pro"]').dataset.scopedFavorite, "true"));
			assert.equal(
				at('[data-providers-model="sonnet"]').dataset.scopedFavorite,
				"true",
				"first favorite not erased by stale storage reload",
			);
			await page.user.click(at("[data-scoped-edit]"));
			await waitFor(() => assert.deepEqual([...visibleModels()].sort(), ["gpt-pro", "sonnet"]));
		} finally {
			Storage.prototype.setItem = originalSetItem;
		}
	});

	it("preserves per-model thinking memory across non-reasoning switches and sibling pickers when localStorage.setItem throws", async () => {
		page = await pageStandIns(
			{
				as: { person: anna, name: "Anna" },
				tree: { workspace: ids.workspace("pi"), kind: ids.kind("pi.things.pi"), name: "Root" },
				viewport: DESKTOP,
			},
			context,
		);
		const originalSetItem = Storage.prototype.setItem;
		Storage.prototype.setItem = () => {
			throw new Error("QuotaExceededError");
		};
		function DualHarness() {
			const [first, setFirst] = useState<ModelChoice | null>(null);
			const [second, setSecond] = useState<ModelChoice | null>(null);
			return (
				<Known>
					<div data-picker="first">
						<ModelPickerView models={ROWS} onChange={setFirst} value={first} />
						<output data-choice="first">
							{first === null ? "" : `${first.provider}/${first.model}/${first.thinking}`}
						</output>
					</div>
					<div data-picker="second">
						<ModelPickerView models={ROWS} onChange={setSecond} value={second} />
						<output data-choice="second">
							{second === null ? "" : `${second.provider}/${second.model}/${second.thinking}`}
						</output>
					</div>
				</Known>
			);
		}
		try {
			page.render(<DualHarness />);
			await waitFor(() =>
				assert.ok(document.querySelector('[data-picker="first"] [data-providers-model-trigger]') !== null),
			);

			// The last popup may still be mounted during its exit animation.
			const user = page.user;
			const pick = async (picker: "first" | "second", id: string) => {
				const trigger = at(`[data-picker="${picker}"] [data-providers-model-trigger]`);
				await user.click(trigger);
				const row = `[data-providers-models][data-open] [data-providers-model="${id}"]`;
				await waitFor(() => assert.ok(document.querySelector(row) !== null));
				await user.click(at(row));
				await waitFor(() => assert.ok(document.querySelector("[data-providers-models][data-open]") === null));
			};

			// 1. Pick sonnet in first picker and set thinking to "xhigh".
			await pick("first", "sonnet");
			await waitFor(() => assert.equal(at('[data-choice="first"]').textContent, `${providerA}/sonnet/high`));

			await page.user.click(at('[data-picker="first"] [data-providers-thinking]'));
			await waitFor(() =>
				assert.ok(
					document.querySelector('[data-providers-levels][data-open] [data-providers-level="xhigh"]') !== null,
				),
			);
			await page.user.click(at('[data-providers-levels][data-open] [data-providers-level="xhigh"]'));
			await waitFor(() => assert.equal(at('[data-choice="first"]').textContent, `${providerA}/sonnet/xhigh`));

			// 2. Switch to non-reasoning haiku (unmounts PickLevel), then to gpt-pro (remounts PickLevel) and set "low".
			await pick("first", "haiku");
			await waitFor(() =>
				assert.ok(document.querySelector('[data-picker="first"] [data-providers-thinking]') === null),
			);

			await pick("first", "gpt-pro");
			await waitFor(() => assert.equal(at('[data-choice="first"]').textContent, `${providerB}/gpt-pro/medium`));

			await page.user.click(at('[data-picker="first"] [data-providers-thinking]'));
			await waitFor(() =>
				assert.ok(
					document.querySelector('[data-providers-levels][data-open] [data-providers-level="low"]') !== null,
				),
			);
			await page.user.click(at('[data-providers-levels][data-open] [data-providers-level="low"]'));
			await waitFor(() => assert.equal(at('[data-choice="first"]').textContent, `${providerB}/gpt-pro/low`));

			// 3. Switch back to sonnet: must still remember "xhigh" (not wiped by PickLevel remount).
			await pick("first", "sonnet");
			await waitFor(() => assert.equal(at('[data-choice="first"]').textContent, `${providerA}/sonnet/xhigh`));

			// 4. Sibling picker in the same window also resolves sonnet -> "xhigh" from in-window broadcast.
			await pick("second", "sonnet");
			await waitFor(() => assert.equal(at('[data-choice="second"]').textContent, `${providerA}/sonnet/xhigh`));
		} finally {
			Storage.prototype.setItem = originalSetItem;
		}
	});
});
