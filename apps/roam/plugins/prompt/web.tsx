// The prompt plugin's web facet: its kinds' page entries and Settings parts, the skill and template `/` completions.

import { collectedByKey, defineFacet, Translations } from "@earendil-works/pi-roam/v1";
import {
	BuildIcon,
	ChatBubbleIcon,
	DescriptionIcon,
	DraftIcon,
	EditSquareIcon,
	thingPage,
} from "@earendil-works/pi-roam/v1/web";
import { AgentsFilesMake, AgentsFilesSettings, FILE_SWITCHES } from "./agents-files-form.tsx";
import { AgentsFilesKind, InstructionsKind, SkillsKind, TemplatesKind } from "./contract.ts";
import { type NativeSkill, SkillPages } from "./contract.web.ts";
import { InstructionsMake } from "./instructions-make.tsx";
import { InstructionsSettings } from "./instructions-settings.tsx";
import { messages } from "./messages.ts";
import { skillMentionPage } from "./skill-mention-web.tsx";
import { SkillsMake, SkillsSettings } from "./skills-form.tsx";
import { SWITCHES } from "./switches-form.tsx";
import { templateCompletion } from "./template-completion.tsx";
import { TemplatesMake, TemplatesSettings } from "./templates-form.tsx";

export default defineFacet((host, self) => {
	host.serve(SkillPages, {
		compose: (table, { report }) => collectedByKey<NativeSkill>(table, (skill) => skill.name, report),
	});
	self.contribute(SkillPages, [
		{
			name: "grill-me",
			icon: ChatBubbleIcon,
			hint: (locale) =>
				locale?.startsWith("zh")
					? "逐题澄清需求与设计取舍，每题提供建议"
					: "Explore design decisions one question at a time, with a recommendation",
		},
	]);
	thingPage(self, InstructionsKind, {
		title: messages.message("kindTitle"),
		icon: EditSquareIcon,
		views: [],
		configuration: true,
		make: { component: InstructionsMake },
		settings: { component: InstructionsSettings },
	});
	thingPage(self, AgentsFilesKind, {
		title: messages.message("agentsFilesTitle"),
		icon: DescriptionIcon,
		views: [],
		configuration: true,
		make: { component: AgentsFilesMake },
		settings: { component: AgentsFilesSettings, read: FILE_SWITCHES },
		hiddenLine: messages.message("agentsFilesHidden"),
	});
	thingPage(self, SkillsKind, {
		title: messages.message("skillsTitle"),
		icon: BuildIcon,
		views: [],
		configuration: true,
		make: { component: SkillsMake },
		settings: { component: SkillsSettings, read: SWITCHES },
		hiddenLine: messages.message("skillsHidden"),
	});
	thingPage(self, TemplatesKind, {
		title: messages.message("templatesTitle"),
		icon: DraftIcon,
		views: [],
		configuration: true,
		make: { component: TemplatesMake },
		settings: { component: TemplatesSettings, read: SWITCHES },
		hiddenLine: messages.message("templatesHidden"),
	});
	skillMentionPage(self);
	templateCompletion(self);
	self.contribute(Translations, messages.translations);
});
