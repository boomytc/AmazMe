// The composer offers skills as slash commands. Keep the mention type for old chips and the worker's skill expansion.
import type { FacetSelf } from "@earendil-works/pi-roam/v1";
import { rankLabel } from "@earendil-works/pi-roam/v1/mentions";
import { CodeIcon, useHeld, useMessages, useRegistry } from "@earendil-works/pi-roam/v1/web";
import { mentionType } from "@earendil-works/pi-roam/v1/web/mentions";
import { composerPart, type TextItem, type TextSourceProps } from "@earendil-works/pi-roam/v1/web/transcript";
import { useCallback, useMemo } from "react";
import { type ListedProps, LocatedSource, useListed, useReportListed, useSwitchesInEffect } from "./composer-place.tsx";
import { SkillsKind } from "./contract.ts";
import { SkillPages, type SkillsByName } from "./contract.web.ts";
import { ITEMS_MAX, matchingSkills, offeredSkills, skillCommands } from "./found-search.ts";
import { messages } from "./messages.ts";
import type { Switches } from "./offered.ts";
import { promptPlugin } from "./plugin.ts";
import { SkillMention } from "./skill-mention.ts";
import { type FoundSkills, SkillsList } from "./skills-list.ts";
import { useTemplates } from "./template-completion.tsx";

export function skillMentionPage(self: FacetSelf): void {
	mentionType(self, SkillMention, {
		title: messages.message("skillsTitle"),
		icon: CodeIcon,
		subjectIcon: SkillIcon,
		describe: () => messages.message("skillMention"),
	});
	composerPart(self, {
		slot: "suggestions",
		part: promptPlugin.id("skill-commands"),
		trigger: { character: "/", position: "start" },
		inline: true,
		completes: { kind: "text", title: messages.message("skillsTitle"), source: SkillSource },
	});
}

function SkillIcon({ subject }: { subject: { builtin?: string } }) {
	const skills = useRegistry(SkillPages);
	const Icon = (subject.builtin && skills?.get(subject.builtin)?.value.icon) || CodeIcon;
	return <Icon />;
}
function SkillSource(props: TextSourceProps) {
	const { locale } = useMessages(messages);
	const { report } = props;
	const pages = useRegistry(SkillPages);
	const includeNative = useCallback<TextSourceProps["report"]>(
		(result) => {
			report({ ...result, items: withNative(result.items, result.query, locale, pages) });
		},
		[report, locale, pages],
	);
	return <LocatedSource {...props} report={includeNative} Listed={ListedSkills} />;
}

function ListedSkills(props: ListedProps<TextItem>) {
	const { scope, at } = props;
	const pages = useRegistry(SkillPages);
	const { t } = useMessages(messages);
	const hold = useHeld(SkillsList, { workspace: scope.workspace, machine: at.machine, folder: at.folder }, LOOKED);
	const looked = hold.kind === "ready" ? hold.held.data.looked : undefined;
	const switches = useSwitchesInEffect(scope.workspace, SkillsKind);
	const skills = useListed(hold, looked, switches, offeredOf, t("skillsFailed"));
	const templates = useTemplates(scope.workspace, at);
	const commands = useMemo(() => {
		if (skills.kind !== "ready") return skills;
		if (templates.kind === "waiting") return templates;
		return {
			kind: "ready" as const,
			entries: skillCommands(skills.entries, templates.kind === "ready" ? templates.entries : [], pages),
		};
	}, [skills, templates, pages]);
	useReportListed(props, commands, matchingSkills);
	return null;
}

/** The skills of a find that `switches` offer. */
const offeredOf = ({ skills }: FoundSkills, switches: Switches) => offeredSkills(skills, switches);

/** What the source reads of the list: its look. */
const LOOKED = ["looked"] as const;

function withNative(
	items: readonly TextItem[],
	query: string,
	locale: string | undefined,
	pages: SkillsByName | undefined,
): readonly TextItem[] {
	if (!pages?.size) return items;
	const native: TextItem[] = [];
	for (const {
		value: { name, icon, hint },
	} of pages.values()) {
		const score = rankLabel(query, name);
		if (score <= 0) continue;
		native.push({
			label: name,
			icon,
			key: name,
			insert: `/${name} `,
			score,
			hint: hint(locale),
			chip: { prefix: "/", type: SkillMention.name, subject: { name, builtin: name } },
		});
	}
	return [...native, ...items].sort((a, b) => b.score - a.score).slice(0, ITEMS_MAX);
}
