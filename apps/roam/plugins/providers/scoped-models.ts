// Native scoped model picker favorites and per-model thinking level memory (`model-picker.tsx`).
// Persisted per person in `localStorage` with zero hardcoded provider UUIDs or fallback presets.

import { THINKING_LEVELS, type ThinkingLevel } from "@earendil-works/pi-roam/v1/harness";
import type { ModelId, ModelInfo, ProviderId } from "./contract.ts";
import type { ModelGroup } from "./model-list.ts";
import { levelRunAt, levelsShown } from "./thinking-levels.ts";

/** Per-person storage prefix for scoped model favorites and view preference. */
export const SCOPED_MODELS_STORAGE_PREFIX = "amazme.scoped-models.v1:";

/** Per-person storage prefix for per-model thinking level memory. */
export const MODEL_THINKING_STORAGE_PREFIX = "amazme.model-thinking.v2:";

/** Default remembered thinking level for reasoning models with no prior manual selection. */
export const DEFAULT_REMEMBERED_THINKING: ThinkingLevel = "high";

/** Same-window notification event when scoped favorites change. */
export const SCOPED_MODELS_CHANGE_EVENT = "amazme:scoped-models-changed";

/** Same-window notification event when per-model thinking memory changes. */
export const MODEL_THINKING_CHANGE_EVENT = "amazme:model-thinking-changed";

/** Same-window notification payload when scoped favorites change. */
export type ScopedModelsChangeDetail = {
	readonly personKey: string;
	readonly prefs: ScopedModelsPrefs;
};

/** Same-window notification payload when per-model thinking memory changes. */
export type ModelThinkingChangeDetail = {
	readonly personKey: string;
	readonly memory: Readonly<Record<string, ThinkingLevel>>;
};

/** Persisted scoped favorites preferences for one person. */
export type ScopedModelsPrefs = {
	readonly favorites: readonly string[];
	readonly preferFavorites: boolean;
};

/** Active view mode for the model picker list. */
export type ScopedViewMode = "search" | "edit" | "favorites" | "all";

/** Localized labels for the scoped model bar (EN + ZH-Hans + ZH-Hant). */
export type ScopedBarLabels = {
	readonly favorites: (count: number) => string;
	readonly all: (count: number) => string;
	readonly edit: string;
	readonly done: string;
};

const EMPTY_SCOPED_PREFS: ScopedModelsPrefs = {
	favorites: [],
	preferFavorites: true,
};

/** Stable storage identifier for one provider's model (`<provider>/<model>`). */
export function scopedModelKey(provider: ProviderId, model: ModelId): string {
	return `${provider}/${model}`;
}

/** Builds a per-person `localStorage` key. */
export function scopedStorageKey(prefix: string, personKey: string): string {
	return `${prefix}${personKey}`;
}

/** Whether `value` is a valid `ThinkingLevel`. */
export function isThinkingLevel(value: unknown): value is ThinkingLevel {
	return typeof value === "string" && (THINKING_LEVELS as readonly string[]).includes(value);
}

/** Returns `localStorage` when available, else `undefined`. */
function defaultStorage(): Storage | undefined {
	try {
		return typeof globalThis.localStorage === "undefined" ? undefined : globalThis.localStorage;
	} catch {
		return undefined;
	}
}

/** Reads per-person scoped favorites from `storage`, defaulting cleanly to an empty list. */
export function readScopedModelsPrefs(
	personKey: string,
	storage: Storage | undefined = defaultStorage(),
): ScopedModelsPrefs {
	if (storage === undefined) return EMPTY_SCOPED_PREFS;
	try {
		const raw = storage.getItem(scopedStorageKey(SCOPED_MODELS_STORAGE_PREFIX, personKey));
		if (raw === null) return EMPTY_SCOPED_PREFS;
		const parsed: unknown = JSON.parse(raw);
		if (parsed === null || typeof parsed !== "object") return EMPTY_SCOPED_PREFS;
		const record = parsed as Record<string, unknown>;
		const rawFavorites = Array.isArray(record.favorites) ? record.favorites : [];
		const seen = new Set<string>();
		const favorites: string[] = [];
		for (const item of rawFavorites) {
			if (typeof item === "string" && item.length > 0 && !seen.has(item)) {
				seen.add(item);
				favorites.push(item);
			}
		}
		const preferFavorites = record.preferFavorites !== false;
		return { favorites, preferFavorites };
	} catch {
		return EMPTY_SCOPED_PREFS;
	}
}

/** Persists per-person scoped favorites to `storage` and broadcasts the updated value in-window. */
export function writeScopedModelsPrefs(
	personKey: string,
	prefs: ScopedModelsPrefs,
	storage: Storage | undefined = defaultStorage(),
): void {
	if (storage !== undefined) {
		try {
			storage.setItem(
				scopedStorageKey(SCOPED_MODELS_STORAGE_PREFIX, personKey),
				JSON.stringify({ favorites: prefs.favorites, preferFavorites: prefs.preferFavorites }),
			);
		} catch {
			// Storage unavailable or full: keep in-memory state for this page.
		}
	}
	if (typeof window !== "undefined") {
		window.dispatchEvent(
			new CustomEvent<ScopedModelsChangeDetail>(SCOPED_MODELS_CHANGE_EVENT, { detail: { personKey, prefs } }),
		);
	}
}

/** Returns updated preferences with `modelKey` added or removed from favorites. */
export function toggleFavoriteModel(prefs: ScopedModelsPrefs, modelKey: string): ScopedModelsPrefs {
	const exists = prefs.favorites.includes(modelKey);
	const favorites = exists ? prefs.favorites.filter((item) => item !== modelKey) : [...prefs.favorites, modelKey];
	return { ...prefs, favorites };
}

