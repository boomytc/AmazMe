// roam-test: plugins test/plugins/test-app
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { componentPage } from "@earendil-works/pi-roam/v1/testing/component";

import { waitFor } from "@testing-library/dom";
import { menuRows, openMenu } from "../../../test/command-menu.ts";
import { pluginsPath } from "../plugins-route.ts";
import { CHROME, chromePage, Root } from "./chrome-world.tsx";

describe("Chrome local-first mode", () => {
	it("hides Sign-ins and security, Sign out, Role, and Groups in MeModalRoute while keeping Name and Preferences", async () => {
		const page = await componentPage({
			as: "owner",
			builtIns: [...CHROME, "sign-in"],
			address: "/?modal=pi.chrome.me",
		});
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
		const { page } = await chromePage({
			address: ({ PI, A, C }) => `/w/${PI}/${A}/${C}?app=roam-test-app.app`,
			commands: true,
		});
		await openMenu(page, "Open your settings");
		assert.ok(!menuRows().includes("Sign out"), `Sign out hidden: ${menuRows().join(", ")}`);
	});

	it("hides pi.radius, pi.ssh, pi.public-address, and pi.sign-in on Plugins page while keeping pi.rewind and pi.artifacts", async () => {
		const page = await componentPage({ as: "owner", builtIns: CHROME, address: pluginsPath({ kind: "list" }) });
		page.render(<Root />);
		await waitFor(() => assert.ok(document.querySelector('[data-chrome-plugin="rewind"]') !== null));
		assert.ok(document.querySelector('[data-chrome-plugin="artifacts"]') !== null, "pi.artifacts kept");
		assert.ok(document.querySelector('[data-chrome-plugin="test-app"]') !== null, "user plugin kept");
		assert.ok(document.querySelector('[data-chrome-plugin="radius"]') === null, "pi.radius hidden");
		assert.ok(document.querySelector('[data-chrome-plugin="ssh"]') === null, "pi.ssh hidden");
		assert.ok(document.querySelector('[data-chrome-plugin="public-address"]') === null, "pi.public-address hidden");
		assert.ok(document.querySelector('[data-chrome-plugin="sign-in"]') === null, "pi.sign-in hidden");
	});
});
