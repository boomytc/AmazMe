// Opt-in paid browser smoke test. The isolated session has only one configured model provider.
import assert from "node:assert/strict";
import { it } from "node:test";
import { BACKGROUND_CONTEXT as context, until } from "@earendil-works/pi-roam/v1";
import { flowOf } from "@earendil-works/pi-roam/v1/auth";
import { builtInKindOf, ModelProvider } from "@earendil-works/pi-roam/v1/providers";
import { CredentialSignIns } from "@earendil-works/pi-roam/v1/server/auth";
import { BROWSER_SKIP, DESKTOP, ids, owner, SHOTS } from "@earendil-works/pi-roam/v1/testing";
import { loadProvider } from "@earendil-works/pi-roam/v1/worker";
import { codingWorld } from "../../../test/coding-world.ts";
import { asAgents } from "../../../test/sessions-server.ts";
import { subagentTool } from "../names.ts";
import { HOSTS, shown } from "./page-world.ts";

it(
	"delegates twice with DeepSeek Flash and opens both tabs, the handoff and the tree",
	{
		skip: BROWSER_SKIP || process.env.AMAZME_LIVE_SUBAGENTS !== "1",
		timeout: 150000,
	},
	async () => {
		const key = process.env.DEEPSEEK_API_KEY;
		delete process.env.DEEPSEEK_API_KEY;
		assert.ok(key);
		const provider = await loadProvider("deepseek");
		const id = ids.model("deepseek-flash");
		assert.equal(provider?.getModels().find((m) => m.id === id)?.baseUrl, "https://api.deepseek.com");
		const kind = builtInKindOf("deepseek");
		assert.ok(kind);
		const w = await codingWorld(DESKTOP, "dark", "owner", [], ["tools"]);
		try {
			const { browser, server } = w.page;
			const host = HOSTS[1]!;
			const by = await owner(server, context);
			const signIns = await server.host.get(CredentialSignIns, { person: by.person }, context);
			const attempt = await signIns
				.hold({ flow: flowOf(kind), credential: { type: "api_key", key } }, context)
				.finally(() => signIns.release());
			const made = await w.store((store) =>
				store.make(
					{
						kind: kind.name,
						name: "DeepSeek",
						workspace: w.pi,
						input: { attempt },
						by: { kind: "person", person: by.person },
					},
					context,
				),
			);
			const model = { provider: ids.thing(made, ModelProvider), model: id, thinking: "high" as const };
			await asAgents(server.host, w.deployFix, (agent, ctx) => agent.setModel!({ model }, ctx), context);
			await browser.call("Page.addScriptToEvaluateOnNewDocument", {
				source: 'Object.defineProperty(Navigator.prototype, "languages", { get: () => ["zh-CN"] })',
			});
			await w.page.open(host.address(w, ""));
			await browser.wait(shown(`${host.root} [data-message]`));
			const handoff = {
				additionalContext: "两批订单分别为 37 件和 19 件。",
				validation: "列出两个小计和总金额。",
				priorAttempt: "上次只计算了第一批。",
			};
			const spawn = subagentTool("spawn");
			const task = `请只委派一次，调用 tools.${spawn}，参数为 ${JSON.stringify({
				name: "Reviewer",
				wait: true,
				task: "用 codemode 计算 37×13+19×7，用中文表格报告订单明细，再逐项写出独立验算过程并核对上次报告。不再委派。",
				handoff,
			})}。等 Reviewer 回答后直接用中文汇报，不要重试或另建代理。`;
			await browser.click(`${host.root} [data-message]`);
			await browser.call("Input.insertText", {
				text: `请只创建一个名为 Lead 的子代理，使用 wait=true。收到结果后用中文汇报总额。把下面整段任务原样交给 Lead 执行。\n${task}`,
			});
			await browser.click(`${host.root} [data-composer-send]`);
			const card = (name: string) => `[data-subagent-card-open="${name}"]`;
			const final = `${host.root} [data-transcript-answer=final]:not([data-subagents-pane] *)`;
			const expectLaunch = async (selector: string) => {
				await browser.wait(`${shown(selector)} || ${shown(final)}`);
				const names = await browser.evaluate<string[]>(
					'Array.from(document.querySelectorAll("[data-subagent-card-open]"), e => e.dataset.subagentCardOpen)',
				);
				assert.ok(await browser.evaluate(shown(selector)), `Expected ${selector}, saw ${names.join(", ")}`);
			};
			await expectLaunch(`${card("Lead")} [data-agent-state="running"]`);
			await browser.click(card("Lead"));
			await expectLaunch(`[data-subagents-pane] ${card("Reviewer")}`);
			await browser.click("[data-subagents-summary]");
			const toggle = '[data-subagents-children="Lead"]';
			await browser.wait(shown(toggle));
			await browser.click(toggle);
			const child = '[data-subagents-branch="Lead"] [data-subagents-row="Reviewer"] button';
			await browser.wait(shown(child));
			// The spinner animates until completion, so only wait for the popover itself to appear.
			await browser.wait('getComputedStyle(document.querySelector("[data-subagents-list]")).opacity === "1"');
			assert.ok(await browser.evaluate(shown('[data-subagents-stop="Lead"]')));
			assert.equal(await browser.text('[data-subagents-count="running"]'), "1 个正在运行");
			await browser.screenshot(`${SHOTS}/subagents-running.png`);
			await browser.click(child);
			await browser.wait(shown("[data-subagents-pane] [data-parent-work]"));
			await browser.wait(shown(final));
			assert.match(await browser.text(final), /614/);
			await asAgents(
				server.host,
				w.deployFix,
				async (agent, ctx) => {
					const { rows } = await until(agent.subagents, () => true, ctx);
					assert.equal(rows.length, 2);
					const lead = rows.find((r) => r.name === "Lead")!;
					const review = rows.find((r) => r.name === "Reviewer")!;
					assert.equal(review.parent, lead.conversation);
					assert.equal(lead.model?.model, id);
					assert.equal(review.model?.model, id);
					assert.equal(lead.model?.thinking, model.thinking);
					assert.equal(review.model?.thinking, model.thinking);
				},
				context,
			);
			const reviewer =
				'document.querySelector("[data-subagents-pane] [data-transcript]")?.textContent.includes("614")';
			await browser.wait(reviewer);
			const work = "[data-subagents-pane] [data-parent-work]";
			const message = `${work} [data-parent-message]`;
			await browser.wait(shown('[data-subagents-summary-state="resting"]'));
			assert.ok(await browser.evaluate(`!document.querySelector("${work}").open`));
			await browser.click(`${work} > summary`);
			await browser.wait(shown(`${message} > summary`));
			assert.ok(await browser.evaluate(`!document.querySelector("${message}").open`));
			await browser.click(`${message} > summary`);
			await browser.wait(shown(`${message} [data-transcript-markdown]`));
			const brief = await browser.evaluate<string>(`document.querySelector("${message}").textContent`);
			for (const text of ["Task", "Additional Context", "Validation & Deliverables", ...Object.values(handoff)])
				assert.ok(brief.includes(text), text);
			await browser.settled(`${message} > summary`);
			assert.ok(
				await browser.evaluate(`(() => {
				const header = document.querySelector("${work} > summary");
				return header.getBoundingClientRect().top >= header.closest("[data-transcript-scroller]").getBoundingClientRect().top;
			})()`),
				"expanding a long assignment keeps its heading visible",
			);
			await browser.screenshot(`${SHOTS}/subagents-handoff.png`);
			await browser.click(`${message} > summary`);
			await browser.click(`${work} > summary`);
			await browser.wait(reviewer);
			const tabs = '[...document.querySelectorAll("[data-pane-tab]")]';
			await browser.wait(`["Lead","Reviewer"].every(name => ${tabs}.some(tab => tab.textContent.includes(name)))`);
			await browser.click("[data-subagents-summary]");
			await browser.wait(shown(toggle));
			await browser.click(toggle);
			await browser.wait(shown(child));
			await browser.settled("[data-subagents-list]");
			await browser.screenshot(`${SHOTS}/subagents-tree.png`);
			await browser.click('[data-subagents-row="Lead"] button');
			await browser.wait(shown(`[data-subagents-pane] ${card("Reviewer")}`));
			await browser.click(`[data-subagents-pane] ${card("Reviewer")}`);
			await browser.wait(reviewer);
			assert.equal(await browser.evaluate(`${tabs}.filter(tab => tab.textContent.includes("Reviewer")).length`), 1);
			assert.deepEqual(browser.errors, []);
			assert.deepEqual(server.errors, []);
		} finally {
			await w.close();
		}
	},
);
