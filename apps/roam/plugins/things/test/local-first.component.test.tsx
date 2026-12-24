// roam-test: plugins test/plugins/test-app
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { KindName } from "@earendil-works/pi-roam/v1";
import { builtInKindOf } from "@earendil-works/pi-roam/v1/providers";
import { componentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { CommandScopeProvider, useMainCommandScope } from "@earendil-works/pi-roam/v1/web/kit";
import { waitFor } from "@testing-library/dom";
import type { ReactNode } from "react";
import { apiKeyProvider } from "../../../test/api-key-provider.node.ts";
import { menuRows, openMenu } from "../../../test/command-menu.ts";
import { localMode } from "../../../test/local-mode.ts";
import { TestApp, TestChild } from "../../../test/plugins/test-app/contract.ts";
import testApp from "../../../test/plugins/test-app/web.tsx";
import { worldPage } from "../../../test/world-page.tsx";
import {
	HIDDEN_LOCAL_FIRST_COMMANDS,
	HIDDEN_LOCAL_FIRST_KINDS,
	HIDDEN_LOCAL_FIRST_PLUGINS,
	useLocalFirst,
} from "../local-first.ts";
import { TargetCommandsView } from "../target-commands.tsx";
import { WorkspaceSettings } from "../workspace-settings.tsx";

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

	for (const on of [false, true])
		it(`local-first mode is ${on} with Chrome ${on ? "loaded" : "absent"}`, async () => {
			const page = await componentPage({
				builtIns: on ? ["chrome", "things", "layout", "preferences"] : ["things"],
			});
			page.render(<ModeProbe />);
			await page.loaded();
			assert.equal(
				document.querySelector<HTMLElement>("[data-local-first-probe]")?.dataset.localFirstProbe,
				String(on),
			);
		});
	it("hides Share rows, People/Groups/Links overviews, and remote kinds in WorkspaceSettings while keeping local kinds", async () => {
		const { page, providerId } = await worldPage(
			{ as: "owner", builtIns: ["things", "preferences"], facets: [localMode(true)] },
			async ({ pi }) => ({ providerId: await apiKeyProvider(pi, builtInKindOf("anthropic")!.name, "Personal") }),
		);
		const rows = await page.things.placesIn(page.pi);
		const id = (kind: string) => rows.find((r) => r.kind === kind)!.thing;
		const deviceId = id("pi.environments.this-device");
		const radiusId = id("pi.radius.account");
		const publicAddrId = id("pi.public-address.address");
		page.render(<WorkspaceSettings manage={[]} workspace={page.pi} />);
		await page.loaded();
		await waitFor(() => assert.ok(document.querySelector(`[data-things-row="${deviceId}"]`) !== null));
		assert.ok(document.querySelector(`[data-things-row="${providerId}"]`) !== null, "non-Radius provider kept");
		assert.ok(document.querySelector(`[data-things-row="${radiusId}"]`) === null, "Radius hidden");
		assert.ok(document.querySelector(`[data-things-row="${publicAddrId}"]`) === null, "Public address hidden");
		assert.ok(document.querySelector("[data-things-share]") === null, "Share section hidden");
		assert.ok(document.querySelector("[data-things-all-people]") === null, "All people hidden");
		assert.ok(document.querySelector("[data-things-all-groups]") === null, "All groups hidden");
		assert.ok(document.querySelector("[data-things-all-links]") === null, "All invite links hidden");
	});

	it("hides Share and Copy invite link commands while keeping Copy link in local-first mode", async () => {
		const { page, child } = await worldPage(
			{
				as: "owner",
				builtIns: ["commands", "things", "preferences"],
				facets: [localMode(true), { name: "test-app", facet: testApp }],
			},
			async ({ pi, place }) => ({ child: await place("Child", await place("App", pi, TestApp), TestChild) }),
		);
		page.render(
			<Main>
				<TargetCommandsView target={{ kind: "workspace", workspace: child }} />
			</Main>,
		);
		await openMenu(page, "Copy link");
		const items = menuRows();
		assert.ok(items.includes("Copy link"), `Copy link kept: ${items.join(", ")}`);
		assert.ok(!items.includes("Share…"), `Share hidden: ${items.join(", ")}`);
		assert.ok(!items.includes("Copy invite link…"), `Copy invite link hidden: ${items.join(", ")}`);
	});
});
