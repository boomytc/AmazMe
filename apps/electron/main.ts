import { homedir } from "node:os";
import { join } from "node:path";
import {
	app,
	BrowserWindow,
	dialog,
	type IpcMainEvent,
	type IpcMainInvokeEvent,
	nativeTheme,
	screen,
	session,
	shell,
	type WebContents,
} from "electron";
import { ReferenceHost } from "../roam/plugins/host-bridge/spec/reference-host.ts";
import { type HostMessage, readPageMessage } from "../roam/plugins/host-bridge/spec/schemas.ts";
import { VERSION } from "../roam/plugins/host-bridge/spec/wire.ts";
import { SIGNED_IN_PATH } from "../roam/src/app.ts";
import { downloads } from "./downloads.ts";
import { dragBridge } from "./drag.ts";
import { files } from "./files.ts";
import { desktopMenu } from "./menu.ts";
import { permissions } from "./permissions.ts";
import { areas, external, page, trusted } from "./policy.ts";
import { connect } from "./service.ts";
import { titlebar } from "./titlebar.ts";
import { openLink, readLayout, routeOf, type Saved, saveLayout, visibleBounds } from "./windows.ts";

declare const AMAZME_VERSION: string;
app.setPath("userData", join(homedir(), "Library", "Application Support", "AmazMe", "Electron"));
app.enableSandbox();
const windows = new Map<
	BrowserWindow,
	{ saved: Saved; origin: () => string | undefined; go: (action: string) => void }
>();
const layoutPath = join(app.getPath("userData"), "windows.json");
const layout = readLayout(layoutPath);
let quitting = false;
let starting = false;
let initialized = false;
let deepLink: string | undefined;
const scheme = app.name.endsWith(" Dev") ? "app.amazingboom.amazme.dev" : "app.amazingboom.amazme";

