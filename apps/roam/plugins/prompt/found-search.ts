// How the prompt plugin's composer completions rank found skills and prompt templates for `/`.
// A description matches by a word, a prefix or a part of it, never by letters merely in order: a long description has
// most letters in some order. What is offered is worked out once per list and switches, the matching per query.

import { rankLabel } from "@earendil-works/pi-roam/v1/mentions";
import type { TextItem } from "@earendil-works/pi-roam/v1/web/transcript";
import { offered, type Switches } from "./offered.ts";
import { isMentionable, SkillMention } from "./skill-mention.ts";
import type { Skill } from "./skills-list.ts";
import { unpickable } from "./template-file.ts";
import type { Template } from "./templates-list.ts";

/** The skills of `skills` that `switches` offer and a mention can name (`isMentionable`), in the order found. */
export function offeredSkills<S extends Skill>(skills: readonly S[], switches: Switches): readonly S[] {
	return offered(skills, switches).offered.filter(({ name }) => isMentionable(name));
}

type SkillCommand = Offered & { readonly skill: Skill };

/** Keep existing commands intact. Disambiguate even a template literally named "skill:review". */
export function skillCommands(
	skills: readonly Skill[],
	templates: readonly Template[],
	builtins?: ReadonlyMap<string, unknown>,
): readonly SkillCommand[] {
	const taken = new Set([...templates.map(({ name }) => name), ...(builtins?.keys() ?? [])]);
	return skills.map((skill) => {
		const { name } = skill;
		let command = name;
		if (unpickable(name) !== undefined || name.startsWith("skill:") || taken.has(name)) {
			command = `skill:${encodeURIComponent(name)}`;
			while (taken.has(command)) command = `skill:${command}`;
		}
		taken.add(command);
		return { name: command, description: skill.description, skill };
	});
}

/** Pick the resolved skill, keeping its command as the label for copy, undo and edit. */
export function matchingSkills(skills: readonly SkillCommand[], query: string): readonly TextItem[] {
	return matching(skills, query, ({ name, description, skill }, score) => ({
		chip: { type: SkillMention.name, subject: { name: skill.name }, prefix: "/" as const },
		key: name,
		label: name,
		score,
		insert: `/${name} `,
		hint: description,
	}));
}

/** The prompt templates of `templates` that `switches` offer and a person can pick (`unpickable`), in the order found. */
export function offeredTemplates<T extends Template>(templates: readonly T[], switches: Switches): readonly T[] {
	return offered(templates, switches).offered.filter(({ name }) => unpickable(name) === undefined);
}

/**
 * The prompt templates of `templates` (offered, `offeredTemplates`) matching `query` as `matchingSkills` does; a pick
 * inserts `/<name> `, the space given: the composer adds none at the end of the text.
 */
export function matchingTemplates(templates: readonly Template[], query: string): readonly TextItem[] {
	return matching(templates, query, ({ name, description, argumentHint }, score) => ({
		key: name,
		label: name,
		score,
		insert: `/${name} `,
		hint: argumentHint === undefined ? description : `${argumentHint} · ${description}`,
	}));
}

/** What an offered skill and an offered template both have: a name and a description. */
type Offered = { readonly name: string; readonly description: string };

/** The lowest score a description's match counts with: a part of it, a word or a prefix; not letters in order. */
const DESCRIPTION_MIN = 50;

/** How many items a source reports at most: the mentions plugin's bound per source. */
export const ITEMS_MAX = 20;

/**
 * The offered `entries` that match `query` (see the file's head), each made an item by `item`: by score, best first,
 * those of one score in the order found (the sort is stable; a bare query scores every one alike).
 */
function matching<T extends Offered, I extends { readonly score: number }>(
	entries: readonly T[],
	query: string,
	item: (entry: T, score: number) => I,
): readonly I[] {
	const items: I[] = [];
	for (const entry of entries) {
		const byDescription = rankLabel(query, entry.description);
		const score = Math.max(rankLabel(query, entry.name), byDescription >= DESCRIPTION_MIN ? byDescription : 0);
		if (score > 0) items.push(item(entry, score));
	}
	return items.sort((a, b) => b.score - a.score).slice(0, ITEMS_MAX);
}
