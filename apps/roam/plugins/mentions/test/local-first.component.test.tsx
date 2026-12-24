// roam-test: plugins test/plugins/mention-kind
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { waitFor } from "@testing-library/dom";
import { localMode } from "../../../test/local-mode.ts";
import { mentionsPage } from "../../../test/mentions-page.tsx";
import type { PartySubject } from "../contract.ts";
import type { Found } from "../contract.web.ts";
import { PartySource } from "../party-web.tsx";

describe("Mentions local-first mode", () => {
	it("hides person mentions while keeping the @pi agent handle", async () => {
		const { page, where } = await mentionsPage({ probes: false, facets: [localMode(true)] });
		let reported: Found<PartySubject> | undefined;
		page.render(
			<PartySource
				base
				purpose="insert"
				query=""
				report={(next) => {
					reported = next;
				}}
				scope={{ workspace: where.workspace }}
				where={where}
			/>,
		);
		await waitFor(() => assert.ok(reported?.done === true));
		assert.deepEqual(
			reported!.items.map((item) => ({ label: item.label, kind: item.subject.kind })),
			[{ label: "pi", kind: "agent" }],
		);
	});
});
