const { contextBridge, ipcRenderer } = require("electron");

const MENU_ACTION_CHANNEL = "amazme:menu-action";
const WINDOW_BACKGROUND_CHANNEL = "amazme:set-window-background";
const PENDING_APPROVALS_CHANNEL = "amazme:set-pending-approvals";
const LOCALE_CHANNEL = "amazme:set-locale";

contextBridge.exposeInMainWorld("amazmeDesktop", {
	platform: process.platform,
	pickDirectories: () => ipcRenderer.invoke("amazme:pick-directories"),
	onMenuAction: (listener) => {
		const handler = (_event, action) => listener(action);
		ipcRenderer.on(MENU_ACTION_CHANNEL, handler);
		return () => ipcRenderer.removeListener(MENU_ACTION_CHANNEL, handler);
	},
	setWindowBackground: (color) => {
		if (typeof color !== "string") return;
		ipcRenderer.send(WINDOW_BACKGROUND_CHANNEL, color);
	},
	setPendingApprovals: (count) => {
		if (typeof count !== "number" || !Number.isSafeInteger(count) || count < 0) return;
		ipcRenderer.send(PENDING_APPROVALS_CHANNEL, count);
	},
	setLocale: (locale) => {
		if (typeof locale !== "string" || locale.length === 0 || locale.length > 32) return;
		ipcRenderer.send(LOCALE_CHANNEL, locale);
	},
});
