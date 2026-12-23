import { join } from "node:path";
import { app, BrowserWindow, type MenuItemConstructorOptions as Entry, Menu, nativeImage, Tray } from "electron";

type Options = {
	create: () => void;
	go: (action: string) => void;
	downloads: () => Entry[];
	showTray: boolean;
	setTray: (enabled: boolean) => void;
};
export function desktopMenu(options: Options) {
	let tray: Tray | undefined;
	const create: Entry = { label: "新建窗口", accelerator: "Cmd+N", click: options.create };
	const home: Entry = { label: "首页", accelerator: "Cmd+Shift+H", click: () => options.go("home") };
	const quit: Entry = { role: "quit", label: `退出 ${app.name}` };
	const show = () => {
		const win = BrowserWindow.getAllWindows().find((w) => !w.isDestroyed());
		if (win) win.show();
		else options.create();
	};
	function toggleTray(on: boolean) {
		tray?.destroy();
		tray = undefined;
		if (!on) return;
		const icon = nativeImage.createFromPath(join(import.meta.dirname, "mark.png")).resize({ width: 18, height: 18 });
		icon.setTemplateImage(true);
		tray = new Tray(icon);
		tray.setToolTip(app.name);
		tray.setContextMenu(
			Menu.buildFromTemplate([{ label: `打开 ${app.name}`, click: show }, create, { type: "separator" }, quit]),
		);
	}
	function refresh() {
		Menu.setApplicationMenu(
			Menu.buildFromTemplate([
				{
					label: app.name,
					submenu: [
						{ role: "about", label: `关于 ${app.name}` },
						{ type: "separator" },
						{
							label: "在菜单栏中显示",
							type: "checkbox",
							checked: !!tray,
							click: (item) => {
								toggleTray(item.checked);
								options.setTray(item.checked);
							},
						},
						{
							label: "登录时打开",
							type: "checkbox",
							checked: app.getLoginItemSettings().openAtLogin,
							click: (item) => app.setLoginItemSettings({ openAtLogin: item.checked }),
						},
						{ type: "separator" },
						{ role: "services", label: "服务" },
						{ role: "hide", label: `隐藏 ${app.name}` },
						{ role: "hideOthers", label: "隐藏其他" },
						{ role: "unhide", label: "显示全部" },
						{ type: "separator" },
						quit,
					],
				},
				{ label: "文件", submenu: [create, { role: "close", label: "关闭窗口" }] },
				{ role: "editMenu", label: "编辑" },
				{
					label: "显示",
					submenu: [
						{ role: "reload", label: "重新加载" },
						{ label: "下载", submenu: options.downloads() },
						{ type: "separator" },
						{ role: "togglefullscreen", label: "切换全屏" },
					],
				},
				{
					label: "历史记录",
					submenu: [
						{ label: "后退", accelerator: "Cmd+[", click: () => options.go("back") },
						{ label: "前进", accelerator: "Cmd+]", click: () => options.go("forward") },
						home,
					],
				},
				{ role: "windowMenu", label: "窗口" },
				{ label: "帮助", role: "help", submenu: [{ label: "AmazMe 使用说明", click: () => options.go("help") }] },
			]),
		);
	}
	toggleTray(options.showTray);
	app.dock?.setMenu(Menu.buildFromTemplate([create]));
	refresh();
	return refresh;
}