function save() {
	if (quitting) return;
	const open = [...windows.values()].map((w) => w.saved);
	if (open.length) layout.windows = open;
	try {
		saveLayout(layoutPath, layout);
	} catch {
		console.warn("Window positions could not be saved");
	}
}
function current() {
	return BrowserWindow.getFocusedWindow() ?? windows.keys().next().value;
}
function activate() {
	const win = current();
	if (!win) {
		if (initialized && !starting) void launch(layout.windows[0] ?? { route: "/" });
		return;
	}
	if (!windows.get(win)?.origin()) return;
	if (win.isMinimized()) win.restore();
	win.show();
}
async function launch(saved: Saved, rest: Saved[] = []) {
	if (quitting) return;
	starting = true;
	try {
		const service = await connect();
		if (!quitting) openWindow(service, saved, rest);
	} catch {
		starting = false;
		await retry(undefined, saved, rest);
	}
}
const recovering = new Set<BrowserWindow | undefined>();
async function retry(win: BrowserWindow | undefined, saved: Saved, rest: Saved[]) {
	if (quitting || recovering.has(win) || win?.isDestroyed()) return;
	recovering.add(win);
	const result = await dialog.showMessageBox({
		type: "error",
		message: "无法连接到本机的 AmazMe",
		buttons: ["重试", "关闭"],
		cancelId: 1,
	});
	if (win && !win.isDestroyed()) win.destroy();
	recovering.delete(win);
	starting = false;
	if (result.response === 0) void launch(saved, rest);
	else if (!windows.size && !layout.tray) app.quit();
}
function canvas() {
	return nativeTheme.shouldUseDarkColors ? "#1b1b1b" : "#fcfcfc";
}
function openWindow({ origin, owner }: Awaited<ReturnType<typeof connect>>, saved: Saved, rest: Saved[]) {
	const bounds = saved.bounds ? visibleBounds(saved.bounds, screen.getDisplayMatching(saved.bounds).workArea) : {};
	const win = new BrowserWindow({
		width: 1409,
		height: 840,
		...bounds,
		minWidth: 460,
		minHeight: 320,
		show: false,
		title: app.name,
		backgroundColor: canvas(),
		titleBarStyle: "hidden",
		trafficLightPosition: { x: 19, y: 19 },
		webPreferences: {
			sandbox: true,
			contextIsolation: true,
			nodeIntegration: false,
			preload: join(import.meta.dirname, "preload.cjs"),
			additionalArguments: [`--amazme-origin=${origin}`],
		},
	});

	const wc = win.webContents;
	const host = new ReferenceHost();
	let login = true;
	let sheet = false;
	let sequence = 0;
	let revealed = false;
	const initial = saved.route;
	let restoring = initial !== "/";
	const failed = () => retry(win, saved, rest);
	const timeout = setTimeout(() => void failed(), 45000);
	function ready() {
		return !login && revealed && !win.isDestroyed() && trusted(wc.mainFrame, origin);
	}
	windows.set(win, { saved, origin: () => (ready() ? origin : undefined), go: navigate });
	function remember() {
		if (!revealed || win.isDestroyed() || quitting) return;
		saved.bounds = win.getNormalBounds();
		saved.maximized = win.isMaximized();
		save();
	}
	win.on("moved", remember);
	win.on("resized", remember);
	win.on("maximize", remember);
	win.on("unmaximize", remember);
	const drag = dragBridge(win, origin, send);
	let pointer = 0;
	let barStart = titlebar(win.getContentBounds().width).end;
	wc.on("before-mouse-event", (_event, mouse) => {
		if (!ready() || host.covered) return;
		if (mouse.type === "mouseMove" && mouse.y < 52 && mouse.x >= barStart) {
			overBar = true;
			send({ kind: "pointer", version: VERSION, ask: ++pointer, at: { x: mouse.x, y: mouse.y } });
		} else if (pointer && (mouse.type === "mouseLeave" || mouse.y >= 52 || mouse.x < barStart) && overBar) {
			overBar = false;
			send({ kind: "pointer", version: VERSION, ask: ++pointer, at: null });
		}
	});
	let overBar = false;
	wc.ipc.on("begin-drag", (e, value) => {
		let started = false;
		try {
			if (!valid(e) || !ready() || host.covered) return;
			const reading = readPageMessage(value);
			if (reading.kind === "take" && reading.message.kind === "drag") started = drag.start(reading.message.files);
		} finally {
			e.returnValue = started;
		}
	});
	wc.on("did-start-navigation", (event) => {
		if (event.isMainFrame && !event.isSameDocument) drag.cancel();
	});
	wc.on("did-finish-load", () => {
		if (!login && page(wc.getURL(), origin)) controls();
	});
	function valid(e: IpcMainEvent | IpcMainInvokeEvent, auth = false) {
		return (
			!win.isDestroyed() &&
			e.sender === wc &&
			e.senderFrame === wc.mainFrame &&
			trusted(e.senderFrame, origin, auth) &&
			login === auth
		);
	}
	function send(message: HostMessage) {
		wc.send("host", message);
	}
	function neighbor(offset: number) {
		const history = wc.navigationHistory;
		const index = history.getActiveIndex() + offset;
		return index >= 0 && index < history.length() && page(history.getEntryAtIndex(index)?.url ?? "", origin);
	}
	function controls() {
		wc.send("history", neighbor(-1), neighbor(1));
	}
	function navigate(action: unknown) {
		if (win.isDestroyed() || host.covered) return;
		if (action === "help") {
			void shell.openPath(join(import.meta.dirname, "说明.txt"));
			return;
		}
		if (action === "home") send({ kind: "navigate", version: VERSION, key: "/", entry: "push" });
		else if (action === "back" && neighbor(-1)) wc.navigationHistory.goBack();
		else if (action === "forward" && neighbor(1)) wc.navigationHistory.goForward();
		wc.focus();
	}
	function update(event: Parameters<ReferenceHost["take"]>[0]) {
		for (const message of host.take(event)) {
			sequence = message.sequence;
			const data = { version: VERSION, sequence, values: areas(win.getContentBounds().width) } as const;
			if (message.kind === "hello")
				send({ ...data, kind: "hello", capabilities: ["route", "signIn", "pointer", "fileDrag"] });
			else send({ ...data, kind: "values" });
		}
	}
	wc.ipc.handle("login", async (e) => {
		if (!valid(e, true)) return null;
		const secret = await owner();
		return valid(e, true) ? secret : null;
	});
	wc.ipc.on("authorized", (e, ok) => {
		if (!valid(e, true)) return;
		if (ok !== true) return void failed();
		login = false;
		const target = routeOf(saved.route) ?? "/";
		void wc.loadURL(origin + target).catch(async () => {
			if (win.isDestroyed()) return;
			if (!restoring) return failed();
			restoring = false;
			saved.route = "/";
			await wc.loadURL(`${origin}/`).catch(failed);
		});
	});
	wc.ipc.on("page", (e, value) => {
		if (!valid(e)) return;
		const reading = readPageMessage(value);
		if (reading.kind !== "take") return;
		const m = reading.message;
		if ("sequence" in m && m.sequence > sequence) return;
		update({ kind: "page", message: m });
		if (m.kind === "hello" || m.kind === "appearance")
			nativeTheme.themeSource = m.kind === "hello" ? m.appearance : m.preference;
		if (host.signedOut) return void failed();
		if (m.kind === "pointer" && m.ask === pointer) wc.send("hit", m.control);
		if (m.kind === "download") drag.answer(m.ask, m.url);
		if (m.kind === "bye" || m.kind === "hello") drag.cancel();
		if (m.kind === "ready" && !host.covered) {
			clearTimeout(timeout);
			if (!revealed) {
				revealed = true;
				if (saved.maximized) win.maximize();
				starting = false;
				wc.navigationHistory.clear();
				if (restoring) wc.send("restoring", initial);
				win.show();
				remember();
				const [next, ...remaining] = rest;
				if (next) void launch(next, remaining);
				else if (deepLink) {
					const route = deepLink;
					deepLink = undefined;
					void launch({ route });
				}
			}
			controls();
		}
		if (m.kind === "route") {
			const key = routeOf(m.key);
			if (key) {
				saved.route = key;
				remember();
			}
			controls();
		}
	});
	wc.ipc.once("missing-route", (e) => {
		if (!valid(e) || !restoring || saved.route !== initial || !ready()) return;
		restoring = false;
		send({ kind: "navigate", version: VERSION, key: "/", entry: "replace" });
	});
	wc.ipc.on("navigate", (e, command) => {
		if (valid(e)) navigate(command);
	});
	wc.ipc.handle("files", async (e, value) => {
		if (!valid(e) || host.covered || sheet) return null;
		sheet = true;
		try {
			return await files(win, value);
		} catch {
			if (!win.isDestroyed())
				await dialog.showMessageBox(win, { type: "error", message: "无法访问这个文件", buttons: ["关闭"] });
			return null;
		} finally {
			sheet = false;
		}
	});
	win.on("resize", () => {
		barStart = titlebar(win.getContentBounds().width).end;
		if (!login && sequence) update({ kind: "values-changed" });
	});
	win.on("close", remember);
	win.on("closed", () => {
		clearTimeout(timeout);
		drag.cancel();
		windows.delete(win);
		if (!revealed) starting = false;
		if (windows.size) save();
	});
	wc.setWindowOpenHandler(({ url }) => {
		if (!login && trusted(wc.mainFrame, origin) && external(url)) void shell.openExternal(url).catch(() => {});
		return { action: "deny" };
	});
	wc.on("will-navigate", (event) => {
		if (page(event.url, origin) && !login) return;
		event.preventDefault();
		if (!login && external(event.url) && new URL(event.url).origin !== origin)
			void shell.openExternal(event.url).catch(() => {});
	});
	wc.on("will-redirect", (event) => {
		if (event.isMainFrame && (login || !page(event.url, origin))) event.preventDefault();
	});
	wc.on("did-navigate-in-page", (_e, _url, main) => {
		if (main && !login) controls();
	});
	wc.on("render-process-gone", () => void failed());
	void wc.loadURL(origin + SIGNED_IN_PATH).catch(failed);
}

