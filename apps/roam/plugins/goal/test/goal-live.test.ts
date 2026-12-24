// Opt-in paid verification. The worker, request delivery, Swarm and final review run in a disposable workspace.
// Force the first turn to yield early and damage one candidate in transit. Never supply a review verdict.
import assert from "node:assert/strict";
import { it, type TestContext } from "node:test";
import type { AssistantMessage, FauxResponseFactory } from "@earendil-works/pi-ai";
import { BACKGROUND_CONTEXT as ctx, Request, type RequestId } from "@earendil-works/pi-roam/v1";
import { owner, ROOT_CONVERSATION } from "@earendil-works/pi-roam/v1/testing";
import { type EntryId, loadProvider } from "@earendil-works/pi-roam/v1/worker";
import { eventually } from "../../../test/until.ts";
import { running } from "../contract.ts";
import { setup } from "./fixture.ts";

const live = process.env.AMAZME_LIVE_GOAL === "1";
const key = live ? process.env.DEEPSEEK_API_KEY : undefined;
if (live) delete process.env.DEEPSEEK_API_KEY;
const gate = { skip: !live, timeout: 240000 };

function text(m: AssistantMessage) {
	return m.content
		.map((c) => (c.type === "text" ? c.text : ""))
		.join("")
		.trim();
}

async function world(t: TestContext, team: boolean) {
	const apiKey = key;
	const provider = await loadProvider("deepseek");
	const model = provider?.getModels().find((m) => m.id === "deepseek-flash");
	assert.ok(apiKey && provider && model?.baseUrl === "https://api.deepseek.com");
	const w = await setup(t, team ? ["swarm", "subagents"] : [], true);
	const limit = team ? 26 : 12;
	let calls = 0;
	const trace = {
		early: false,
		continued: false,
		damaged: false,
		repair: false,
		members: 0,
		reviews: [] as boolean[],
	};
	t.after(() =>
		t.diagnostic(
			`DeepSeek Goal: ${calls}/${limit} requests. ${trace.reviews.length} reviews, ${trace.members} member turns`,
		),
	);
	const step: FauxResponseFactory = async (req, opts) => {
		const safe = JSON.stringify(req)
			.replaceAll(w.server.home, "/sandbox")
			.replaceAll(process.env.HOME!, "/home/test");
		assert.ok(!safe.includes(apiKey) && !safe.includes("/Users/"));
		const data: typeof req = JSON.parse(safe);
		const review =
			data.messages[0]?.role === "system" &&
			String(data.messages[0].content).includes("Independent completion auditor");
		const member =
			!review &&
			!data.messages.some((m) => m.role === "system" && m.sections?.goal) &&
			safe.includes("you are @alpha");
		if (review) {
			assert.equal(data.messages.length, 2);
			assert.doesNotMatch(safe, /toolsAdded/);
			const evidence = data.messages[1];
			assert.ok(evidence?.role === "user" && typeof evidence.content === "string");
			const reviewInput = JSON.parse(evidence.content);
			if (team) {
				assert.ok(reviewInput.amendments.includes("JSON"));
				assert.equal(reviewInput.interviews.length, 1);
				assert.partialDeepStrictEqual(reviewInput.interviews[0], { status: "resolved", answer: { text: "JSON" } });
				assert.equal(reviewInput.swarm.reports.length, 1);
				assert.match(
					reviewInput.swarm.reports.find((r: { agent: string }) => r.agent === "alpha")?.text ?? "",
					/481/,
				);
			}
			assert.equal(reviewInput.answer.includes("TRUNCATED"), trace.reviews.length === 0);
		}
		if (member) trace.members++;
		const first = calls === 0 && !team;
		for (const m of data.messages) {
			if (first && m.role === "system") delete m.toolsAdded;
			if (m.role === "assistant") Object.assign(m, { api: model.api, model: model.id, provider: model.provider });
		}
		if (safe.includes("[Goal check]")) trace.continued = true;
		if (safe.includes("[Goal review]")) trace.repair = true;
		let requestNumber = 0;
		const response = await provider
			.streamSimple(model, data, {
				apiKey,
				maxTokens: 1400,
				maxRetries: 0,
				timeoutMs: 45000,
				...(opts?.signal ? { signal: opts.signal } : {}),
				fetch: async (url, init) => {
					const target = new URL(url instanceof globalThis.Request ? url.url : String(url));
					assert.equal(target.origin, model.baseUrl);
					assert.ok(calls < limit, "DeepSeek request limit reached");
					requestNumber = ++calls;
					return fetch(url, { ...init, redirect: "error" });
				},
			})
			.result();
		assert.notEqual(response.stopReason, "error", "DeepSeek request failed");
		if (first) trace.early = response.stopReason === "stop";
		if (review) {
			const verdict = JSON.parse(text(response).replace(/^\x60{3}(?:json)?\s*|\s*\x60{3}$/gi, ""));
			if (!verdict.pass) assert.match(verdict.reason, /TRUNCATED|LIME-731|截断/i);
			trace.reviews.push(verdict.pass);
		}
		for (const c of response.content) {
			if (c.type !== "toolCall") continue;
			assert.ok(!review && (c.name === "goal_update" || (team && c.name === "codemode")));
		}
		t.diagnostic(
			`#${requestNumber} ${review ? "review" : member ? "member" : "main"} ${response.content.flatMap((c) => (c.type === "toolCall" ? [c.name === "goal_update" ? String(c.arguments.action) : c.name] : [])).join(",") || response.stopReason}`,
		);
		if (
			!member &&
			!review &&
			!trace.damaged &&
			response.stopReason === "stop" &&
			text(response).includes("LIME-731") &&
			data.messages.some((m) => m.role === "system" && m.sections?.goal_progress?.includes('"submitted":true'))
		) {
			trace.damaged = true;
			for (const c of response.content) if (c.type === "text") c.text = c.text.replaceAll("LIME-731", "TRUNCATED");
		}
		return response;
	};
	const checked: FauxResponseFactory = async (...args) => {
		try {
			return await step(...args);
		} catch (e) {
			t.diagnostic(`error ${e instanceof Error ? e.message.replaceAll(apiKey, "***").slice(0, 210) : "unknown"}`);
			throw e;
		}
	};
	w.h.respond(Array.from({ length: limit }, () => checked));
	async function final() {
		const g = (
			await eventually(w.read, (b) => !!b.current && (!running(b.current) || !!b.current.question || calls >= limit))
		).current!;
		assert.equal(g.phase, "complete", `${g.phase} after ${g.turns} rounds: ${g.note}`);
		const open = await w.h.harness(ctx);
		const answer = await open.durable.commit((tx) => tx.entry(g.answer as EntryId), ctx);
		const message = answer?.model?.[0];
		assert.ok(message?.role === "assistant");
		return { g, answer: text(message) };
	}
	return { ...w, trace, final };
}

