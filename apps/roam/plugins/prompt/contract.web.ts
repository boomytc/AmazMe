// Slash menu entries supplied by plugins, indexed by command name.

import type { TableItem } from "@earendil-works/pi-roam/v1";
import { promptPlugin } from "./plugin.ts";
export type NativeSkill = {
	name: string;
	icon: import("react").ComponentType;
	hint(locale: string | undefined): string;
};
export type SkillsByName = ReadonlyMap<string, TableItem<NativeSkill>>;
export const SkillPages = promptPlugin.registry<readonly NativeSkill[], SkillsByName>("native-web", { version: 1 });
