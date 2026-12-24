// Browser coverage of the Swarm pane, worktree controls and history links.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { it } from "node:test";
import { BACKGROUND_CONTEXT as context, type SessionId } from "@earendil-works/pi-roam/v1";
import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import {
	BROWSER_SKIP,
	callAnswer,
	DESKTOP,
	ids,
	owner,
	SHOTS,
	testModelProvider,
} from "@earendil-works/pi-roam/v1/testing";
import { type CodingWorld, codingWorld } from "../../../test/coding-world.ts";
import { installPanel } from "../../../test/optional-panel.ts";
import { pathTo } from "../../../test/page-tools.ts";
import { TranscriptAnswer } from "../../../test/plugins/transcript-answer/contract.ts";
import { asAgents } from "../../../test/sessions-server.ts";
import { frames } from "../../../test/transcript-page.ts";

const ANSWER = "test/plugins/transcript-answer";
const host = {
	root: "[data-coding-session]",
	address: (w: CodingWorld) => pathTo([w.pi, w.p3, w.deployFix], "?app=pi.coding.app"),
};
function answer(w: CodingWorld, session: SessionId, at: number, conversation?: ConversationKey): Promise<void> {
	return w.page.server.host.root(async (ctx) => {
		await (await ctx.get(TranscriptAnswer, { session })).answer(
			{ text: `An answer at ${at}.`, at, ...(conversation === undefined ? {} : { conversation }) },
			ctx,
		);
	}, context);
}

