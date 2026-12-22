import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { PAGE_DIRECTORY } from "@amazme/web/assets";
import type { Locale } from "@amazme/web/locale";
import {
	app,
	BrowserWindow,
	dialog,
	ipcMain,
	Menu,
	nativeImage,
	Notification,
	shell,
	Tray,
	type Event as ElectronEvent,
	type IpcMainEvent,
	type IpcMainInvokeEvent,
	type MessageBoxOptions,
} from "electron";
import { attentionOnPendingApprovals } from "./attention.ts";
import { desktopLocale, parseDesktopLocale } from "./locale.ts";
import { closeDialogCopy, hostFailureCopy, lifecycleErrorCopy, renderDialogRecovery, renderFailureCopy, type HostFailure, type RenderFailure } from "./dialogs.ts";
import { createHostConnection, type HostStartupFailure, type HostSupervisor } from "./host.ts";
import { PythonDesktopApi } from "./desktop-api.ts";
import { createDesktopLifecycle, type DesktopLifecycle, type LifecycleError } from "./lifecycle.ts";
import { hostWorkingDirectory } from "./launch.ts";
import { applicationMenuTemplate, editMenuTemplate } from "./menu.ts";
import { isAllowedNavigation, isExternalUrl, isHostPageDocument } from "./navigation.ts";
import { createShellController, type ShellController } from "./shell.ts";
import { desktopDataDirectory } from "./data-directory.ts";
import { withWindowTarget, type WindowAddress } from "./deep-link.ts";
import { trayMenuTemplate } from "./tray.ts";
import { translate } from "@amazme/web/strings";
import { readControlToken, requirePythonBackend } from "./python-backend.ts";

const APP_NAME = "AmazMe";
const APP_ICON = join(PAGE_DIRECTORY, "app-icon.png");
const TRAY_ICON = fileURLToPath(new URL("../assets/tray-icon.png", import.meta.url));
const STORAGE_PARTITION = "persist:amazme";
app.setName(APP_NAME);
const SMOKE = process.env.AMAZME_GUI_SMOKE === "1";
app.setPath("userData", desktopDataDirectory(process.env));
if (SMOKE && !process.env.AMAZME_PROFILE && !process.env.AMAZME_AGENT_DIR && !process.env.AMAZME_HOME) throw new Error("desktop smoke requires an isolated profile");

const SMOKE_EXPRESSION = `({
	title: document.title,
	boot: globalThis.__AMAZME_BOOT__ != null && typeof globalThis.__AMAZME_BOOT__ === "object",
	name: globalThis.__AMAZME_BOOT__ && globalThis.__AMAZME_BOOT__.app && globalThis.__AMAZME_BOOT__.app.name,
	mode: globalThis.__AMAZME_BOOT__ && globalThis.__AMAZME_BOOT__.mode,
	serverId: globalThis.__AMAZME_BOOT__ && globalThis.__AMAZME_BOOT__.server && globalThis.__AMAZME_BOOT__.server.id,
	language: document.documentElement.lang,
	transport: globalThis.__AMAZME_BOOT__ && globalThis.__AMAZME_BOOT__.transport && globalThis.__AMAZME_BOOT__.transport.url
})`;

let host: HostSupervisor | undefined;
/** The host URL without a deep link: what a new window opens. */
let hostPageUrl: string | undefined;
/** Open windows sharing the profile's persistent storage partition. */
const windows = new Set<BrowserWindow>();
const pageUrls = new Map<number, string>();
const windowPending = new Map<number, number>();
let cachedLocale: Locale | undefined;
let showingDialog = false;
let deferredHost: HostFailure | undefined;
/** AMAZME_GUI_SESSION opens one conversation without changing the shared last-selection file. */
const deepLinkSession = process.env.AMAZME_GUI_SESSION;
let startupFailure: HostStartupFailure | undefined;
let folderPicker: Promise<readonly string[]> | undefined;
let tray: Tray | undefined;
let notices: ShellController;
let lifecycle: DesktopLifecycle<BrowserWindow>;
let desktopApi: PythonDesktopApi;
let pythonProfile = "";
let pythonWebToken = "";
let selectedWorkspace = "primary";

