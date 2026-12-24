// Drive the native completion, worker and dock at both widths with a local provider.
import assert from "node:assert/strict";
import { join } from "node:path";
import { it } from "node:test";
import { BACKGROUND_CONTEXT as ctx } from "@earendil-works/pi-roam/v1";
import {
	BROWSER_SKIP,
	callAnswer,
	DESKTOP,
	ids,
	owner,
	PHONE,
	SHOTS,
	testModelProvider,
} from "@earendil-works/pi-roam/v1/testing";
import { codingWorld } from "../../../test/coding-world.ts";
import { installPanel } from "../../../test/optional-panel.ts";
import { pathTo } from "../../../test/page-tools.ts";
import { TranscriptAnswer } from "../../../test/plugins/transcript-answer/contract.ts";
import { asAgents } from "../../../test/sessions-server.ts";
import { frames } from "../../../test/transcript-page.ts";

for (const device of ["desktop", "phone"] as const) {
	it(`opens the verified goal and history from the composer on ${device}`, { skip: BROWSER_SKIP }, async () => {
		const w = await codingWorld(
			device === "desktop" ? { ...DESKTOP, width: 1380, height: 860 } : PHONE,
			device === "desktop" ? "light" : "dark",
			"owner",
			["test/plugins/transcript-answer"],
		);
		try {
			const { browser } = w.page;
			const provider = await testModelProvider(
				w.page.server,
				{
					workspace: w.pi,
					by: await owner(w.page.server, ctx),
					script: [
						// The auditor has no previous assistant messages; the main conversation has one.
						'{"pass":true,"reason":"Both the date and export format are present."}',
						callAnswer("goal_update", {
							action: "plan",
							tasks: [
								{ title: "Announce the release", check: "Include the launch date" },
								{ title: "Tell readers what changed", check: "Mention the new export", parent: 1 },
							],
						}),
						callAnswer("codemode", { code: 'return "CSV - 12 June"' }),
						callAnswer("goal_update", { action: "record", task: 1, summary: "Scheduled for 12 June." }),
						callAnswer("goal_update", { action: "record", task: 2, summary: "Reports now export to CSV." }),
						callAnswer("goal_update", { action: "submit" }),
						"On 12 June, export your reports to CSV.",
					],
				},
				ctx,
			);
			const model = { provider, model: ids.model("faux-1"), thinking: "off" } as const;
			await asAgents(w.page.server.host, w.deployFix, (agent, c) => agent.setModel!({ model }, c), ctx);
			await w.page.server.host.root(async (context) => {
				await (await context.get(TranscriptAnswer, { session: w.deployFix })).answer(
					{ text: "The CSV export launches on 12 June.", at: Date.now() - 60000 },
					context,
				);
			}, ctx);
			await w.page.open(pathTo([w.pi, w.p3, w.deployFix], "?app=pi.coding.app"));
			await browser.wait('document.querySelector("[data-coding-session] [data-composer]") !== null');
			await browser.click("[data-coding-session] [data-message]");
			await browser.call("Input.insertText", { text: "/goa" });
			await browser.click('[data-suggestions]:not([data-stale]) [data-suggestion="goal"]');
			await browser.wait('document.querySelector("[data-message] [data-goal-icon]")!==null');
			const objective = "Draft release notes for the new CSV export";
			await browser.call("Input.insertText", { text: device === "desktop" ? `${objective} --rounds 1` : objective });
			await browser.click("[data-coding-session] [data-composer-send]");
			const phase = device === "desktop" ? "limited" : "complete";
			await browser.wait(`document.querySelector("[data-goal-bar=${phase}]")!==null`);
			await browser.click("[data-goal-bar] button");
			await browser.wait(`document.querySelector("[data-goal-state=${phase}]")!==null`);
			if (device === "desktop") {
				const remove = await installPanel(w, "goal-dashboard", "[data-goal-dashboard]");
				await browser.click("[data-goal-dashboard] summary");
				assert.match(await browser.text("[data-goal-dashboard]"), /No evidence\s*2/);
				await browser.click("[data-coding-session] [data-message]");
				await browser.call("Input.insertText", { text: "/goal resume --rounds 64" });
				await browser.click("[data-coding-session] [data-composer-send]");
				await browser.wait('document.querySelector("[data-goal-state=complete]")!==null');
				assert.match(await browser.text("[data-goal-dashboard]"), /Current evidence\s*2/);
				await browser.screenshot(join(SHOTS, "goal-dashboard.png"));
				await remove(async () => {
					await browser.click("[data-goal-state=complete] + div button:nth-child(2)");
					await browser.click("[data-goal-view=newGoal] textarea");
					await browser.call("Input.insertText", { text: "Next release" });
					await browser.click("[data-goal-view] input[type=checkbox]");
				});
				await browser.wait('!!document.querySelector("[data-goal-view] nav")');
				assert.equal(
					await browser.evaluate('document.querySelector("[data-goal-view=newGoal] textarea")?.value'),
					"Next release",
				);
				assert.equal(
					await browser.evaluate('document.querySelector("[data-goal-view] input[type=checkbox]")?.checked'),
					true,
				);
				await browser.click("[data-goal-view] form button[type=button]");
				await browser.click("[data-goal-state=complete] + div button:nth-child(2)");
				await browser.wait('!!document.querySelector("[data-goal-view=newGoal] textarea")');
				assert.equal(await browser.evaluate('document.querySelector("[data-goal-view] textarea").value'), "");
				await browser.click("[data-goal-view] form button[type=button]");
			}
			await browser.click('[data-goal-step="1"] summary');
			await frames(browser, 15);
			await browser.screenshot(join(SHOTS, `goal-${device}.png`));
			assert.match(await browser.text("[data-goal-view]"), /12 June/);
			assert.equal(
				await browser.evaluate(
					'document.querySelector("[data-goal-view]").scrollWidth<=document.querySelector("[data-goal-view]").clientWidth+1',
				),
				true,
			);
			await browser.wait('document.querySelector("[data-goal-entry][href]")!==null');
			await browser.click("[data-goal-view] details:last-of-type summary");
			await browser.click("[data-goal-view] details:last-of-type button");
			await browser.wait('document.querySelector("[data-goal-output=full]")!==null');
			assert.match(await browser.text("[data-goal-output]"), /CSV - 12 June/);
			await browser.click("[data-goal-view] nav button:nth-child(3)");
			await browser.wait('document.querySelector("[data-goal-view=history]")!==null');
			await browser.click("[data-goal-view] nav button:nth-child(4)");
			await browser.wait('document.querySelector("[data-goal-view=settings] form")!==null');
			await browser.click("[data-goal-view] input[type=checkbox]");
			await browser.click("[data-goal-view] button[type=submit]");
			await browser.wait('document.querySelector("[data-goal-view=overview]")!==null');
			await browser.click("[data-goal-view] nav button:nth-child(4)");
			await browser.wait('document.querySelector("[data-goal-view=settings] input[type=checkbox]")?.checked===true');
			await browser.click("[data-goal-view] nav button:first-child");
			await browser.wait(
				'document.querySelector("[data-goal-state=complete] + div button:last-child")?.textContent==="Archive"',
			);
			await browser.click("[data-goal-state=complete] + div button:last-child");
			await browser.wait(
				'!document.querySelector("[data-goal-bar]") && document.querySelector("[data-goal-view=overview] textarea")!==null',
			);
			await browser.click("[data-goal-view] nav button:nth-child(3)");
			await browser.wait('document.querySelector("[data-goal-history]")!==null');
			await browser.click("[data-goal-history]");
			await browser.wait('document.querySelector("[data-goal-state=complete] [data-goal-entry]")!==null');
			assert.match(await browser.text("[data-goal-view]"), /CSV export/);
			if (device === "phone") {
				const remove = await installPanel(w, "goal-dashboard", "[data-goal-dashboard]");
				await browser.click("[data-goal-dashboard] summary");
				assert.match(await browser.text("[data-goal-dashboard]"), /Current evidence\s*2/);
				assert.ok(
					await browser.evaluate(
						'Array.from(document.querySelectorAll("[data-goal-dashboard]")).every(e => e.scrollWidth <= e.clientWidth + 1)',
					),
				);
				await browser.screenshot(join(SHOTS, "goal-dashboard-history.png"));
				await remove();
			}
			await browser.click("[data-goal-state=complete] [data-goal-entry]");
			await browser.wait('document.querySelector("[data-reveal-entry]")?.textContent.includes("On 12 June")');
			assert.deepEqual(browser.errors, []);
			assert.deepEqual(w.page.server.errors, []);
		} finally {
			await w.close();
		}
	});
}

