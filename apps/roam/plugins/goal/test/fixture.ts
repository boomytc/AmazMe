// A disposable workspace with a real worker. Only the model transport is supplied by each case.
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import type { TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { BACKGROUND_CONTEXT as ctx, until, uuidv7 } from "@earendil-works/pi-roam/v1";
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
import { Expansion } from "@earendil-works/pi-roam/v1/worker/mentions";
import { Goals } from "../doc.ts";
export async function setup(t: TestContext, extra: string[] = [], guarded = false) {
	const guards = guarded ? [fileURLToPath(new URL("../../../test/plugins/goal-live-guard/", import.meta.url))] : [];
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER, ...guards] }, ctx);
	await mkdir(join(server.home, ".git"));
	const one = await server.host.get(OneThing, { kind: ThisDevice.name }, ctx);
	const machine = (await until(one.thing, (v) => v !== "", ctx)) as MachineId;
	one.release();
	const plugins = ["goal", "prompt", "mentions", "environments", ...extra].map((name) =>
		fileURLToPath(new URL(`../../${name}/`, import.meta.url)),
	);
	const h = await testHarness(
		server,
		{
			plugins: [...plugins, ...guards],
			location: { machine, folder: ids.folder(server.home) },
			settings: "agent thing",
		},
		ctx,
	);
	t.after(async () => {
		try {
			await h.close(ctx);
		} finally {
			await server.close(ctx);
		}
	});
	const { person } = await owner(server, ctx);
	async function send(text: string, requestId = uuidv7()) {
		const open = await h.harness(ctx);
		return h.host.root(async (context) => {
			const expansion = await context.get(Expansion, {});
			return open.submit(
				undefined,
				{
					text,
					author: { kind: "person", name: "Tester", person },
					requestId,
					mentions: (deadline, c) =>
						expansion.expand({ conversation: ROOT_CONVERSATION, text, mentions: [], deadline }, c),
				},
				context,
			);
		}, ctx);
	}
	async function read() {
		const { durable } = await h.harness(ctx);
		await durable.waitForIdle(ctx);
		const root = await durable.root(ctx);
		return (await durable.snapshot(Goals, root.id, ctx))!;
	}
	return { h, send, read, server };
}