for (const scheme of ["dark", "light"] as const)
	it(
		`swarm opens beside the conversation, tracks a real run and controls the board (${scheme})`,
		{ skip: BROWSER_SKIP },
		async () => {
			const w = await codingWorld(
				scheme === "dark" ? { ...DESKTOP, width: 1510, height: 990 } : { ...DESKTOP, height: 800 },
				scheme,
				"owner",
				[ANSWER],
			);
			try {
				const { browser } = w.page;

				const args = {
					action: "start",
					title: "Release readiness",
					goal: "Check the desktop release and verify migration coverage.",
					workers: [
						{
							name: "build",
							role: "Engineer",
							thread: "Release checks",
							description: "Check the desktop build, packaging and upgrade path.",
							task: "Review the desktop build and check the signed application.",
						},
						{
							name: "packaging",
							role: "Reviewer",
							thread: "Release checks",
							task: "Verify the installer and release artifacts.",
						},
						{
							name: "migration",
							role: "Analyst",
							thread: "Data migration",
							task: "Check the data migration plan for existing users.",
						},
						{
							name: "verify",
							role: "Verifier",
							thread: "Independent verification",
							task: "Audit the migration tests.",
							channel: "qa",
						},
					],
				};
				const provider = await testModelProvider(
					w.page.server,
					{
						workspace: w.pi,
						by: await owner(w.page.server, context),
						script: [
							"Checks passed.\n\n[done]",
							"Verified.",
							callAnswer("codemode", {
								code: `return await tools.pi__subagents__tools__swarm(${JSON.stringify(args)})`,
							}),
							scheme === "light"
								? `Reports received.\n\n${args.workers.map((m) => `**${m.role} · @${m.name}**\n\n${m.task}\n\n${m.description ?? "I’ll cross-check the results against the release checklist."}`).join("\n\n")}`
								: "Reports received.",
							"I’ll consolidate the findings before the final release decision.",
							"Ready.",
							"OK.",
						],
					},
					context,
				);
				const model = { provider, model: ids.model("faux-1"), thinking: "off" } as const;
				await asAgents(w.page.server.host, w.deployFix, (agent, ctx) => agent.setModel!({ model }, ctx), context);
				await answer(w, w.deployFix, 1000);
				await answer(w, w.deployFix, 2000);
				await w.page.open(host.address(w));
				await browser.wait(`document.querySelector("${host.root} [data-composer]") !== null`);
				await browser.click(`${host.root} [data-message]`);
				await browser.call("Input.insertText", { text: "/swar" });
				await browser.click('[data-suggestions]:not([data-stale]) [data-suggestion="swarm"]');
				await browser.wait('document.querySelector("[data-message] [data-bee]")!==null');
				await browser.call("Input.insertText", { text: "Check release readiness" });
				await browser.click(`${host.root} [data-composer-send]`);
				await browser.wait('document.querySelector("[data-swarm]")?.textContent.includes("4 of 4")');
				await browser.wait('document.querySelector("[data-transcript-user] [data-bee]")!==null');
				assert.equal(await browser.evaluate('document.querySelector("[data-subagents-summary]")'), null);
				await frames(browser, 10);
				assert.equal(
					await browser.evaluate('document.querySelectorAll("[data-transcript-user=subagent]").length'),
					0,
				);
				await browser.wait('document.querySelector("[data-swarm-status=live] [data-flying]")!==null');
				assert.equal(await browser.evaluate('document.querySelectorAll("[data-swarm-brief] li").length'), 4);
				assert.match(await browser.text("[data-swarm-brief]"), /Review the desktop build/);
				assert.equal(await browser.evaluate('document.querySelectorAll("[data-swarm-threads]").length'), 1);
				assert.deepEqual(
					await browser.evaluate(
						`Array.from(document.querySelectorAll('[data-swarm-threads] ~ details > summary strong'), el=>el.textContent).sort()`,
					),
					["Data migration", "Independent verification", "Release checks"],
				);
				await browser.wait(
					'Array.from(document.querySelectorAll("[data-transcript-answer]")).some(el=>el.textContent.includes("Reports received."))',
				);
				await frames(browser, 35);
				await browser.wait('document.querySelector("[data-transcript-user=own][data-transcript-progress]")!==null');
				assert.equal(
					await browser.evaluate(
						'document.querySelectorAll("[data-transcript-progress] :is([data-transcript-answer-foot],[data-transcript-actions],.pi-rewind-user-controls)").length',
					),
					0,
				);
				assert.ok(
					await browser.evaluate(
						'document.querySelector("[data-transcript-answer][data-transcript-progress]")!==null',
					),
				);
				assert.ok(
					await browser.evaluate(
						'document.querySelector("[data-transcript-answer=final] [data-transcript-answer-foot]")!==null',
					),
				);
				if (scheme === "light") {
					// A long progress message must not strand the live link above or outside the viewport.
					await browser.wait(`(()=>{
						const status=document.querySelector("[data-swarm-status]");
						const scroller=status?.closest("[data-transcript-scroller]");
						return scroller && scroller.scrollHeight>scroller.clientHeight && status.getBoundingClientRect().top>=scroller.getBoundingClientRect().top && status.getBoundingClientRect().bottom<=scroller.getBoundingClientRect().bottom+1;
					})()`);
				}
				assert.ok(
					await browser.evaluate(
						`Array.from(document.querySelectorAll("[data-transcript-answer]")).every(el=>el.getBoundingClientRect().bottom <= document.querySelector("[data-swarm-open]").getBoundingClientRect().top)`,
					),
				);
				assert.ok(
					await browser.evaluate(
						'document.querySelector("[data-swarm-status]").getBoundingClientRect().top > document.querySelector("[data-swarm-open]").getBoundingClientRect().bottom',
					),
				);
				await browser.screenshot(`${SHOTS}/swarm-overview-${scheme}.png`);
				await browser.click("[data-swarm-open]");
				await browser.wait('location.pathname.endsWith("/pi.subagents.swarm/1")');
				await browser.click("[data-tasks] summary");
				await browser.wait('document.querySelectorAll("[data-tasks][open] button").length===4');
				await browser.screenshot(`${SHOTS}/swarm-tasks-${scheme}.png`);
				await browser.click("[data-tasks] summary");
				await browser.click("[data-worker=build]");
				await browser.wait('document.querySelector("[data-tasks]")?.textContent.includes("1 of 1")');
				await browser.click("[data-worker=build]");
				const remove =
					scheme === "dark" ? await installPanel(w, "swarm-board", "[data-swarm-tab=graph]") : undefined;
				for (const tab of remove ? ["members", "graph", "board"] : ["members", "board"]) {
					await browser.click(`[data-swarm-tab="${tab}"]`);
					await browser.wait(`document.querySelector('[data-swarm-view="${tab}"]')!==null`);
					if (tab === "members") await browser.screenshot(`${SHOTS}/swarm-members-${scheme}.png`);
					if (tab === "graph" && remove) {
						const cells =
							'document.querySelectorAll("[data-swarm] svg[aria-label=Hive] polygon:not([data-progress])").length';
						await browser.wait(`${cells}===4`);
						await browser.screenshot(`${SHOTS}/swarm-hive-${scheme}.png`);
						await browser.click('[data-swarm] button[title="Zoom in"]');
						await browser.wait(
							'document.querySelector("[data-swarm] svg[aria-label=Hive]").style.width==="150%"',
						);
						await browser.click("[data-mentions]");
						await browser.wait('document.querySelector("[data-swarm] svg line")!==null');
						await browser.screenshot(`${SHOTS}/swarm-mentions-${scheme}.png`);
						await browser.click("[data-replay]");
						await browser.wait('document.querySelector("[data-swarm] input[type=range]").value==="0"');
						await browser.click('[data-swarm] button[title="Next post"]');
						await browser.wait('document.querySelectorAll("[data-swarm] svg foreignObject").length===2');
						await browser.click('[data-swarm] button[title="Previous post"]');
						await browser.wait('document.querySelectorAll("[data-swarm] svg foreignObject").length===1');
						await browser.click("[data-hive]");
						await browser.wait(`${cells}===1`);
						await browser.click("[data-swarm] input[type=range] + button");
						await browser.wait(`${cells}===4`);
						await browser.click('[data-swarm] button[title="Jump to start"]');
						await browser.wait(`${cells}===1`);
						await remove();
						await browser.wait('document.querySelector("[data-swarm=live] [data-swarm-view=overview]")!==null');
					}
				}
				await browser.wait('document.querySelectorAll("[data-swarm-seq]").length===8');
				assert.equal(await browser.evaluate('document.querySelectorAll("[data-swarm] textarea").length'), 0);
				await browser.screenshot(`${SHOTS}/swarm-board-${scheme}.png`);
				await browser.click("[data-filters]");
				await browser.click("[data-swarm] button[data-author=verify]");
				await browser.wait('document.querySelectorAll("[data-swarm-seq]").length===1');
				await browser.click("[data-swarm] button[data-author=verify]");
				await browser.wait('document.querySelectorAll("[data-swarm-seq]").length===8');
				await browser.click("[data-swarm] [type=checkbox]");
				await browser.wait('!document.querySelector("[data-swarm] [type=checkbox]").checked');
				await browser.click("[data-filters]");
				await browser.click("[data-swarm] input[type=search]");
				await browser.call("Input.insertText", { text: "Audit the migration" });
				await browser.wait('document.querySelectorAll("[data-swarm-seq]").length===1');
				await browser.click("[data-swarm-tab=overview]");
				await browser.click("[data-swarm-tab=board]");
				await browser.click("[data-swarm] header button");
				await browser.wait('document.querySelector("[data-swarm=paused]")!==null');
				await browser.wait('document.querySelector("[data-swarm-status=paused]")!==null');
				assert.equal(
					await browser.evaluate('document.querySelectorAll("[data-swarm-status] [data-flying]").length'),
					0,
				);
				await browser.click("[data-swarm] header button");
				await browser.wait('document.querySelector("[data-swarm=live]")!==null');
				await browser.click("[data-swarm-tab=members]");
				await browser.click("[data-message-member=verify]");
				await browser.wait('document.querySelector("[data-swarm=live] textarea")!==null');
				await browser.click("[data-swarm] textarea");
				await browser.call("Input.insertText", { text: "check once more" });
				if (scheme === "light") {
					const uninstall = await installPanel(w, "swarm-board", "[data-swarm-tab=graph]");
					await uninstall();
					await browser.wait('!!document.querySelector("[data-swarm=live] nav")');
					assert.equal(
						await browser.evaluate('document.querySelector("[data-swarm] textarea")?.value'),
						"@verify check once more",
					);
				}
				await browser.click("[data-filters]");
				await browser.click("[data-swarm-channel=main]");
				assert.equal(await browser.evaluate('document.querySelector("[data-swarm] footer select").value'), "qa");
				await browser.click("[data-swarm] footer button");
				await browser.wait('!document.querySelector("[data-swarm] footer textarea")');
				await browser.click("[data-swarm-channel=qa]");
				await browser.wait(
					'document.querySelector("[data-swarm-view]")?.textContent.includes("@verify check once more")',
				);
				assert.deepEqual(browser.errors, []);
				assert.deepEqual(w.page.server.errors, []);
			} finally {
				await w.close();
			}
		},
	);

