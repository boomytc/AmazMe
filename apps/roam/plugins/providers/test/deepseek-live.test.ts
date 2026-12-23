// Opt in explicitly. Only generated prompts go to DeepSeek, with no tools or user profile attached.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { it } from "node:test";
import { openNodeSqliteDatabase } from "@earendil-works/chord/sqlite/node";
import { BACKGROUND_CONTEXT as ctx, openStore, sqliteBackend } from "@earendil-works/pi-roam/v1";
import { createModels, createRegistry, Harness, loadProvider, StoreStorage } from "@earendil-works/pi-roam/v1/worker";
import type { InterfaceHeld } from "@earendil-works/pi-roam/v1/worker/harness";
import type { ModelProvider, ProviderId } from "../contract.ts";
import { heldProvider } from "../held-provider.ts";
import { modelsSource } from "./provider-source.ts";

it(
	"retains a decision across a long DeepSeek conversation, compaction and SQLite reopen",
	{
		skip: process.env.AMAZME_LIVE_DEEPSEEK !== "1",
		timeout: 300_000,
	},
	async (t) => {
		const apiKey = process.env.DEEPSEEK_API_KEY;
		assert.ok(apiKey, "Set DEEPSEEK_API_KEY for the paid live test");
		const loaded = await loadProvider("deepseek");
		assert.ok(loaded);
		const code = loaded;
		const provider = "test-deepseek" as ProviderId;
		const catalog = code.getModels().find((m) => m.id === "deepseek-flash");
		assert.ok(catalog);
		assert.equal(catalog.baseUrl, "https://api.deepseek.com");
		const model = { ...catalog, provider };
		const folder = await mkdtemp(join(tmpdir(), "amazme-long-chat-"));
		const decision = randomUUID().slice(0, 8);
		const held = {
			thing: provider,
			kind: "pi.providers.deepseek",
			ref: {
				info: { value: { providerName: "DeepSeek", status: "signedIn" } },
				promptCache: { value: { retention: "short", warm: false } },
				authorize: async () => ({ auth: { apiKey } }),
			},
		} as unknown as InterfaceHeld<typeof ModelProvider>;
		let requests = 0;
		async function run(reopen: boolean) {
			const models = createModels();
			models.setProvider(
				heldProvider(held, {
					...modelsSource(() => [model]),
					code: async () => code,
					definition: (_provider, id) =>
						id === model.id ? { kind: "bound", model, revision: "v1", headers: undefined } : undefined,
					dispatchable: () => true,
					sent: () => {
						requests++;
					},
				}),
			);
			const store = await openStore(sqliteBackend(await openNodeSqliteDatabase(join(folder, "store.sqlite"))), ctx);
			try {
				const harness = await Harness.open(
					await StoreStorage.open(store, "harness", ctx),
					{
						models,
						registry: createRegistry(),
						settings: { compaction: { keepRecentTokens: 512 } },
					},
					ctx,
				);
				try {
					const root = await harness.root(
						ctx,
						reopen ? undefined : { agent: { model: { provider, modelId: model.id }, thinkingLevel: "off" } },
					);
					const send = async (content: string) => {
						const result = await (await root.submit({ type: "input", content }, ctx)).wait(ctx);
						assert.equal(result.status, "done");
						const last = (await root.context(ctx)).messages.at(-1);
						assert.ok(last?.role === "assistant" && last.stopReason === "stop");
						return last.content
							.map((block) => (block.type === "text" ? block.text : ""))
							.join("")
							.trim();
					};
					const recall =
						"What is the exact permanent project code set at the beginning? Reply with the code only.";
					if (reopen) {
						const history = await root.context(ctx);
						assert.ok(history.head);
						assert.ok(JSON.stringify(history.head.model).includes(decision));
						assert.equal(await send(recall), decision);
						return;
					}
					await send(
						`This is a synthetic test. The permanent project code is ${decision}. Keep this decision for all later turns. Reply OK.`,
					);
					for (let n = 1; n <= 24; n++) {
						if (n === 17) assert.equal(await send(recall), decision);
						const rows = Array.from(
							{ length: 40 },
							(_, i) => `row ${n}-${i}: rain ${(n * 41 + i) % 101} mm, station west, status normal.`,
						).join("\n");
						const answer = await send(
							`Batch ${n}. Discard this temporary weather data after reading.\n${rows}\nAcknowledge only with BATCH-${n}.`,
						);
						assert.ok(answer.includes(`BATCH-${n}`));
					}
					const count = (await root.context(ctx)).messages.length;
					const compact = await root.compact("Keep the permanent project code verbatim. Omit weather data.", ctx);
					const task = await harness.waitForTask(compact, ctx);
					assert.equal(task.state.outcome.status, "completed");
					const reduced = await root.context(ctx);
					assert.ok(reduced.messages.length < count);
					t.diagnostic(`Active messages before and after compaction: ${count} -> ${reduced.messages.length}`);
				} finally {
					await harness.close(ctx);
				}
			} finally {
				await store.close(ctx);
			}
		}
		try {
			await run(false);
			await run(true);
			assert.ok(requests >= 28);
			t.diagnostic(`DeepSeek requests: ${requests}`);
		} finally {
			await rm(folder, { recursive: true, force: true });
		}
	},
);