function readinessTimeout(): number | undefined {
	const raw = process.env.AMAZME_GUI_READY_TIMEOUT_MS;
	if (raw === undefined || raw.length === 0) return undefined;
	const parsed = Number(raw);
	return Number.isFinite(parsed) && parsed > 0 ? parsed : undefined;
}

function shutdownHost(): Promise<void> {
	if (host === undefined) return Promise.resolve();
	return host.shutdown();
}

function systemLanguages(): readonly string[] {
	const preferred = app.getPreferredSystemLanguages();
	if (preferred.length > 0) return preferred;
	const system = app.getLocale();
	return system.length > 0 ? [system] : [];
}

function currentLocale(): Locale {
	cachedLocale ??= desktopLocale(undefined, systemLanguages());
	return cachedLocale;
}

function updateCachedLocale(next: Locale): void {
	if (cachedLocale === next) return;
	cachedLocale = next;
	refreshApplicationMenu();
	if (tray !== undefined) refreshTrayMenu();
}

function liveWindows(): BrowserWindow[] {
	return [...windows].filter((candidate) => !candidate.isDestroyed());
}

/** The window an action applies to: the focused one, else a visible one, else any open one. */
function liveWindow(): BrowserWindow | undefined {
	const focused = BrowserWindow.getFocusedWindow();
	if (focused !== null && windows.has(focused) && !focused.isDestroyed()) return focused;
	const open = liveWindows();
	return open.find((candidate) => candidate.isVisible()) ?? open[0];
}

function verifiedSenderWindow(event: IpcMainEvent | IpcMainInvokeEvent): BrowserWindow | undefined {
	const current = liveWindows().find((candidate) => candidate.webContents === event.sender);
	if (current === undefined) return undefined;
	const pageUrl = pageUrls.get(current.id);
	if (pageUrl === undefined || event.senderFrame !== current.webContents.mainFrame) return undefined;
	if (!isHostPageDocument(current.webContents.getURL(), pageUrl)) return undefined;
	return current;
}

function totalPendingApprovals(): number {
	let total = 0;
	for (const count of windowPending.values()) total += count;
	return total;
}

function showWindow(): void {
	const current = liveWindow();
	if (current === undefined) return;
	if (current.isMinimized()) current.restore();
	current.show();
	current.focus();
}

/** The application menu carries the session actions the shell can perform for the page. */
function refreshApplicationMenu(): void {
	try {
		const locale = currentLocale();
		const send = (action: "new-session" | "settings") => {
			const current = liveWindow();
			if (current === undefined || current.isDestroyed()) return;
			current.webContents.send("amazme:menu-action", action);
		};
		Menu.setApplicationMenu(
			Menu.buildFromTemplate(
				applicationMenuTemplate(process.platform, locale, {
					newSession: () => send("new-session"),
					newWindow: () => {
						if (hostPageUrl !== undefined) void openWindow(hostPageUrl, pythonWindow({ workspace: selectedWorkspace, fresh: true }));
					},
					settings: () => send("settings"),
				}),
			),
		);
	} catch (error: unknown) {
		console.error(`desktop menu unavailable: ${error instanceof Error ? error.message : String(error)}`);
	}
}

/** Window close is reversible while the tray exists; leaving is a separate, confirmed action. */
function refreshTrayMenu(): void {
	if (SMOKE) return;
	try {
		if (tray === undefined) {
			const image = nativeImage.createFromPath(TRAY_ICON);
			if (image.isEmpty()) return;
			tray = new Tray(image.resize({ width: 18, height: 18 }));
			tray.setToolTip(APP_NAME);
			tray.on("click", showWindow);
			tray.on("double-click", showWindow);
		}
		const locale = currentLocale();
		const pending = totalPendingApprovals();
		tray.setToolTip(pending > 0 ? `${APP_NAME} · ${pending}` : APP_NAME);
		tray.setContextMenu(Menu.buildFromTemplate(trayMenuTemplate(locale, {
			show: showWindow,
			quit: () => { void requestUserQuit(); },
		}, pending)));
	} catch (error: unknown) {
		console.error(`desktop tray unavailable: ${error instanceof Error ? error.message : String(error)}`);
	}
}

