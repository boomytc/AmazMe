import { isAbsolute, normalize } from "node:path";
import type { Values } from "../roam/plugins/host-bridge/spec/schemas.ts";
import { SIGNED_IN_PATH } from "../roam/src/app.ts";
import { titlebar } from "./titlebar.ts";

export function localOrigin(port: number) {
	if (!Number.isInteger(port) || port <= 0 || port > 65535 || port === 8799) throw new Error("Invalid AmazMe port");
	return `http://127.0.0.1:${port}`;
}
export function ownerSecret(link: unknown, origin: string) {
	if (typeof link !== "string") throw new Error("Missing sign-in");
	const url = new URL(link);
	if (
		url.origin !== origin ||
		url.pathname !== "/_pi-roam/sign-in/owner/" ||
		url.username ||
		url.password ||
		url.search ||
		url.hash.length < 2
	)
		throw new Error("Invalid sign-in");
	return url.hash.slice(1);
}
export function page(url: string, origin: string) {
	if (!URL.canParse(url)) return false;
	const u = new URL(url);
	return (
		u.origin === origin &&
		u.protocol === "http:" &&
		!u.username &&
		!u.password &&
		!/^\/(?:_pi-roam|_p4)(?:\/|$)/.test(u.pathname)
	);
}
export function trusted(frame: { origin: string; url: string } | null, origin: string, login = false) {
	return frame?.origin === origin && (login ? frame.url === origin + SIGNED_IN_PATH : page(frame.url, origin));
}
export function external(url: string) {
	if (!URL.canParse(url)) return false;
	const u = new URL(url);
	return ["https:", "http:", "mailto:"].includes(u.protocol) && !u.username && !u.password;
}
export function fileRequest(value: unknown) {
	if (!value || typeof value !== "object" || !("action" in value)) return;
	const { action } = value;
	const path = "path" in value ? value.path : undefined;
	if (
		path !== undefined &&
		(typeof path !== "string" || path.includes("\0") || !isAbsolute(path) || normalize(path) !== path)
	)
		return;
	if (action === "file" || action === "folder") return { action, path } as const;
	if (path && (action === "save" || action === "preview" || action === "reveal")) return { action, path } as const;
}
export function areas(width: number): Values {
	const { left, buttons, height, end } = titlebar(width);
	return {
		insets: { top: 52, right: 0, bottom: 0, left: 0 },
		titlebarArea: { x: end, y: 0, width: Math.max(0, width - end), height: 52 },
		titlebarAreaInsetRight: 0,
		regions: [
			{ id: "window-controls", x: 0, y: 0, width: 90, height: 52 },
			{ id: "navigation", x: left, y: Math.floor((52 - height) / 2), width: buttons, height },
		],
	};
}

export function downloadAllowed(chain: readonly string[], origin: string) {
	return (
		chain.length > 0 &&
		chain.every((raw) => {
			if (!URL.canParse(raw)) return false;
			const url = new URL(raw);
			return url.protocol === "blob:" ? url.origin === origin : page(raw, origin);
		})
	);
}

export function permissionPrompt(permission: string, media?: readonly string[]) {
	if (permission === "notifications") return "发送通知";
	if (permission === "clipboard-read") return "读取剪贴板";
	if (permission !== "media" || !media?.length || media.some((kind) => kind !== "audio" && kind !== "video")) return;
	return media.map((kind) => (kind === "video" ? "使用摄像头" : "使用麦克风")).join("和");
}
