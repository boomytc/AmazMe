// Mentions local-first mode on page stand-ins: PartySource hides person mentions while keeping the @pi agent handle.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
	BACKGROUND_CONTEXT as context,
	defineFacet,
	type Party,
	type PiRoamPrincipal,
	type PluginFacet,
	partyKey,
	sessionOf,
} from "@earendil-works/pi-roam/v1";
import { ids } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns, type StandInShareRow } from "@earendil-works/pi-roam/v1/testing/page";
import { LocalFirstMode } from "@earendil-works/pi-roam/v1/web/things";
import { waitFor } from "@testing-library/dom";
import type { PartySubject } from "../contract.ts";
import type { Found } from "../contract.web.ts";
import { PartySource } from "../party-web.tsx";

const PI = ids.workspace("pi");
const SESSION = ids.workspace("s1");

const LOCAL_FIRST_ON: PluginFacet<PiRoamPrincipal> = {
	name: "x-local-first-on",
	facet: defineFacet((_host, self) => {
		self.contribute(LocalFirstMode, true);
	}),
};

function shareRow(party: Party, name: string, owner = false): StandInShareRow {
	return {
		partyKey: partyKey(party),
		party,
		name,
		unnamed: false,
		role: "admin",
		extras: [],
		from: null,
		by: { kind: "system", as: owner ? "owner" : "maker" },
		set: "admin",
		rowHere: true,
		opens: true,
		extrasHere: [],
		owner,
		elevation: null,
	};
}

describe("Mentions local-first mode", () => {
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

	it("hides person mentions while keeping the @pi agent handle", async () => {
		const session = sessionOf(SESSION);
		page = await pageStandIns(
			{
				as: { person: ids.person("anna"), name: "Anna", owner: true },
				builtIns: ["things"],
				facets: [LOCAL_FIRST_ON],
				tree: {
					workspace: PI,
					kind: ids.kind("pi.things.pi"),
					name: "Global",
					children: [
						{
							workspace: SESSION,
							kind: ids.kind("pi.sessions.session"),
							name: "Session",
							people: [
								shareRow({ kind: "agent", session }, ""),
								shareRow({ kind: "person", person: ids.person("anna") }, "Anna", true),
								shareRow({ kind: "person", person: ids.person("bob") }, "Bob"),
							],
						},
					],
				},
			},
			context,
		);
		let reported: Found<PartySubject> | undefined;
		page.render(
			<PartySource
				base
				purpose="insert"
				query=""
				report={(next) => {
					reported = next;
				}}
				scope={{ workspace: SESSION }}
				where={{ workspace: SESSION, session }}
			/>,
		);
		await waitFor(() => assert.ok(reported?.done === true));
		assert.deepEqual(
			reported!.items.map((item) => ({ label: item.label, kind: item.subject.kind })),
			[{ label: "pi", kind: "agent" }],
		);
	});
});
