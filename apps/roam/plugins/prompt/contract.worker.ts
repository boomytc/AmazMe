// Instructions for plugin commands, resolved on the worker at send time.

import type { TableItem } from "@earendil-works/pi-roam/v1";
import { promptPlugin } from "./plugin.ts";
export type NativeSkill = { name: string; instructions: string };
export type SkillsByName = ReadonlyMap<string, TableItem<NativeSkill>>;
export const SkillPrompts = promptPlugin.registry<readonly NativeSkill[], SkillsByName>("native-worker", {
	version: 1,
});
