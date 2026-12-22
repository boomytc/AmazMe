import type { PageRenderer, ToastSource, ToastTone, WindowApp } from "../render.ts";
import { translate } from "../strings.ts";
import type { WebView } from "../view.ts";
import { sameViewValue } from "../view-equality.ts";
import type { ComposerView, TranscriptView } from "./chat.tsx";

export class Snapshot<T> {
	private value: T;
	private readonly listeners = new Set<() => void>();
	private readonly equal: (left: T, right: T) => boolean;
	constructor(value: T, equal: (left: T, right: T) => boolean = sameViewValue) {
		this.value = value;
		this.equal = equal;
	}
	readonly getSnapshot = (): T => this.value;
	readonly subscribe = (listener: () => void): (() => void) => {
		this.listeners.add(listener);
		return () => {
			this.listeners.delete(listener);
		};
	};
	replace(value: T): boolean {
		if (this.equal(this.value, value)) return false;
		this.value = value;
		return true;
	}
	readonly notify = (): void => {
		for (const listener of [...this.listeners]) listener();
	};
	publish(value: T): void {
		if (this.replace(value)) this.notify();
	}
	clear(): void {
		this.listeners.clear();
	}
}

export type ShellView = Pick<
	WebView,
	| "locale"
	| "typography"
	| "sidebar"
	| "rosterFilter"
	| "newSession"
	| "transcriptScope"
	| "attachedId"
	| "sessionLabel"
	| "approvalIndicator"
	| "status"
	| "run"
	| "lane"
	| "readOnly"
	| "connecting"
	| "connectionIssue"
	| "sessionDraft"
> & {
	readonly emptyTranscript: boolean;
	readonly pageTitle?: string;
	readonly dock: Pick<WebView["dock"], "open">;
	readonly panel: Pick<
		WebView["panel"],
		"nav" | "current" | "settingsSection"
	>;
};
function fields<T extends object>(
	spec: { readonly [K in keyof T]-?: true },
): (left: T | undefined, right: T | undefined) => boolean {
	const keys = Object.keys(spec);
	return (left, right) =>
		left === right ||
		(left !== undefined &&
			right !== undefined &&
			keys.every((key) =>
				sameViewValue(Reflect.get(left, key), Reflect.get(right, key)),
			));
}

export interface ConnectionNotice {
	readonly text: string | ((locale: WebView["locale"]) => string);
	/** `unavailable` never promises a live session: the host answered but this window cannot attach. */
	readonly state: "connecting" | "connected" | "unavailable" | "disconnected";
}

/** One message awaiting its top-right card. Persistent cards wait for a dismissal. */
export interface ToastMessage {
	readonly id: number;
	readonly text: string;
	readonly tone: ToastTone;
	readonly persistent: boolean;
	/** Connection failures retire with the reconnect; operation failures wait for a dismissal. */
	readonly source: ToastSource;
}

/** At most five cards stand at once; an identical message reuses its card instead of stacking. */
const MAX_TOASTS = 5;

