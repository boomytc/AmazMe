// Ports local-first mode on page stand-ins: ForwardProblem renders a calm local-only message with no Radius
// setup link or RemoteAccessOffer, and OpenSheet hides the public-URL checkbox.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
	BACKGROUND_CONTEXT as context,
	defineFacet,
	type PiRoamPrincipal,
	type PluginFacet,
} from "@earendil-works/pi-roam/v1";
import { messages as radius } from "@earendil-works/pi-roam/v1/radius";
import { DESKTOP } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { LocalFirstMode } from "@earendil-works/pi-roam/v1/web/things";
import { waitFor } from "@testing-library/dom";
import { ForwardProblem } from "../problem.tsx";

const LOCAL_FIRST_ON: PluginFacet<PiRoamPrincipal> = {
	name: "x-local-first-on",
	facet: defineFacet((_host, self) => {
		self.contribute(LocalFirstMode, true);
	}),
};

describe("Ports local-first mode", () => {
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

	it("replaces Radius remote-access offers with a calm local-only note in ForwardProblem", async () => {
		page = await pageStandIns(
			{
				viewport: DESKTOP,
				builtIns: ["things"],
				facets: [LOCAL_FIRST_ON],
			},
			context,
		);
		page.render(<ForwardProblem link problem={{ message: radius.message("forwardsRemoteOff"), details: "" }} />);
		const note = await waitFor(() => {
			const found = document.querySelector<HTMLElement>('[data-ports-unavailable="forwardsRemoteOff"]');
			assert.ok(found !== null, "local-only note rendered");
			return found;
		});
		assert.equal(note.textContent, "Local-only mode: remote port forwarding is disabled.");
		assert.ok(document.querySelector("[data-ports-setup]") === null, "no Radius setup link");
		assert.ok(document.querySelector("[data-radius-remote-offer]") === null, "no Radius remote offer");
	});
});
