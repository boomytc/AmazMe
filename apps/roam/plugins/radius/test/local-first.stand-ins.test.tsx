// Radius local-first mode on page stand-ins: RadiusProfileRow, RemoteOffer, RemoteDevicePart, and ThisDevicePart
// all render null when LocalFirstMode is active.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
	BACKGROUND_CONTEXT as context,
	defineFacet,
	type PiRoamPrincipal,
	type PluginFacet,
} from "@earendil-works/pi-roam/v1";
import type { MachineId } from "@earendil-works/pi-roam/v1/environments";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { LocalFirstMode } from "@earendil-works/pi-roam/v1/web/things";
import { waitFor } from "@testing-library/dom";
import { RemoteDevicePart, RemoteOffer } from "../address-parts.tsx";
import { RadiusProfileRow } from "../profile-row.tsx";
import { ThisDevicePart } from "../this-device-part.tsx";

const LOCAL_FIRST_ON: PluginFacet<PiRoamPrincipal> = {
	name: "x-local-first-on",
	facet: defineFacet((_host, self) => {
		self.contribute(LocalFirstMode, true);
	}),
};

describe("Radius local-first mode", () => {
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

	it("returns null from RadiusProfileRow, RemoteOffer, RemoteDevicePart, and ThisDevicePart", async () => {
		page = await pageStandIns(
			{
				as: { person: ids.person("anna"), name: "Anna", owner: true },
				builtIns: ["things"],
				facets: [LOCAL_FIRST_ON],
			},
			context,
		);
		page.render(
			<div data-radius-local-first="">
				<RadiusProfileRow />
				<RemoteOffer />
				<RemoteDevicePart />
				<ThisDevicePart machine={"m1" as MachineId} readOnly={false} workspace={ids.workspace("pi")} />
			</div>,
		);
		await waitFor(() => assert.ok(document.querySelector("[data-radius-local-first]") !== null));
		assert.equal(document.querySelector("[data-radius-local-first]")?.innerHTML, "");
	});
});