it("does not transfer a pending cancellation when the composer switches goals", { skip: BROWSER_SKIP }, async () => {
	const w = await codingWorld({ ...DESKTOP, width: 1380 }, "light", "owner", []);
	try {
		const { browser, server } = w.page;
		const provider = await testModelProvider(server, { workspace: w.pi, by: await owner(server, ctx) }, ctx);
		const model = { provider, model: ids.model("faux-1"), thinking: "off" } as const;
		await asAgents(server.host, w.deployFix, (agent, c) => agent.setModel!({ model }, c), ctx);
		await w.page.open(pathTo([w.pi, w.p3, w.deployFix], "?app=pi.coding.app"));
		const state = "[data-goal-state=limited]";
		const cancel = `${state} + div button:last-child`;
		for (const name of ["First goal", "Second goal"]) {
			await browser.click("[data-coding-session] [data-message]");
			await browser.call("Input.insertText", { text: `/goal ${name} --rounds 1` });
			await browser.click("[data-coding-session] [data-composer-send]");
			await browser.wait(`document.querySelector("[data-goal-bar=limited]")?.textContent.includes("${name}")`);
			if (name === "First goal") await browser.click("[data-goal-bar] button");
			await browser.wait(`document.querySelector("${state}")?.textContent.includes("${name}")`);
			assert.equal(await browser.text(cancel), "Cancel goal");
			await browser.click(cancel);
			await browser.wait(
				'document.querySelector("[data-goal-state=limited] + div")?.textContent.includes("Confirm cancellation")',
			);
		}
	} finally {
		await w.close();
	}
});
