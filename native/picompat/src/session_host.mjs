import { readFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { getCurrentSystemMessage } from "@earendil-works/pi-ai";
import { ExtensionRunner, keyHint, keyText } from "@earendil-works/pi-coding-agent";
import { BUILTIN_TOOL_NAMES, loadPiExtensions, summarizeExtensions } from "./loader.mjs";
import { ERROR_CODES, JsonRpcPeer, PROTOCOL_VERSION, RpcError } from "./protocol.mjs";
import { ProviderBridge } from "./provider_bridge.mjs";
import { HostSessionManager } from "./session_manager.mjs";
import { getPiThemeModule, HostUIBridge, renderComponentToAnsiPanel } from "./ui_bridge.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const MANIFEST = JSON.parse(readFileSync(path.join(__dirname, "..", "amazme-plugin.json"), "utf8"));

let cachedPiRunnerModule = null;
async function getPiRunnerModule() {
	if (cachedPiRunnerModule) return cachedPiRunnerModule;
	const indexPath = fileURLToPath(import.meta.resolve("@earendil-works/pi-coding-agent"));
	const runnerPath = path.join(path.dirname(indexPath), "core", "extensions", "runner.js");
	cachedPiRunnerModule = await import(pathToFileURL(runnerPath).href);
	return cachedPiRunnerModule;
}

function sameMessages(left, right) {
	return left.length === right.length && left.every((message, idx) => message === right[idx]);
}

function restoreSystemMessages(current, visible, returned) {
	if (sameMessages(returned, visible)) return current;
	const head = getCurrentSystemMessage(current);
	return head ? [head, ...returned] : returned;
}

function isDeepEqualJson(a, b) {
	return JSON.stringify(a) === JSON.stringify(b);
}

/**
 * Per-session process (`--mode=session`):
 * - Runs Pi 1.12.0 ExtensionRunner with full virtual modules
 * - Bridges ALL 42 Pi extension lifecycle & mutating hooks
 * - Bridges registerTool, registerCommand, registerShortcut, registerFlag, registerMessageRenderer
 * - Implements ReadonlySessionManager backed by host SessionSnapshot + local mutation mirroring
 * - Implements full ExtensionUIContext (dialogs, notify, status, title, editor text, setWidget,
 *   setFooter, setHeader, custom() rendered as ANSI panels with keyboard input forwarding)
 */
export class SessionHost {
	constructor({ input = process.stdin, output = process.stdout, defaultExtensions = [], defaultCwd = process.cwd(), exitOnShutdown = false } = {}) {
		this.defaultExtensions = defaultExtensions;
		this.defaultCwd = defaultCwd;
		this.exitOnShutdown = exitOnShutdown;

		this.initConfig = {};
		this.sessionId = "";
		this.cwd = defaultCwd;
		this.projectTrusted = true;
		this.model = undefined;
		this.thinkingLevel = "off";
		this.activeTools = [...BUILTIN_TOOL_NAMES];
		this.scopedModels = [];
		this.systemPrompt = "";
		this.isIdle = true;
		this.hasPendingMessages = false;
		this._resetContextUsage();

		this.extensions = [];
		this.runtime = null;
		this.runner = null;
		this.sessionManager = null;
		this.uiBridge = null;
		this.providerBridge = null;
		this.modelRegistry = null;
		this.loadErrors = [];
		this.extensionErrors = [];
		this.activeToolExecutions = new Map(); // toolCallId -> AbortController
		this.nestedToolCounters = new Map(); // callerId -> next nested index
		this.sessionInitialized = false;
		this.shutdownEmitted = false;

		this.peer = new JsonRpcPeer({ input, output, facet: "session" });
		this._registerHandlers();
	}

	start() {
		this.peer.start();
	}

	close() {
		this._cleanup();
		this.peer.close();
	}

	_registerHandlers() {
		this.peer.onRequest("plugin.init", async (params) => this._handlePluginInit(params));
		this.peer.onRequest("plugin.shutdown", async (params) => this._handleShutdown(params));
		this.peer.onRequest("session.init", async (params) => this._handleSessionInit(params));
		this.peer.onRequest("session.hook", async (params) => this._handleSessionHook(params));
		this.peer.onRequest("tool.execute", async (params) => this._handleToolExecute(params));
		this.peer.onRequest("command.execute", async (params) => this._handleCommandExecute(params));
		this.peer.onRequest("shortcut.trigger", async (params) => this._handleShortcutTrigger(params));
		this.peer.onRequest("ui.event", async (params) => this._handleUiEvent(params));
		this.peer.onRequest("render.message", async (params) => this._handleRenderMessage(params));
		this.peer.onRequest("contract.call", async (params) => {
			throw new RpcError(ERROR_CODES.NOT_FOUND, `Contract not found: ${params?.contract ?? ""}`);
		});

		this.peer.onNotification("tool.cancel", (params) => {
			const ctrl = params?.toolCallId ? this.activeToolExecutions.get(params.toolCallId) : null;
			if (ctrl) {
				ctrl.abort();
				this.activeToolExecutions.delete(params.toolCallId);
			}
		});
		this.peer.onNotification("state.changed", (params) => this._handleStateChanged(params));
		this.peer.onClose(() => {
			this._cleanup();
		});
	}

	async _handlePluginInit(params) {
		if (params?.protocolVersion && params.protocolVersion !== PROTOCOL_VERSION) {
			throw new RpcError(
				ERROR_CODES.VERSION_MISMATCH,
				`Unsupported protocol version "${params.protocolVersion}", expected "${PROTOCOL_VERSION}"`,
			);
		}
		if (params?.facet && params.facet !== "session") {
			throw new RpcError(ERROR_CODES.FACET_MISMATCH, `Session host received facet "${params.facet}"`);
		}

		this.initConfig = params?.config && typeof params.config === "object" ? params.config : {};

		return {
			protocolVersion: PROTOCOL_VERSION,
			id: MANIFEST.id,
			title: MANIFEST.title,
			version: MANIFEST.version,
			engines: MANIFEST.engines,
			data_owner: MANIFEST.data_owner || MANIFEST.id,
			facet: "session",
			capabilities: MANIFEST.capabilities,
			requires: [],
			contracts: { exports: [], imports: [] },
			contributes: {
				providers: [],
				tools: [],
				commands: [],
				hooks: [],
				slots: ["composer.controls", "composer.footer", "composer.below", "session.header", "panel.right_tab"],
				shortcuts: [],
				flags: [],
				messageRenderers: [],
			},
		};
	}

	async _handleSessionInit(params) {
		this._cleanupSessionOnly();

		this.sessionId = typeof params?.sessionId === "string" && params.sessionId.length > 0 ? params.sessionId : "session-default";
		this.cwd = typeof params?.cwd === "string" && params.cwd.length > 0
			? params.cwd
			: (typeof this.initConfig.cwd === "string" ? this.initConfig.cwd : this.defaultCwd);
		this.projectTrusted = params?.projectTrusted !== undefined ? Boolean(params.projectTrusted) : true;
		this.model = params?.model ?? undefined;
		this.thinkingLevel = typeof params?.thinkingLevel === "string" ? params.thinkingLevel : "off";
		this.activeTools = Array.isArray(params?.activeTools) ? params.activeTools.map(String) : [...BUILTIN_TOOL_NAMES];
		this.scopedModels = Array.isArray(params?.scopedModels) ? params.scopedModels : [];
		this.systemPrompt = typeof params?.systemPrompt === "string" ? params.systemPrompt : "";
		this.isIdle = true;
		this.hasPendingMessages = false;
		this._resetContextUsage();
		this.shutdownEmitted = false;
		this.extensionErrors = [];

		const hasUI = params?.hasUI !== undefined ? Boolean(params.hasUI) : true;
		const mode = params?.mode === "rpc" || params?.mode === "tui" || params?.mode === "json" || params?.mode === "print"
			? params.mode
			: (hasUI ? "tui" : "print");
		const viewport = params?.viewport ?? { width: 80, height: 24 };

		this.sessionManager = new HostSessionManager({
			sessionId: this.sessionId,
			cwd: this.cwd,
			snapshot: params?.sessionSnapshot ?? null,
		});

		const themeMod = await getPiThemeModule();
		if (typeof params?.theme?.name === "string") {
			try {
				themeMod.setTheme?.(params.theme.name);
			} catch {
				// Keep default dark theme if requested name unavailable
			}
		}

		this.uiBridge = new HostUIBridge({
			peer: this.peer,
			sessionId: this.sessionId,
			cwd: this.cwd,
			themeMod,
			viewport,
			mode,
		});

		this.providerBridge = new ProviderBridge({
			peer: this.peer,
			onRegister: (descriptor) => {
				if (this.sessionInitialized && !this.peer.closed) {
					void this.peer.callHost("provider.register", { provider: descriptor }).catch(() => {});
				}
			},
			onUnregister: (id) => {
				if (this.sessionInitialized && !this.peer.closed) {
					void this.peer.callHost("provider.unregister", { id }).catch(() => {});
				}
			},
		});

		this.modelRegistry = this.providerBridge.createModelRegistryFacade({
			currentModels: this.model ? [this.model] : [],
		});

		const extensionPaths = Array.isArray(params?.extensions)
			? params.extensions
			: (Array.isArray(this.initConfig.extensions) ? this.initConfig.extensions : this.defaultExtensions);
		const flagValues = {
			...(this.initConfig.flags && typeof this.initConfig.flags === "object" ? this.initConfig.flags : {}),
			...(params?.flags && typeof params.flags === "object" ? params.flags : {}),
		};

		const loaded = await loadPiExtensions({
			paths: extensionPaths,
			cwd: this.cwd,
			flagValues,
			execHandler: async (command, args, options, fallbackExec) => {
				if (!this.peer || this.peer.closed) {
					return fallbackExec(command, args, options);
				}
				try {
					const res = await this.peer.callHost(
						"host.exec",
						{
							command: String(command),
							args: Array.isArray(args) ? args.map(String) : [],
							cwd: options?.cwd ?? this.cwd,
							...(typeof options?.timeout === "number" ? { timeoutMs: options.timeout } : {}),
						},
						{ signal: options?.signal, timeoutMs: options?.timeout },
					);
					return {
						stdout: typeof res?.stdout === "string" ? res.stdout : "",
						stderr: typeof res?.stderr === "string" ? res.stderr : "",
						code: typeof res?.code === "number" ? res.code : 0,
						killed: Boolean(res?.killed),
					};
				} catch (err) {
					if (err instanceof RpcError && err.code === ERROR_CODES.METHOD_NOT_FOUND) {
						return fallbackExec(command, args, options);
					}
					throw err;
				}
			},
		});
		this.extensions = loaded.extensions;
		this.runtime = loaded.runtime;
		this.loadErrors = loaded.errors;

		this.runner = new ExtensionRunner(
			this.extensions,
			this.runtime,
			this.cwd,
			this.sessionManager,
			this.modelRegistry,
		);

		this.runner.onError((err) => {
			this.extensionErrors.push(err);
			process.stderr.write(`[pi-compat:ext-error] ${err.extensionPath} (${err.event}): ${err.error}\n`);
		});

		this._bindRunner();
		this.runner.setUIContext(hasUI ? this.uiBridge.createUIContext() : undefined, mode);

		// Activate extension tools whose defaultActive !== false and exposure is direct/model-only
		for (const reg of this.runner.getAllRegisteredTools()) {
			const exposure = reg.definition.exposure ?? "direct";
			const defaultActive = reg.definition.defaultActive !== false;
			if (defaultActive && (exposure === "direct" || exposure === "model-only")) {
				if (!this.activeTools.includes(reg.definition.name)) {
					this.activeTools.push(reg.definition.name);
				}
			}
		}

		this.sessionInitialized = true;

		// Subscribe best-effort to host read-only state topics so sync Pi getters stay live
		if (this.peer && !this.peer.closed) {
			const manager = this.sessionManager;
			try {
				const subRes = await this.peer.callHost("state.subscribe", {
					topics: [
						"model.selection",
						"composer.draft",
						"session.active",
						"run.status",
						"usage.context",
						"usage.balance",
						"theme",
					],
				});
				if (manager === this.sessionManager && subRes?.snapshots && typeof subRes.snapshots === "object") {
					for (const [topic, value] of Object.entries(subRes.snapshots)) {
						this._handleStateChanged({ topic, value, sessionId: subRes.sessionId, revision: subRes.revisions?.[topic] }, true);
					}
				}
			} catch {
				// Host may not expose state.subscribe or may not grant state:read; mirror stays functional
			}
		}

		const summary = summarizeExtensions(this.extensions);
		const providers = this.providerBridge.listProviders().providers;

		return {
			ok: true,
			tools: summary.tools,
			commands: summary.commands,
			shortcuts: summary.shortcuts,
			flags: summary.flags,
			hooks: summary.hooks,
			messageRenderers: summary.messageRenderers,
			providers,
			...(this.loadErrors.length > 0 ? { loadErrors: this.loadErrors } : {}),
		};
	}

	_bindRunner() {
		const self = this;
		const fireHost = (method, payload) => {
			if (!this.peer || this.peer.closed) return;
			void this.peer.callHost(method, payload).catch(() => {});
		};

		this.runner.bindCore(
			{
				sendMessage(message, options) {
					self.sessionManager.recordLocalCustomMessage(message);
					fireHost("session.send_message", {
						sessionId: self.sessionId,
						message,
						...(options ? { options } : {}),
					});
				},
				sendUserMessage(content, options) {
					fireHost("session.send_user_message", {
						sessionId: self.sessionId,
						content,
						...(options ? { options } : {}),
					});
				},
				appendEntry(customType, data) {
					self.sessionManager.recordLocalCustomEntry(customType, data);
					fireHost("session.append_entry", {
						sessionId: self.sessionId,
						customType,
						...(data !== undefined ? { data } : {}),
					});
				},
				appendUsage(record) {
					self.sessionManager.recordLocalUsage(record);
					fireHost("session.append_usage", {
						sessionId: self.sessionId,
						record,
					});
				},
				setSessionName(name) {
					self.sessionManager.recordLocalSessionName(name);
					fireHost("session.set_name", {
						sessionId: self.sessionId,
						name: String(name ?? ""),
					});
				},
				getSessionName() {
					return self.sessionManager.getSessionName();
				},
				setLabel(entryId, label) {
					self.sessionManager.recordLocalLabel(entryId, label);
					fireHost("session.set_label", {
						sessionId: self.sessionId,
						entryId,
						label: label === undefined ? null : String(label),
					});
				},
				getActiveTools() {
					return self.activeTools.slice();
				},
				getAllTools() {
					const byName = new Map();
					for (const name of BUILTIN_TOOL_NAMES) {
						byName.set(name, {
							name,
							description: `Built-in ${name} tool`,
							parameters: { type: "object", properties: {} },
							exposure: "direct",
							sourceInfo: { source: "builtin", path: "<builtin>" },
						});
					}
					for (const reg of self.runner.getAllRegisteredTools()) {
						byName.set(reg.definition.name, {
							name: reg.definition.name,
							description: reg.definition.description,
							parameters: reg.definition.parameters,
							outputSchema: reg.definition.outputSchema,
							promptGuidelines: reg.definition.promptGuidelines,
							reachesTools: reg.definition.reachesTools,
							exposure: reg.definition.exposure ?? "direct",
							namespace: reg.definition.namespace,
							annotations: reg.definition.annotations,
							sourceInfo: reg.sourceInfo,
						});
					}
					return [...byName.values()];
				},
				getSettings() {
					return {
						theme: "dark",
						defaultThinkingLevel: self.thinkingLevel,
					};
				},
				setActiveTools(toolNames) {
					self.activeTools = Array.isArray(toolNames) ? toolNames.map(String) : [];
					fireHost("session.set_active_tools", {
						sessionId: self.sessionId,
						tools: self.activeTools,
					});
				},
				refreshTools() {},
				getCommands() {
					return self.runner.getRegisteredCommands().map((cmd) => ({
						name: cmd.invocationName,
						description: cmd.description,
						source: "extension",
						sourceInfo: cmd.sourceInfo,
					}));
				},
				async setModel(model) {
					if (!model?.provider || !model?.id) return false;
					try {
						const res = await self.peer.callHost("session.set_model", {
							sessionId: self.sessionId,
							provider: model.provider,
							model: model.id,
						});
						if (res?.ok) {
							self.model = model;
							return true;
						}
						return false;
					} catch {
						return false;
					}
				},
				getThinkingLevel() {
					return self.thinkingLevel;
				},
				setThinkingLevel(level) {
					self.thinkingLevel = String(level ?? "off");
					fireHost("session.set_thinking_level", {
						sessionId: self.sessionId,
						level: self.thinkingLevel,
					});
				},
			},
			{
				getModel: () => this.model,
				getScopedModels: () => this.scopedModels,
				isIdle: () => this.isIdle,
				isProjectTrusted: () => this.projectTrusted,
				getSignal: () => undefined,
				abort: () => {
					for (const ctrl of this.activeToolExecutions.values()) {
						ctrl.abort();
					}
				},
				hasPendingMessages: () => this.hasPendingMessages,
				shutdown: () => {
					void this._handleShutdown({ reason: "quit" });
				},
				getContextUsage: () => this.contextUsage,
				compact: () => {},
				getSystemPrompt: () => this.systemPrompt,
				executeTool: async (callerId, name, args, options = {}) => {
					const toolDef = this.runner.getToolDefinition(name);
					const nextSeq = this.nestedToolCounters.get(callerId) ?? 0;
					this.nestedToolCounters.set(callerId, nextSeq + 1);
					const nestedId = `${callerId}/${nextSeq}`;
					if (!toolDef) {
						return {
							toolCall: { type: "toolCall", id: nestedId, name, arguments: args ?? {} },
							result: {
								content: [{ type: "text", text: `Tool "${name}" not found` }],
								details: {},
							},
							isError: true,
						};
					}
					try {
						const preparedArgs = typeof toolDef.prepareArguments === "function" ? toolDef.prepareArguments(args) : args;
						const toolCtx = this.runner.createToolContext(nestedId, options.signal);
						const result = await toolDef.execute(nestedId, preparedArgs, options.signal, options.onUpdate, toolCtx);
						return {
							toolCall: { type: "toolCall", id: nestedId, name, arguments: preparedArgs ?? {} },
							result,
							isError: Boolean(result?.isError),
						};
					} catch (err) {
						return {
							toolCall: { type: "toolCall", id: nestedId, name, arguments: args ?? {} },
							result: {
								content: [{ type: "text", text: err instanceof Error ? err.message : String(err) }],
								details: {},
							},
							isError: true,
						};
					}
				},
			},
			{
				registerProvider: (name, config) => this.providerBridge.registerLegacyProvider(name, config),
				registerNativeProvider: (provider) => this.providerBridge.registerNativeProvider(provider),
				unregisterProvider: (name) => this.providerBridge.unregisterProvider(name),
				registerVirtualModel: (def) => this.providerBridge.registerVirtualModel(def),
				unregisterVirtualModel: (provider, id) => this.providerBridge.unregisterVirtualModel(provider, id),
			},
		);

		this.runner.bindCommandContext({
			waitForIdle: async () => {},
			newSession: async () => ({ cancelled: false }),
			fork: async () => ({ cancelled: false }),
			navigateTree: async () => ({ cancelled: false }),
			switchSession: async () => ({ cancelled: false }),
			reload: async () => {},
		});
	}

	_applyHookContext(context, sessionId) {
		if (!context || typeof context !== "object") return;
		if (typeof context.cwd === "string" && context.cwd.length > 0) this.cwd = context.cwd;
		if (typeof context.projectTrusted === "boolean") this.projectTrusted = context.projectTrusted;
		if (context.model !== undefined) this.model = context.model ?? undefined;
		if (typeof context.thinkingLevel === "string") this.thinkingLevel = context.thinkingLevel;
		if (typeof context.isIdle === "boolean") this.isIdle = context.isIdle;
		if (typeof context.hasPendingMessages === "boolean") this.hasPendingMessages = context.hasPendingMessages;
		if (typeof context.systemPrompt === "string") this.systemPrompt = context.systemPrompt;
		if (context.contextUsage !== undefined && this.contextRevision < 0 && !this.contextScoped && !this.contextNotified
			&& this._ownsUsage(context.contextUsage, sessionId, context.sessionId)) {
			this.contextUsage = context.contextUsage ?? undefined;
		}
		if (context.sessionSnapshot) this.sessionManager?.applySnapshot(context.sessionSnapshot);
	}

	async _handleSessionHook(params) {
		if (!this.runner) {
			throw new RpcError(ERROR_CODES.INVALID_REQUEST, "Session not initialized; call session.init first");
		}
		const hook = params?.hook;
		if (typeof hook !== "string" || hook.length === 0) {
			throw new RpcError(ERROR_CODES.INVALID_PARAMS, "session.hook requires hook name");
		}

		this._applyHookContext(params?.context, params?.sessionId);
		const event = params?.event && typeof params.event === "object" ? structuredClone(params.event) : {};
		event.type = hook;

		switch (hook) {
			case "project_trust": {
				const runnerMod = await getPiRunnerModule();
				const ctx = this.runner.createContext();
				const trustCtx = {
					cwd: event.cwd ?? this.cwd,
					mode: ctx.mode,
					hasUI: ctx.hasUI,
					ui: ctx.ui,
				};
				const res = await runnerMod.emitProjectTrustEvent(
					{ extensions: this.extensions, errors: [], runtime: this.runtime },
					{ type: "project_trust", cwd: event.cwd ?? this.cwd },
					trustCtx,
				);
				return res.result ?? { trusted: "undecided" };
			}

			case "resources_discover": {
				const res = await this.runner.emitResourcesDiscover(event.cwd ?? this.cwd, event.reason ?? "startup");
				return {
					skillPaths: res.skillPaths.map((x) => x.path),
					promptPaths: res.promptPaths.map((x) => x.path),
					themePaths: res.themePaths.map((x) => x.path),
				};
			}

			case "context": {
				const messages = Array.isArray(event.messages) ? structuredClone(event.messages) : [];
				const updated = await this._emitContextOnly(messages);
				return { messages: updated };
			}

			case "context_with_system": {
				const messages = Array.isArray(event.messages) ? structuredClone(event.messages) : [];
				const updated = await this._emitContextWithSystemOnly(messages);
				return { messages: updated };
			}

			case "before_provider_headers": {
				const headers = event.headers && typeof event.headers === "object" ? { ...event.headers } : {};
				const updated = await this.runner.emitBeforeProviderHeaders(headers);
				return { headers: updated };
			}

			case "before_provider_request": {
				const payload = await this.runner.emitBeforeProviderRequest(event.payload);
				return { payload };
			}

			case "before_agent_start": {
				const trigger =
					event.messageType === "custom"
						? { messageType: "custom", message: event.message }
						: {
								messageType: "user",
								prompt: typeof event.prompt === "string" ? event.prompt : "",
								...(event.images ? { images: event.images } : {}),
							};
				const initialPrompt = event.systemPrompt ?? this.systemPrompt;
				const sysOpts = {
					cwd: this.cwd,
					...(initialPrompt ? { forceSystemPrompt: initialPrompt } : {}),
					...(event.systemPromptOptions && typeof event.systemPromptOptions === "object"
						? event.systemPromptOptions
						: {}),
				};
				const combined = await this.runner.emitBeforeAgentStart(trigger, sysOpts);
				const out = {};
				if (combined.systemPromptOptions?.forceSystemPrompt !== undefined) {
					out.systemPrompt = combined.systemPromptOptions.forceSystemPrompt;
				}
				if (combined.messages.length > 0) {
					out.message = combined.messages[0];
					out.messages = combined.messages;
				}
				return out;
			}

			case "tool_call": {
				const originalInput = structuredClone(event.input ?? {});
				const toolCallEvent = {
					type: "tool_call",
					toolCallId: String(event.toolCallId ?? ""),
					...(event.parentToolCallId ? { parentToolCallId: event.parentToolCallId } : {}),
					toolName: String(event.toolName ?? ""),
					input: structuredClone(originalInput),
				};
				const decision = await this.runner.emitToolCall(toolCallEvent);
				const out = {};
				if (decision?.block) out.block = true;
				if (decision?.reason !== undefined) out.reason = decision.reason;
				if (decision?.terminate) out.terminate = true;
				if (decision?.allow === true) out.allow = true;
				if (decision?.approved === true) out.approved = true;
				if (!isDeepEqualJson(originalInput, toolCallEvent.input)) {
					out.input = toolCallEvent.input;
				}
				return out;
			}

			case "tool_result": {
				const result = await this.runner.emitToolResult(event);
				return result ?? {};
			}

			case "message_end": {
				const modified = await this.runner.emitMessageEnd(event);
				return modified ? { message: modified } : {};
			}

			case "user_bash": {
				const res = await this.runner.emitUserBash({
					type: "user_bash",
					command: String(event.command ?? ""),
					excludeFromContext: Boolean(event.excludeFromContext),
					cwd: event.cwd ?? this.cwd,
				});
				if (!res) return { handled: false };
				if (res.result) {
					return { handled: true, result: res.result };
				}
				if (res.operations && typeof res.operations.exec === "function") {
					const chunks = [];
					const execOut = await res.operations.exec(String(event.command ?? ""), event.cwd ?? this.cwd, {
						onData: (buf) => {
							chunks.push(Buffer.isBuffer(buf) ? buf.toString("utf8") : String(buf));
						},
					});
					return {
						handled: true,
						result: {
							output: chunks.join(""),
							exitCode: execOut?.exitCode ?? 0,
							cancelled: false,
							truncated: false,
						},
					};
				}
				return { handled: false };
			}

			case "input": {
				const res = await this.runner.emitInput(
					String(event.text ?? ""),
					event.images,
					event.source ?? "interactive",
					event.streamingBehavior,
				);
				return res;
			}

			case "turn_end":
			case "agent_before_settle": {
				const preview = event.context ?? {
					contextEntries: this.sessionManager.buildContextEntries(),
					contextMessages: this.sessionManager.buildSessionProjection().messages,
					llmMessages: [],
					pendingMessages: [],
					canContinue: false,
				};
				const res = await this.runner.emitBoundary(
					{
						...event,
						outcome: event.outcome ?? "completed",
					},
					() => preview,
				);
				return {
					entries: res.entries,
					continue: res.continue,
				};
			}

			case "cache_warming_decision": {
				const action = await this.runner.emitCacheWarmingDecision(event);
				return { action };
			}

			case "session_shutdown": {
				this.shutdownEmitted = true;
				await this.runner.emit({
					type: "session_shutdown",
					reason: event.reason ?? "quit",
					...(event.targetSessionFile ? { targetSessionFile: event.targetSessionFile } : {}),
				});
				return { ok: true };
			}

			default: {
				if (hook === "session_before_compact" || hook === "session_before_tree") {
					if (!event.signal) {
						event.signal = new AbortController().signal;
					}
				}
				const res = await this.runner.emit(event);
				return res ?? {};
			}
		}
	}

	async _emitContextOnly(messages) {
		const ctx = this.runner.createContext();
		let currentMessages = structuredClone(messages);

		for (const ext of this.extensions) {
			const handlers = ext.handlers.get("context")?.slice() ?? [];
			for (const handler of handlers) {
				try {
					const visibleMessages = currentMessages.filter((m) => m.role !== "system");
					const visibleSnapshot = visibleMessages.slice();
					const event = { type: "context", messages: visibleMessages };
					const handlerResult = await handler(event, ctx);
					const returned =
						handlerResult?.messages ??
						(sameMessages(visibleMessages, visibleSnapshot) ? undefined : visibleMessages);
					if (!returned) continue;
					currentMessages = restoreSystemMessages(currentMessages, visibleSnapshot, returned);
				} catch (err) {
					this.runner.emitError({
						extensionPath: ext.path,
						event: "context",
						error: err instanceof Error ? err.message : String(err),
						stack: err instanceof Error ? err.stack : undefined,
					});
				}
			}
		}
		return currentMessages;
	}

	async _emitContextWithSystemOnly(messages) {
		const ctx = this.runner.createContext();
		let currentMessages = structuredClone(messages);

		for (const ext of this.extensions) {
			const handlers = ext.handlers.get("context_with_system")?.slice() ?? [];
			for (const handler of handlers) {
				try {
					const event = { type: "context_with_system", messages: currentMessages };
					const handlerResult = await handler(event, ctx);
					if (handlerResult?.messages) {
						currentMessages = handlerResult.messages;
					}
				} catch (err) {
					this.runner.emitError({
						extensionPath: ext.path,
						event: "context_with_system",
						error: err instanceof Error ? err.message : String(err),
						stack: err instanceof Error ? err.stack : undefined,
					});
				}
			}
		}
		return currentMessages;
	}

	async _handleToolExecute(params) {
		if (!this.runner) {
			throw new RpcError(ERROR_CODES.INVALID_REQUEST, "Session not initialized");
		}
		const name = params?.name;
		const toolCallId = String(params?.toolCallId ?? "");
		const def = this.runner.getToolDefinition(name);
		if (!def) {
			throw new RpcError(ERROR_CODES.NOT_FOUND, `Tool not found: ${name}`);
		}

		const controller = new AbortController();
		if (toolCallId) {
			this.activeToolExecutions.set(toolCallId, controller);
		}

		const onUpdate = (partialResult) => {
			if (!this.peer.closed) {
				this.peer.notifyHost("tool.update", {
					sessionId: this.sessionId,
					toolCallId,
					partialResult,
				});
			}
		};

		try {
			const rawArgs = params?.arguments ?? {};
			const args = typeof def.prepareArguments === "function" ? def.prepareArguments(rawArgs) : rawArgs;
			const ctx = this.runner.createToolContext(toolCallId, controller.signal);
			const result = await def.execute(toolCallId, args, controller.signal, onUpdate, ctx);
			return {
				content: Array.isArray(result?.content) ? result.content : [],
				...(result?.details !== undefined ? { details: result.details } : {}),
				...(result?.structuredContent !== undefined ? { structuredContent: result.structuredContent } : {}),
				isError: Boolean(result?.isError),
			};
		} catch (err) {
			if (controller.signal.aborted) {
				throw new RpcError(ERROR_CODES.CANCELLED, `Tool "${name}" execution cancelled`);
			}
			return {
				content: [{ type: "text", text: err instanceof Error ? err.message : String(err) }],
				details: {},
				isError: true,
			};
		} finally {
			if (toolCallId) {
				this.activeToolExecutions.delete(toolCallId);
			}
		}
	}

	async _handleCommandExecute(params) {
		if (!this.runner) {
			throw new RpcError(ERROR_CODES.INVALID_REQUEST, "Session not initialized");
		}
		const name = params?.name;
		const cmd = this.runner.getCommand(name);
		if (!cmd) {
			throw new RpcError(ERROR_CODES.NOT_FOUND, `Command not found: ${name}`);
		}
		const ctx = this.runner.createCommandContext();
		await cmd.handler(typeof params?.args === "string" ? params.args : "", ctx);
		return { ok: true };
	}

	async _handleShortcutTrigger(params) {
		if (!this.runner) {
			throw new RpcError(ERROR_CODES.INVALID_REQUEST, "Session not initialized");
		}
		const targetKey = String(params?.key ?? "").toLowerCase();
		let matched = null;
		for (const ext of this.extensions) {
			for (const [k, sc] of ext.shortcuts.entries()) {
				if (String(k).toLowerCase() === targetKey) {
					matched = sc;
				}
			}
		}
		if (!matched) {
			throw new RpcError(ERROR_CODES.NOT_FOUND, `Shortcut not found: ${params?.key ?? ""}`);
		}
		await matched.handler(this.runner.createContext());
		return { ok: true };
	}

	async _handleUiEvent(params) {
		if (!this.uiBridge) {
			return { handled: false };
		}
		return this.uiBridge.handleUiEvent(params);
	}

	async _handleRenderMessage(params) {
		if (!this.runner || !this.uiBridge) {
			return { view: null };
		}
		const customType = params?.customType;
		const renderer = this.runner.getMessageRenderer(customType);
		if (!renderer) {
			return { view: null };
		}
		const width = typeof params?.width === "number" && params.width > 0 ? params.width : this.uiBridge.viewport.width;
		const expanded = Boolean(params?.expanded);
		const comp = renderer(
			params?.message ?? { role: "custom", customType, content: "", display: true, timestamp: Date.now() },
			{ expanded, outputPad: 1, keyText, keyHint },
			this.uiBridge.theme,
		);
		if (!comp) {
			return { view: null };
		}
		const view = renderComponentToAnsiPanel(comp, {
			id: `msg:${customType}`,
			width,
			interactive: false,
		});
		return { view };
	}

	_resetContextUsage() {
		this.contextUsage = undefined;
		this.contextRevision = -1;
		this.contextScoped = false;
		this.contextNotified = false;
	}

	_ownsUsage(value, ...owners) {
		return [...owners, value?.sessionId, value?.session_id, value?.session].every((id) => id === undefined || id === this.sessionId);
	}

	_handleStateChanged(params, snapshot = false) {
		const { topic, value } = params ?? {};
		switch (topic) {
			case "model.selection":
				if (value && typeof value === "object") {
					const modelId = typeof value.id === "string" && value.id.length > 0
						? value.id
						: (typeof value.model === "string" && value.model.length > 0 ? value.model : this.model?.id);
					const provider = typeof value.provider === "string" && value.provider.length > 0
						? value.provider
						: this.model?.provider;
					this.model = {
						...(this.model && typeof this.model === "object" ? this.model : {}),
						...value,
						...(provider ? { provider } : {}),
						...(modelId ? { id: modelId } : {}),
					};
					const thinking = typeof value.thinking === "string"
						? value.thinking
						: (typeof value.thinkingLevel === "string" ? value.thinkingLevel : undefined);
					if (thinking !== undefined && thinking.length > 0) {
						this.thinkingLevel = thinking;
					}
				} else if (value === null) {
					this.model = undefined;
				}
				break;
			case "composer.draft":
				this.uiBridge?.setMirroredEditorText(typeof value === "string" ? value : (value?.text ?? ""));
				break;
			case "session.active":
				if (value && typeof value === "object") {
					const sid = typeof value.sessionId === "string" && value.sessionId.length > 0
						? value.sessionId
						: (typeof value.session_id === "string" && value.session_id.length > 0 ? value.session_id : undefined);
					const sameSession = !this.sessionId || !sid || sid === this.sessionId;
					if (sameSession && Array.isArray(value.entries)) {
						this.sessionManager?.applySnapshot(value);
						if (sid) this.sessionId = sid;
						const cwd = typeof value.cwd === "string" && value.cwd.length > 0
							? value.cwd
							: (typeof value.folder === "string" && value.folder.length > 0 ? value.folder : undefined);
						if (cwd) this.cwd = cwd;
					} else if (sameSession) {
						this.sessionManager?.updateMetadata(value);
						if (sid) this.sessionId = sid;
						const cwd = typeof value.cwd === "string" && value.cwd.length > 0
							? value.cwd
							: (typeof value.folder === "string" && value.folder.length > 0 ? value.folder : undefined);
						if (cwd) this.cwd = cwd;
					}
				}
				break;
			case "run.status":
				if (value && typeof value === "object") {
					if (typeof value.isIdle === "boolean") {
						this.isIdle = value.isIdle;
					} else if (typeof value.active === "boolean") {
						this.isIdle = !value.active;
					} else if (typeof value.phase === "string") {
						this.isIdle = value.phase === "idle" || value.phase === "done" || value.phase === "error" || value.phase === "stopped";
					}
					if (typeof value.hasPendingMessages === "boolean") {
						this.hasPendingMessages = value.hasPendingMessages;
					}
				}
				break;
			case "usage.context": {
				// Older hosts omit owner and snapshot revision. Once scoped, never accept an unowned update.
				const { sessionId, revision } = params;
				if (sessionId === undefined && this.contextScoped) break;
				if (!this._ownsUsage(value, sessionId)) break;
				if (revision === undefined) {
					if (this.contextRevision >= 0 || (snapshot && this.contextNotified)) break;
				} else {
					if (!Number.isSafeInteger(revision) || revision <= this.contextRevision) break;
					this.contextRevision = revision;
				}
				if (sessionId !== undefined) this.contextScoped = true;
				if (!snapshot) this.contextNotified = true;
				if (Number.isSafeInteger(value?.tokens) && value.tokens >= 0) {
					const tokens = value.tokens;
					const contextWindow = typeof value.contextWindow === "number"
						? value.contextWindow
						: (typeof value.context_window === "number" ? value.context_window : 0);
					let percent = typeof value.percent === "number" ? value.percent : undefined;
					if (percent === undefined) {
						if (typeof value.fill_bps === "number") {
							percent = value.fill_bps / 100;
						} else if (contextWindow > 0) {
							percent = (tokens * 100) / contextWindow;
						} else {
							percent = 0;
						}
					}
					this.contextUsage = {
						...value,
						tokens,
						contextWindow,
						percent,
					};
				} else {
					this.contextUsage = undefined;
				}
				break;
			}
			case "theme":
				if (typeof value === "string") {
					this.uiBridge?.createUIContext().setTheme(value);
				} else if (value && typeof value === "object") {
					if (typeof value.name === "string" && value.name.length > 0) {
						this.uiBridge?.createUIContext().setTheme(value.name);
					} else if (typeof value.dark === "boolean") {
						this.uiBridge?.createUIContext().setTheme(value.dark ? "dark" : "light");
					} else if (typeof value.palette === "string" && value.palette.length > 0) {
						const res = this.uiBridge?.createUIContext().setTheme(value.palette);
						if (!res?.success) {
							this.uiBridge?.createUIContext().setTheme("dark");
						}
					}
				}
				break;
			default:
				break;
		}
	}

	async _handleShutdown(params) {
		if (this.runner && !this.shutdownEmitted) {
			this.shutdownEmitted = true;
			try {
				await this.runner.emit({
					type: "session_shutdown",
					reason: params?.reason === "reload" ? "reload" : "quit",
				});
			} catch {
				// Ignore shutdown handler errors
			}
		}
		this._cleanup();
		setImmediate(() => {
			this.peer.close();
			if (this.exitOnShutdown) {
				process.exit(0);
			}
		});
		return { ok: true };
	}

	_cleanupSessionOnly() {
		for (const ctrl of this.activeToolExecutions.values()) {
			ctrl.abort();
		}
		this.activeToolExecutions.clear();
		this.nestedToolCounters.clear();
		if (this.uiBridge) {
			this.uiBridge.dispose();
			this.uiBridge = null;
		}
		if (this.runner) {
			try {
				this.runner.invalidate("Session replaced or shut down");
			} catch {
				// Ignore
			}
			this.runner = null;
		}
		this.sessionInitialized = false;
	}

	_cleanup() {
		this._cleanupSessionOnly();
	}
}
