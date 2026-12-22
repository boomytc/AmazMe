/**
 * Failure dialogs for the page process and the local backend connector.
 *
 * Titles, bodies, and button labels are assembled here from the page catalog (`desktop.*`). The
 * main process only shows the result. The reload button loads the host address again; the other
 * button quits.
 */
import type { Locale } from "@amazme/web/locale";
import { errorCodeCopy } from "@amazme/web/errors";
import { translate, type MessageKey } from "@amazme/web/strings";
import type { HostStartupFailure } from "./host.ts";

/** Chromium `net::ERR_ABORTED`. A load the page itself replaced, or a window tearing down. */
const ERR_ABORTED = -3;

/** Cap on the diagnostic message placed in the dialog box. */
export const HOST_DIALOG_DETAIL_CHARS = 4_000;

const RENDER_REASONS = {
	"clean-exit": "desktop.render.reason.clean-exit",
	"abnormal-exit": "desktop.render.reason.abnormal-exit",
	killed: "desktop.render.reason.killed",
	crashed: "desktop.render.reason.crashed",
	oom: "desktop.render.reason.oom",
	"launch-failed": "desktop.render.reason.launch-failed",
	"integrity-failure": "desktop.render.reason.integrity-failure",
	"memory-eviction": "desktop.render.reason.memory-eviction",
} as const satisfies Record<string, MessageKey>;

export type RenderFailure =
	| {
			readonly kind: "render-process-gone";
			readonly reason: string;
			readonly exitCode: number;
	  }
	| {
			readonly kind: "did-fail-load";
			readonly isMainFrame: boolean;
			readonly errorCode: number;
			readonly errorDescription: string;
			readonly validatedURL: string;
	  };

/** A host connection or startup failure that the desktop shell can explain. */
export type HostFailure =
	| HostStartupFailure
	| { readonly kind: "startup-error"; readonly message: string };

export interface RenderDialogCopy {
	readonly title: string;
	readonly message: string;
	readonly detail: string;
	/** Index 0 loads the host address again. Index 1 quits the app. */
	readonly buttons: readonly [string, string];
}

export interface HostDialogCopy {
	readonly title: string;
	readonly message: string;
	readonly detail: string;
	/** The only button quits the app. The dialog has already decided the host is unavailable. */
	readonly buttons: readonly [string];
}

export interface QuitDialogCopy {
	readonly title: string;
	readonly message: string;
	readonly detail: string;
	readonly buttons: readonly [string, string];
}

export interface CloseDialogCopy {
	readonly title: string;
	readonly message: string;
	readonly detail: string;
	readonly buttons: readonly [string, string, string];
	readonly checkboxLabel: string;
}

export function closeDialogCopy(locale: Locale): CloseDialogCopy {
	return {
		title: translate(locale, "desktop.close.title"),
		message: translate(locale, "desktop.close.title"),
		detail: translate(locale, "desktop.close.detail"),
		buttons: [
			translate(locale, "desktop.close.background"),
			translate(locale, "desktop.close.quit"),
			translate(locale, "desktop.dialog.cancel"),
		],
		checkboxLabel: translate(locale, "desktop.close.remember"),
	};
}

export function lifecycleErrorCopy(locale: Locale, kind: "activity" | "preferences" | "shutdown"): QuitDialogCopy {
	const prefix = kind;
	return {
		title: translate(locale, `desktop.lifecycle.${prefix}.title`),
		message: translate(locale, `desktop.lifecycle.${prefix}.title`),
		detail: translate(locale, `desktop.lifecycle.${prefix}.detail`),
		buttons: [translate(locale, `desktop.lifecycle.${prefix}.retry`), translate(locale, "desktop.lifecycle.later")],
	};
}

export type RenderDialogRecovery = { readonly kind: "load"; readonly url: string } | { readonly kind: "quit" };

/**
 * What the reload button does. Index 0 loads `hostUrl` with `loadURL`. `webContents.reload()` is
 * not used: a first load that never committed has no document to reload, so it would not come
 * back to the host. Any other button, a quit already in progress, or a missing host address leaves.
 */
