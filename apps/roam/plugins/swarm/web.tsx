// Swarm command, session pane and transcript links.

import { defineFacet, Translations } from "@earendil-works/pi-roam/v1";
import { Components, componentOf } from "@earendil-works/pi-roam/v1/web";
import { SkillPages } from "@earendil-works/pi-roam/v1/web/prompt";
import { AgentRoster } from "@earendil-works/pi-roam/v1/web/subagents";
import { entryRenderer, SessionParts, sidePart } from "@earendil-works/pi-roam/v1/web/transcript";
import { Bee } from "./bee.tsx";
import { SwarmPane } from "./contract.web.ts";
import { messages } from "./labels.ts";
import { SwarmLink, SwarmResult } from "./swarm.ts";
import { Puzzle, SwarmEntry, SwarmPaneView, SwarmRoster } from "./swarm-pane.tsx";
export default defineFacet((_host, self) => {
	self.contribute(SkillPages, [
		{
			name: "swarm",
			icon: Bee,
			hint: (locale) =>
				locale?.startsWith("zh")
					? "多智能体并行协作 · 会消耗更多模型额度"
					: "Parallel agents and a shared board · Uses more model quota",
		},
	]);
	self.contribute(Components, [componentOf(AgentRoster, SwarmRoster)]);
	self.contribute(SessionParts, [
		sidePart({
			token: SwarmPane,
			teamRun: { command: "swarm", value: (id) => id },
			title: messages.message("swarmTitle"),
			icon: Puzzle,
			route: {
				parse(segments) {
					if (!segments.length) return { value: undefined, inner: [] };
					const id = Number(segments[0]);
					return Number.isSafeInteger(id) && id > 0 && String(id) === segments[0]
						? { value: id, inner: segments.slice(1) }
						: undefined;
				},
				format: (id) => (id === undefined ? [] : [String(id)]),
			},
			component: SwarmPaneView,
		}),
	]);
	entryRenderer(self, SwarmLink, SwarmEntry, {
		summarizes: SwarmResult,
		placement: ({ id, pending }) => ({ key: String(id), pending: pending === true }),
	});
	self.contribute(Translations, messages.translations);
});
