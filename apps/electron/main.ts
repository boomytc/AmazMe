import { homedir } from "node:os";
import { join } from "node:path";
import {
	app,
	BrowserWindow,
	dialog,
	type IpcMainEvent,
	type IpcMainInvokeEvent,
	Menu,
	nativeTheme,
	shell,
} from "electron";
import { ReferenceHost } from "../roam/plugins/host-bridge/spec/reference-host.ts";
import { type HostMessage, readPageMessage } from "../roam/plugins/host-bridge/spec/schemas.ts";
import { VERSION } from "../roam/plugins/host-bridge/spec/wire.ts";
import { SIGNED_IN_PATH } from "../roam/src/app.ts";
import { files } from "./files.ts";
import { areas, external, page, trusted } from "./policy.ts";
import { connect } from "./service.ts";

app.setPath("userData", join(homedir(), "Library", "Application Support", "AmazMe", "Electron"));
app.enableSandbox();
let current: BrowserWindow | undefined;
let starting = false;
function focus() {
	if (current?.isMinimized()) current.restore();
	current?.show();
}
async function launch() {
	if (starting || recovering) return;
	if (current) return focus();
	starting = true;
	try {
		const service = await connect();
		openWindow(service);
	} catch {
		starting = false;
		await retry();
	}
}
let recovering = false;
async function retry() {
	if (recovering) return;
	recovering = true;
	const result = await dialog.showMessageBox({
		type: "error",
		message: "无法连接到本机的 AmazMe",
		buttons: ["重试", "退出"],
		cancelId: 1,
	});
	if (result.response !== 0) return app.quit();
	current?.destroy();
	recovering = false;
	await launch();
}

function openWindow({ origin, owner }: Awaited<ReturnType<typeof connect>>) {
	const win = new BrowserWindow({
		width: 1409,
		height: 840,
		minWidth: 460,
		minHeight: 320,
		show: false,
		title: app.name,
		backgroundColor: nativeTheme.shouldUseDarkColors ? "#1b1b1b" : "#fbfbfb",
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
	current = win;
	const wc = win.webContents;
	const host = new ReferenceHost();
	let login = true;
	let sheet = false;
	let sequence = 0;
	const timeout = setTimeout(() => void retry(), 45000);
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
		if (action === "home") send({ kind: "navigate", version: VERSION, key: "/", entry: "push" });
		else if (action === "back" && neighbor(-1)) wc.navigationHistory.goBack();
		else if (action === "forward" && neighbor(1)) wc.navigationHistory.goForward();
		wc.focus();
	}
	function update(event: Parameters<ReferenceHost["take"]>[0]) {
		for (const message of host.take(event)) {
			sequence = message.sequence;
			const data = { version: VERSION, sequence, values: areas(win.getContentBounds().width) } as const;
			if (message.kind === "hello") send({ ...data, kind: "hello", capabilities: ["route", "signIn"] });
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
		if (ok !== true) return void retry();
		login = false;
		void wc.loadURL(`${origin}/`).catch(() => retry());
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
		if (host.signedOut) return void retry();
		if (m.kind === "ready" && !host.covered) {
			clearTimeout(timeout);
			if (starting) {
				starting = false;
				wc.navigationHistory.clear();
				win.show();
			}
			controls();
		}
		if (m.kind === "route") controls();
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
		if (!login && sequence) update({ kind: "values-changed" });
	});
	win.on("closed", () => {
		clearTimeout(timeout);
		current = undefined;
		starting = false;
	});
	// Keep copy working in the editor and terminal without granting clipboard reads to plugins or frames.
	wc.session.setPermissionRequestHandler((sender, permission, reply, details) => {
		reply(
			sender === wc &&
				!login &&
				details.isMainFrame &&
				permission === "clipboard-sanitized-write" &&
				trusted(wc.mainFrame, origin),
		);
	});
	wc.session.setPermissionCheckHandler(
		(sender, permission, requester, details) =>
			sender === wc &&
			!login &&
			details.isMainFrame &&
			permission === "clipboard-sanitized-write" &&
			requester === origin,
	);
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
	wc.on("render-process-gone", () => {
		if (!win.isDestroyed()) void retry();
	});
	Menu.setApplicationMenu(
		Menu.buildFromTemplate([
			{ role: "appMenu" },
			{ role: "editMenu", label: "编辑" },
			{
				label: "导航",
				submenu: [
					{ label: "后退", accelerator: "Cmd+[", click: () => navigate("back") },
					{ label: "前进", accelerator: "Cmd+]", click: () => navigate("forward") },
					{ label: "首页", accelerator: "Cmd+Shift+H", click: () => navigate("home") },
					{ role: "reload", label: "重新加载" },
					{ role: "togglefullscreen", label: "切换全屏" },
				],
			},
			{ role: "windowMenu", label: "窗口" },
		]),
	);
	void wc.loadURL(origin + SIGNED_IN_PATH).catch(() => retry());
}
if (app.requestSingleInstanceLock()) {
	app.on("second-instance", () => {
		if (!starting) void launch();
	});
	app.on("activate", () => {
		if (app.isReady()) void launch();
	});
	app.on("window-all-closed", () => {
		if (!recovering && !current && !starting) app.quit();
	});
	void app.whenReady().then(launch);
} else app.quit();