/** Window-owned projection. Publishing never waits for a React commit or starts a command. */
export class Presentation implements PageRenderer {
	readonly state = new Snapshot<WebView | undefined>(undefined);
	readonly shell = new Snapshot<ShellView | undefined>(
		undefined,
		fields<ShellView>({
			locale: true,
			typography: true,
			sidebar: true,
			rosterFilter: true,
			newSession: true,
			transcriptScope: true,
			attachedId: true,
			sessionLabel: true,
			approvalIndicator: true,
			status: true,
			run: true,
			lane: true,
			readOnly: true,
			connecting: true,
			connectionIssue: true,
			sessionDraft: true,
			emptyTranscript: true,
			pageTitle: true,
			dock: true,
			panel: true,
		}),
	);
	readonly transcript = new Snapshot<TranscriptView | undefined>(
		undefined,
		fields<TranscriptView>({
			locale: true,
			transcriptScope: true,
			attachedId: true,
			readOnly: true,
			connecting: true,
			connectionIssue: true,
			blocks: true,
			history: true,
			status: true,
			busy: true,
			sidebar: true,
			rosterFilter: true,
			newSession: true,
			sessionDraft: true,
			model: true,
			empty: true,
		}),
	);
	readonly composer = new Snapshot<ComposerView | undefined>(
		undefined,
		fields<ComposerView>({
			locale: true,
			transcriptScope: true,
			attachedId: true,
			readOnly: true,
			connecting: true,
			sessionDraft: true,
			attachments: true,
			approvals: true,
			questions: true,
			queue: true,
			palette: true,
			promptHistory: true,
			run: true,
			model: true,
			modelPending: true,
			approvalPolicy: true,
			busy: true,
			suggestion: true,
			commandLine: true,
			shortcuts: true,
			meter: true,
		}),
	);
	readonly management = new Snapshot<
		| Pick<WebView, "panel" | "locale" | "modelConnections" | "typography">
		| undefined
	>(
		undefined,
		fields<
			Pick<WebView, "panel" | "locale" | "modelConnections" | "typography">
		>({
			panel: true,
			locale: true,
			modelConnections: true,
			typography: true,
		}),
	);
	readonly dock = new Snapshot<WebView["dock"] | undefined>(undefined);
	readonly draft = new Snapshot("");
	readonly connection = new Snapshot<ConnectionNotice>({
		text: (locale) => translate(locale, "connection.starting"),
		state: "connecting",
	});
	readonly toasts = new Snapshot<readonly ToastMessage[]>(
		[],
		(left, right) => left === right,
	);
	readonly app: WindowApp;
	private disposed = false;
	private pendingDraft = "";
	private toastId = 0;
	private unmount?: () => void;
	onSelect: PageRenderer["onSelect"] = () => {};
	onCreateSession: PageRenderer["onCreateSession"] = () => {};
	onBrowseDirectories?: PageRenderer["onBrowseDirectories"];
	onPickDirectories?: PageRenderer["onPickDirectories"];
	onSubmit: PageRenderer["onSubmit"] = () => {};
	onAbort: PageRenderer["onAbort"] = () => {};
	onSelectModel: PageRenderer["onSelectModel"] = () => {};
	onSelectThinking: PageRenderer["onSelectThinking"] = () => {};
	onSelectPermission: PageRenderer["onSelectPermission"] = () => {};
	onAttachFiles: PageRenderer["onAttachFiles"] = () => {};
	onFilterRoster: PageRenderer["onFilterRoster"] = () => {};
	onRevealProjects: PageRenderer["onRevealProjects"] = () => {};
	onShortcut: PageRenderer["onShortcut"] = () => {};
	onPaletteSelection: PageRenderer["onPaletteSelection"] = () => {};
	onDraftChange: PageRenderer["onDraftChange"] = () => {};
	onDismissSuggestion: PageRenderer["onDismissSuggestion"] = () => {};
	onCommandPick: PageRenderer["onCommandPick"] = () => {};
	onPanelAction: PageRenderer["onPanelAction"] = () => {};
	onTerminalInput?: PageRenderer["onTerminalInput"];
	onTerminalResize?: PageRenderer["onTerminalResize"];
	readonly dispatchPanelAction: PageRenderer["onPanelAction"] = (action) =>
		this.onPanelAction(action);
	readonly dispatchTerminalInput: NonNullable<PageRenderer["onTerminalInput"]> =
		(id, data) => this.onTerminalInput?.(id, data);
	readonly dispatchTerminalResize: NonNullable<
		PageRenderer["onTerminalResize"]
	> = (id, cols, rows) => this.onTerminalResize?.(id, cols, rows);
	readonly browseDirectories: NonNullable<PageRenderer["onBrowseDirectories"]> =
		async (path) => {
			if (!this.onBrowseDirectories)
				throw new Error(
					translate(
						this.view?.locale ?? "en",
						"error.browseDirectoriesUnavailable",
					),
				);
			return this.onBrowseDirectories(path);
		};
	readonly pickDirectories: NonNullable<PageRenderer["onPickDirectories"]> =
		async () => this.onPickDirectories?.();
	constructor(app: WindowApp = { name: "AmazMe" }) {
		this.app = app;
	}
	get view(): WebView | undefined {
		return this.state.getSnapshot();
	}
	render(view: WebView): void {
		if (this.disposed) return;
		const notifications: Array<() => void> = [];
		const stage = <T>(snapshot: Snapshot<T>, value: T): void => {
			if (snapshot.replace(value)) notifications.push(snapshot.notify);
		};
		stage(this.state, view);
		stage(this.draft, this.pendingDraft);
		stage(this.shell, {
			...view,
			emptyTranscript:
				view.blocks.length === 0 && view.history.blocks.length === 0,
			pageTitle:
				view.panel.current === "chat"
					? view.sessionLabel
					: view.panel.panel?.title,
			dock: { open: view.dock.open },
			panel: {
				nav: view.panel.nav,
				current: view.panel.current,
				settingsSection: view.panel.settingsSection,
			},
		});
		stage(this.management, view);
		stage(this.dock, view.dock);
		stage(this.transcript, view);
		stage(this.composer, view);
		for (const notify of notifications) notify();
	}
	showToast(
		text: string,
		tone: ToastTone = "info",
		persistent = false,
		source: ToastSource = "operation",
	): void {
		if (this.disposed || text.trim().length === 0) return;
		const current = this.toasts.getSnapshot();
		/* A repeating identical diagnostic keeps the standing card and its original clock. A later
		   operation failure outranks an earlier connection failure: the card must not disappear
		   with the next reconnect. */
		const standing = current.find((item) => item.text === text && item.tone === tone);
		if (standing !== undefined) {
			const nextPersistent = standing.persistent || persistent;
			const nextSource =
				standing.source === "operation" ? standing.source : source;
			if (
				nextPersistent !== standing.persistent ||
				nextSource !== standing.source
			)
				this.toasts.publish(
					current.map((item) =>
						item.id === standing.id
							? {
									...item,
									persistent: nextPersistent,
									source: nextSource,
								}
							: item,
					),
				);
			return;
		}
		this.toastId += 1;
		const next: ToastMessage[] = [
			{ id: this.toastId, text, tone, persistent, source },
			...current,
		];
		/* Overflow retires an expiring card first; a wall of failures is never dropped silently
		   while a transient notice still has a clock. Only an all-persistent stack loses its oldest. */
		if (next.length > MAX_TOASTS) {
			let retire = next.length - 1;
			for (let index = next.length - 1; index >= 0; index -= 1) {
				if (next[index]!.persistent) continue;
				retire = index;
				break;
			}
			next.splice(retire, 1);
		}
		this.toasts.publish(next);
	}
	dismissToast(id: number): void {
		const current = this.toasts.getSnapshot();
		const remaining = current.filter((item) => item.id !== id);
		if (remaining.length !== current.length) this.toasts.publish(remaining);
	}
	/**
	 * Recovery retires only the failures the broken connection produced; informational cards keep
	 * their clocks and operation failures (a save that did not land) stay until dismissed, even
	 * though a session switch also cycles through connecting and connected.
	 */
	clearConnectionErrors(): void {
		if (this.disposed) return;
		const current = this.toasts.getSnapshot();
		const remaining = current.filter(
			(item) => item.tone !== "error" || item.source !== "connection",
		);
		if (remaining.length !== current.length) this.toasts.publish(remaining);
	}
	setConnectionState(
		text: ConnectionNotice["text"],
		state: ConnectionNotice["state"],
	): void {
		if (!this.disposed) this.connection.publish({ text, state });
	}
	syncDraft(text: string): void {
		if (!this.disposed) this.pendingDraft = text;
	}
	setDraft(text: string, focus = true): void {
		if (this.disposed) return;
		this.pendingDraft = text;
		this.onDraftChange(text);
		this.draft.publish(text);
		window.dispatchEvent(
			new CustomEvent("amazme:draft-focus", { detail: { text, focus } }),
		);
	}
	insertDraft(text: string, focus = true): void {
		if (!this.disposed)
			window.dispatchEvent(
				new CustomEvent("amazme:draft-insert", { detail: { text, focus } }),
			);
	}
	refreshTranscriptSearch(options?: { readonly loadHistory?: boolean }): void {
		if (!this.disposed)
			window.dispatchEvent(
				new CustomEvent("amazme:transcript-search", { detail: options }),
			);
	}
	attach(unmount: () => void): void {
		if (this.disposed) unmount();
		else this.unmount = unmount;
	}
	dispose(): void {
		this.disposed = true;
		this.unmount?.();
		this.unmount = undefined;
		this.state.clear();
		this.shell.clear();
		this.transcript.clear();
		this.composer.clear();
		this.management.clear();
		this.dock.clear();
		this.draft.clear();
		this.connection.clear();
		this.toasts.clear();
	}
}
