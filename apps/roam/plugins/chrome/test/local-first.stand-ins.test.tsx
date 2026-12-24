// Chrome local-first mode on page stand-ins: MeModalRoute omits Sign-ins & security, Role, Groups, ProfileRows,
// and Sign out; Command Menu omits Sign out; Plugins page hides pi.radius, pi.ssh, pi.public-address, and pi.sign-in
// while keeping pi.rewind, pi.artifacts, and user plugins visible.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
	allow,
	constant,
	BACKGROUND_CONTEXT as context,
	type PluginOrigin,
	type PluginPath,
	type PluginSwitch,
	type PluginsPolicy,
} from "@earendil-works/pi-roam/v1";
import {
	ControlPlugins,
	FailingOrder,
	PageErrorOrder,
	type PluginEntry,
	PluginEntryOrder,
	ProblemOrder,
} from "@earendil-works/pi-roam/v1/control";
import { DESKTOP, ids } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns, standInRows } from "@earendil-works/pi-roam/v1/testing/page";
import { waitFor } from "@testing-library/dom";
import { menuRows, openMenu } from "../../../test/command-menu-rows.ts";
import { QUIET_SOURCES } from "../../../test/owner-plugins-stand-in.ts";
import { onPlatform } from "../../../test/platform.ts";
import { pluginsPath } from "../plugins-route.ts";
import { A, C, chromeStandIns, PI, Root } from "./chrome-stand-ins.tsx";

const NO_POLICY: PluginsPolicy = { ownFolder: { on: true, origin: null }, change: { kind: "same" } };

function entry(plugin: string, name: string, origin: PluginOrigin = "earendil"): PluginEntry {
	const sw: PluginSwitch = { kind: "free", on: true, from: "default" };
	return {
		plugin: plugin as PluginPath,
		root: "/shipped",
		origin,
		rootRequired: origin === "earendil",
		manifest: {
			name: ids.plugin(name),
			version: "1.0.0",
			title: name,
			description: `Description of ${name}`,
			icon: null,
		},
		warnings: 0,
		needs: 0,
		state: { kind: "loaded" },
		switch: sw,
	};
}

describe("Chrome local-first mode", () => {
	onPlatform("Win32");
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

	it("hides Sign-ins and security, Sign out, Role, and Groups in MeModalRoute while keeping Name and Preferences", async () => {
		page = await pageStandIns(
			{
				viewport: DESKTOP,
				as: { person: ids.person("anna"), name: "Anna", owner: true },
				tree: { workspace: PI, kind: ids.kind("pi.things.pi"), name: "Pi" },
				builtIns: ["chrome", "things", "layout", "preferences", "sign-in"],
				address: "/?modal=pi.chrome.me",
			},
			context,
		);
		page.render(<Root />);
		await waitFor(() => assert.ok(document.querySelector("[data-me]") !== null));
		assert.ok(document.querySelector('[data-me-section="profile"]') !== null, "Profile kept");
		assert.ok(document.querySelector('[data-me-section="preferences"]') !== null, "Preferences kept");
		assert.ok(document.querySelector('[data-me-section="another-device"]') === null, "Another device hidden");
		assert.ok(document.querySelector('[data-me-section="sign-ins"]') === null, "Sign-ins hidden");
		assert.ok(document.querySelector("[data-me-sign-out]") === null, "Sign out button hidden");
		await waitFor(() => assert.ok(document.querySelector("[data-me-name]") !== null, "Name row kept"));
		assert.ok(document.querySelector("[data-me-role]") === null, "Role row hidden");
		assert.ok(document.querySelector("[data-me-groups]") === null, "Groups row hidden");
	});

	it("does not offer Sign out command in Command Menu by default under AmazMe local-first", async () => {
		page = await chromeStandIns({ address: `/w/${PI}/${A}/${C}?app=roam-test-app.app`, commands: true }, context);
		await openMenu(page, "Open your settings");
		assert.ok(!menuRows().includes("Sign out"), `Sign out hidden: ${menuRows().join(", ")}`);
	});

	it("hides pi.radius, pi.ssh, pi.public-address, and pi.sign-in on Plugins page while keeping pi.rewind and pi.artifacts", async () => {
		const plugins = standInRows("plugins", PluginEntryOrder, [
			entry("radius", "pi.radius"),
			entry("ssh", "pi.ssh"),
			entry("public-address", "pi.public-address"),
			entry("sign-in", "pi.sign-in"),
			entry("rewind", "pi.rewind"),
			entry("artifacts", "pi.artifacts"),
			entry("custom", "acme.local", "installed"),
		]);
		const problems = standInRows("problems", ProblemOrder, []);
		const failing = standInRows("failing", FailingOrder, []);
		const pageErrors = standInRows("page-errors", PageErrorOrder, []);
		page = await pageStandIns(
			{
				viewport: DESKTOP,
				as: { person: ids.person("anna"), name: "Anna", owner: true },
				tree: { workspace: PI, kind: ids.kind("pi.things.pi"), name: "Pi" },
				builtIns: ["chrome", "things", "layout", "preferences"],
				address: pluginsPath({ kind: "list" }),
				serve: [
					{
						serve: (host) => {
							plugins.serve(host);
							problems.serve(host);
							failing.serve(host);
							pageErrors.serve(host);
							host.serve(
								ControlPlugins,
								(_params, _principal, _admitted, self) => ({
									status: constant({ kind: "none" }),
									plugins: plugins.list(self, "plugins").value,
									problems: problems.list(self, "problems").value,
									failing: failing.list(self, "failing").value,
									pageErrors: pageErrors.list(self, "page-errors").value,
									marks: constant({ dirty: [], install: [], restart: [], set: true, base: [] }),
									lastApply: constant(null),
									supervised: constant(false),
									policy: constant(NO_POLICY),
									apply: async () => ({ seq: 1 }),
									restart: async () => ({}),
									switch: async () => ({
										kind: "delivered",
										switched: [],
										sources: [],
										record: null,
										states: [],
									}),
									toApply: constant(0),
									recheck: async () => ({ kind: "applied", seq: 1 }),
									changes: async () => [],
									more: async () => null,
									details: async () => ({
										warnings: [],
										requires: [],
										needs: [],
										neededBy: [],
										docs: { readme: false, changelog: false },
										folder: "",
									}),
									file: async () => ({ kind: "none" }) as const,
									topics: async () => ({ topics: [], more: false }),
									...QUIET_SOURCES,
								}),
								{ admit: () => constant(allow({})) },
							);
						},
					},
				],
			},
			context,
		);
		page.render(<Root />);
		await waitFor(() => assert.ok(document.querySelector('[data-chrome-plugin="rewind"]') !== null));
		assert.ok(document.querySelector('[data-chrome-plugin="artifacts"]') !== null, "pi.artifacts kept");
		assert.ok(document.querySelector('[data-chrome-plugin="custom"]') !== null, "user plugin kept");
		assert.ok(document.querySelector('[data-chrome-plugin="radius"]') === null, "pi.radius hidden");
		assert.ok(document.querySelector('[data-chrome-plugin="ssh"]') === null, "pi.ssh hidden");
		assert.ok(document.querySelector('[data-chrome-plugin="public-address"]') === null, "pi.public-address hidden");
		assert.ok(document.querySelector('[data-chrome-plugin="sign-in"]') === null, "pi.sign-in hidden");
	});
});
