import { rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { app, type BrowserWindow, dialog } from "electron";
import type { HostMessage, PageMessage } from "../roam/plugins/host-bridge/spec/schemas.ts";
import { VERSION } from "../roam/plugins/host-bridge/spec/wire.ts";
import { stageFiles } from "./export-files.ts";

const temporary = new Set<string>();
app.once("will-quit", () => {
	for (const dir of temporary) rmSync(dir, { recursive: true, force: true });
});

export function dragBridge(win: BrowserWindow, origin: string, send: (m: HostMessage) => void) {
	let next = 0;
	let active: AbortController | undefined;
	const answers = new Map<number, (url: string | null) => void>();
	function cancel() {
		active?.abort();
		active = undefined;
		for (const reply of answers.values()) reply(null);
		answers.clear();
	}
	async function start(files: Extract<PageMessage, { kind: "drag" }>["files"]) {
		cancel();
		if (!win.isFocused() || !files.length) return;
		const controller = new AbortController();
		active = controller;
		const timer = setTimeout(cancel, 30000);
		const document = win.webContents.mainFrame;
		try {
			const offered = await Promise.all(
				files.map(
					({ file, name }) =>
						new Promise<{ name: string; url: string }>((resolve, reject) => {
							const ask = ++next;
							answers.set(ask, (url) => (url ? resolve({ name, url }) : reject(new Error("Unavailable"))));
							send({ kind: "download", version: VERSION, ask, file });
						}),
				),
			);
			const staged = await stageFiles(offered, origin, controller.signal);
			if (
				controller.signal.aborted ||
				win.isDestroyed() ||
				document !== win.webContents.mainFrame ||
				!win.isFocused()
			) {
				await staged.dispose();
				return;
			}
			const first = staged.paths[0];
			if (!first) {
				await staged.dispose();
				return;
			}
			const dir = dirname(first);
			temporary.add(dir);
			setTimeout(() => {
				temporary.delete(dir);
				void staged.dispose().catch(() => {});
			}, 300000).unref();
			clearTimeout(timer);
			win.webContents.startDrag({
				file: first,
				files: staged.paths,
				icon: join(import.meta.dirname, "mark.png"),
			});
		} catch {
			if (!controller.signal.aborted && !win.isDestroyed())
				void dialog.showMessageBox(win, { message: "文件无法拖出，请检查文件和访问权限。", buttons: ["关闭"] });
		} finally {
			clearTimeout(timer);
			if (active === controller) cancel();
		}
	}
	return {
		cancel,
		start,
		answer(ask: number, url: string | null) {
			answers.get(ask)?.(url);
			answers.delete(ask);
		},
	};
}
