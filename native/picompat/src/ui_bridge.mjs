import { existsSync, readFileSync, statSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { CURSOR_MARKER, KeybindingsManager, visibleWidth } from "@earendil-works/pi-tui";

let cachedThemeModule = null;

export async function getPiThemeModule() {
	if (cachedThemeModule) return cachedThemeModule;
	const indexFile = fileURLToPath(import.meta.resolve("@earendil-works/pi-coding-agent"));
	const themePath = path.join(path.dirname(indexFile), "modes", "interactive", "theme", "theme.js");
	cachedThemeModule = await import(pathToFileURL(themePath).href);
	try {
		cachedThemeModule.initTheme("dark", false);
	} catch {
		// Theme may already be initialized
	}
	return cachedThemeModule;
}

/**
 * Resolve git branch synchronously without starting background fs.watch handles
 * that could leak open file descriptors or keep the worker alive.
 */
function readGitBranchSync(cwd) {
	let dir = cwd;
	while (dir) {
		const gitPath = path.join(dir, ".git");
		if (existsSync(gitPath)) {
			try {
				const st = statSync(gitPath);
				let headPath = null;
				if (st.isDirectory()) {
					headPath = path.join(gitPath, "HEAD");
				} else if (st.isFile()) {
					const content = readFileSync(gitPath, "utf8").trim();
					if (content.startsWith("gitdir: ")) {
						headPath = path.join(path.resolve(dir, content.slice(8).trim()), "HEAD");
					}
				}
				if (headPath && existsSync(headPath)) {
					const head = readFileSync(headPath, "utf8").trim();
					if (head.startsWith("ref: refs/heads/")) {
						return head.slice(16);
					}
					return "detached";
				}
			} catch {
				return null;
			}
		}
		const parent = path.dirname(dir);
		if (parent === dir) break;
		dir = parent;
	}
	return null;
}

/**
 * Extract CURSOR_MARKER (if present) from rendered ANSI lines and return clean lines + cursor coordinates.
 */
export function extractCursorFromLines(rawLines) {
	const lines = [];
	let cursorRow;
	let cursorCol;

	for (let r = 0; r < rawLines.length; r++) {
		const raw = String(rawLines[r] ?? "");
		const idx = raw.indexOf(CURSOR_MARKER);
		if (idx !== -1 && cursorRow === undefined) {
			const before = raw.slice(0, idx);
			const after = raw.slice(idx + CURSOR_MARKER.length);
			cursorRow = r;
			cursorCol = visibleWidth(before);
			lines.push(before + after);
		} else {
			lines.push(raw.replaceAll(CURSOR_MARKER, ""));
		}
	}

	return { lines, cursorRow, cursorCol };
}

/**
 * Render any pi-tui Component into a declarative `ansi_panel` ViewNode.
 */
export function renderComponentToAnsiPanel(component, { id, width = 80, interactive = false } = {}) {
	const cols = Math.max(1, Math.floor(Number(width) || 80));
	let rawLines = [];
	if (component && typeof component.render === "function") {
		const rendered = component.render(cols);
		rawLines = Array.isArray(rendered) ? rendered : [];
	}
	const { lines, cursorRow, cursorCol } = extractCursorFromLines(rawLines);
	const node = {
		kind: "ansi_panel",
		id,
		cols,
		rows: lines.length,
		lines,
		interactive: Boolean(interactive),
	};
	if (cursorRow !== undefined && cursorCol !== undefined) {
		node.cursorRow = cursorRow;
		node.cursorCol = cursorCol;
	}
	return node;
}

/**
 * Lightweight ReadonlyFooterDataProvider for Pi custom footer components.
 */
export class BridgeFooterDataProvider {
	constructor(cwd) {
		this._cwd = cwd;
		this._statuses = new Map();
		this._availableProviderCount = 0;
		this._branchCallbacks = new Set();
		this._cachedBranch = undefined;
	}

	getGitBranch() {
		if (this._cachedBranch === undefined) {
			this._cachedBranch = readGitBranchSync(this._cwd);
		}
		return this._cachedBranch;
	}

	getExtensionStatuses() {
		return this._statuses;
	}

	getAvailableProviderCount() {
		return this._availableProviderCount;
	}

	onBranchChange(callback) {
		this._branchCallbacks.add(callback);
		return () => this._branchCallbacks.delete(callback);
	}

	setExtensionStatus(key, text) {
		if (text === undefined || text === null) {
			this._statuses.delete(key);
		} else {
			this._statuses.set(key, String(text));
		}
	}

	setAvailableProviderCount(count) {
		this._availableProviderCount = count;
	}

	refreshBranch() {
		const next = readGitBranchSync(this._cwd);
		if (this._cachedBranch !== next) {
			this._cachedBranch = next;
			for (const cb of this._branchCallbacks) {
				try {
					cb();
				} catch {
					// Ignore callback errors
				}
			}
		}
	}

	dispose() {
		this._branchCallbacks.clear();
		this._statuses.clear();
	}
}

/**
 * Headless VirtualTUI satisfying Pi 1.12.0's TUI interface for components created by
 * ctx.ui.custom(), setWidget(), setFooter(), setHeader(), and setEditorComponent().
 */
export class VirtualTUI {
	constructor({ width = 80, height = 24, onRequestRender, onShowOverlay }) {
		this._width = width;
		this._height = height;
		this._onRequestRender = onRequestRender;
		this._onShowOverlay = onShowOverlay;
		this._focus = null;
		this._inputListeners = new Set();
		this._renderScheduled = false;
		this._started = true;

		const self = this;
		this.terminal = {
			get columns() {
				return self._width;
			},
			get rows() {
				return self._height;
			},
			kittyProtocolActive: false,
			start() {},
			stop() {},
			write() {},
			clearLine() {},
			moveBy() {},
			hideCursor() {},
			showCursor() {},
		};
	}

	get columns() {
		return this._width;
	}

	get rows() {
		return this._height;
	}

	setViewport(width, height) {
		if (typeof width === "number" && width > 0) this._width = Math.floor(width);
		if (typeof height === "number" && height > 0) this._height = Math.floor(height);
	}

	start() {
		this._started = true;
	}

	stop() {
		this._started = false;
	}

	setFocus(component) {
		if (this._focus && "focused" in this._focus) {
			this._focus.focused = false;
		}
		this._focus = component;
		if (this._focus && "focused" in this._focus) {
			this._focus.focused = true;
		}
	}

	getFocus() {
		return this._focus;
	}

	addInputListener(listener) {
		this._inputListeners.add(listener);
		return () => this._inputListeners.delete(listener);
	}

	removeInputListener(listener) {
		this._inputListeners.delete(listener);
	}

	requestRender(_force = false) {
		if (this._renderScheduled) return;
		this._renderScheduled = true;
		queueMicrotask(() => {
			this._renderScheduled = false;
			this._onRequestRender?.();
		});
	}

	showOverlay(component, options = undefined) {
		if (this._onShowOverlay) {
			return this._onShowOverlay(component, options);
		}
		let hidden = false;
		let focused = true;
		return {
			hide() {
				hidden = true;
				focused = false;
			},
			setHidden(next) {
				hidden = Boolean(next);
			},
			isHidden() {
				return hidden;
			},
			focus() {
				focused = true;
			},
			unfocus() {
				focused = false;
			},
			isFocused() {
				return focused;
			},
		};
	}
}

/**
 * Full Pi 1.12.0 ExtensionUIContext bridged to AmazMe's JSON-RPC host callbacks.
 *
 * Canonical Pi ctx.ui -> ViewSlot mapping (PROTOCOL.md Section 8):
 * - setWidget(..., aboveEditor) -> slot "composer.controls", placement "aboveEditor"
 * - setWidget(..., belowEditor) -> slot "composer.below",    placement "belowEditor"
 * - setFooter(factory)          -> slot "composer.footer",   placement "inline"
 * - setHeader(factory)          -> slot "session.header",    placement "inline"
 * - custom(..., overlay: true)  -> slot "panel.right_tab",   placement "overlay"
 * - custom(..., overlay: false) -> slot "composer.below",    placement "inline"
 */
export class HostUIBridge {
	constructor({ peer, sessionId, cwd, themeMod, viewport = { width: 80, height: 24 }, mode = "tui" }) {
		this.peer = peer;
		this.sessionId = sessionId;
		this.cwd = cwd;
		this.themeMod = themeMod;
		this.mode = mode;
		this.viewport = {
			width: viewport?.width > 0 ? Math.floor(viewport.width) : 80,
			height: viewport?.height > 0 ? Math.floor(viewport.height) : 24,
		};
		this.keybindings = new KeybindingsManager({});
		this.footerData = new BridgeFooterDataProvider(cwd);

		this._editorText = "";
		this._editorComponentFactory = undefined;
		this._autocompleteFactories = [];
		this._toolsExpanded = false;
		this._workingMessage = undefined;
		this._workingVisible = true;
		this._workingIndicator = undefined;
		this._hiddenThinkingLabel = undefined;
		this._terminalInputHandlers = new Set();
		this._activeViews = new Map();
		this._focusStack = [];
		this._returnFocus = null;
		this._nextViewSeq = 1;
		this._disposed = false;

		this.tui = new VirtualTUI({
			width: this.viewport.width,
			height: this.viewport.height,
			onRequestRender: () => this.rerenderAllViews(),
			onShowOverlay: (component, options) => this._mountOverlayComponent(component, options),
		});
	}

	get theme() {
		return this.themeMod.theme;
	}

	setViewport(width, height) {
		if (typeof width === "number" && width > 0) this.viewport.width = Math.floor(width);
		if (typeof height === "number" && height > 0) this.viewport.height = Math.floor(height);
		this.tui.setViewport(this.viewport.width, this.viewport.height);
		for (const view of this._activeViews.values()) {
			view.component?.invalidate?.();
		}
		this.rerenderAllViews();
	}

	setMirroredEditorText(text) {
		this._editorText = typeof text === "string" ? text : "";
	}

	/**
	 * Returns the ExtensionUIContext object passed to ExtensionRunner.setUIContext().
	 */
	createUIContext() {
		const bridge = this;

		return {
			async select(title, options, opts = undefined) {
				const res = await bridge._callDialog(
					{
						kind: "select",
						title: String(title ?? ""),
						options: Array.isArray(options) ? options.map(String) : [],
						...(typeof opts?.timeout === "number" ? { timeoutMs: opts.timeout } : {}),
					},
					opts,
				);
				if (!res || res.cancelled) return undefined;
				return typeof res.value === "string" ? res.value : undefined;
			},

			async confirm(title, message, opts = undefined) {
				const res = await bridge._callDialog(
					{
						kind: "confirm",
						title: String(title ?? ""),
						message: String(message ?? ""),
						...(typeof opts?.timeout === "number" ? { timeoutMs: opts.timeout } : {}),
					},
					opts,
				);
				if (!res || res.cancelled) return false;
				return Boolean(res.confirmed);
			},

			async input(title, placeholder = undefined, opts = undefined) {
				const res = await bridge._callDialog(
					{
						kind: "input",
						title: String(title ?? ""),
						...(placeholder !== undefined ? { placeholder: String(placeholder) } : {}),
						...(typeof opts?.timeout === "number" ? { timeoutMs: opts.timeout } : {}),
					},
					opts,
				);
				if (!res || res.cancelled) return undefined;
				return typeof res.value === "string" ? res.value : undefined;
			},

			async editor(title, prefill = undefined) {
				const res = await bridge._callDialog({
					kind: "editor",
					title: String(title ?? ""),
					...(prefill !== undefined ? { prefill: String(prefill) } : {}),
				});
				if (!res || res.cancelled) return undefined;
				return typeof res.value === "string" ? res.value : undefined;
			},

			notify(message, type = "info") {
				const level = type === "warning" || type === "error" ? type : "info";
				bridge._fireAndForget("ui.notify", {
					message: String(message ?? ""),
					level,
				});
			},

			onTerminalInput(handler) {
				if (typeof handler !== "function") return () => {};
				bridge._terminalInputHandlers.add(handler);
				return () => bridge._terminalInputHandlers.delete(handler);
			},

			setStatus(key, text) {
				const k = String(key ?? "");
				bridge.footerData.setExtensionStatus(k, text);
				bridge._fireAndForget("ui.status", {
					key: k,
					text: text === undefined ? null : String(text),
				});
				if (bridge._activeViews.has("footer")) {
					bridge._renderAndPushView("footer");
				}
			},

			setWorkingMessage(message = undefined) {
				bridge._workingMessage = message;
			},

			setWorkingVisible(visible) {
				bridge._workingVisible = Boolean(visible);
			},

			setWorkingIndicator(options = undefined) {
				bridge._workingIndicator = options;
			},

			setHiddenThinkingLabel(label = undefined) {
				bridge._hiddenThinkingLabel = label;
			},

			setWidget(key, content, options = undefined) {
				const widgetKey = String(key ?? "default");
				const placement = options?.placement === "belowEditor" ? "belowEditor" : "aboveEditor";
				const slot = placement === "belowEditor" ? "composer.below" : "composer.controls";
				const viewId = `widget:${widgetKey}`;

				bridge._unmountView(viewId, false);

				if (content === undefined || content === null) {
					bridge._pushViewUpdate({ slot, viewId, placement, node: null });
					return;
				}

				if (Array.isArray(content)) {
					const lines = content.map(String);
					const view = {
						viewId,
						slot,
						placement,
						interactive: false,
						hidden: false,
						staticLines: lines,
						component: null,
						width: bridge.viewport.width,
					};
					bridge._activeViews.set(viewId, view);
					bridge._renderAndPushView(viewId);
					return;
				}

				if (typeof content === "function") {
					const comp = content(bridge.tui, bridge.theme);
					const view = {
						viewId,
						slot,
						placement,
						interactive: Boolean(comp && typeof comp.handleInput === "function"),
						hidden: false,
						staticLines: null,
						component: comp,
						width: bridge.viewport.width,
					};
					bridge._activeViews.set(viewId, view);
					bridge._renderAndPushView(viewId);
				}
			},

			setFooter(factory) {
				const viewId = "footer";
				const slot = "composer.footer";
				const placement = "inline";

				bridge._unmountView(viewId, false);
				if (!factory) {
					bridge._pushViewUpdate({ slot, viewId, placement, node: null });
					return;
				}

				const comp = factory(bridge.tui, bridge.theme, bridge.footerData);
				const view = {
					viewId,
					slot,
					placement,
					interactive: Boolean(comp && typeof comp.handleInput === "function"),
					hidden: false,
					staticLines: null,
					component: comp,
					width: bridge.viewport.width,
				};
				bridge._activeViews.set(viewId, view);
				bridge._renderAndPushView(viewId);
			},

			setHeader(factory) {
				const viewId = "header";
				const slot = "session.header";
				const placement = "inline";

				bridge._unmountView(viewId, false);
				if (!factory) {
					bridge._pushViewUpdate({ slot, viewId, placement, node: null });
					return;
				}

				const comp = factory(bridge.tui, bridge.theme);
				const view = {
					viewId,
					slot,
					placement,
					interactive: Boolean(comp && typeof comp.handleInput === "function"),
					hidden: false,
					staticLines: null,
					component: comp,
					width: bridge.viewport.width,
				};
				bridge._activeViews.set(viewId, view);
				bridge._renderAndPushView(viewId);
			},

			setTitle(title) {
				bridge._fireAndForget("ui.title", {
					title: String(title ?? ""),
				});
			},

			custom(factory, options = undefined) {
				return bridge._runCustomComponent(factory, options);
			},

			pasteToEditor(text) {
				const next = String(text ?? "");
				bridge._editorText += next;
				bridge._fireAndForget("ui.editor_text", { action: "paste", text: next });
			},

			setEditorText(text) {
				const next = String(text ?? "");
				bridge._editorText = next;
				bridge._fireAndForget("ui.editor_text", { action: "set", text: next });
			},

			getEditorText() {
				return bridge._editorText;
			},

			addAutocompleteProvider(factory) {
				if (typeof factory === "function") {
					bridge._autocompleteFactories.push(factory);
				}
			},

			setEditorComponent(factory) {
				bridge._editorComponentFactory = factory;
			},

			getEditorComponent() {
				return bridge._editorComponentFactory;
			},

			get theme() {
				return bridge.themeMod.theme;
			},

			getAllThemes() {
				if (typeof bridge.themeMod.getAvailableThemesWithPaths === "function") {
					return bridge.themeMod.getAvailableThemesWithPaths();
				}
				return [
					{ name: "dark", path: undefined },
					{ name: "light", path: undefined },
					{ name: "system", path: undefined },
				];
			},

			getTheme(name) {
				if (typeof bridge.themeMod.getThemeByName === "function") {
					return bridge.themeMod.getThemeByName(name);
				}
				return undefined;
			},

			setTheme(themeOrName) {
				try {
					if (typeof themeOrName === "string") {
						if (typeof bridge.themeMod.setTheme === "function") {
							return bridge.themeMod.setTheme(themeOrName);
						}
					} else if (themeOrName && typeof bridge.themeMod.setThemeInstance === "function") {
						bridge.themeMod.setThemeInstance(themeOrName);
						return { success: true };
					}
					return { success: false, error: "Theme switching unavailable" };
				} catch (err) {
					return { success: false, error: err instanceof Error ? err.message : String(err) };
				}
			},

			getToolsExpanded() {
				return bridge._toolsExpanded;
			},

			setToolsExpanded(expanded) {
				bridge._toolsExpanded = Boolean(expanded);
			},
		};
	}

	/**
	 * Handle incoming host `ui.event` RPC (keyboard input, resize, close, or declarative interaction).
	 */
	handleUiEvent(params) {
		const { viewId, kind, data, width, height } = params ?? {};
		const view = viewId ? this._activeViews.get(viewId) : this._findTopInteractiveView();

		if (kind === "ansi_resize") {
			if (typeof width === "number" && width > 0) {
				if (view) {
					view.width = Math.floor(width);
					view.component?.invalidate?.();
					this._renderAndPushView(view.viewId);
				} else {
					this.setViewport(width, height ?? this.viewport.height);
				}
				return { handled: true };
			}
			return { handled: false };
		}

		if (!view || view.hidden) {
			return { handled: false };
		}

		if (kind === "ansi_close") {
			if (view.onClose) {
				view.onClose();
			} else {
				this._unmountView(view.viewId, true);
			}
			return { handled: true };
		}

		if (kind === "ansi_key") {
			let payload = typeof data === "string" ? data : "";
			for (const listener of this._terminalInputHandlers) {
				try {
					const res = listener(payload);
					if (res?.consume) {
						return { handled: true };
					}
					if (typeof res?.data === "string") {
						payload = res.data;
					}
				} catch {
					// Ignore listener errors
				}
			}

			if (view.component && typeof view.component.handleInput === "function") {
				view.component.handleInput(payload);
				// Re-render if view is still mounted (handleInput may have called done())
				if (this._activeViews.has(view.viewId)) {
					this._renderAndPushView(view.viewId);
				}
				return { handled: true };
			}
			return { handled: false };
		}

		return { handled: false };
	}

	rerenderAllViews() {
		if (this._disposed) return;
		for (const viewId of this._activeViews.keys()) {
			this._renderAndPushView(viewId);
		}
	}

	dispose() {
		this._disposed = true;
		for (const view of this._activeViews.values()) {
			if (view.onClose) {
				try {
					view.onClose();
				} catch {
					// Ignore
				}
			} else {
				try {
					view.component?.dispose?.();
				} catch {
					// Ignore
				}
			}
		}
		this._activeViews.clear();
		this._terminalInputHandlers.clear();
		this.footerData.dispose();
	}

	async _callDialog(params, opts = undefined) {
		if (!this.peer || this.peer.closed) {
			return { cancelled: true };
		}
		try {
			return await this.peer.callHost("ui.dialog", params, {
				timeoutMs: opts?.timeout,
				signal: opts?.signal,
			});
		} catch {
			return { cancelled: true };
		}
	}

	_fireAndForget(method, params) {
		if (!this.peer || this.peer.closed) return;
		void this.peer.callHost(method, params).catch(() => {
			// Host may reject if capability is not granted or closing; do not crash extension handler
		});
	}

	_pushViewUpdate({ slot, viewId, placement, title, node, parentRequestId }) {
		const params = {
			sessionId: this.sessionId,
			slot,
			viewId,
			placement,
			node,
		};
		if (parentRequestId !== undefined) params.parentRequestId = parentRequestId;
		if (title !== undefined) {
			params.title = title;
		}
		this._fireAndForget("ui.view_update", params);
	}

	_renderAndPushView(viewId) {
		const view = this._activeViews.get(viewId);
		if (!view) return;
		if (view.hidden) {
			this._pushViewUpdate({
				slot: view.slot,
				viewId: view.viewId,
				placement: view.placement,
				title: view.title,
				node: null,
			});
			return;
		}

		const width = view.width || this.viewport.width;
		let node;
		if (view.staticLines !== null) {
			node = {
				kind: "ansi_panel",
				id: view.viewId,
				cols: width,
				rows: view.staticLines.length,
				lines: view.staticLines,
				interactive: false,
			};
		} else {
			node = renderComponentToAnsiPanel(view.component, {
				id: view.viewId,
				width,
				interactive: view.interactive,
			});
		}

		if (view.placement === "overlay" && this.tui.getFocus() !== view.component) node.nonCapturing = true;
		this._pushViewUpdate({
			slot: view.slot,
			viewId: view.viewId,
			placement: view.placement,
			title: view.title,
			parentRequestId: view.parentRequestId,
			node,
		});
	}

	_unmountView(viewId, sendNullUpdate = true) {
		const existing = this._activeViews.get(viewId);
		if (!existing) return;
		this._activeViews.delete(viewId);
		if (this._focusStack.includes(existing)) this._setViewFocus(existing, false);
		try {
			existing.component?.dispose?.();
		} catch {
			// Ignore component dispose errors
		}
		if (sendNullUpdate) {
			this._pushViewUpdate({
				slot: existing.slot,
				viewId: existing.viewId,
				placement: existing.placement,
				node: null,
			});
		}
	}

	// Hold one keyboard owner even when multiple overlays coexist. Lower
	// views remain available as ordinary tabs and resume in focus order.
	_setViewFocus(view, acquire, options) {
		const current = this.tui.getFocus();
		const stack = this._focusStack;
		const old = stack.indexOf(view);
		if (old >= 0) stack.splice(old, 1);
		if (acquire) {
			if (old < 0 && !stack.length) this._returnFocus = current;
			stack.push(view);
		} else if (current !== view.component) {
			return;
		}
		const next = acquire ? view.component
			: options && "target" in options ? options.target
			: stack.at(-1)?.component ?? this._returnFocus;
		if (!stack.length) this._returnFocus = null;
		if (next === current) return;
		this.tui.setFocus(next);
		if (this._disposed) return;
		for (const other of this._activeViews.values()) {
			if (other === view || other.placement !== "overlay" || other.hidden) continue;
			if (other.component === current || other.component === next) this._renderAndPushView(other.viewId);
		}
	}

	_mountInteractive(view, options) {
		const { viewId, component } = view;
		const capture = view.interactive && !options?.nonCapturing;
		const live = () => this._activeViews.get(viewId) === view;
		const focused = () => live() && !view.hidden && this.tui.getFocus() === component;
		this._activeViews.set(viewId, view);
		if (capture) this._setViewFocus(view, true);
		else if (component && "focused" in component) component.focused = false;
		return {
			hide: () => { if (live()) view.onClose(); },
			isHidden: () => !live() || view.hidden,
			setHidden: (hidden) => {
				if (!live() || Boolean(hidden) === view.hidden) return;
				view.hidden = Boolean(hidden);
				this._setViewFocus(view, capture && !view.hidden);
				this._renderAndPushView(viewId);
			},
			isFocused: focused,
			focus: () => {
				if (!live() || view.hidden || focused()) return;
				this._setViewFocus(view, true);
				this._renderAndPushView(viewId);
			},
			unfocus: (target) => {
				if (!focused()) return;
				this._setViewFocus(view, false, target);
				this._renderAndPushView(viewId);
			},
		};
	}

	_mountOverlayComponent(component, options = undefined) {
		const viewId = `overlay:${this._nextViewSeq++}`;
		const settings = typeof options === "function" ? options() : options;
		const handle = this._mountInteractive({
			viewId,
			slot: "panel.right_tab",
			placement: "overlay",
			interactive: Boolean(component && typeof component.handleInput === "function"),
			hidden: false,
			staticLines: null,
			component,
			width: this._resolveOverlayWidth(settings),
			onClose: () => this._unmountView(viewId, true),
		}, settings);
		this._renderAndPushView(viewId);
		return handle;
	}

	_resolveOverlayWidth(options) {
		const raw = options?.width;
		if (typeof raw === "number" && raw > 0) return Math.floor(raw);
		if (typeof raw === "string" && raw.endsWith("%")) {
			const pct = Number.parseFloat(raw.slice(0, -1));
			if (Number.isFinite(pct) && pct > 0) {
				return Math.max(10, Math.floor((this.viewport.width * pct) / 100));
			}
		}
		return this.viewport.width;
	}

	_runCustomComponent(factory, options = undefined) {
		const isOverlay = Boolean(options?.overlay);
		const slot = isOverlay ? "panel.right_tab" : "composer.below";
		const placement = isOverlay ? "overlay" : "inline";
		const viewId = `custom:${this._nextViewSeq++}`;
		// Redraws and unhide can run in a different ui.event, or outside any RPC.
		const parentRequestId = this.peer?.currentRequestId;

		return new Promise((resolve, reject) => {
			let settled = false;

			const finish = (value) => {
				if (settled) return;
				settled = true;
				this._unmountView(viewId, true);
				resolve(value);
			};

			Promise.resolve()
				.then(() => factory(this.tui, this.theme, this.keybindings, finish))
				.then((component) => {
					if (settled) {
						component?.dispose?.();
						return;
					}
					const requested = isOverlay ? options?.overlayOptions : undefined;
					const settings = typeof requested === "function" ? requested() : requested;
					const width = isOverlay ? this._resolveOverlayWidth(settings) : this.viewport.width;
					const view = {
						viewId,
						slot,
						placement,
						title: options?.blocked?.message,
						parentRequestId,
						interactive: true,
						hidden: false,
						staticLines: null,
						component,
						width,
						onClose: () => finish(undefined),
					};
					const handle = this._mountInteractive(view, settings);
					if (typeof options?.onHandle === "function") {
						options.onHandle(handle);
					}
					this._renderAndPushView(viewId);
				})
				.catch((err) => {
					if (!settled) {
						settled = true;
						this._unmountView(viewId, true);
						reject(err);
					}
				});
		});
	}

	_findTopInteractiveView() {
		const views = [...this._activeViews.values()];
		for (let i = views.length - 1; i >= 0; i--) {
			if (views[i].interactive && !views[i].hidden &&
				(views[i].placement !== "overlay" || this.tui.getFocus() === views[i].component)) {
				return views[i];
			}
		}
		return null;
	}
}
