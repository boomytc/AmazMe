// Keep the existing per-person storage format. Page slots notify every picker synchronously and
// hold unsaved values across remounts when storage is full or unavailable.
import type { ThinkingLevel } from "@earendil-works/pi-roam/v1/harness";
import { type PageSlot, type SlotValue, useMe, usePageSlot } from "@earendil-works/pi-roam/v1/web";
import { useCallback, useEffect, useMemo } from "react";
import type { ModelId, ProviderId } from "./contract.ts";
import {
	MODEL_THINKING_STORAGE_PREFIX,
	readModelThinkingMemory,
	readScopedModelsPrefs,
	SCOPED_MODELS_STORAGE_PREFIX,
	type ScopedModelsPrefs,
	scopedModelKey,
	scopedStorageKey,
	writeModelThinkingMemory,
	writeScopedModelsPrefs,
} from "./scoped-models.ts";
import { providersWeb } from "./web-plugin.ts";

type Local<T> = { readonly unsaved?: T };
type Memory = Readonly<Record<string, ThinkingLevel>>;
const Favorites = providersWeb.pageSlot<Local<ScopedModelsPrefs>>("favorite-models", { initial: {} });
const Thinking = providersWeb.pageSlot<Local<Memory>>("model-thinking", { initial: {} });

function usePreference<T extends SlotValue>(
	slot: PageSlot<Local<T>>,
	person: string,
	prefix: string,
	read: (person: string) => T,
	write: (person: string, value: T) => boolean,
) {
	const [local, setLocal] = usePageSlot(slot, person);
	const current = useMemo(() => local.unsaved ?? read(person), [local, person, read]);
	useEffect(() => {
		const key = scopedStorageKey(prefix, person);
		const changed = (event: StorageEvent) => {
			if (event.key === null || event.key === key) setLocal({});
		};
		window.addEventListener("storage", changed);
		return () => window.removeEventListener("storage", changed);
	}, [person, prefix, setLocal]);
	const update = useCallback(
		(change: (before: T) => T) => {
			setLocal((before) => {
				const next = change(before.unsaved ?? read(person));
				return write(person, next) ? {} : { unsaved: next };
			});
		},
		[person, setLocal, read, write],
	);
	return [current, update] as const;
}

export type ScopedPrefsState = {
	readonly prefs: ScopedModelsPrefs;
	readonly updatePrefs: (updater: (before: ScopedModelsPrefs) => ScopedModelsPrefs) => void;
};

export function useModelPreferences() {
	const me = useMe();
	const person = me?.kind === "person" ? me.person : "anonymous";
	const [prefs, updatePrefs] = usePreference(
		Favorites,
		person,
		SCOPED_MODELS_STORAGE_PREFIX,
		readScopedModelsPrefs,
		writeScopedModelsPrefs,
	);
	const [memory, updateMemory] = usePreference(
		Thinking,
		person,
		MODEL_THINKING_STORAGE_PREFIX,
		readModelThinkingMemory,
		writeModelThinkingMemory,
	);
	const setLevel = useCallback(
		(provider: ProviderId, model: ModelId, level: ThinkingLevel) => {
			updateMemory((before) => ({ ...before, [scopedModelKey(provider, model)]: level }));
		},
		[updateMemory],
	);
	return { scopedPrefs: { prefs, updatePrefs }, thinking: { memory, setLevel } };
}