export function renderDialogRecovery(
	response: number,
	quitting: boolean,
	hostUrl: string | undefined,
): RenderDialogRecovery {
	if (response === 0 && !quitting && hostUrl !== undefined && hostUrl.length > 0) {
		return { kind: "load", url: hostUrl };
	}
	return { kind: "quit" };
}

/** A load the user or the page aborted, not a failure worth a dialog. */
export function isIntentionalLoadAbort(errorCode: number, errorDescription: string): boolean {
	return errorCode === ERR_ABORTED || errorDescription === "ERR_ABORTED";
}

/**
 * Whether this renderer event should open the reload/quit dialog. Quitting wins: a normal
 * app quit tears the page down, and that is not a failure. Hiding through the tray is not a
 * render failure either. Subframes and aborted loads are ignored even while the app is running.
 */
export function shouldPresentRenderFailure(quitting: boolean, failure: RenderFailure): boolean {
	if (quitting) return false;
	if (failure.kind === "render-process-gone") return true;
	if (!failure.isMainFrame) return false;
	return !isIntentionalLoadAbort(failure.errorCode, failure.errorDescription);
}

function boundedDiagnostic(message: string): string {
	const normalized = message.replace(/\r\n/gu, "\n").replace(/\r/gu, "\n").trim();
	if (normalized.length === 0) return "";
	return normalized.length > HOST_DIALOG_DETAIL_CHARS
		? `...\n${normalized.slice(-HOST_DIALOG_DETAIL_CHARS)}`
		: normalized;
}

function renderReason(locale: Locale, reason: string): string {
	const key = Object.hasOwn(RENDER_REASONS, reason) ? RENDER_REASONS[reason as keyof typeof RENDER_REASONS] : undefined;
	return key === undefined ? translate(locale, "desktop.render.reason.unknown") : translate(locale, key);
}

/** Reload / quit copy for a page-process failure. `detail` is the URL, or empty. */
export function renderFailureCopy(locale: Locale, failure: RenderFailure): RenderDialogCopy {
	const buttons = [translate(locale, "desktop.dialog.reload"), translate(locale, "desktop.dialog.quit")] as const;
	if (failure.kind === "render-process-gone") {
		return {
			title: translate(locale, "desktop.render.gone.title"),
			message: translate(locale, "desktop.render.gone.message", {
				reason: renderReason(locale, failure.reason),
				exitCode: String(failure.exitCode),
			}),
			detail: "",
			buttons,
		};
	}
	return {
		title: translate(locale, "desktop.render.load.title"),
		message: translate(locale, "desktop.render.load.message", {
			reason: errorCodeCopy(locale, failure.errorDescription) ?? translate(locale, "desktop.render.load.retry"),
		}),
		detail: failure.validatedURL,
		buttons,
	};
}

function hostCopy(
	locale: Locale,
	titleKey: MessageKey,
	messageKey: MessageKey,
	diagnostic: string,
): HostDialogCopy {
	const visible = boundedDiagnostic(diagnostic);
	return {
		title: translate(locale, titleKey),
		message: translate(locale, messageKey),
		detail: visible.length > 0 ? visible : translate(locale, "desktop.host.noOutput"),
		buttons: [translate(locale, "desktop.dialog.quit")],
	};
}

/** Quit-only copy: the kind selects localized prose; connector diagnostics stay in bounded detail. */
export function hostFailureCopy(locale: Locale, failure: HostFailure): HostDialogCopy {
	switch (failure.kind) {
		case "spawn-error":
			return hostCopy(locale, "desktop.host.spawn.title", "desktop.host.spawn.message", failure.message);
		case "startup-error":
			return hostCopy(locale, "desktop.host.invalid.title", "desktop.host.invalid.message", failure.message);
		default: {
			const exhaustive: never = failure;
			return exhaustive;
		}
	}
}
