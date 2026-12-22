import type { ReactElement } from "react";
import { useEffect, useRef, useState } from "react";
import type { Locale } from "../locale.ts";
import type { PageRenderer } from "../render.ts";
import { type MessageKey, translate } from "../strings.ts";

export type IconName =
	| "activity"
	| "alert"
	| "arrow-left"
	| "arrow-up"
	| "check"
	| "chevron-down"
	| "clock"
	| "compass"
	| "copy"
	| "eye"
	| "eye-off"
	| "file"
	| "folder"
	| "fullscreen"
	| "git-fork"
	| "hand"
	| "home"
	| "info"
	| "message"
	| "minimize"
	| "more"
	| "package"
	| "panel-left"
	| "panel-right"
	| "play"
	| "plus"
	| "refresh"
	| "restore"
	| "search"
	| "settings"
	| "shield-alert"
	| "shield-terminal"
	| "sliders"
	| "sparkles"
	| "spinner"
	| "square-pen"
	| "stop"
	| "terminal"
	| "thumb-down"
	| "thumb-up"
	| "wrap"
	| "wrench"
	| "x";

export interface IconProps {
	readonly name: IconName;
	readonly className?: string;
}

export function Icon({ name, className = "icon" }: IconProps): ReactElement {
	return (
		<svg
			className={className}
			viewBox="0 0 24 24"
			aria-hidden="true"
			focusable="false"
		>
			<use href={`#i-${name}`} />
		</svg>
	);
}

export function dispatchCommand(
	actions: PageRenderer,
	id: string,
	data?: string,
): void {
	actions.onPanelAction({ kind: "command", id, data });
}

export function scrollableAncestor(
	node: HTMLElement | null,
): HTMLElement | undefined {
	for (
		let current = node?.parentElement;
		current;
		current = current.parentElement
	) {
		const style = getComputedStyle(current);
		if (/auto|scroll/.test(style.overflowY)) return current;
	}
	return undefined;
}

export interface CopyButtonProps {
	readonly locale: Locale;
	readonly text: string;
	readonly label?: MessageKey;
	readonly labelText?: string;
	readonly className?: string;
	readonly visibleLabel?: boolean;
}

export function CopyButton({
	locale,
	text,
	label,
	labelText,
	className = "message-action icon-button icon-button--compact",
	visibleLabel = false,
}: CopyButtonProps): ReactElement {
	const [outcome, setOutcome] = useState<"idle" | "copied" | "failed">("idle");
	const timer = useRef<number | undefined>(undefined);
	const mounted = useRef(true);

	useEffect(() => {
		mounted.current = true;
		return () => {
			mounted.current = false;
			if (timer.current !== undefined) window.clearTimeout(timer.current);
		};
	}, []);

	const showOutcome = (next: "copied" | "failed"): void => {
		if (!mounted.current) return;
		setOutcome(next);
		if (timer.current !== undefined) window.clearTimeout(timer.current);
		timer.current = window.setTimeout(() => {
			if (mounted.current) setOutcome("idle");
		}, 1200);
	};

	const copy = (): void => {
		const written = navigator.clipboard?.writeText(text);
		if (written === undefined) {
			showOutcome("failed");
			return;
		}
		void written.then(
			() => showOutcome("copied"),
			() => showOutcome("failed"),
		);
	};

	const idleLabel =
		labelText ?? translate(locale, label ?? "copy.copy");
	const shownLabel =
		outcome === "idle"
			? idleLabel
			: translate(locale, outcome === "copied" ? "copy.copied" : "copy.failed");
	const icon: IconName =
		outcome === "copied" ? "check" : outcome === "failed" ? "x" : "copy";
	return (
		<button
			type="button"
			className={className}
			title={shownLabel}
			aria-label={shownLabel}
			data-copy-label={visibleLabel ? "visible" : undefined}
			onClick={copy}
		>
			<Icon name={icon} />
			{visibleLabel ? <span className="copy-label">{shownLabel}</span> : null}
		</button>
	);
}
