// Local port problems explain the local-only restriction and hide remote access offers.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { messages as radius } from "@earendil-works/pi-roam/v1/radius";
import { componentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { waitFor } from "@testing-library/dom";
import { localMode } from "../../../test/local-mode.ts";
import { ForwardProblem } from "../problem.tsx";

describe("Ports local-first mode", () => {
	it("replaces Radius remote-access offers with a calm local-only note in ForwardProblem", async () => {
		const page = await componentPage({ as: "owner", builtIns: ["things"], facets: [localMode(true)] });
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
