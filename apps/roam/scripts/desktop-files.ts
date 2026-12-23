// Authorize every folder and file against the current workspace. Native operations require local Use.
import { openAsBlob } from "node:fs";
import { lstat } from "node:fs/promises";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import type { Context } from "@earendil-works/chord/context";
import {
	type Host,
	idOf,
	type PiRoamPrincipal,
	ThingsList,
	until,
	uuidv7,
	type WorkspaceId,
} from "@earendil-works/pi-roam/v1";
import { Machine, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { FILES_UPLOAD_MAX, Files, FolderListing } from "@earendil-works/pi-roam/v1/files";
import type { Location } from "@earendil-works/pi-roam/v1/harness";
import { MENTIONS_MAX, mentionPart } from "@earendil-works/pi-roam/v1/mentions";
import { FileMention } from "../plugins/files/file-mention.ts";

export function below(root: string, file: string) {
	const rel = relative(root, file);
	return rel !== ".." && !rel.startsWith("../") && !isAbsolute(rel);
}
export function filePane(client: Host<PiRoamPrincipal>, ctx: Context, emit: (event: Record<string, unknown>) => void) {
	let last: { workspace: WorkspaceId; folder: string; paths: Set<string> } | undefined;
	async function command(
		workspace: WorkspaceId,
		location: Location | null,
		cmd: { op: string; path?: string; text?: string; limit?: number; hidden?: boolean },
	) {
		return client.root(async (scope) => {
			const devices = await scope.get(ThingsList, { workspace, kind: ThisDevice.name, from: "" });
			const row = (await until(devices.list, () => true, scope)).rows.at(-1);
			const device = row && idOf(Machine, row);
			const machine = location?.machine ?? device;
			if (!machine) throw new Error("machine");
			const params = { workspace, machine };
			const files = await scope.get(Files, params);
			const access = await until(files.access, (x) => x !== undefined, scope);
			const local = machine === device && access?.kind === "use";
			const home = location ? undefined : await until(files.home, (x) => x !== undefined, scope);
			const root = location?.folder ?? (home?.kind === "found" ? home.home : undefined);
			if (!root) throw new Error("missing folder");
			const path = cmd.path || root;
			if (!isAbsolute(path) || !below(root, path)) throw new Error("outside");
			if (cmd.op === "readfile" || cmd.op === "native") {
				if (!last || last.workspace !== workspace || !last.paths.has(path) || path === root)
					throw new Error("stale");
				const entry = await files.entry({ folder: dirname(path), name: basename(path) }, scope);
				if (entry.kind !== "present" || entry.entry.kind === "symlink" || entry.entry.path !== path)
					throw new Error("changed");
				const parent = await files.folder({ path: dirname(path) }, scope);
				if (!below(root, parent) || parent !== dirname(path)) throw new Error("link");
				if (cmd.op === "native") {
					if (!local || !["trash", "reveal", "quicklook", "renamefile", "editfile"].includes(cmd.text ?? ""))
						throw new Error("permission");
					emit({ event: "native", path, action: cmd.text, folder: last.folder });
				} else {
					const content = await files.read({ path }, scope);
					emit({
						event: "file",
						path,
						name: basename(path),
						text: content.kind === "text" ? content.text : null,
						local,
					});
				}
				return;
			}
			const folder = await files.folder({ path }, scope);
			if (!below(root, folder)) throw new Error("link");
			if (cmd.op === "mkdir" || cmd.op === "newfile") {
				if (
					!local ||
					!cmd.text ||
					cmd.text === "." ||
					cmd.text === ".." ||
					/[/\\\0]/.test(cmd.text) ||
					cmd.text.length > 255
				)
					throw new Error("name");
				const target = join(folder, cmd.text);
				if ((await files.entry({ folder, name: cmd.text }, scope)).kind !== "absent") throw new Error("exists");
				if (cmd.op === "newfile") {
					emit({ event: "native", path: target, action: "newfile", folder });
					return;
				}
				await files.makeFolder({ path: target }, scope);
			}
			let items: { name: string; path: string; kind: string }[] = [];
			let more = false;
			if (cmd.op === "findfile" && cmd.text?.trim()) {
				const matches = await files.search({ folder, query: cmd.text }, scope);
				items = matches.files
					.map((f) => ({ ...f, path: resolve(folder, f.path) }))
					.filter((f) => below(folder, f.path) && f.path !== folder)
					.map((f) => ({ ...f, name: relative(folder, f.path) }));
			} else {
				const list = await scope.get(FolderListing, {
					...params,
					path: folder,
					screen: uuidv7(),
					folders: false,
					hidden: !!cmd.hidden,
				});
				const entries = await list.entries.watch(scope);
				entries.start(async () => {});
				try {
					const status = await until(list.status, (x) => x !== undefined && x.kind !== "reading", scope);
					if (status?.kind !== "read") throw new Error("folder");
					for (let i = 1; i < Math.min(50, cmd.limit ?? 1) && entries.value?.moreAfter; i++) {
						const count = entries.value.rows.length;
						await list.more({}, scope);
						if (entries.value.rows.length <= count) break;
					}
					items = [...(entries.value?.rows ?? [])];
					more = !!entries.value?.moreAfter;
				} finally {
					await entries.stop();
				}
			}
			last = { workspace, folder, paths: new Set(items.map((f) => f.path)) };
			emit({ event: "directory", folder, up: folder === root ? "" : dirname(folder), items, local, more });
		}, ctx);
	}
	return {
		command,
		reset() {
			last = undefined;
		},
	};
}

// Land only files explicitly chosen in the system picker. The worker receives ordinary file mentions.
export async function attachments(
	client: Host<PiRoamPrincipal>,
	ctx: Context,
	origin: string,
	workspace: WorkspaceId,
	location: Location | null,
	paths: string[],
) {
	if (!paths.length) return [];
	if (paths.length > MENTIONS_MAX || !origin) throw new Error("attachment count");
	return client.root(async (scope) => {
		const devices = await scope.get(ThingsList, { workspace, kind: ThisDevice.name, from: "" });
		const row = (await until(devices.list, () => true, scope)).rows.at(-1);
		const machine = row && idOf(Machine, row);
		if (!machine || (location && machine !== location.machine)) throw new Error("local attachments only");
		const files = await scope.get(Files, { workspace, machine });
		const parts = [];
		for (const path of paths) {
			const meta = await lstat(path);
			if (!isAbsolute(path) || !meta.isFile() || meta.size > FILES_UPLOAD_MAX) throw new Error("file");
			const name = basename(path);
			const body = await openAsBlob(path);
			const target = await files.attach({ name }, scope);
			const address = new URL(target.url, origin);
			if (address.origin !== origin) throw new Error("origin");
			const result = await fetch(address, {
				method: "PUT",
				body,
				redirect: "error",
				signal: AbortSignal.timeout(120000),
			});
			await result.body?.cancel();
			if (result.status !== 200) throw new Error("upload");
			parts.push(mentionPart(FileMention, { machine, path: target.path }, name), "\n");
		}
		return parts;
	}, ctx);
}