ipcMain.handle("amazme:pick-directories", async (event) => {
	const current = verifiedSenderWindow(event);
	if (current === undefined || notices.quitting) return [];
	const pending = folderPicker ??= (async () => {
		const locale = currentLocale();
		if (current.isDestroyed() || notices.quitting) return [];
		const result = await dialog.showOpenDialog(current, {
			title: translate(locale, "project.folders"), buttonLabel: translate(locale, "project.chooseFolder"),
			defaultPath: hostWorkingDirectory(process.env, process.cwd()), properties: ["openDirectory", "multiSelections"],
		});
		return result.canceled ? [] : result.filePaths;
	})();
	try { return await pending; } finally { if (folderPicker === pending) folderPicker = undefined; }
});

/**
 * Keep the native window backdrop on the canvas the page paints, so a resize or theme flip never
 * shows a stale fill. Only a window's own main frame may ask, and the colour is a plain hex fill.
 */
ipcMain.on("amazme:set-window-background", (event, value: unknown) => {
	if (typeof value !== "string" || !/^#[0-9a-fA-F]{6}$/u.test(value)) return;
	const target = verifiedSenderWindow(event);
	if (target === undefined) return;
	target.setBackgroundColor(value);
});

ipcMain.on("amazme:set-pending-approvals", (event, value: unknown) => {
	if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) return;
	const target = verifiedSenderWindow(event);
	if (target === undefined || notices.quitting) return;
	applyPendingApprovals(target, value);
});

ipcMain.on("amazme:set-locale", (event, value: unknown) => {
	const next = parseDesktopLocale(value);
	if (next === undefined) return;
	const target = verifiedSenderWindow(event);
	if (target === undefined || notices.quitting) return;
	updateCachedLocale(next);
});

/** A hidden window cannot parent a modal. Show it before the dialog so the buttons are reachable. */
function revealWindow(): void {
	const current = liveWindow();
	if (current !== undefined && !current.isVisible()) current.show();
}

function boxOptions(
	copy: { readonly title: string; readonly message: string; readonly detail: string; readonly buttons: readonly string[] },
	cancelId: number,
): MessageBoxOptions {
	return {
		type: "error",
		title: copy.title,
		message: copy.message,
		buttons: [...copy.buttons],
		defaultId: 0,
		cancelId,
		noLink: true,
		...(copy.detail.length > 0 ? { detail: copy.detail } : {}),
	};
}

/**
 * Smoke must not block on a modal. A failure still takes the quit button so the process can
 * leave; the success path never asks.
 */
async function ask(options: MessageBoxOptions): Promise<number> {
	if (SMOKE || notices.quitting) return options.cancelId ?? 0;
	const parent = liveWindow();
	const result =
		parent === undefined ? await dialog.showMessageBox(options) : await dialog.showMessageBox(parent, options);
	return result.response;
}

function requestQuit(): void {
	void lifecycle.quitImmediately();
}

async function requestUserQuit(): Promise<void> {
	await lifecycle.requestQuit();
}

function finishLifecycleDialog(): void {
	showingDialog = false;
	const failure = deferredHost;
	deferredHost = undefined;
	if (failure !== undefined && !notices.quitting) beginHostDialog(failure);
}

function logHostFailure(failure: HostFailure): void {
	console.error(`desktop host failed (${failure.kind}): ${failure.message}`);
}

/** Leaving a failed desktop never stops a shared Host. */
function leaveAfterHostFailure(): void {
	if (notices.quitting) return;
	notices.applicationWillQuit();
	app.exit(1);
}

function beginHostDialog(failure: HostFailure): void {
	showingDialog = true;
	revealWindow();
	void ask(boxOptions(hostFailureCopy(currentLocale(), failure), 0))
		.catch((error: unknown) => {
			console.error(error instanceof Error ? error.message : String(error));
		})
		.finally(() => {
			showingDialog = false;
			deferredHost = undefined;
			leaveAfterHostFailure();
		});
}

function presentHostFailure(failure: HostFailure): void {
	logHostFailure(failure);
	if (showingDialog) {
		deferredHost ??= failure;
		return;
	}
	beginHostDialog(failure);
}