if (app.requestSingleInstanceLock()) {
	app.on("open-url", (event, url) => {
		event.preventDefault();
		const route = openLink(url, scheme);
		if (!route) return;
		if (!initialized || starting) deepLink = route;
		else void launch({ route });
	});
	app.on("before-quit", () => {
		save();
		quitting = true;
	});
	app.on("second-instance", activate);
	app.on("activate", activate);
	app.on("window-all-closed", () => {
		if (!layout.tray && !recovering.size && !starting) app.quit();
	});
	void app.whenReady().then(() => {
		app.setAboutPanelOptions({ applicationVersion: AMAZME_VERSION, version: "" });
		nativeTheme.on("updated", () => {
			for (const win of windows.keys()) if (!win.isDestroyed()) win.setBackgroundColor(canvas());
		});
		const originFor = (wc: WebContents) => {
			const win = BrowserWindow.fromWebContents(wc);
			return win ? windows.get(win)?.origin() : undefined;
		};
		const watchPermissions = permissions(session.defaultSession, originFor);
		app.on("browser-window-created", (_, win) => watchPermissions(win.webContents));
		const recent = downloads(session.defaultSession, originFor, () => refresh());
		const refresh = desktopMenu({
			downloads: recent,
			showTray: layout.tray,
			setTray: (enabled) => {
				layout.tray = enabled;
				save();
			},
			create: () => {
				const bounds = current()?.getNormalBounds();
				if (bounds) {
					bounds.x += 22;
					bounds.y += 22;
				}
				void launch({ route: "/", bounds });
			},
			go: (action) => {
				const win = current();
				if (win) windows.get(win)?.go(action);
				else activate();
			},
		});
		initialized = true;
		const [first, ...rest] = layout.windows;
		void launch(first ?? { route: "/" }, rest);
	});
} else app.quit();
