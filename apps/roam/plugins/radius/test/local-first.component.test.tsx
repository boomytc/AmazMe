// Check which Radius controls are available in the local workspace.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { MachineId } from "@earendil-works/pi-roam/v1/environments";
import { componentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { waitFor } from "@testing-library/dom";
import { localMode } from "../../../test/local-mode.ts";
import { RemoteDevicePart, RemoteOffer } from "../address-parts.tsx";
import { RadiusProfileRow } from "../profile-row.tsx";
import { ThisDevicePart } from "../this-device-part.tsx";

describe("Radius local-first mode", () => {
	it("returns null from RadiusProfileRow, RemoteOffer, RemoteDevicePart, and ThisDevicePart", async () => {
		const page = await componentPage({ as: "owner", builtIns: ["things"], facets: [localMode(true)] });
		page.render(
			<div data-radius-local-first="">
				<RadiusProfileRow />
				<RemoteOffer />
				<RemoteDevicePart />
				<ThisDevicePart machine={"m1" as MachineId} readOnly={false} workspace={page.pi} />
			</div>,
		);
		await waitFor(() => assert.ok(document.querySelector("[data-radius-local-first]") !== null));
		assert.equal(document.querySelector("[data-radius-local-first]")?.innerHTML, "");
	});
});
