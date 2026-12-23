// The composer offers skills as slash commands. Keep the mention type for old chips and the worker's skill expansion.
import type { FacetSelf } from "@earendil-works/pi-roam/v1";
import { CodeIcon, useHeld, useMessages } from "@earendil-works/pi-roam/v1/web";
import { mentionType } from "@earendil-works/pi-roam/v1/web/mentions";
import { composerPart, type TextItem, type TextSourceProps } from "@earendil-works/pi-roam/v1/web/transcript";
import { useMemo } from "react";
import { type ListedProps, LocatedSource, useListed, useReportListed, useSwitchesInEffect } from "./composer-place.tsx";
import { SkillsKind } from "./contract.ts";
import { matchingSkills, offeredSkills, skillCommands } from "./found-search.ts";
import { messages } from "./messages.ts";
import { promptPlugin } from "./plugin.ts";
import { SkillMention } from "./skill-mention.ts";
import { SkillsList } from "./skills-list.ts";
import { useTemplates } from "./template-completion.tsx";

export function skillMentionPage(self: FacetSelf): void {
	mentionType(self, SkillMention, {
		title: messages.message("skillsTitle"),
		icon: CodeIcon,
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

function SkillSource(props: TextSourceProps) {
	return <LocatedSource {...props} Listed={ListedSkills} />;
}

function ListedSkills(props: ListedProps<TextItem>) {
	const { scope, at } = props;
	const { t } = useMessages(messages);
	const hold = useHeld(SkillsList, { workspace: scope.workspace, machine: at.machine, folder: at.folder }, SKILLS);
	const data = hold.kind === "ready" ? hold.held.data : undefined;
	const switches = useSwitchesInEffect(scope.workspace, SkillsKind);
	const skills = useListed(hold, data?.status, data?.skills.rows, switches, offeredSkills, t("skillsFailed"));
	const templates = useTemplates(scope.workspace, at);
	const commands = useMemo(() => {
		if (skills.kind !== "ready") return skills;
		if (templates.kind === "waiting") return templates;
		return {
			kind: "ready" as const,
			entries: skillCommands(skills.entries, templates.kind === "ready" ? templates.entries : []),
		};
	}, [skills, templates]);
	useReportListed(props, commands, matchingSkills);
	return null;
}

const SKILLS = ["status", "skills"] as const;