function finishRenderDialog(response: number): void {
	showingDialog = false;
	const deferred = deferredHost;
	deferredHost = undefined;
	if (deferred !== undefined) {
		beginHostDialog(deferred);
		return;
	}
	const recovery = renderDialogRecovery(response, notices.quitting, hostPageUrl);
	if (recovery.kind === "load") {
		const current = liveWindow();
		if (current !== undefined) {
			void current.loadURL(recovery.url).catch((error: unknown) => {
				console.error(error instanceof Error ? error.message : String(error));
			});
			return;
		}
	}
	requestQuit();
}

function presentRenderFailure(failure: RenderFailure): void {
	if (showingDialog || notices.quitting) return;
	showingDialog = true;
	revealWindow();
	void ask(boxOptions(renderFailureCopy(currentLocale(), failure), 1)).then(
		(response) => {
			finishRenderDialog(response);
		},
		(error: unknown) => {
			console.error(error instanceof Error ? error.message : String(error));
			finishRenderDialog(1);
		},
	);
}

notices = createShellController({ presentHostFailure, presentRenderFailure });

async function lifecycleBox(options: () => MessageBoxOptions, cancelId: number, target?: BrowserWindow): Promise<{ readonly response: number; readonly checkboxChecked: boolean }> {
	if (SMOKE) return { response: cancelId, checkboxChecked: false };
	if (target !== undefined && !target.isDestroyed()) target.show();
	else showWindow();
	showingDialog = true;
	try {
		const requested = options();
		const parent = target !== undefined && !target.isDestroyed() ? target : liveWindow();
		return parent === undefined ? await dialog.showMessageBox(requested) : await dialog.showMessageBox(parent, requested);
	} catch (error: unknown) {
		console.error(`desktop lifecycle dialog failed: ${error instanceof Error ? error.message : String(error)}`);
		return { response: cancelId, checkboxChecked: false };
	} finally {
		finishLifecycleDialog();
	}
}

desktopApi = new PythonDesktopApi(() => host?.pythonReady(), () => pythonProfile, () => pythonWebToken);
lifecycle = createDesktopLifecycle<BrowserWindow>({
	readPreferences: () => desktopApi.readPreferences(),
	readActivity: () => desktopApi.activity(),
	savePreferences: value => desktopApi.savePreferences(value),
	confirmClose: async target => {
		const result = await lifecycleBox(() => {
			const copy = closeDialogCopy(currentLocale());
			return {
				type: "question", title: copy.title, message: copy.message, detail: copy.detail,
				buttons: [...copy.buttons], defaultId: 0, cancelId: 2, noLink: true,
				checkboxLabel: copy.checkboxLabel, checkboxChecked: false,
			};
		}, 2, target);
		return {
			choice: result.response === 0 ? "background" : result.response === 1 ? "quit" : "cancel",
			remember: result.response !== 2 && result.checkboxChecked,
		};
	},

	reportError: async (kind: LifecycleError) => {
		const result = await lifecycleBox(() => {
			const copy = lifecycleErrorCopy(currentLocale(), kind);
			return {
				type: "warning", title: copy.title, message: copy.message, detail: copy.detail,
				buttons: [...copy.buttons], defaultId: 0, cancelId: 1, noLink: true,
			};
		}, 1);
		return result.response === 0;
	},
	hideWindow: target => {
		if (target.isDestroyed()) return;
		if (target.isFullScreen()) target.setFullScreen(false);
		target.hide();
	},
	stopBackend: () => shutdownHost(),
	applicationWillQuit: () => notices.applicationWillQuit(),
	releaseQuit: () => app.quit(),
});

function updateApprovalIndicators(): void {
	const pending = totalPendingApprovals();
	app.dock?.setBadge(pending > 0 ? String(pending) : "");
	if (tray !== undefined) refreshTrayMenu();
}

function clearWindowPending(windowId: number): void {
	const previous = windowPending.get(windowId) ?? 0;
	windowPending.delete(windowId);
	if (previous > 0) updateApprovalIndicators();
}

