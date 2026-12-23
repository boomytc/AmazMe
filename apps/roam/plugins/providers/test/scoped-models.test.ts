// Pure unit tests for native scoped model picker filtering, per-person persistence, EN/ZH labels,
// and per-model thinking level memory + clamping (`scoped-models.ts`).

import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { THINKING_LEVELS, type ThinkingLevel } from "@earendil-works/pi-roam/v1/harness";
import type { ModelId, ModelInfo, ProviderId, ProviderRows } from "../contract.ts";
import { listedProviders, rankedModels } from "../model-list.ts";
import {
	countMatchingFavorites,
	DEFAULT_REMEMBERED_THINKING,
	filterScopedGroups,
	MODEL_THINKING_STORAGE_PREFIX,
	readModelThinkingMemory,
	readScopedModelsPrefs,
	resolveScopedViewMode,
	resolveThinkingForModel,
	SCOPED_MODELS_STORAGE_PREFIX,
	scopedBarLabels,
	scopedModelKey,
	scopedStorageKey,
	toggleFavoriteModel,
	writeModelThinkingLevel,
	writeScopedModelsPrefs,
} from "../scoped-models.ts";

class MemoryStorage implements Storage {
	readonly #map = new Map<string, string>();
	get length(): number {
		return this.#map.size;
	}
	clear(): void {
		this.#map.clear();
	}
	getItem(key: string): string | null {
		return this.#map.get(key) ?? null;
	}
	key(index: number): string | null {
		return [...this.#map.keys()][index] ?? null;
	}
	removeItem(key: string): void {
		this.#map.delete(key);
	}
	setItem(key: string, value: string): void {
		this.#map.set(key, value);
	}
}

const providerA = "provider-a" as ProviderId;
const providerB = "provider-b" as ProviderId;

function makeModel(
	id: string,
	name: string,
	reasoning = true,
	thinkingLevels: readonly ThinkingLevel[] = reasoning ? THINKING_LEVELS : ["off"],
): ModelInfo {
	return {
		model: id as ModelId,
		name,
		reasoning,
		thinkingLevels: [...thinkingLevels],
		contextWindow: 128_000,
		cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
	};
}

const sampleRows: readonly ProviderRows[] = [
	{
		provider: providerA,
		name: "Anthropic",
		providerName: "Anthropic",
		models: [makeModel("sonnet", "Claude Sonnet", true), makeModel("haiku", "Claude Haiku", false)],
	},
	{
		provider: providerB,
		name: "OpenAI",
		providerName: "OpenAI",
		models: [makeModel("gpt-5", "GPT-5", true, ["low", "medium", "high"])],
	},
];

describe("scoped models persistence & view mode", () => {
	it("starts empty cleanly for new users with zero hardcoded defaults", () => {
		const storage = new MemoryStorage();
		assert.deepEqual(readScopedModelsPrefs("person-1", storage), {
			favorites: [],
			preferFavorites: true,
		});
	});

	it("persists favorites per person under amazme.scoped-models.v1:<personKey>", () => {
		const storage = new MemoryStorage();
		const key1 = scopedModelKey(providerA, "sonnet" as ModelId);
		const key2 = scopedModelKey(providerB, "gpt-5" as ModelId);

		let prefs = readScopedModelsPrefs("alice", storage);
		prefs = toggleFavoriteModel(prefs, key1);
		prefs = toggleFavoriteModel(prefs, key2);
		writeScopedModelsPrefs("alice", prefs, storage);

		assert.ok(storage.getItem(scopedStorageKey(SCOPED_MODELS_STORAGE_PREFIX, "alice")) !== null);
		assert.deepEqual(readScopedModelsPrefs("alice", storage).favorites, [key1, key2]);
		assert.deepEqual(readScopedModelsPrefs("bob", storage).favorites, [], "isolated per person");

		// Toggling again removes the favorite cleanly.
		const updated = toggleFavoriteModel(prefs, key1);
		writeScopedModelsPrefs("alice", updated, storage);
		assert.deepEqual(readScopedModelsPrefs("alice", storage).favorites, [key2]);
	});

	it("filters groups to favorites, drops empty groups, and keeps search over ALL models", () => {
		const groups = listedProviders(sampleRows);
		const favKey = scopedModelKey(providerA, "sonnet" as ModelId);
		const favorites = new Set([favKey]);

		assert.equal(countMatchingFavorites(groups, favorites), 1);
		const filtered = filterScopedGroups(groups, favorites);
		assert.equal(filtered.length, 1);
		assert.equal(filtered[0]!.provider, providerA);
		assert.deepEqual(
			filtered[0]!.models.map((m) => m.info.model),
			["sonnet"],
		);

		// Searching runs over ALL `groups`, finding non-favorited models in other providers.
		const searchHit = rankedModels(groups, "gpt");
		assert.deepEqual(
			searchHit?.map((m) => m.info.model),
			["gpt-5"],
		);
	});

	it("resolves view mode: search > edit > favorites (when non-empty & preferred) > all", () => {
		assert.equal(
			resolveScopedViewMode({ searching: true, editing: true, preferFavorites: true, matchingFavoritesCount: 2 }),
			"search",
		);
		assert.equal(
			resolveScopedViewMode({ searching: false, editing: true, preferFavorites: true, matchingFavoritesCount: 2 }),
			"edit",
		);
		assert.equal(
			resolveScopedViewMode({ searching: false, editing: false, preferFavorites: true, matchingFavoritesCount: 2 }),
			"favorites",
		);
		assert.equal(
			resolveScopedViewMode({ searching: false, editing: false, preferFavorites: true, matchingFavoritesCount: 0 }),
			"all",
		);
		assert.equal(
			resolveScopedViewMode({ searching: false, editing: false, preferFavorites: false, matchingFavoritesCount: 2 }),
			"all",
		);
	});

	it("localizes scoped bar labels for EN, ZH-Hans, and ZH-Hant", () => {
		const en = scopedBarLabels("en");
		assert.equal(en.favorites(3), "Favorites 3");
		assert.equal(en.all(12), "All 12");
		assert.equal(en.edit, "Edit");
		assert.equal(en.done, "Done");

		const zhHans = scopedBarLabels("zh-Hans");
		assert.equal(zhHans.favorites(3), "常用 3");
		assert.equal(zhHans.all(12), "全部 12");
		assert.equal(zhHans.edit, "编辑");
		assert.equal(zhHans.done, "完成");

		const zhHant = scopedBarLabels("zh-Hant");
		assert.equal(zhHant.edit, "編輯");
		assert.equal(zhHant.done, "完成");
	});
});

describe("per-model thinking level memory & clamping", () => {
	it("persists per-model thinking levels per person under amazme.model-thinking.v2:<personKey>", () => {
		const storage = new MemoryStorage();
		writeModelThinkingLevel("alice", providerA, "sonnet" as ModelId, "xhigh", storage);
		writeModelThinkingLevel("alice", providerA, "gpt-5" as ModelId, "low", storage);

		writeModelThinkingLevel("alice", providerB, "sonnet" as ModelId, "low", storage);
		assert.ok(storage.getItem(scopedStorageKey(MODEL_THINKING_STORAGE_PREFIX, "alice")) !== null);
		assert.deepEqual(readModelThinkingMemory("alice", storage), {
			"provider-a/sonnet": "xhigh",
			"provider-b/sonnet": "low",
			"provider-a/gpt-5": "low",
		});
		assert.deepEqual(readModelThinkingMemory("bob", storage), {});
	});

	it("defaults reasoning models to high, restores remembered level, clamps via levelRunAt, and leaves non-reasoning fallback intact", () => {
		const fullReasoning = makeModel("sonnet", "Claude Sonnet", true, THINKING_LEVELS);
		const limitedReasoning = makeModel("mini-reason", "Mini Reason", true, ["low", "medium"]);
		const sparseReasoning = makeModel("flash", "Flash", true, ["low", "high", "max"]);
		const nonReasoning = makeModel("haiku", "Claude Haiku", false, ["off"]);

		// Unseen reasoning model defaults to "high".
		assert.equal(DEFAULT_REMEMBERED_THINKING, "high");
		assert.equal(
			resolveThinkingForModel({
				provider: providerA,
				model: fullReasoning,
				providerLabel: "Anthropic",
				memory: {},
				fallback: "medium",
			}),
			"high",
		);

		// Unseen reasoning model that caps at "medium" clamps default "high" down to "medium".
		assert.equal(
			resolveThinkingForModel({
				provider: providerA,
				model: limitedReasoning,
				providerLabel: "Test",
				memory: {},
				fallback: "medium",
			}),
			"medium",
		);

		// Remembered level "medium" on sparse model ["low", "high", "max"] clamps to next higher ("high").
		assert.equal(
			resolveThinkingForModel({
				provider: providerA,
				model: sparseReasoning,
				providerLabel: "Test",
				memory: { "provider-a/flash": "medium" },
				fallback: "low",
			}),
			"high",
		);

		// Remembered level "xhigh" restored directly when supported.
		assert.equal(
			resolveThinkingForModel({
				provider: providerA,
				model: fullReasoning,
				providerLabel: "Anthropic",
				memory: { "provider-a/sonnet": "xhigh" },
				fallback: "low",
			}),
			"xhigh",
		);

		// Non-reasoning model preserves fallback unchanged.
		assert.equal(
			resolveThinkingForModel({
				provider: providerA,
				model: nonReasoning,
				providerLabel: "Anthropic",
				memory: { "provider-a/haiku": "xhigh" },
				fallback: "medium",
			}),
			"medium",
		);
	});
});
