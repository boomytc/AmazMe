import { BrowserWindow, dialog, type Session, systemPreferences, type WebContents } from "electron";
import { page, permissionPrompt, trusted } from "./policy.ts";

export function permissions(session: Session, originFor: (wc: WebContents) => string | undefined) {
	const active = new WeakSet<WebContents>();
	const input = new WeakMap<WebContents, number>();
	const granted = new WeakMap<WebContents, Set<string>>();
	session.setPermissionCheckHandler((sender, permission, requester, details) => {
		if (!sender || sender.isDestroyed() || !details.isMainFrame) return false;
		const origin = originFor(sender);
		if (!origin || requester !== origin || !trusted(sender.mainFrame, origin)) return false;
		return (
			permission === "clipboard-sanitized-write" ||
			(permission === "notifications" && granted.get(sender)?.has(permission) === true)
		);
	});
	session.setPermissionRequestHandler((sender, permission, reply, details) => {
		const win = BrowserWindow.fromWebContents(sender);
		const origin = originFor(sender);
		if (
			!origin ||
			!win ||
			!details.isMainFrame ||
			!page(details.requestingUrl, origin) ||
			!trusted(sender.mainFrame, origin)
		)
			return reply(false);
		if (permission === "clipboard-sanitized-write") return reply(true);
		if (!win.isFocused() || active.has(sender) || Date.now() - (input.get(sender) ?? 0) > 5000) return reply(false);
		input.delete(sender);
		const media = permission === "media" && "mediaTypes" in details ? details.mediaTypes : undefined;
		const title = permissionPrompt(permission, media);
		if (!title) return reply(false);
		const frame = sender.mainFrame;
		const valid = () =>
			!win.isDestroyed() && !sender.isDestroyed() && sender.mainFrame === frame && trusted(frame, origin);
		active.add(sender);
		const ask = async () => {
			const { response } = await dialog.showMessageBox(win, {
				type: "question",
				message: `允许当前页面${title}吗？`,
				buttons: ["不允许", "允许"],
				cancelId: 0,
				defaultId: 0,
			});
			if (response !== 1 || !valid()) return false;
			for (const type of media ?? []) {
				if (!valid() || !(await systemPreferences.askForMediaAccess(type === "video" ? "camera" : "microphone")))
					return false;
			}
			if (!valid()) return false;
			if (permission === "notifications") {
				granted.set(sender, new Set([permission]));
				sender.once("did-navigate", () => granted.delete(sender));
			}
			return true;
		};
		void ask()
			.catch(() => false)
			.then((ok) => {
				active.delete(sender);
				reply(ok);
			});
	});
	return (wc: WebContents) => {
		const mark = () => {
			if (wc.isFocused() && originFor(wc)) input.set(wc, Date.now());
		};
		wc.on("before-mouse-event", (_, mouse) => {
			if (mouse.type === "mouseDown") mark();
		});
		wc.on("before-input-event", (_, key) => {
			if (key.type === "keyDown" && !key.isAutoRepeat) mark();
		});
		wc.on("did-navigate", () => input.delete(wc));
	};
}