function applyPendingApprovals(target: BrowserWindow, count: number): void {
	const previous = windowPending.get(target.id) ?? 0;
	const attention = attentionOnPendingApprovals(previous, count, target.isFocused(), target.isVisible());
	if (attention.flash !== undefined) target.flashFrame(attention.flash);
	if (attention.notify) announceApprovals(target.getTitle() || APP_NAME, attention.pending, target);
	if (attention.pending === 0) windowPending.delete(target.id);
	else windowPending.set(target.id, attention.pending);
	if (attention.pending !== previous) updateApprovalIndicators();
}

/** One notification per rise; clicking it brings that window back with the approval in front. */
function announceApprovals(title: string, count: number, target: BrowserWindow): void {
	if (SMOKE || !Notification.isSupported()) return;
	try {
		const locale = currentLocale();
		const notification = new Notification({
			title: translate(locale, "desktop.notify.pending", { count: String(count) }),
			body: title,
		});
		notification.on("click", () => {
			if (target.isDestroyed()) return;
			if (target.isMinimized()) target.restore();
			target.show();
			target.focus();
		});
		notification.show();
	} catch (error: unknown) {
		console.error(`desktop notification unavailable: ${error instanceof Error ? error.message : String(error)}`);
	}
}

function pythonWindow(target: WindowAddress): WindowAddress {
	const hostId = host?.pythonReady()?.profileId;
	return hostId === undefined || hostId.length === 0 ? target : { ...target, hostId };
}

async function openWindow(pageUrl: string, target: WindowAddress = {}): Promise<void> {
	hostPageUrl ??= pageUrl;
	const addressed = withWindowTarget(pageUrl, target);
	const origin = new URL(addressed).origin;
	const created = new BrowserWindow({
		width: 1440,
		height: 920,
		// Rail 56 + sidebar 268 + the dock's 320px floor leaves 540px for the conversation here.
		minWidth: 1184,
		minHeight: 640,
		show: false,
		title: APP_NAME,
		icon: APP_ICON,
		autoHideMenuBar: true,
		// The page draws its own 48px toolbar. macOS hides the native title bar and keeps the traffic
		// lights inside that row; the renderer reserves the leading 78px, so the two values move together.
		...(process.platform === "darwin"
			? { titleBarStyle: "hiddenInset" as const, trafficLightPosition: { x: 16, y: 18 } }
			: {}),
		webPreferences: {
			preload: fileURLToPath(new URL("./preload.cjs", import.meta.url)),
			contextIsolation: true,
			nodeIntegration: false,
			sandbox: true,
			webSecurity: true,
			// Persist UI layout, preferences, and input history under the profile's userData directory.
			partition: STORAGE_PARTITION,
		},
	});
	windows.add(created);
	pageUrls.set(created.id, addressed);
	created.on("closed", () => {
		windows.delete(created);
		pageUrls.delete(created.id);
		clearWindowPending(created.id);
	});
	created.on("focus", () => {
		created.flashFrame(false);
	});
	// `close` is before the renderer is torn down, so a render-process-gone from that teardown
	// already sees the quitting flag and does not dialog.
	created.on("close", (event) => {
		if (lifecycle.allowQuit()) return;
		event.preventDefault();
		void lifecycle.requestClose(created);
	});
	created.webContents.on("context-menu", (_event, params) => {
		if (created.isDestroyed() || notices.quitting || showingDialog) return;
		const template = editMenuTemplate(params, currentLocale());
		if (template.length === 0) return;
		Menu.buildFromTemplate(
			template.map((item) => ({ role: item.role, label: item.label, enabled: item.enabled })),
		).popup({ window: created });
	});
	created.webContents.on("did-start-loading", () => {
		clearWindowPending(created.id);
	});
	created.webContents.on("render-process-gone", (_event, details) => {
		clearWindowPending(created.id);
		notices.renderProcessGone(details);
	});
	created.webContents.on("did-fail-load", (_event, errorCode, errorDescription, validatedURL, isMainFrame) => {
		notices.didFailLoad({ errorCode, errorDescription, validatedURL, isMainFrame });
	});
	created.webContents.on("will-navigate", (event, targetUrl) => {
		if (isAllowedNavigation(targetUrl, origin)) return;
		event.preventDefault();
		if (isExternalUrl(targetUrl)) void shell.openExternal(targetUrl);
	});
	created.webContents.setWindowOpenHandler(({ url }) => {
		if (isExternalUrl(url)) void shell.openExternal(url);
		return { action: "deny" };
	});
	try {
		await created.loadURL(addressed);
	} catch (error: unknown) {
		// The did-fail-load handler owns the dialog. Rejecting here would look like a host failure.
		console.error(error instanceof Error ? error.message : String(error));
	}
	if (created.isDestroyed() || notices.quitting) return;
	created.show();
	if (tray === undefined) refreshTrayMenu();
	if (!SMOKE) return;
	const marker: unknown = await created.webContents.executeJavaScript(SMOKE_EXPRESSION);
	if (typeof marker !== "object" || marker === null) throw new Error("Invalid desktop smoke marker");
	process.stdout.write(`desktop smoke: ${created.webContents.getURL()} ${JSON.stringify({ ...marker, desktopLocale: currentLocale() })}\n`);
	if (process.env.AMAZME_GUI_SMOKE_HOLD === "1") return;
	notices.applicationWillQuit();
	await shutdownHost();
	app.exit(0);
}

