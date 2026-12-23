// One slash completion, a compact live control and the native session side tab.
import { defineFacet, Translations } from "@earendil-works/pi-roam/v1";
import { SkillPages } from "@earendil-works/pi-roam/v1/web/prompt";
import { entryRenderer, SessionParts, sidePart, toolCard } from "@earendil-works/pi-roam/v1/web/transcript";
import { GoalNotice } from "./contract.ts";
import { GoalPane } from "./contract.web.ts";
import { messages } from "./labels.ts";
import { GoalBar, GoalIcon, Notice, Panel } from "./panel.tsx";
import { goalPlugin, TOOL } from "./plugin.ts";

export default defineFacet((_host, self) => {
	self.contribute(SkillPages, [
		{
			name: "goal",
			icon: GoalIcon,
			hint: (locale) =>
				locale?.startsWith("zh")
					? "设定目标，持续执行并逐项验收"
					: "Pursue an objective and verify each requirement",
		},
	]);
	self.contribute(SessionParts, [
		{ slot: "composer", part: goalPlugin.id("progress"), component: GoalBar },
		sidePart({ token: GoalPane, title: messages.message("goalTitle"), icon: GoalIcon, component: Panel }),
	]);
	entryRenderer(self, GoalNotice, Notice);
	toolCard(self, TOOL, {
		describe: () => ({ kind: "agent", verb: messages.message("updated") }),
		running: () => ({ kind: "agent", verb: messages.message("updating") }),
		summary: (count) => ({ message: messages.message("updates", count), count }),
		input: () => null,
	});
	self.contribute(Translations, messages.translations);
});
