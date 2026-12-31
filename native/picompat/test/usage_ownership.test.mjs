import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { it } from "node:test";
import { HostRpcClient } from "./rpc_client.mjs";

const topic = "usage.context";
const usage = (tokens) => ({ tokens, context_window: 1000 });

async function withUsageProbe(onSubscribe, test) {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "context-mirror-"));
	const extension = path.join(dir, "probe.mjs");
	fs.writeFileSync(extension, `
export default function (pi) {
	pi.registerCommand("peek", {
		description: "Read the synchronous usage mirror",
		async handler(args, ctx) {
			const value = ctx.getContextUsage();
			ctx.ui.notify(args + ":" + JSON.stringify(value?.tokens ?? null), "info");
		}
	});
}`);
	const client = HostRpcClient.spawn({
		mode: "session", env: { HOME: dir, PI_CODING_AGENT_DIR: path.join(dir, "agent") },
	});
	const change = (sessionId, revision, value) => client.notify("state.changed", { sessionId, revision, topic, value });
	const hook = (sessionId, contextUsage) => client.call("session.hook", {
		sessionId, hook: "session_start", event: {}, context: { contextUsage },
	});
	client.onHostCallback("state.subscribe", () => onSubscribe(change));
	let seq = 0;
	async function peek() {
		const args = "read-" + ++seq;
		await client.call("command.execute", { sessionId: "a", name: "peek", args, cwd: dir });
		const cb = await client.waitForCallback((message) =>
			message.method === "ui.notify" && message.params.message.startsWith(args + ":"));
		return JSON.parse(cb.params.message.slice(args.length + 1));
	}
	try {
		await client.call("plugin.init", {
			protocolVersion: "1.0", hostVersion: "0.1.0", facet: "session", pluginId: "amazme.pi-compat",
			instanceHome: dir, dataOwner: "amazme.pi-compat", grantedCapabilities: ["ui:notify", "state:read"],
			config: { cwd: dir, extensions: [extension] },
		});
		await client.call("session.init", { sessionId: "a", cwd: dir, projectTrusted: true, hasUI: true });
		await test(change, peek, hook);
	} finally {
		await client.shutdown("quit");
		fs.rmSync(dir, { recursive: true, force: true });
	}
}

it("keeps context usage bound to this warm session and discards late notifications after a clear", async () => {
	await withUsageProbe(() => ({ snapshots: { [topic]: usage(10) } }), async (change, peek) => {
		assert.equal(await peek(), 10);
		change("a", 4, usage(200));
		change("b", 6, usage(900));
		assert.equal(await peek(), 200);
		change("a", 5, null);
		assert.equal(await peek(), null);
		change("a", 4, usage(200));
		assert.equal(await peek(), null);
		change("a", 6, usage(0));
		assert.equal(await peek(), 0);
	});
});

it("does not restore a delayed subscribe snapshot over a newer usage notification", async () => {
	await withUsageProbe((change) => {
		change("a", 5, null);
		return { snapshots: { [topic]: usage(700) } };
	}, async (_, peek) => {
		assert.equal(await peek(), null);
	});
});

it("accepts older unscoped hosts and distinguishes a real zero from missing usage", async () => {
	await withUsageProbe(() => ({ snapshots: { [topic]: usage(10) } }), async (change, peek) => {
		change(undefined, 1, usage(0));
		assert.equal(await peek(), 0);
		change(undefined, 2, null);
		assert.equal(await peek(), null);
		change(undefined, 3, usage(15));
		assert.equal(await peek(), 15);
	});
});

it("accepts session-local legacy hook usage until the authoritative stream clears it", async () => {
	await withUsageProbe(() => ({ snapshots: {} }), async (change, peek, hook) => {
		await hook("a", usage(12));
		await hook("a", usage(18));
		await hook("b", usage(90));
		assert.equal(await peek(), 18);
		change("a", 3, null);
		await hook("a", usage(15));
		assert.equal(await peek(), null);
	});
});

it("keeps a scoped subscription bound through late updates, same revisions and foreign values", async () => {
	await withUsageProbe(() => ({
		sessionId: "a", revisions: { [topic]: 4 }, snapshots: { [topic]: usage(24) },
	}), async (change, peek) => {
		change(undefined, 7, usage(40));
		change("a", 6, { ...usage(30), session_id: "b" });
		change("a", 4, null);
		assert.equal(await peek(), 24);
		change("a", 5, null);
		assert.equal(await peek(), null);
	});
});