async function boot(): Promise<void> {
	app.dock?.setIcon(APP_ICON);
	const pythonExecutable = requirePythonBackend(process.env.AMAZME_PYTHON_BACKEND);
	const cwd = hostWorkingDirectory(process.env, process.cwd());
	host = createHostConnection({
		executable: pythonExecutable, cwd, env: process.env,
		...(readinessTimeout() === undefined ? {} : { readinessTimeoutMs: readinessTimeout() }),
		onStartupFailure: failure => { startupFailure = failure; },
	});
	const pageUrl = await host.start();
	const connection = host.connection();
	if (connection === undefined) throw new Error("local_host_unavailable");
	pythonProfile = connection.profilePath;
	pythonWebToken = connection.webToken;
	selectedWorkspace = connection.workspace;
	if (pythonWebToken === readControlToken(pythonProfile)) throw new Error("desktop control token is not distinct");
	const savedLocale = await desktopApi.localePreference().catch(() => undefined);
	cachedLocale = desktopLocale(savedLocale, systemLanguages());
	refreshApplicationMenu();
	const namedSession = deepLinkSession?.trim();
	await openWindow(pageUrl, pythonWindow(namedSession ? { sessionId: namedSession, workspace: selectedWorkspace } : { workspace: selectedWorkspace }));
}

async function initializeDesktop(): Promise<void> {
	if (!app.requestSingleInstanceLock()) { app.quit(); return; }

	app.on("second-instance", (_event, argv) => {
		const fresh = argv.some((arg) => arg === "--amazme-new-window");
		if (fresh && hostPageUrl !== undefined) {
			process.stdout.write("desktop window requested\n");
			void openWindow(hostPageUrl, pythonWindow({ workspace: selectedWorkspace, fresh: true }));
			return;
		}
		showWindow();
	});
	app.on("activate", () => {
		if (liveWindows().length === 0 && hostPageUrl !== undefined) void openWindow(hostPageUrl, pythonWindow({ workspace: selectedWorkspace }));
		else showWindow();
	});
	app.on("window-all-closed", () => {
		if (SMOKE) app.quit();
	});
	app.on("before-quit", (event: ElectronEvent) => {
		if (lifecycle.allowQuit()) return;
		event.preventDefault();
		if (notices.quitting) {
			requestQuit();
			return;
		}
		void requestUserQuit();
	});
	app.whenReady().then(boot).catch((error: unknown) => {
		const message = error instanceof Error ? error.message : String(error);
		console.error(message);
		if (SMOKE) {
			process.stdout.write(`desktop backend refused: ${message}\n`);
			app.exit(1);
			return;
		}
		const failure: HostFailure = startupFailure ?? {
			kind: "startup-error",
			message,
		};
		notices.startupFailed(failure);
	});
}

void initializeDesktop().catch(() => { console.error("desktop startup unavailable"); app.exit(1); });