it("DeepSeek automatic continuation and repair of a damaged submission", gate, async (t) => {
	const { send, trace, final } = await world(t, false);
	await send(
		"/goal --review strict --rounds 10 -- 做一次纯文本交付。最终答复必须精确等于 JSON|481|LIME-731，不得省略或更改任何字符，不加解释。只允许一条 proof=answer 的验收项。仅用 goal_update。若第一轮无工具，只回复准备中，恢复后继续。",
	);
	const done = await final();
	assert.equal(done.answer, "JSON|481|LIME-731");
	assert.ok(trace.early && trace.continued);
	assert.ok(trace.damaged && trace.repair);
	assert.deepEqual(trace.reviews, [false, true]);
	assert.equal(done.g.rejections, 1);
	assert.equal(done.g.revision, 2);
});

it("DeepSeek guided recovery, Swarm handoff and independent rejection and repair", gate, async (t) => {
	const { server, h, read, send, trace, final } = await world(t, true);
	await send(
		"/goal --guided --review strict --rounds 21 -- /swarm 交付一行虚构产品的导出标签。先通过 codemode 用 return await tools.pi__things__workspace__ask 和 interview:true 询问格式（CSV 或 JSON），只问一次，收到回答即确认。然后按实际交付要求设定验收项，启动唯一的只读 reviewer 成员 alpha，让它心算 37×13，以 [done] 开头返回结果。等它实际回报后通过 swarm 的 finish 关闭看板，摘要写明结果。最终答复必须精确为 所选大写格式|乘积数字|LIME-731，不要省略任何字段，不要其他文字。只用 goal_update 与上述访谈和 tools.pi__subagents__tools__ 前缀的 swarm、swarm_wait、read_board。禁止文件和 Git 操作。若工具暂时不可用，仅简短说明进度，恢复后继续。",
	);
	const waiting = (await read()).current!;
	assert.equal(waiting.phase, "waiting", waiting.note);
	assert.ok(waiting.question);
	const asked = waiting.receipts.filter((r) => r.operation === "interview");
	assert.equal(asked.length, 1);
	const { durable } = await h.harness(ctx);
	const receipt = await durable.commit((tx) => tx.entry(asked[0]!.id as EntryId), ctx);
	const tool = receipt?.model?.[0];
	assert.ok(tool?.role === "toolResult");
	const request = waiting.question as RequestId;
	const by = await owner(server, ctx);
	const answer = { text: "JSON" };
	await server.host.root(
		async (root) => {
			const ref = await root.get(Request, { request });
			const view = await ref.read!({}, root);
			assert.partialDeepStrictEqual(view.input, { interview: true });
			assert.match(JSON.stringify(view.input), /JSON/);
			assert.equal((await ref.answer!({ answer }, root))?.kind, "resolved");
		},
		ctx,
		{ principal: by },
	);
	await h.restart(ctx);
	assert.equal(
		(
			await h.deliver(
				{
					kind: "settled",
					conversation: ROOT_CONVERSATION,
					request,
					toolCall: tool.toolCallId,
					status: "resolved",
					answer,
				},
				ctx,
			)
		).kind,
		"delivered",
	);
	const done = await final();
	assert.equal(done.answer, "JSON|481|LIME-731");
	assert.equal(done.g.team, 1);
	assert.ok(trace.members > 0);
	assert.ok(trace.damaged && trace.repair);
	assert.deepEqual(trace.reviews, [false, true]);
	assert.equal(done.g.rejections, 1);
	assert.ok(done.g.amendments.includes("JSON"));
});
