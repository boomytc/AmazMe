import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { isRouteKey } from "../roam/plugins/host-bridge/spec/schemas.ts";

export type Frame = { x: number; y: number; width: number; height: number };
export type Saved = { route: string; bounds?: Frame; maximized?: boolean };
export type Layout = { windows: Saved[]; tray: boolean };

// Avoid persisting sign-in links, download tickets and arbitrary query parameters.
export function routeOf(value: unknown): string | undefined {
	if (typeof value !== "string" || !isRouteKey(value)) return;
	const url = new URL(value, "http://localhost");
	if (!/^\/(?:$|(?:w|at|-)\/)/.test(url.pathname)) return;
	for (const part of url.pathname.split("/")) {
		const literal = decodeURIComponent(part);
		if (literal.includes("/") || literal.includes("\\") || Array.from(literal).some((c) => c.charCodeAt(0) < 32))
			return;
	}
	for (const [key] of url.searchParams) if (!["app", "from", "view", "piece"].includes(key)) return;
	return url.pathname + url.search;
}
export function openLink(value: string, scheme: string) {
	const start = `${scheme}://open`;
	if (!value.startsWith(`${start}/`)) return;
	return routeOf(value.slice(start.length));
}
function frame(value: unknown): value is Frame {
	if (!value || typeof value !== "object") return false;
	const { x, y, width, height } = value as Frame;
	return (
		[x, y, width, height].every((n) => Number.isSafeInteger(n) && Math.abs(n) < 100000) && width >= 460 && height >= 320
	);
}
export function layoutOf(raw: unknown): Layout {
	const layout: Layout = { windows: [], tray: false };
	if (raw && typeof raw === "object") {
		layout.tray = "tray" in raw && raw.tray === true;
		if ("windows" in raw && Array.isArray(raw.windows)) {
			for (const item of raw.windows.slice(0, 16)) {
				if (!item || typeof item !== "object") continue;
				const copy: Saved = { route: routeOf(item.route) ?? "/", maximized: item.maximized === true };
				if (frame(item.bounds)) {
					const { x, y, width, height } = item.bounds;
					copy.bounds = { x, y, width, height };
				}
				layout.windows.push(copy);
			}
		}
	}
	if (!layout.windows.length) layout.windows.push({ route: "/" });
	return layout;
}
export function visibleBounds(request: Frame, display: Frame): Frame {
	const width = Math.min(display.width, request.width);
	const height = Math.min(display.height, request.height);
	return {
		width,
		height,
		x: Math.max(display.x, Math.min(request.x, display.x + display.width - width)),
		y: Math.max(display.y, Math.min(request.y, display.y + display.height - height)),
	};
}
export function readLayout(path: string) {
	try {
		return layoutOf(JSON.parse(readFileSync(path, "utf8")));
	} catch {
		return layoutOf(null);
	}
}
export function saveLayout(path: string, layout: Layout) {
	const temp = `${path}.tmp`;
	writeFileSync(temp, JSON.stringify(layout), { mode: 0o600 });
	renameSync(temp, path);
}
