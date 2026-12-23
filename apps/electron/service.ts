import { execFile } from "node:child_process";
import { resolve } from "node:path";
import { promisify } from "node:util";
import { dirsOf, existingDataDir } from "../roam/src/files.ts";
import { ASK_MS, askServer } from "../roam/src/local-socket.ts";
import { localOrigin, ownerSecret } from "./policy.ts";

async function running() {
	const dir = await existingDataDir(dirsOf({}).data);
	if (!dir) return;
	const reply = await askServer(dir, { kind: "status" }, ASK_MS);
	if (reply.kind !== "answered" || reply.answer.kind !== "running") return;
	const origin = localOrigin(reply.answer.port);
	return {
		origin,
		async owner() {
			const result = await askServer(dir, { kind: "command", name: "owner-link" }, ASK_MS);
			if (result.kind !== "answered" || result.answer.kind !== "answer") throw new Error("Unavailable");
			return ownerSecret(result.answer.value, origin);
		},
	};
}

export async function connect() {
	const live = await running();
	if (live) return live;
	// Finder may start the local development bundle before its service.
	const checkout = resolve(process.resourcesPath, "../../../../../..");
	if (!process.resourcesPath.startsWith(`${resolve(checkout, "apps/electron/build")}/`))
		throw new Error("Missing local checkout");
	await promisify(execFile)(resolve(checkout, "start.sh"), ["server", "start"], { cwd: checkout, timeout: 60000 });
	const service = await running();
	if (!service) throw new Error("Unavailable");
	return service;
}
