// Resolve the first recognized command once per send. Templates replace the message. Skills keep the command as typed
// and attach the file through the existing skill expander. Unknown commands pass through unchanged.

import {
	type Ctx,
	isChordError,
	type NativeWatchable,
	type PiRoamPrincipal,
	type Reference,
	until,
} from "@earendil-works/pi-roam/v1";
import type { Holding } from "@earendil-works/pi-roam/v1/worker/harness";
import {
	type ExpandAt,
	type Said,
	type SlashRewrite,
	slashWords,
	type ToolsAt,
} from "@earendil-works/pi-roam/v1/worker/mentions";
import { SkillsKind, TemplatesKind } from "./contract.ts";
import type { SkillsByName } from "./contract.worker.ts";
import { offeredSkills, offeredTemplates, skillCommands } from "./found-search.ts";
import { heldSwitches } from "./held-switches.ts";
import { SkillMention } from "./skill-mention.ts";
import type { SkillsHeld } from "./skills-held.ts";
import { fillTemplate } from "./template-args.ts";
import { templateFile } from "./template-file.ts";
import { type Template, TemplatesList } from "./templates-list.ts";

/** Resolve commands against the switches and files available to the agents, never a client-supplied path. */
export function commandRewrite(
	held: NativeWatchable<Holding | undefined | null>,
	skills: SkillsHeld,
	builtins: NativeWatchable<SkillsByName>,
): SlashRewrite {
	return async (said, at, ctx) => {
		if (!said.text.includes("/")) return undefined;
		const words = slashWords(said);
		let word = words.next();
		if (word.done) return undefined;
		// A plugin command has no filesystem dependency, including when a session's machine is offline.
		const tools = builtins.value?.has(word.value.name) ? undefined : await at.tools(ctx);
		const templates = tools ? await templatesAt(held, at, tools, ctx) : [];
		const byName = new Map(templates.map((template) => [template.name, template]));
		let commands: Map<string, string> | undefined;
		for (; !word.done; word = words.next()) {
			const { name, at: start, end, index } = word.value;
			const builtin = builtins.value?.has(name);
			const template = builtin ? undefined : byName.get(name);
			if (template !== undefined && tools) {
				const text = await tools.env.readTextFile(template.path, ctx);
				if (!text.ok) return undefined;
				const args = said.text.slice(end).trimStart();
				return filled(templateFile(text.value).body, args, said, start, index);
			}
			if (commands === undefined && tools && !builtin) {
				const switches = heldSwitches(held, SkillsKind);
				const rows = switches === undefined ? undefined : await skills.at(tools.location, ctx);
				const available = switches && rows ? offeredSkills(rows, switches) : [];
				commands = new Map(
					skillCommands(available, templates, builtins.value).map(({ name, skill }) => [name, skill.name]),
				);
			}
			const skill = commands?.get(name);
			if (skill === undefined && !builtin) continue;
			// Preserve the message and chip offsets. Only the model receives the expanded file.
			const mentions = [...said.mentions];
			mentions.splice(index, 0, {
				type: SkillMention.name,
				subject: skill === undefined ? { name, builtin: name } : { name: skill },
				label: name,
				at: start,
				end,
			});
			return { text: said.text, mentions };
		}
		return undefined;
	};
}

async function templatesAt(
	held: NativeWatchable<Holding | undefined | null>,
	at: ExpandAt,
	tools: ToolsAt,
	ctx: Ctx<PiRoamPrincipal>,
): Promise<readonly Template[]> {
	const switches = heldSwitches(held, TemplatesKind);
	if (switches === undefined) return [];
	const { machine, folder } = tools.location;
	const workspace = at.objects.here.info.value.workspace;
	let list: Reference<typeof TemplatesList>;
	try {
		list = await ctx.get(TemplatesList, { workspace, machine, folder });
	} catch (error) {
		// No Work on the machine: no templates there for the agents.
		if (isChordError(error, "forbidden")) return [];
		throw error;
	}
	const status = await until(list.status, (value) => value !== "reading", ctx);
	if (status !== "found") return [];
	// A snapshot of the list, inside this call: a watch follows it until the value comes.
	const templates = await until(list.templates, () => true, ctx);
	return offeredTemplates(templates.rows, switches);
}

/** Keep the prefix and its chips as-is. Only the template arguments are rearranged. */
function filled(body: string, args: string, said: Said, start: number, index: number): Said {
	const argsAt = said.text.length - args.length;
	const mentions = said.mentions.slice(index);
	const fill = fillTemplate(
		body,
		args,
		mentions.map(({ at, end }) => ({ at: at - argsAt, end: end - argsAt })),
	);
	const moved = mentions.map((mention, index) => {
		const at = start + fill.spans[index]!;
		return { ...mention, at, end: at + mention.end - mention.at };
	});
	return {
		text: said.text.slice(0, start) + fill.text,
		mentions: [...said.mentions.slice(0, index), ...moved.sort((a, b) => a.at - b.at)],
	};
}
