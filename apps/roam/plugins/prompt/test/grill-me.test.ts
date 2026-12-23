// The built-in interview and an optional user override use the same slash expander.

import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { it } from "node:test";
import { fileURLToPath } from "node:url";

import { BACKGROUND_CONTEXT as ctx, until, uuidv7 } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { INPUT_ENTRY, inputMentions } from "@earendil-works/pi-roam/v1/harness";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import {
	ids,
	owner,
	ROOT_CONVERSATION,
	TEST_MODEL_PROVIDER,
	testHarness,
	testServer,
} from "@earendil-works/pi-roam/v1/testing";
import { fauxAssistantMessage, fauxText } from "@earendil-works/pi-roam/v1/worker";
import { Expansion } from "@earendil-works/pi-roam/v1/worker/mentions";

const plugins = ["prompt", "mentions", "environments"].map((name) =>
	fileURLToPath(new URL(`../../${name}/`, import.meta.url)),
);
const say = (text: string) => fauxAssistantMessage([fauxText(text)]);
it("reserves /grill-me once and keeps the local /skill:grill-me accessible across restart", async (t) => {
	const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
	const dir = join(server.home, "project");
	await mkdir(join(dir, ".git"), { recursive: true });
	const local = join(dir, ".pi/skills/grill-me");

	await mkdir(local, { recursive: true });
	await writeFile(join(local, "SKILL.md"), "---\ndescription: Local skill.\n---\nCustom interview");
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
	const { person } = await owner(server, ctx);
	async function send(text: string) {
		h.respond([say("OK")]);
		const harness = await h.harness(ctx);
		await h.host.root(async (context) => {
			const expansion = await context.get(Expansion, {});
			await harness.submit(
				undefined,
				{
					text,
					requestId: uuidv7(),
					author: { kind: "person", person, name: "Tester" },
					mentions: (deadline, c) =>
						expansion.expand({ conversation: ROOT_CONVERSATION, text, mentions: [], deadline }, c),
				},
				context,
			);
		}, ctx);
		await harness.durable.waitForIdle(ctx);
		const root = await harness.durable.root(ctx);
		const entry = (await root.entries({ order: "ascending" }, 100, undefined, ctx)).items
			.filter((e) => e.kind === INPUT_ENTRY)
			.at(-1)!;
		assert.equal(inputMentions(entry).length, 1);
		return JSON.stringify(entry.model);
	}
	const native = await send("/grill-me Review");
	assert.equal(native.match(/Ask exactly one short question/g)?.length, 1);
	assert.doesNotMatch(native, /Custom interview/);
	assert.match(native, /tools\.pi__things__workspace__ask/);
	await h.restart(ctx);
	assert.match(await send("/grill-me Review"), /Ask exactly one short question/);
	const custom = await send("/skill:grill-me Review");
	assert.match(custom, /Custom interview/);
	assert.doesNotMatch(custom, /Ask exactly one short question/);
});
