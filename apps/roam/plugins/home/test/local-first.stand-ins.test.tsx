// Home local-first branding and Radius hiding on page stand-ins: clean AmazMe hero wordmark + tagline,
// and ProviderChoice omitting RadiusCard while preserving OpenRouter, common providers, and All model providers.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
	allow,
	constant,
	BACKGROUND_CONTEXT as context,
	defineFacet,
	type IdOf,
	type PiRoamPrincipal,
	type PluginFacet,
} from "@earendil-works/pi-roam/v1";
import { type AttemptId, CredentialSignIn } from "@earendil-works/pi-roam/v1/auth";
import type { RadiusAccount } from "@earendil-works/pi-roam/v1/radius";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { LocalFirstMode } from "@earendil-works/pi-roam/v1/web/things";
import { waitFor } from "@testing-library/dom";
import { Hero } from "../hero.tsx";
import { ProviderChoice } from "../provider-choice.tsx";

const pi = ids.workspace("pi");

const LOCAL_FIRST_ON: PluginFacet<PiRoamPrincipal> = {
	name: "x-local-first-on",
	facet: defineFacet((_host, self) => {
		self.contribute(LocalFirstMode, true);
	}),
};

describe("Home local-first branding and entry points", () => {
	let page: PageStandIns | undefined;

	afterEach(async () => {
		const opened = page;
		page = undefined;
		if (opened === undefined) return;
		try {
			assert.deepEqual(opened.errors, []);
		} finally {
			await opened.close(context);
		}
	});

	it("renders clean AmazMe typographic hero and calm local-first tagline when LocalFirstMode is active", async () => {
		page = await pageStandIns(
			{
				builtIns: ["things", "home"],
				facets: [LOCAL_FIRST_ON],
			},
			context,
		);
		page.render(<Hero />);
		const hero = await waitFor(() => {
			const found = document.querySelector<HTMLElement>('[data-home-hero][data-home-brand="amazme"]');
			assert.ok(found !== null, "AmazMe hero rendered");
			return found;
		});
		assert.equal(hero.querySelector("[data-wordmark]")?.textContent, "AmazMe");
		assert.ok(hero.querySelector("svg[data-wordmark]") === null, "no ROAM SVG wordmark");
		assert.equal(hero.querySelector("[data-tagline]")?.textContent, "Local-first personal AI coding workspace");
		assert.equal(
			hero.querySelector("h1")?.getAttribute("aria-label"),
			"AmazMe: Local-first personal AI coding workspace",
		);
	});

	it("hides RadiusCard in ProviderChoice while keeping non-Radius providers and All model providers", async () => {
		const radiusId = ids.thing("radius") as IdOf<typeof RadiusAccount>;
		page = await pageStandIns(
			{
				builtIns: ["things", "home", "auth", "radius", "preferences", "environments"],
				facets: [LOCAL_FIRST_ON],
				tree: { workspace: pi, kind: ids.kind("pi.things.pi"), name: "Global" },
				serve: [
					{
						serve: (host) =>
							host.serve(
								CredentialSignIn,
								() => ({
									flows: constant([]),
									attempt: constant(null),
									start: async () => "a1" as AttemptId,
									answer: async () => null,
									cancel: async () => null,
								}),
								{ admit: () => constant(allow({})) },
							),
					},
				],
			},
			context,
		);
		page.render(<ProviderChoice models={undefined} onSignedIn={() => {}} pi={pi} radius={radiusId} />);
		await waitFor(() => assert.ok(document.querySelector("[data-home-providers]") !== null));
		assert.ok(document.querySelector('[data-provider="radius"]') === null, "RadiusCard hidden");
		assert.ok(document.querySelector('[data-provider="openrouter"]') !== null, "OpenRouter card kept");
		assert.ok(
			document.querySelector("[data-home-providers]")?.textContent?.includes("All model providers"),
			"All model providers kept",
		);
	});
});