it("worktree controls inspect, land and remove a real member branch", { skip: BROWSER_SKIP }, async () => {
	const w = await codingWorld(DESKTOP, "dark", "owner", [ANSWER]);
	try {
		const { browser, server } = w.page;
		const root = join(server.home, "p3");
		const git = (...args: string[]) => execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
		git("init", "-q", "-b", "main");
		git("config", "user.name", "Test");
		git("config", "user.email", "test@example.invalid");
		git("config", "commit.gpgsign", "false");
		git("commit", "-qm", "Base", "--allow-empty");

		const args = {
			action: "start",
			title: "Check release notes",
			goal: "Prepare the release notes on an independent branch.",
			workers: [
				{ name: "author", role: "Writer", workspace: "worktree", task: "Write and commit the release notes." },
			],
		};
		const provider = await testModelProvider(
			server,
			{
				workspace: w.pi,
				by: await owner(server, context),
				script: [
					callAnswer("bash", {
						command: "printf 'Ready for review' > notes.md && git add notes.md && git commit -qm 'Release notes'",
					}),
					"[done] Committed notes.md for review.",
					callAnswer("codemode", {
						code: `return await tools.pi__subagents__tools__swarm(${JSON.stringify(args)})`,
					}),
					"Preparing the notes.",
					"Ready to review.",
					"Reviewed.",
				],
			},
			context,
		);
		const model = { provider, model: ids.model("faux-1"), thinking: "off" } as const;
		await asAgents(server.host, w.deployFix, (agent, ctx) => agent.setModel!({ model }, ctx), context);
		await answer(w, w.deployFix, 1000);
		await answer(w, w.deployFix, 2000);
		await w.page.open(host.address(w));
		await browser.wait(`document.querySelector("${host.root} [data-composer]") !== null`);
		await browser.click(`${host.root} [data-message]`);
		await browser.call("Input.insertText", { text: "/swarm Prepare release notes in a worktree" });
		await browser.click(`${host.root} [data-composer-send]`);
		await browser.wait('document.querySelector("[data-tasks] summary")?.textContent.includes("1 of 1")');
		assert.equal(existsSync(join(root, "notes.md")), false);
		await browser.click("[data-swarm-tab=members]");
		await browser.click("[data-worktree] > summary");
		await browser.wait('document.querySelector("[data-tree-action=inspect]")?.disabled===false');
		await browser.click("[data-tree-action=inspect]");
		await browser.wait('document.querySelector("[data-tree-action=merge]")!==null');
		await browser.screenshot(`${SHOTS}/worktree.png`);
		await browser.click("[data-tree-action=merge]");
		await browser.wait('document.querySelector("[data-tree-action=cleanup]")!==null');
		assert.equal(readFileSync(join(root, "notes.md"), "utf8"), "Ready for review");
		await browser.click("[data-tree-action=cleanup]");
		await browser.wait('document.querySelector("[data-worktree=removed]")!==null');
		assert.equal(git("branch", "--format=%(refname:short)"), "main");
		assert.equal(git("worktree", "list", "--porcelain").match(/^worktree /gm)?.length, 1);
		assert.deepEqual(browser.errors, []);
		assert.deepEqual(server.errors, []);
	} finally {
		await w.close();
	}
});

