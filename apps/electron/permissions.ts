import { BrowserWindow, dialog, type Session, systemPreferences, type WebContents } from "electron";
import { blockedDevice, PagePermissions } from "./permission-state.ts";
import { page, permissionPrompt, trusted } from "./policy.ts";

export function permissions(session: Session, originFor: (wc: WebContents) => string | undefined) {
	const pages = new WeakMap<WebContents, PagePermissions>();
	session.setPermissionCheckHandler((sender, permission, requester, details) => {
		if (!sender || sender.isDestroyed() || !details.isMainFrame) return false;
		const origin = originFor(sender);
		if (
			!origin ||
			!URL.canParse(requester) ||
			new URL(requester).origin !== origin ||
			!trusted(sender.mainFrame, origin)
		)
			return false;
		return pages.get(sender)?.allowed(permission) ?? false;
	});
	session.setPermissionRequestHandler((sender, permission, reply, details) => {
		const win = BrowserWindow.fromWebContents(sender);
		const origin = originFor(sender);
		const state = pages.get(sender);
		if (
			!origin ||
			!win ||
			!state ||
			!details.isMainFrame ||
			!page(details.requestingUrl, origin) ||
			!trusted(sender.mainFrame, origin)
		)
			return reply(false);
		if (permission === "clipboard-sanitized-write") return reply(true);
		if (!win.isFocused()) return reply(false);
		if (state.allowed(permission)) return reply(true);
		const media = permission === "media" && "mediaTypes" in details ? details.mediaTypes : undefined;
		const title = permissionPrompt(permission, media);
		if (!title) return reply(false);
		const frame = sender.mainFrame;
		const valid = () =>
			!win.isDestroyed() &&
			!sender.isDestroyed() &&
			pages.get(sender) === state &&
			sender.mainFrame === frame &&
			trusted(frame, origin);
		void state
			.request(permission, performance.now(), async () => {
				for (const type of media ?? []) {
					const camera = type === "video";
					const reason = blockedDevice(
						systemPreferences.getMediaAccessStatus(camera ? "camera" : "microphone"),
						camera,
					);
					if (reason) {
						await dialog.showMessageBox(win, { message: reason, buttons: ["关闭"] });
						return false;
					}
				}
				const { response } = await dialog.showMessageBox(win, {
					type: "question",
					message: `允许当前页面${title}吗？`,
					buttons: ["不允许", permission === "notifications" ? "允许此页面" : "允许一次"],
					cancelId: 0,
					defaultId: 0,
				});
				if (response !== 1 || !valid()) return false;
				for (const type of media ?? []) {
					if (!valid() || !(await systemPreferences.askForMediaAccess(type === "video" ? "camera" : "microphone")))
						return false;
				}
				return valid();
			})
			.then(reply);
	});
	return (wc: WebContents) => {
		const reset = () => {
			pages.get(wc)?.close();
			pages.set(wc, new PagePermissions());
		};
		reset();
		const mark = () => {
			if (wc.isFocused() && originFor(wc)) pages.get(wc)?.input(performance.now());
		};
		wc.on("before-mouse-event", (_, mouse) => {
			if (mouse.type === "mouseDown" && mouse.button === "left") mark();
		});
		wc.on("before-input-event", (_, key) => {
			if (key.type === "keyDown" && !key.isAutoRepeat && ["Enter", " "].includes(key.key)) mark();
		});
		wc.on("blur", () => pages.get(wc)?.blur());
		wc.on("did-start-navigation", (event) => {
			if (event.isMainFrame) reset();
		});
		wc.on("did-navigate-in-page", (_, _url, main) => {
			if (main) reset();
		});
		wc.once("destroyed", () => pages.get(wc)?.close());
	};
}
