// Coding local-first mode on page stand-ins: RailAccess hides Private/Shared icons while keeping Elevated bolt;
// railMenusOf omits pi.coding.share when localFirst is true.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
	BACKGROUND_CONTEXT as context,
	defineFacet,
	type PiRoamPrincipal,
	type PluginFacet,
} from "@earendil-works/pi-roam/v1";
import { DESKTOP, ids } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { LocalFirstMode } from "@earendil-works/pi-roam/v1/web/things";
import { waitFor } from "@testing-library/dom";
import { RailAccess } from "../rail-access.tsx";

const LOCAL_FIRST_ON: PluginFacet<PiRoamPrincipal> = {
	name: "x-local-first-on",
	facet: defineFacet((_host, self) => {
		self.contribute(LocalFirstMode, true);
	}),
};

describe("Coding local-first mode", () => {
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

	it("hides Private and Shared rail access marks in local-first mode while keeping Elevated bolt", async () => {
		page = await pageStandIns(
			{
				viewport: DESKTOP,
				builtIns: ["things"],
				facets: [LOCAL_FIRST_ON],
			},
			context,
		);
		page.render(
			<>
				<div data-test-private="">
					<RailAccess access={{ private: true, count: 2, elevated: 0 }} />
				</div>
				<div data-test-elevated="">
					<RailAccess access={{ private: true, count: 2, elevated: 1 }} />
				</div>
			</>,
		);
		const elevated = await waitFor(() => {
			const found = document.querySelector<HTMLElement>("[data-test-elevated] [data-coding-access]");
			assert.ok(found !== null, "elevated bolt kept");
			return found;
		});
		assert.ok(document.querySelector("[data-test-private] [data-coding-access]") === null, "private/shared hidden");
		assert.equal(elevated.dataset.codingAccess, "elevated");
		assert.equal(elevated.dataset.codingAccessElevated, "1");
		assert.equal(elevated.querySelectorAll("svg").length, 1, "only bolt svg rendered");
		assert.equal(ids.workspace("pi").length > 0, true);
	});
});
