// Opt in to a bounded paid interview in a synthetic workspace.

import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { it } from "node:test";
import { fileURLToPath } from "node:url";
import type { FauxResponseFactory } from "@earendil-works/pi-ai";
import { BACKGROUND_CONTEXT as ctx, Request, type RequestId, until, uuidv7 } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import {
	ids,
	owner,
	ROOT_CONVERSATION,
	TEST_MODEL_PROVIDER,
	testHarness,
	testServer,
} from "@earendil-works/pi-roam/v1/testing";
import { fauxAssistantMessage, fauxText, fauxToolCall, loadProvider } from "@earendil-works/pi-roam/v1/worker";
import { Expansion } from "@earendil-works/pi-roam/v1/worker/mentions";
import { placeRequestDelivery } from "../request-delivery.ts";

const plugins = ["prompt", "mentions", "environments"].map((name) =>
	fileURLToPath(new URL(`../../${name}/`, import.meta.url)),
);

// The same session and delivery assertions run offline by default.
function scripted(turn: number, history: string) {
	if (turn === 2 || turn === 4) return fauxAssistantMessage([fauxText("等待回答")]);
	if (turn >= 3) assert.match(history, /JSON/);
	if (turn === 5) {
		assert.match(history, /当前页/);
		return fauxAssistantMessage([fauxText("JSON，当前页")]);
	}
	const input =
		turn === 1
			? { question: "格式？", choices: ["CSV", "JSON"] }
			: { question: "范围？", choices: ["全部", "当前页"] };
	return fauxAssistantMessage(
		[
			fauxToolCall("codemode", {
				code: `return await tools.pi__things__workspace__ask(${JSON.stringify({ ...input, interview: true })})`,
			}),
		],
		{ stopReason: "toolUse" },
	);
}
const live = process.env.AMAZME_LIVE_GRILL === "1";
it(
	`delivers two /grill-me answers across restart (${live ? "DeepSeek" : "scripted"})`,
	{ timeout: 120000 },
	async (t) => {
		const apiKey = live ? process.env.DEEPSEEK_API_KEY : undefined;
		const provider = live ? await loadProvider("deepseek") : undefined;
		const model = provider?.getModels().find((m) => m.id === "deepseek-flash");
		if (live) assert.ok(apiKey && provider && model?.baseUrl === "https://api.deepseek.com");
		const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
		const dir = server.home;
		await mkdir(join(dir, ".git"));
		const one = await server.host.get(OneThing, { kind: ThisDevice.name }, ctx);
		const machine = (await until(one.thing, (v) => v !== "", ctx)) as MachineId;
		one.release();
		const h = await testHarness(
			server,
			{ plugins, location: { machine, folder: ids.folder(dir) }, settings: "agent thing" },
			ctx,
		);
		t.after(async () => {
			try {
				await h.close(ctx);
			} finally {
				await server.close(ctx);
			}
		});

		const by = await owner(server, ctx);
		let calls = 0;
		const tools: string[] = [];
		const step: FauxResponseFactory = async (req, opts) => {
			const sanitized = JSON.stringify(req)
				.replaceAll(server.home, "/sandbox")
				.replaceAll(process.env.HOME!, "/home/test");
			if (!calls) assert.ok(sanitized.includes("Ask exactly one short question"));
			assert.ok(++calls <= 10);
			const result =
				apiKey && provider && model
					? await provider
							.streamSimple(model, JSON.parse(sanitized), {
								apiKey,
								maxTokens: 1300,
								...(opts?.signal ? { signal: opts.signal } : {}),
							})
							.result()
					: scripted(calls, JSON.stringify(req.messages.at(-1)));
			assert.notEqual(result.stopReason, "error", result.errorMessage);
			for (const part of result.content)
				if (part.type === "toolCall") {
					assert.equal(part.name, "codemode");
					const code = String(part.arguments.code);
					if (!code.includes("tools.") && /\bapi\(/.test(code)) continue;

					assert.match(code, /tools\.pi__things__workspace__ask\(/);
					assert.equal(code.match(/\btools\b/g)?.length, 1);
					tools.push(part.id);
				}
			return result;
		};
		h.respond(Array.from({ length: 10 }, () => step));
		const text =
			"/grill-me 仅访谈，不需要代码。为虚构产品设计导出功能，依次确认格式（CSV 或 JSON）和范围（全部或当前页），恰好两题，每次只用一次 return await tools.pi__things__workspace__ask，收到回执立即结束本轮。全部答完后用中文总结选择。";
		const harness = await h.harness(ctx);
		await h.host.root(async (context) => {
			const expansion = await context.get(Expansion, {});
			await harness.submit(
				undefined,
				{
					text,
					requestId: uuidv7(),
					author: { kind: "person", person: by.person, name: "Tester" },
					mentions: (deadline, c) =>
						expansion.expand({ conversation: ROOT_CONVERSATION, text, mentions: [], deadline }, c),
				},
				context,
			);
		}, ctx);
		for (const [i, value] of ["JSON", "当前页"].entries()) {
			let open = await h.harness(ctx);
			await open.durable.waitForIdle(ctx);
			assert.equal(tools.length, i + 1, `requests ${calls} results ${JSON.stringify(h.results()).slice(-200)}`);
			const receipt = h.results().findLast((r) => r.tool === "codemode");
			assert.ok(receipt && !receipt.isError);
			const { request, status } = JSON.parse(
				receipt.text.slice(receipt.text.indexOf("{"), receipt.text.lastIndexOf("}") + 1),
			) as { request: RequestId; status: string };
			assert.equal(status, "open");
			const answer = { text: value };
			await server.host.root(
				async (root) => {
					const ref = await root.get(Request, { request });
					const view = await ref.read!({}, root);
					assert.partialDeepStrictEqual(view.input, { interview: true });
					assert.ok(JSON.stringify(view.input).includes(value));
					assert.equal((await ref.answer!({ answer }, root))?.kind, "resolved");
				},
				ctx,
				{ principal: by },
			);
			if (i === 0) {
				await h.restart(ctx);
				open = await h.harness(ctx);
			}
			const delivered = await placeRequestDelivery(
				open,
				{
					kind: "settled",
					conversation: ROOT_CONVERSATION,
					request,
					toolCall: tools[i]!,
					status: "resolved",
					answer,
				},
				() => false,
				ctx,
			);
			assert.equal(delivered.kind, "delivered");
		}
		const open = await h.harness(ctx);
		await open.durable.waitForIdle(ctx);
		assert.equal(tools.length, 2);
		const entries = await (await open.durable.root(ctx)).entries({ order: "ascending" }, 100, undefined, ctx);
		const answer = entries.items.flatMap((e) => e.model ?? []).findLast((m) => m.role === "assistant");
		assert.match(JSON.stringify(answer?.content), /JSON/);
		assert.match(JSON.stringify(answer?.content), /当前页/);
		assert.deepEqual(h.errors, []);
		if (live) t.diagnostic(`${calls} DeepSeek requests, two separate cards and final choices verified`);
	},
);
