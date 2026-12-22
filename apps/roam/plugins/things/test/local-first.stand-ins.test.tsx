// Local-first mode (`local-first.ts`) on page stand-ins: verifies `LocalFirstMode` registry composition,
// hidden-set invariants (keeping local devices, non-Radius providers, `pi.rewind`, and `pi.artifacts` intact),
// `WorkspaceSettings` hiding Share/People/Groups/Invites and remote kinds, and `TargetCommands` hiding Share & Invite.

import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import {
	BACKGROUND_CONTEXT as context,
	defineFacet,
	type KindName,
	type PiRoamPrincipal,
	type PluginFacet,
} from "@earendil-works/pi-roam/v1";
import { DESKTOP, ids } from "@earendil-works/pi-roam/v1/testing";
import { type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { CommandScopeProvider, useMainCommandScope } from "@earendil-works/pi-roam/v1/web/kit";
import { waitFor } from "@testing-library/dom";
import type { ReactNode } from "react";
import { menuRows, openMenu, piKeysStandIn } from "../../../test/command-menu-rows.ts";
import { onPlatform } from "../../../test/platform.ts";
import { TestApp, TestChild } from "../../../test/plugins/test-app/contract.ts";
import testApp from "../../../test/plugins/test-app/web.tsx";
import {
	HIDDEN_LOCAL_FIRST_COMMANDS,
	HIDDEN_LOCAL_FIRST_KINDS,
	HIDDEN_LOCAL_FIRST_PLUGINS,
	LocalFirstMode,
	useLocalFirst,
} from "../local-first.ts";
import { TargetCommandsView } from "../target-commands.tsx";
import { WorkspaceSettings } from "../workspace-settings.tsx";

const PI = ids.workspace("pi");
const APP = ids.workspace("app");
const CHILD = ids.workspace("child");

const LOCAL_FIRST_ON: PluginFacet<PiRoamPrincipal> = {
	name: "x-local-first-on",
	facet: defineFacet((_host, self) => {
		self.contribute(LocalFirstMode, true);
	}),
};

function Main({ children }: { readonly children: ReactNode }) {
	const scope = useMainCommandScope();
	return (
		<main ref={scope.ref}>
			<CommandScopeProvider scope={scope}>{children}</CommandScopeProvider>
		</main>
	);
}

function ModeProbe() {
	const on = useLocalFirst();
	return <output data-local-first-probe={String(on)}>{String(on)}</output>;
}

describe("local-first mode (things)", () => {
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

	it("keeps local folders, non-Radius providers, pi.rewind, and pi.artifacts outside hidden sets", () => {
		for (const hidden of [
			"pi.radius.account",
			"pi.radius.machine",
			"pi.radius.models",
			"pi.providers.radius",
			"pi.ssh.host",
			"pi.public-address.address",
		] as KindName[]) {
			assert.ok(HIDDEN_LOCAL_FIRST_KINDS.has(hidden), `${hidden} hidden`);
		}
		for (const kept of [
			"pi.environments.this-device",
			"pi.providers.anthropic",
			"pi.providers.openai",
			"pi.providers.openrouter",
			"pi.mcp.server",
			"pi.skills.skill",
		] as KindName[]) {
			assert.ok(!HIDDEN_LOCAL_FIRST_KINDS.has(kept), `${kept} kept`);
		}
		for (const plugin of ["pi.radius", "pi.ssh", "pi.public-address", "pi.sign-in"]) {
			assert.ok(HIDDEN_LOCAL_FIRST_PLUGINS.has(plugin), `${plugin} hidden`);
		}
		for (const kept of ["pi.rewind", "pi.artifacts", "pi.providers", "pi.coding", "pi.mcp", "pi.skills"]) {
			assert.ok(!HIDDEN_LOCAL_FIRST_PLUGINS.has(kept), `${kept} kept`);
		}
		for (const command of [
			"pi.things.share",
			"pi.things.invite-link",
			"pi.chrome.sign-out",
			"pi.transcript.send-other",
			"pi.transcript.chat-mode",
		]) {
			assert.ok(HIDDEN_LOCAL_FIRST_COMMANDS.has(command), `${command} hidden`);
		}
	});

	it("activates LocalFirstMode when chrome is loaded and defaults false without contribution", async () => {
		page = await pageStandIns({ builtIns: ["things"] }, context);
		page.render(<ModeProbe />);
		await waitFor(() =>
			assert.equal(
				document.querySelector<HTMLElement>("[data-local-first-probe]")?.dataset.localFirstProbe,
				"false",
			),
		);
		await page.close(context);

		page = await pageStandIns({ builtIns: ["chrome", "things", "layout", "preferences"] }, context);
		page.render(<ModeProbe />);
		await waitFor(() =>
			assert.equal(document.querySelector<HTMLElement>("[data-local-first-probe]")?.dataset.localFirstProbe, "true"),
		);
	});

	it("hides Share rows, People/Groups/Links overviews, and remote kinds in WorkspaceSettings while keeping local kinds", async () => {
		const deviceId = ids.thing("device");
		const providerId = ids.thing("anthropic");
		const radiusId = ids.thing("radius");
		const sshId = ids.thing("ssh");
		const publicAddrId = ids.thing("pubaddr");
		page = await pageStandIns(
			{
				viewport: DESKTOP,
				as: { person: ids.person("anna"), name: "Anna", owner: true },
				builtIns: ["things", "preferences"],
				facets: [LOCAL_FIRST_ON],
				tree: {
					workspace: PI,
					kind: ids.kind("pi.things.pi"),
					name: "Global",
					ticks: ["move", "rename", "hide", "share"],
					things: [
						{ thing: deviceId, kind: ids.kind("pi.environments.this-device"), name: "This device" },
						{ thing: providerId, kind: ids.kind("pi.providers.anthropic"), name: "Anthropic" },
						{ thing: radiusId, kind: ids.kind("pi.radius.account"), name: "Radius" },
						{ thing: sshId, kind: ids.kind("pi.ssh.host"), name: "Build box" },
						{ thing: publicAddrId, kind: ids.kind("pi.public-address.address"), name: "Public address" },
					],
				},
			},
			context,
		);
		page.render(<WorkspaceSettings manage={[]} workspace={PI} />);
		await waitFor(() => assert.ok(document.querySelector(`[data-things-row="${deviceId}"]`) !== null));
		assert.ok(document.querySelector(`[data-things-row="${providerId}"]`) !== null, "non-Radius provider kept");
		assert.ok(document.querySelector(`[data-things-row="${radiusId}"]`) === null, "Radius hidden");
		assert.ok(document.querySelector(`[data-things-row="${sshId}"]`) === null, "SSH host hidden");
		assert.ok(document.querySelector(`[data-things-row="${publicAddrId}"]`) === null, "Public address hidden");
		assert.ok(document.querySelector("[data-things-share]") === null, "Share section hidden");
		assert.ok(document.querySelector("[data-things-all-people]") === null, "All people hidden");
		assert.ok(document.querySelector("[data-things-all-groups]") === null, "All groups hidden");
		assert.ok(document.querySelector("[data-things-all-links]") === null, "All invite links hidden");
	});

	it("hides Share and Copy invite link commands while keeping Copy link in local-first mode", async () => {
		page = await pageStandIns(
			{
				tree: {
					workspace: PI,
					kind: ids.kind("pi.things.pi"),
					name: "Root",
					ticks: "inert",
					children: [
						{
							workspace: APP,
							kind: TestApp.name,
							name: "App",
							ticks: "inert",
							children: [{ workspace: CHILD, kind: TestChild.name, name: "Child", ticks: ["share"] }],
						},
					],
				},
				builtIns: ["commands", "things", "preferences"],
				facets: [LOCAL_FIRST_ON, { name: "test-app", facet: testApp }],
				serve: [piKeysStandIn()],
				publicBase: "http://127.0.0.1:8899",
			},
			context,
		);
		page.render(
			<Main>
				<TargetCommandsView target={{ kind: "workspace", workspace: CHILD }} />
			</Main>,
		);
		await openMenu(page, "Copy link");
		const items = menuRows();
		assert.ok(items.includes("Copy link"), `Copy link kept: ${items.join(", ")}`);
		assert.ok(!items.includes("Share…"), `Share hidden: ${items.join(", ")}`);
		assert.ok(!items.includes("Copy invite link…"), `Copy invite link hidden: ${items.join(", ")}`);
	});
});
