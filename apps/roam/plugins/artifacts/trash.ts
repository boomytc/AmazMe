// Server only. The caller must authorize both the registered delivery and the
// machine's real scratch root. Never accept an arbitrary root from a client.
import { darwinTrash } from "./trash-darwin.ts";

export function trashAdapter(platform: NodeJS.Platform) {
	return platform === "darwin" ? darwinTrash : undefined;
}
const adapter = trashAdapter(process.platform);

async function owned(op: "fingerprint" | "inspect" | "trash", folder: string, name: string, expected: string) {
	if (
		!adapter ||
		!/^\/.*\/scratch\/[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(folder) ||
		!name ||
		name.startsWith(".") ||
		name.trim() !== name ||
		// biome-ignore lint/suspicious/noControlCharactersInRegex: intentionally rejects control characters in filenames
		/[\x00-\x1f\x7f-\x9f/\\:\u202a-\u202e\u2066-\u2069]/u.test(name) ||
		Buffer.byteLength(name) > 230 ||
		Buffer.from(name).toString() !== name ||
		(op !== "fingerprint" && !/^[a-f0-9]{64}$/.test(expected))
	)
		throw new Error("需要本机 macOS 会话临时目录中的直接子文件和有效指纹");
	const result = await adapter(op, folder, name, expected);
	if (result.error) throw new Error(result.error);
	if (!/^[a-f0-9]{64}$/.test(result.fingerprint) || !Number.isSafeInteger(result.size) || result.size < 0)
		throw new Error("无法核实文件操作结果");
	return result;
}

export async function fingerprintOwned(folder: string, name: string): Promise<string> {
	return (await owned("fingerprint", folder, name, "")).fingerprint;
}

export async function inspectOwned(folder: string, name: string, fingerprint: string): Promise<number> {
	return (await owned("inspect", folder, name, fingerprint)).size;
}

export async function trashOwned(folder: string, name: string, fingerprint: string): Promise<string> {
	const { receipt } = await owned("trash", folder, name, fingerprint);
	if (!receipt) throw new Error("无法核实移动结果，请检查废纸篓");
	return receipt;
}
