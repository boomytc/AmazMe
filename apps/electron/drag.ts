import { createRequire } from "node:module";
import { join } from "node:path";
import { type BrowserWindow, dialog } from "electron";
import type { HostMessage, PageMessage } from "../roam/plugins/host-bridge/spec/schemas.ts";
import { VERSION } from "../roam/plugins/host-bridge/spec/wire.ts";
import { dragNames, writePromise } from "./export-files.ts";

type Drop = (
	kind: "over" | "drop" | "leave" | "end" | "released" | "write",
	x: number,
	y: number,
	path?: string,
	done?: (ok: boolean) => void,
) => void;
const native: { start(handle: Buffer, names: string[], callback: Drop): boolean } = createRequire(import.meta.url)(
	join(import.meta.dirname, "file-promises.node"),
);

export function dragBridge(win: BrowserWindow, origin: string, send: (m: HostMessage) => void) {
	let next = 0;
	let visit = new AbortController();
	let gesture = 0;
	const answers = new Map<number, (url: string | null) => void>();
	function cancel() {
		visit.abort();
		visit = new AbortController();
		gesture++;
	}
	async function write(file: string, destination: string, document: AbortSignal, onError: () => void) {
		const ask = ++next;
		const signal = AbortSignal.any([document, AbortSignal.timeout(120000)]);
		try {
			const url = await new Promise<string | null>((resolve) => {
				const abort = () => resolve(null);
				signal.addEventListener("abort", abort, { once: true });
				answers.set(ask, (value) => {
					signal.removeEventListener("abort", abort);
					resolve(value);
				});
				send({ kind: "download", version: VERSION, ask, file });
			});
			if (!url) throw new Error("File not available");
			await writePromise(destination, url, origin, signal);
			return true;
		} catch {
			if (!document.aborted && !win.isDestroyed()) onError();
			return false;
		} finally {
			answers.delete(ask);
		}
	}

	function start(files: Extract<PageMessage, { kind: "drag" }>["files"]) {
		if (!win.isFocused() || !files.length) return false;
		const document = visit.signal;
		const id = ++gesture;
		const writing = new Set<number>();
		let ended = false;
		let reported = false;
		function report() {
			if (reported || win.isDestroyed()) return;
			reported = true;
			void dialog.showMessageBox(win, {
				message: "部分文件未保存，请检查是否有同名文件或文件夹访问限制。",
				buttons: ["关闭"],
			});
		}
		// A successful external drop can ask for its data after the drag session ends.
		let names: string[];
		try {
			names = dragNames(files.map((f) => f.name));
		} catch {
			return false;
		}
		return native.start(win.getNativeWindowHandle(), names, (kind, x, y, path, done) => {
			if (kind === "write" && done) {
				const offer = files[x];
				if (!offer || !path || document.aborted || writing.has(x)) return done(false);
				writing.add(x);
				void write(offer.file, path, document, report).then(done);
				return;
			}
			if (ended || document.aborted || id !== gesture || win.isDestroyed()) return;
			if (kind === "released") {
				ended = true;
				// The OS never accepted the drop. Never guess where a point outside our window landed.
				void dialog
					.showOpenDialog(win, {
						title: "选择文件保存位置",
						buttonLabel: "保存到此处",
						properties: ["openDirectory", "createDirectory"],
					})
					.then(async (result) => {
						const folder = result.filePaths[0];
						if (result.canceled || !folder || document.aborted || id !== gesture) return;
						await Promise.all(
							names.map((name, i) => {
								const offer = files[i];
								return offer && write(offer.file, join(folder, name), document, report);
							}),
						);
					})
					.catch(report);
				return;
			}
			const at = { x: Math.max(0, x), y: Math.max(0, y) };
			if (kind === "drop") send({ kind: "drop", version: VERSION, at });
			else send({ kind: "over", version: VERSION, at: kind === "over" ? at : null });
			if (kind === "end") ended = true;
		});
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
