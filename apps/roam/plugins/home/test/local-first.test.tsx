// Personal mode uses the AmazMe brand, and keeps local provider choices without a Radius card.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { IdOf } from "@earendil-works/pi-roam/v1";
import type { RadiusAccount } from "@earendil-works/pi-roam/v1/radius";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import { componentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { waitFor } from "@testing-library/dom";
import { localMode } from "../../../test/local-mode.ts";
import { Hero } from "../hero.tsx";
import { ProviderChoice } from "../provider-choice.tsx";

describe("Home local-first branding and entry points", () => {
	it("renders clean AmazMe typographic hero and calm local-first tagline when LocalFirstMode is active", async () => {
		const page = await componentPage({
			as: "owner",
			builtIns: ["things", "home", "auth"],
			facets: [localMode(true)],
		});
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
		const page = await componentPage({
			as: "owner",
			builtIns: ["things", "home", "auth"],
			facets: [localMode(true)],
		});
		page.render(<ProviderChoice models={undefined} onSignedIn={() => {}} pi={page.pi} radius={radiusId} />);
		await waitFor(() => assert.ok(document.querySelector("[data-home-providers]") !== null));
		assert.ok(document.querySelector('[data-provider="radius"]') === null, "RadiusCard hidden");
		assert.ok(document.querySelector('[data-provider="openrouter"]') !== null, "OpenRouter card kept");
		assert.ok(
			document.querySelector("[data-home-providers]")?.textContent?.includes("All model providers"),
			"All model providers kept",
		);
	});
});
