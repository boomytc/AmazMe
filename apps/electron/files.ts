import { constants } from "node:fs";
import { copyFile, mkdtemp, rename, rm, stat } from "node:fs/promises";
import { basename, dirname, join } from "node:path";
import { type BrowserWindow, dialog, shell } from "electron";
import { fileRequest } from "./policy.ts";

export async function files(win: BrowserWindow, message: unknown) {
	const request = fileRequest(message);
	if (!request || !win.isFocused()) return null;
	const { action, path } = request;
	if (action === "file" || action === "folder") {
		const result = await dialog.showOpenDialog(win, {
			...(path ? { defaultPath: path } : {}),
			properties: [action === "file" ? "openFile" : "openDirectory"],
		});
		return result.canceled ? null : (result.filePaths[0] ?? null);
	}
	if (!path) return null;
	const info = await stat(path);
	if (action === "reveal") shell.showItemInFolder(path);
	else if (!info.isFile()) throw new Error("Expected file");
	else if (action === "preview") win.previewFile(path);
	else {
		const { filePath, canceled } = await dialog.showSaveDialog(win, { defaultPath: basename(path) });
		if (canceled || !filePath || filePath === path) return null;
		// Replace only the entry confirmed in the sheet, never follow a destination symlink.
		const temp = await mkdtemp(join(dirname(filePath), ".amazme-"));
		try {
			const copy = join(temp, "copy");
			await copyFile(path, copy, constants.COPYFILE_EXCL);
			await rename(copy, filePath);
		} finally {
			await rm(temp, { recursive: true, force: true });
		}
	}
	return null;
}
