// The harness plugin on a session's worker (target §6, §19).

import { collectedByKey, contribute, defineFacet } from "@earendil-works/pi-roam/v1";
import { WorkerRuntime } from "@earendil-works/pi-roam/v1/worker";
import { PLACES_NAMESPACE, placesTools, serveAgentTools, WORKSPACE_TOOLS } from "./agent-tools.ts";
import { codemodePart, codemodeTools } from "./codemode-tools.ts";
import { onlyContribution, pluginsByName, runSettings } from "./compose.ts";
import {
	HarnessPlugins,
	HarnessSettings,
	HeldThings,
	type PersonCommand,
	PersonCommands,
	RunDependencies,
	type RunDependency,
	SessionHarness,
	SessionSettings,
} from "./contract.worker.ts";
import { PERSONAL_PLACES, PLACES_SWITCHES, PlacesToolsKind } from "./places-kind.ts";
import { harnessPlugin } from "./plugin.ts";
import { harnessRuntime } from "./runtime.ts";
import { serveShownThings } from "./shown-things.ts";
import { serveThingParts } from "./thing-parts.ts";
import { switchedTools, switchesTools } from "./tool-switches-worker.ts";

export default defineFacet((host, self) => {
	host.serve(RunDependencies, {
		compose: (table, { report }) => collectedByKey<RunDependency>(table, (x) => x.name, report),
	});
	host.serve(PersonCommands, {
		compose: (table, { report }) => collectedByKey<PersonCommand>(table, (x) => x.name, report),
	});
	host.serve(HarnessPlugins, { compose: pluginsByName });
	host.serve(HarnessSettings, { compose: runSettings });
	host.serve(HeldThings, { compose: onlyContribution });
	host.serve(SessionSettings, { compose: onlyContribution });
	// The harness object is the one contributor.
	host.serve(SessionHarness, { compose: (table) => table[0]?.value });
	contribute(host, harnessPlugin.id("runtime"), harnessRuntime);
	serveThingParts(host);
	serveAgentTools(host);
	// The places and things tools read the session (`WorkerRuntime`): a facet's setup only contributes, so they come
	// from a host-lifetime object of their own.
	contribute(host, harnessPlugin.id("places"), (self) => {
		const { session, personal } = self.registry(WorkerRuntime).value;
		const namespace = personal
			? {
					name: WORKSPACE_TOOLS,
					description:
						"Find and organize local workspaces and their contents. Ask the user questions or request approval.",
					instructions:
						"Use workspaces for workspace IDs and things for item IDs. Omit workspace to use this session.",
				}
			: PLACES_NAMESPACE;
		switchedTools(self, PlacesToolsKind, placesTools(session, personal), namespace);
		switchesTools(self, PlacesToolsKind, {
			description: `Places and things tools: which tools of \`${WORKSPACE_TOOLS}\` the agents at and below their place get.`,
			names: personal ? PERSONAL_PLACES : PLACES_SWITCHES,
			seed: "Places and things",
		});
	});
	serveShownThings(host);
	codemodePart(self);
	codemodeTools(self);
});
