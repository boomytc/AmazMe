// The local workspace keeps its coding controls without the remote sharing actions.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { componentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { waitFor } from "@testing-library/dom";
import { localMode } from "../../../test/local-mode.ts";
import { RailAccess } from "../rail-access.tsx";

describe("Coding local-first mode", () => {
	it("hides Private and Shared rail access marks in local-first mode while keeping Elevated bolt", async () => {
		const page = await componentPage({ as: "owner", builtIns: ["things"], facets: [localMode(true)] });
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
	});
});
