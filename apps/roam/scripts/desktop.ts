// Local, single-owner desktop transport. Credentials never appear in args,
// stdout, GPUI state, diagnostic strings, or the UI process.
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { createInterface } from "node:readline";
import {
	BACKGROUND_CONTEXT as context,
	createHost,
	type PiRoamPrincipal,
	webSocketLink,
} from "@earendil-works/pi-roam/v1";
import { LINK_PROTOCOL, TOKEN_PROTOCOL } from "../src/app.ts";
import { dirsOf, existingDataDir, writePrivate } from "../src/files.ts";
import { ASK_MS, askServer } from "../src/local-socket.ts";
import { desktop } from "./desktop-session.ts";

const emit = (event: Record<string, unknown>) => process.stdout.write(`${JSON.stringify(event)}\n`);
async function local() {
	const dir = await existingDataDir(dirsOf({}).data);
	if (!dir) throw new Error("missing");
	const reply = await askServer(dir, { kind: "status" }, ASK_MS);
	if (reply.kind !== "answered" || reply.answer.kind !== "running" || reply.answer.port === 8799)
		throw new Error("server");
	const origin = `http://127.0.0.1:${reply.answer.port}`;
	const path = join(dir, "desktop-sign-in");
	const kept = await readFile(path, "utf8").catch(() => "");
	const options = () => ({ redirect: "error" as const, signal: AbortSignal.timeout(ASK_MS) });
	if (kept) {
		const checked = await fetch(`${origin}/_pi-roam/signed-in`, {
			...options(),
			headers: { authorization: `Bearer ${kept}` },
		});
		if (checked.ok) return { origin, token: kept };
		if (checked.status !== 401) throw new Error("check");
	}
	const result = await askServer(dir, { kind: "command", name: "owner-link" }, ASK_MS);
	if (result.kind !== "answered" || result.answer.kind !== "answer" || typeof result.answer.value !== "string")
		throw new Error("link");
	const url = new URL(result.answer.value);
	if (url.origin !== origin || url.pathname !== "/_pi-roam/sign-in/owner/" || url.hash.length < 2)
		throw new Error("origin");
	const response = await fetch(origin + url.pathname, {
		...options(),
		method: "POST",
		headers: { "content-type": "application/json" },
		body: JSON.stringify({ token: url.hash.slice(1) }),
	});
	if (!response.ok) throw new Error("login");
	const { token } = (await response.json()) as { token: unknown };
	if (typeof token !== "string" || !token) throw new Error("token");
	await writePrivate(path, token);
	return { origin, token };
}
async function run() {
	const { origin, token } = await local();
	const client = createHost<PiRoamPrincipal>({ readyTimeout: 30000, onError: () => {} });
	const socket = new WebSocket(`${origin.replace("http:", "ws:")}/chord`, [LINK_PROTOCOL, TOKEN_PROTOCOL + token]);
	let closing = false;
	socket.addEventListener("close", () => {
		if (!closing) process.exit(1);
	});
	client.connect(webSocketLink(socket), { principal: { kind: "server" } }, context);
	await client.load([], context);
	const bridge = await desktop(client, context, emit, origin);
	emit({ event: "ready" });
	const input = createInterface({ input: process.stdin });
	try {
		for await (const line of input) {
			let stream = false;
			try {
				const command = JSON.parse(line);
				stream = ["pointer", "keys", "paste", "resize", "detach"].includes(command.op);
				await bridge.command(command);
				if (!stream) emit({ event: "done", op: command.op });
			} catch {
				emit({ event: stream ? "termerror" : "failed" });
			}
		}
	} finally {
		closing = true;
		await bridge.close();
		await client.close(context);
	}
}
run().catch(() => {
	process.exitCode = 1;
	process.exit(1);
});
