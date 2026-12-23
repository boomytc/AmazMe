// The Mac host installs this reply handler only in local windows. An active connection to this Mac
// can still show a different machine's files. Never hand those paths to Finder.
import type { MachineId } from "@earendil-works/pi-roam/v1/environments";
import { ContextMenu, Menu, useMessages } from "@earendil-works/pi-roam/v1/web";
import { createElement, type KeyboardEvent } from "react";
import { messages } from "./messages.ts";

type Pick = "file" | "folder";
type Action = "reveal" | "preview" | "save";
type Host = { postMessage(request: { action: Pick | Action; path?: string }): Promise<unknown> };

export function localFiles(machine: MachineId | undefined, device: MachineId | undefined) {
	if (!machine || machine !== device || typeof window === "undefined" || window !== window.top) return undefined;
	const host = (window as Window & { webkit?: { messageHandlers?: { amazmeFiles?: Host } } }).webkit?.messageHandlers
		?.amazmeFiles;
	return typeof host?.postMessage === "function" ? host : undefined;
}

export type LocalFiles = NonNullable<ReturnType<typeof localFiles>>;

export async function pickLocal(host: LocalFiles, action: Pick, start?: string): Promise<string | undefined> {
	const picked = await host.postMessage(start?.startsWith("/") ? { action, path: start } : { action });
	if (picked == null) return undefined;
	if (typeof picked !== "string" || !picked.startsWith("/") || picked.includes("\0"))
		throw new Error("Invalid file selection");
	return picked;
}

function request(host: LocalFiles, action: Action, path: string) {
	// The host reports file errors in a sheet. The reply can also disappear with its window.
	void host.postMessage({ action, path }).catch(() => {});
}

export function fileInteractions(host: LocalFiles | undefined, path: string, file: boolean) {
	if (!host) return {};
	return {
		onKeyDownCapture(event: KeyboardEvent) {
			if (
				event.target !== event.currentTarget ||
				event.defaultPrevented ||
				event.altKey ||
				event.ctrlKey ||
				event.nativeEvent.isComposing
			)
				return;
			const key = event.key.toLowerCase();
			let action: Action | undefined;
			if (file && !event.metaKey && !event.shiftKey && key === " ") action = "preview";
			if (event.metaKey && !event.shiftKey && key === "enter") action = "reveal";
			if (file && event.metaKey && event.shiftKey && key === "s") action = "save";
			if (!action) return;
			event.preventDefault();
			event.stopPropagation();
			if (!event.repeat) request(host, action, path);
		},
	};
}

export function LocalFileItems({
	host,
	path,
	folder = false,
	context = false,
}: {
	host: LocalFiles | undefined;
	path: string;
	folder?: boolean;
	context?: boolean;
}) {
	const { t } = useMessages(messages);
	if (!host) return null;
	const items = folder ? (["reveal"] as const) : (["preview", "reveal", "save"] as const);
	return items.map((action) =>
		createElement(
			context ? ContextMenu.Item : Menu.Item,
			{ key: action, onClick: () => request(host, action, path) },
			t(action === "preview" ? "quickLook" : action === "save" ? "saveAs" : "showFinder"),
		),
	);
}
