import { join } from "node:path";
import {
	app,
	BrowserWindow,
	type DownloadItem,
	type MenuItemConstructorOptions as Entry,
	type Session,
	shell,
	type WebContents,
} from "electron";
import { downloadAllowed } from "./policy.ts";

type Recent = { name: string; path: string; status: string; item?: DownloadItem; progress?: number };
export function downloads(session: Session, originFor: (wc: WebContents) => string | undefined, refresh: () => void) {
	let records: Recent[] = [];
	let timer: ReturnType<typeof setTimeout> | undefined;
	const update = () => {
		if (!timer)
			timer = setTimeout(() => {
				timer = undefined;
				refresh();
			}, 250);
	};
	session.on("will-download", (e, item, wc) => {
		const origin = wc && !wc.isDestroyed() ? originFor(wc) : undefined;
		if (!origin || !downloadAllowed(item.getURLChain(), origin)) {
			e.preventDefault();
			return;
		}
		const win = BrowserWindow.fromWebContents(wc);
		const row: Recent = { name: item.getFilename(), path: "", status: "正在下载", item };
		records = [row, ...records.filter((r, i) => r.item || i < 19)];
		item.on("updated", (_, state) => {
			const total = item.getTotalBytes();
			row.progress = total > 0 ? item.getReceivedBytes() / total : -1;
			row.status =
				state === "interrupted"
					? "已中断"
					: item.isPaused()
						? "已暂停"
						: row.progress < 0
							? "正在下载"
							: `${Math.floor(row.progress * 100)}%`;
			if (win && !win.isDestroyed()) win.setProgressBar(row.progress < 0 ? 2 : row.progress);
			update();
		});
		item.once("done", (_, state) => {
			row.status = state === "completed" ? "已完成" : state === "cancelled" ? "已取消" : "下载失败";
			row.path = state === "completed" ? item.getSavePath() : "";
			delete row.item;
			if (win && !win.isDestroyed()) win.setProgressBar(-1);
			update();
		});
		update();
	});
	return (): Entry[] => [
		{
			label: "打开下载文件夹",
			accelerator: "Cmd+Shift+J",
			click: () => void shell.openPath(app.getPath("downloads") || join(app.getPath("home"), "Downloads")),
		},
		...(records.length ? [{ type: "separator" as const }] : []),
		...records.map(
			(r): Entry => ({
				label: `${r.name}  ${r.status}`,
				enabled: !!r.item || !!r.path,
				...(r.item
					? {
							submenu: [
								{
									label: r.item.isPaused() ? "继续" : "暂停",
									click: () => {
										if (r.item?.isPaused()) r.item.resume();
										else r.item?.pause();
										update();
									},
								},
								{ label: "取消下载", click: () => r.item?.cancel() },
							],
						}
					: {
							click: () => {
								if (r.path) shell.showItemInFolder(r.path);
							},
						}),
			}),
		),
		{ type: "separator" },
		{
			label: "清除已结束的记录",
			enabled: records.some((r) => !r.item),
			click: () => {
				records = records.filter((r) => r.item);
				refresh();
			},
		},
	];
}