/** Filters `groups` to models present in `favorites`, dropping groups with zero matches. */
export function filterScopedGroups(
	groups: readonly ModelGroup[],
	favorites: ReadonlySet<string>,
): readonly ModelGroup[] {
	const filtered: ModelGroup[] = [];
	for (const group of groups) {
		const models = group.models.filter((each) => favorites.has(scopedModelKey(group.provider, each.info.model)));
		if (models.length > 0) filtered.push({ ...group, models });
	}
	return filtered;
}

/** Counts how many currently offered models in `groups` are marked as favorites. */
export function countMatchingFavorites(groups: readonly ModelGroup[], favorites: ReadonlySet<string>): number {
	let count = 0;
	for (const group of groups) {
		for (const each of group.models) {
			if (favorites.has(scopedModelKey(group.provider, each.info.model))) count += 1;
		}
	}
	return count;
}

/**
 * Resolves the picker's active view mode:
 * - Typing a query always searches all available models.
 * - Edit mode shows all available models with star toggles.
 * - Otherwise defaults to Favorites when at least one offered model is favorited and `preferFavorites` is true;
 *   cleanly falls back to All when empty.
 */
export function resolveScopedViewMode({
	searching,
	editing,
	preferFavorites,
	matchingFavoritesCount,
}: {
	readonly searching: boolean;
	readonly editing: boolean;
	readonly preferFavorites: boolean;
	readonly matchingFavoritesCount: number;
}): ScopedViewMode {
	if (searching) return "search";
	if (editing) return "edit";
	if (preferFavorites && matchingFavoritesCount > 0) return "favorites";
	return "all";
}

/** Reads per-person model thinking level memory from `storage`. */
export function readModelThinkingMemory(
	personKey: string,
	storage: Storage | undefined = defaultStorage(),
): Readonly<Record<string, ThinkingLevel>> {
	if (storage === undefined) return {};
	try {
		const raw = storage.getItem(scopedStorageKey(MODEL_THINKING_STORAGE_PREFIX, personKey));
		if (raw === null) return {};
		const parsed: unknown = JSON.parse(raw);
		if (parsed === null || typeof parsed !== "object") return {};
		const memory: Record<string, ThinkingLevel> = {};
		for (const [modelId, level] of Object.entries(parsed as Record<string, unknown>)) {
			if (modelId.length > 0 && isThinkingLevel(level)) memory[modelId] = level;
		}
		return memory;
	} catch {
		return {};
	}
}

/** Persists `level` as the last manually selected thinking level for `model` and broadcasts the updated map in-window. */
export function writeModelThinkingLevel(
	personKey: string,
	provider: ProviderId,
	model: ModelId,
	level: ThinkingLevel,
	storage: Storage | undefined = defaultStorage(),
	current?: Readonly<Record<string, ThinkingLevel>>,
): Readonly<Record<string, ThinkingLevel>> {
	const next = {
		...(current ?? readModelThinkingMemory(personKey, storage)),
		[scopedModelKey(provider, model)]: level,
	};
	if (storage !== undefined) {
		try {
			storage.setItem(scopedStorageKey(MODEL_THINKING_STORAGE_PREFIX, personKey), JSON.stringify(next));
		} catch {
			// Storage unavailable or full: ignore persistence failure.
		}
	}
	if (typeof window !== "undefined") {
		window.dispatchEvent(
			new CustomEvent<ModelThinkingChangeDetail>(MODEL_THINKING_CHANGE_EVENT, {
				detail: { personKey, memory: next },
			}),
		);
	}
	return next;
}

/**
 * Computes the thinking level to apply when switching to `model`:
 * - For reasoning models (`levelsShown` is true), resolves `memory[scopedModelKey(provider, model.model)] ?? "high"` and clamps via `levelRunAt`.
 * - For non-reasoning models, preserves `fallback` unchanged.
 */
export function resolveThinkingForModel({
	provider,
	model,
	providerLabel,
	memory,
	fallback,
}: {
	readonly provider: ProviderId;
	readonly model: ModelInfo;
	readonly providerLabel: string;
	readonly memory: Readonly<Record<string, ThinkingLevel>>;
	readonly fallback: ThinkingLevel;
}): ThinkingLevel {
	const offered = { providerLabel, model };
	if (!levelsShown(offered)) return fallback;
	const remembered = memory[scopedModelKey(provider, model.model)] ?? DEFAULT_REMEMBERED_THINKING;
	return levelRunAt(remembered, offered);
}

/** Returns localized bar labels matching the active Pi Roam locale (EN / ZH-Hans / ZH-Hant). */
export function scopedBarLabels(locale: string | undefined): ScopedBarLabels {
	const lang = (locale ?? (typeof document !== "undefined" ? document.documentElement.lang : "")).toLowerCase();
	if (lang.startsWith("zh")) {
		const traditional = lang.includes("hant") || lang.includes("tw") || lang.includes("hk");
		return traditional
			? {
					favorites: (count) => `常用 ${count}`,
					all: (count) => `全部 ${count}`,
					edit: "編輯",
					done: "完成",
				}
			: {
					favorites: (count) => `常用 ${count}`,
					all: (count) => `全部 ${count}`,
					edit: "编辑",
					done: "完成",
				};
	}
	return {
		favorites: (count) => `Favorites ${count}`,
		all: (count) => `All ${count}`,
		edit: "Edit",
		done: "Done",
	};
}