it("a Swarm link reopens the archived run without replacing the current board", { skip: BROWSER_SKIP }, async () => {
	const w = await codingWorld(DESKTOP, "dark", "owner", [ANSWER, "examples/swarm-board"]);
	try {
		const { browser, server } = w.page;

		const tool = "tools.pi__subagents__tools__swarm";
		const provider = await testModelProvider(
			server,
			{
				workspace: w.pi,
				by: await owner(server, context),
				script: [
					"[done] Ready.",
					"OK.",
					callAnswer("codemode", {
						code: `await ${tool}({action:"start",goal:"First review",workers:[{name:"audit",task:"Review the first draft."}]});
 await tools.pi__subagents__tools__swarm_wait({since:1});
 await ${tool}({action:"overview",layout:{sections:["progress","summary"],compact:true,fields:["risk","result"],focus:"Evidence first"}});
 await ${tool}({action:"finish",summary:"First review finished."});return await ${tool}({action:"start",goal:"Second review",workers:[{name:"audit",task:"Review the second draft."}]})`,
					}),
					"Second review started.",
					"Ready.",
				],
			},
			context,
		);
		const model = { provider, model: ids.model("faux-1"), thinking: "off" } as const;
		await asAgents(server.host, w.deployFix, (agent, ctx) => agent.setModel!({ model }, ctx), context);
		await answer(w, w.deployFix, 1000);
		await answer(w, w.deployFix, 2000);
		await w.page.open(host.address(w));
		await browser.wait(`document.querySelector("${host.root} [data-composer]")!==null`);
		await browser.click(`${host.root} [data-message]`);
		await browser.call("Input.insertText", { text: "/swarm Review two drafts in sequence" });
		await browser.click(`${host.root} [data-composer-send]`);
		await browser.wait('document.querySelectorAll("[data-swarm-open]").length===2');
		await browser.wait('document.querySelectorAll("[data-swarm-status]").length===1');
		assert.ok(
			await browser.evaluate(
				`document.querySelector('[data-swarm-open="2"]').parentElement.querySelector("[data-swarm-status]")!==null`,
			),
		);
		assert.match(await browser.text('[data-swarm-brief="1"]'), /Review the first draft/);
		assert.match(await browser.text('[data-swarm-brief="2"]'), /Review the second draft/);
		await browser.click('[data-swarm-open="1"]');
		await browser.wait(
			'document.querySelector("[data-swarm=finished] header option:checked")?.textContent==="First review"',
		);
		await browser.wait('document.querySelector("[data-highlights]")?.textContent.includes("First review finished.")');
		assert.match(await browser.text("[data-swarm-view]"), /Evidence first/);
		assert.equal(
			await browser.evaluate('document.querySelectorAll("[data-overview-section][data-compact]").length'),
			2,
		);
		assert.deepEqual(
			await browser.evaluate(
				'Array.from(document.querySelectorAll("[data-overview-section]"),e=>e.dataset.overviewSection)',
			),
			["progress", "summary"],
		);
		await browser.click("[data-save-default]");
		await browser.wait('document.querySelector("[data-reset-default]")!==null');
		await browser.click("[data-highlights] button");
		await browser.wait('document.querySelector("[data-focused=true] [data-swarm-seq]")!==null');
		await browser.click("[data-swarm-tab=members]");
		await browser.wait('document.querySelector("[data-swarm-view=members]")?.textContent.includes("@audit")');
		assert.doesNotMatch(await browser.text("[data-swarm-view=members]"), /faux-1/);
		await browser.click('[data-swarm-open="2"]');
		await browser.wait(
			'document.querySelector("[data-swarm=live] header option:checked")?.textContent==="Second review"',
		);
		assert.equal(await browser.evaluate('document.querySelectorAll("[data-swarm]").length'), 1);
		await browser.wait('document.querySelector("[data-reset-default]")!==null');
		assert.deepEqual(
			await browser.evaluate(
				'Array.from(document.querySelectorAll("[data-overview-section]"),e=>e.dataset.overviewSection)',
			),
			["progress", "summary"],
		);
		await browser.click("[data-reset-default]");
		await browser.wait('document.querySelectorAll("[data-overview-section]").length===4');
		await browser.click("[data-swarm-tab=members]");
		await browser.wait('document.querySelector("[data-swarm-view=members]")?.textContent.includes("faux-1")');
		// Even a matching name does not make an ordinary subagent part of an archived team.
		await server.host.root(async (ctx) => {
			const writer = await ctx.get(TranscriptAnswer, { session: w.deployFix });
			const conversation = await writer.branch({}, ctx);
			await asAgents(
				server.host,
				w.deployFix,
				(agent, actx) => agent.addAgent!({ conversation, name: "swarm-1-outsider" }, actx),
				ctx,
			);
		}, context);
		// A starting agent shows a count. Its identity is available in the roster in every state.
		await browser.wait('document.querySelector("[data-subagents-summary]")!==null');

		await browser.click("[data-subagents-summary]");
		await browser.wait(
			"document.querySelector('[data-subagents-list] [data-subagents-row=\"swarm-1-outsider\"]')!==null",
		);
		assert.equal(
			await browser.evaluate('document.querySelectorAll("[data-subagents-list] [data-subagents-row]").length'),
			1,
		);
		assert.deepEqual(browser.errors, []);
		assert.deepEqual(server.errors, []);
	} finally {
		await w.close();
	}
});

