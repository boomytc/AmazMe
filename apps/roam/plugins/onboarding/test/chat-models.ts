// Shared provider and chat catalog fixtures for the onboarding page tests.

import { ModelProvider } from "@earendil-works/pi-roam/v1/providers";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import type { StandInThing } from "@earendil-works/pi-roam/v1/testing/page";
import { sessionModelsStandIn } from "../../../test/session-models-stand-in.ts";

export const PROVIDER = ids.thing("openrouter", ModelProvider);

export const CONNECTED_PROVIDER: StandInThing = {
	thing: PROVIDER,
	kind: ids.kind("pi.providers.openrouter"),
	name: "OpenRouter",
	ticks: ["read", "edit"],
	implements: ModelProvider.name,
};

export function models(connected: boolean, names: string[] = ["claude", "haiku"]) {
	if (!connected) return sessionModelsStandIn([]);
	return sessionModelsStandIn([
		{
			provider: PROVIDER,
			name: CONNECTED_PROVIDER.name,
			providerName: CONNECTED_PROVIDER.name,
			models: names.map((name) => ({
				model: ids.model(name),
				name,
				reasoning: true,
				thinkingLevels: ["low", "medium"],
				contextWindow: 1000,
				cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
			})),
		},
	]);
}