it("finish freezes one Swarm link before the final summary across reload", { skip: BROWSER_SKIP }, async () => {
	const w = await codingWorld(DESKTOP, "light", "owner", [ANSWER]);
	try {
		const { browser, server } = w.page;
		await browser.call("Page.addScriptToEvaluateOnNewDocument", {
			source: 'Object.defineProperty(Navigator.prototype, "languages", { get: () => ["zh-CN"] })',
		});
		const provider = await testModelProvider(
			server,
			{
				workspace: w.pi,
				by: await owner(server, context),
				script: [
					"Evidence.\n[done] Ready.",
					"OK.",
					callAnswer("codemode", {
						code: 'await tools.pi__subagents__tools__swarm({action:"start",goal:"Check notes",workers:[{name:"reader",task:"Review notes",channel:"review"}]});return await tools.pi__subagents__tools__swarm_wait({since:1})',
					}),
					callAnswer("codemode", {
						code: 'return await tools.pi__subagents__tools__swarm({action:"finish",summary:"Checks complete"})',
					}),
					"Final review summary.",
				],
			},
			context,
		);
		const model = { provider, model: ids.model("faux-1"), thinking: "off" } as const;
		await asAgents(server.host, w.deployFix, (agent, ctx) => agent.setModel!({ model }, ctx), context);
		await answer(w, w.deployFix, 1000);
		await answer(w, w.deployFix, 2000);
		await w.page.open(host.address(w));
		await browser.wait(`document.querySelector("${host.root} [data-composer]")!==null`);
		await browser.click(`${host.root} [data-message]`);
		await browser.call("Input.insertText", { text: "/swarm Check notes" });
		await browser.click(`${host.root} [data-composer-send]`);
		for (const reload of [false, true]) {
			if (reload) await browser.call("Page.reload", {});
			await browser.wait(
				'Array.from(document.querySelectorAll("[data-transcript-answer]")).some(el=>el.textContent.includes("Final review summary."))',
			);
			await browser.wait(
				'document.querySelectorAll("[data-swarm-open]").length===1 && !document.querySelector("[data-swarm-status]")',
			);
			await browser.wait(
				'Array.from(document.querySelectorAll("[data-transcript-answer=final]")).some(el=>el.textContent.includes("Final review summary.")&&el.querySelector("[data-transcript-answer-foot]"))',
			);
			await browser.wait('document.querySelector("[data-transcript-user=own] [data-transcript-actions]")!==null');
			await frames(browser, 36);
			assert.ok(
				await browser.evaluate(
					'document.querySelector("[data-swarm-open]").getBoundingClientRect().bottom < Array.from(document.querySelectorAll("[data-transcript-answer]")).find(el=>el.textContent.includes("Final review summary.")).getBoundingClientRect().top',
				),
			);
			assert.equal(await browser.evaluate('document.querySelectorAll("[data-transcript-user=subagent]").length'), 0);
			assert.equal(await browser.evaluate('document.querySelectorAll("[data-transcript-activity]").length'), 1);
			assert.equal(await browser.evaluate('document.querySelectorAll("[data-swarm-brief]").length'), 1);
			assert.match(await browser.text("[data-swarm-brief]"), /Check notes.*reader.*Review notes/s);
			await browser.wait('document.querySelector("[data-swarm=finished] [data-tasks]")!==null');
			assert.equal(await browser.evaluate('document.querySelectorAll("[data-swarm-threads]").length'), 0);
			if (!reload) await browser.screenshot(`${SHOTS}/swarm-complete.png`);
		}
		await browser.click("[data-transcript-activity]");
		await browser.wait('document.querySelector("[data-transcript-steps] [data-step]")!==null');
		assert.equal(
			await browser.evaluate('document.querySelectorAll("[data-transcript-steps] [data-step]").length'),
			2,
		);
		assert.deepEqual(browser.errors, []);
		assert.deepEqual(server.errors, []);
	} finally {
		await w.close();
	}
});
