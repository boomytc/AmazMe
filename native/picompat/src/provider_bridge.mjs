import { createInitialSystemMessage, defaultProviderAuthContext } from "@earendil-works/pi-ai";
import * as piAiCompat from "@earendil-works/pi-ai/compat";
import * as piAiProviders from "@earendil-works/pi-ai/providers/all";
import { ERROR_CODES, RpcError } from "./protocol.mjs";

const BUILTIN_PROVIDER_IDS = new Set(piAiProviders.getBuiltinProviders());

function normalizeModelSpec(model, defaults = {}) {
	const cost = model?.cost ?? {};
	return {
		id: String(model?.id ?? ""),
		name: String(model?.name ?? model?.id ?? ""),
		api: String(model?.api ?? defaults.api ?? "openai-completions"),
		baseUrl: String(model?.baseUrl ?? defaults.baseUrl ?? ""),
		reasoning: Boolean(model?.reasoning),
		input: Array.isArray(model?.input) ? model.input.map(String) : ["text"],
		contextWindow: Number(model?.contextWindow ?? 0),
		maxTokens: Number(model?.maxTokens ?? 0),
		cost: {
			input: Number(cost.input ?? 0),
			output: Number(cost.output ?? 0),
			cacheRead: Number(cost.cacheRead ?? 0),
			cacheWrite: Number(cost.cacheWrite ?? 0),
		},
		...(model?.compat && typeof model.compat === "object" ? { compat: model.compat } : {}),
		...(model?.thinkingLevelMap ? { thinkingLevelMap: model.thinkingLevelMap } : {}),
		...(model?.headers && typeof model.headers === "object" ? { headers: model.headers } : {}),
	};
}

function serializeLegacyProvider(id, config, extensionPath) {
	const models = Array.isArray(config.models)
		? config.models.map((m) =>
				normalizeModelSpec(m, {
					api: config.api,
					baseUrl: config.baseUrl,
				}),
			)
		: [];
	const defaultModelId =
		typeof config.getDefaultModelId === "function" ? (config.getDefaultModelId() ?? "") : "";

	return {
		id,
		name: config.name ?? id,
		api: config.api ?? models[0]?.api ?? "",
		baseUrl: config.baseUrl ?? models[0]?.baseUrl ?? "",
		apiKeySpec: typeof config.apiKey === "string" ? config.apiKey : "",
		authHeader: Boolean(config.authHeader),
		headers: config.headers && typeof config.headers === "object" ? { ...config.headers } : {},
		hasCustomStream: typeof config.streamSimple === "function",
		hasRefreshModels: typeof config.refreshModels === "function",
		hasOAuth: Boolean(config.oauth),
		oauthName: config.oauth?.name ?? "",
		oauthIsSubscription: Boolean(config.oauth?.isSubscription),
		hasUsage: typeof config.getUsage === "function",
		defaultModelId,
		overridesBuiltin: BUILTIN_PROVIDER_IDS.has(id),
		models,
		extensionPath,
	};
}

function serializeNativeProvider(provider, extensionPath) {
	const rawModels = typeof provider.getModels === "function" ? provider.getModels() : [];
	const models = Array.isArray(rawModels)
		? rawModels.map((m) =>
				normalizeModelSpec(m, {
					api: m?.api ?? provider.chatApis?.[0]?.api ?? "",
					baseUrl: m?.baseUrl ?? provider.baseUrl ?? "",
				}),
			)
		: [];
	const oauth = provider.auth?.oauth;
	const defaultModelId =
		typeof provider.getDefaultModelId === "function" ? (provider.getDefaultModelId() ?? "") : "";

	return {
		id: provider.id,
		name: provider.name ?? provider.id,
		api: models[0]?.api ?? provider.chatApis?.[0]?.api ?? "",
		baseUrl: provider.baseUrl ?? models[0]?.baseUrl ?? "",
		apiKeySpec: "",
		authHeader: true,
		headers: provider.headers && typeof provider.headers === "object" ? { ...provider.headers } : {},
		hasCustomStream: typeof provider.streamSimple === "function" || typeof provider.stream === "function",
		hasRefreshModels: typeof provider.refreshModels === "function",
		hasOAuth: Boolean(oauth),
		oauthName: oauth?.name ?? "",
		oauthIsSubscription: Boolean(oauth?.isSubscription),
		hasUsage: typeof provider.getUsage === "function",
		defaultModelId,
		overridesBuiltin: BUILTIN_PROVIDER_IDS.has(provider.id),
		models,
		extensionPath,
	};
}

function normalizeTranscriptMessage(msg) {
	if (!msg || typeof msg !== "object") return msg;
	const now = Date.now();
	if (msg.role === "assistant") {
		let content = msg.content;
		if (typeof content === "string") {
			content = content.length > 0 ? [{ type: "text", text: content }] : [];
		} else if (!Array.isArray(content)) {
			content = [];
		}
		return {
			...msg,
			role: "assistant",
			content,
			timestamp: typeof msg.timestamp === "number" ? msg.timestamp : now,
		};
	}
	if (msg.role === "toolResult" || msg.role === "tool") {
		let content = msg.content;
		if (typeof content === "string") {
			content = [{ type: "text", text: content }];
		} else if (!Array.isArray(content)) {
			content = [];
		}
		return {
			...msg,
			role: "toolResult",
			toolCallId: String(msg.toolCallId ?? msg.call_id ?? ""),
			toolName: String(msg.toolName ?? ""),
			content,
			isError: Boolean(msg.isError),
			timestamp: typeof msg.timestamp === "number" ? msg.timestamp : now,
		};
	}
	if (msg.role === "user") {
		return {
			...msg,
			role: "user",
			timestamp: typeof msg.timestamp === "number" ? msg.timestamp : now,
		};
	}
	return msg;
}

function toTranscriptContext(context) {
	const rawMessages = Array.isArray(context?.messages) ? structuredClone(context.messages) : [];
	const messages = rawMessages.map(normalizeTranscriptMessage);
	const hasLeadingSystem = messages[0]?.role === "system";
	if (!hasLeadingSystem && (context?.systemPrompt || (Array.isArray(context?.tools) && context.tools.length > 0))) {
		const sysMsg = createInitialSystemMessage(
			context.systemPrompt ?? "",
			Array.isArray(context.tools) ? context.tools : undefined,
		);
		if (sysMsg) {
			messages.unshift(sysMsg);
		}
	}
	return { messages };
}

function toOAuthCredentialsWire(cred) {
	if (!cred || typeof cred !== "object") {
		throw new RpcError(ERROR_CODES.INTERNAL_ERROR, "OAuth flow returned invalid credentials");
	}
	const { access, refresh, expires, ...rest } = cred;
	return {
		access: String(access ?? ""),
		refresh: String(refresh ?? ""),
		expires: Number(expires ?? 0),
		extra: rest,
	};
}

function fromOAuthCredentialsWire(wire) {
	if (!wire || typeof wire !== "object") return {};
	const extra = wire.extra && typeof wire.extra === "object" ? wire.extra : {};
	return {
		...extra,
		access: wire.access,
		refresh: wire.refresh,
		expires: wire.expires,
	};
}

/**
 * Manages Pi extension provider registrations, refreshModels, OAuth flows,
 * non-native / custom streamSimple execution, and the ModelRegistry facade.
 *
 * Security rule: NEVER writes API keys or OAuth credentials to disk.
 * All credentials arrive per-request from the host or are returned to the host
 * for macOS Keychain persistence.
 */
export class ProviderBridge {
	constructor({ peer = null, onRegister = null, onUnregister = null } = {}) {
		this.peer = peer;
		this.onRegister = onRegister;
		this.onUnregister = onUnregister;

		this.legacyProviders = new Map(); // id -> { config, extensionPath, descriptor }
		this.nativeProviders = new Map(); // id -> { provider, extensionPath, descriptor }
		this.unregisteredIds = new Set();
		this.virtualModels = new Map(); // `${provider}/${id}` -> definition
		this.activeStreams = new Map(); // streamId -> AbortController
		this.builtinById = new Map();

		for (const p of piAiProviders.builtinProviders()) {
			this.builtinById.set(p.id, p);
		}
	}

	registerLegacyProvider(name, config, extensionPath = "<unknown>") {
		const descriptor = serializeLegacyProvider(name, config, extensionPath);
		this.unregisteredIds.delete(name);
		this.nativeProviders.delete(name);
		this.legacyProviders.set(name, { config, extensionPath, descriptor });

		if (typeof config.streamSimple === "function" && config.api) {
			piAiCompat.registerApiProvider(
				{
					api: config.api,
					stream: config.streamSimple,
					streamSimple: config.streamSimple,
				},
				`picompat:${name}`,
			);
		}

		if (this.onRegister) {
			this.onRegister(this._publicDescriptor(descriptor));
		}
	}

	registerNativeProvider(provider, extensionPath = "<unknown>") {
		const descriptor = serializeNativeProvider(provider, extensionPath);
		this.unregisteredIds.delete(provider.id);
		this.legacyProviders.delete(provider.id);
		this.nativeProviders.set(provider.id, { provider, extensionPath, descriptor });

		if (this.onRegister) {
			this.onRegister(this._publicDescriptor(descriptor));
		}
	}

	unregisterProvider(name) {
		this.legacyProviders.delete(name);
		this.nativeProviders.delete(name);
		this.unregisteredIds.add(name);
		try {
			piAiCompat.unregisterApiProviders(`picompat:${name}`);
		} catch {
			// Ignore if no api provider was registered
		}
		if (this.onUnregister) {
			this.onUnregister(name);
		}
	}

	registerVirtualModel(definition) {
		this.virtualModels.set(`${definition.provider}/${definition.id}`, definition);
	}

	unregisterVirtualModel(provider, id) {
		this.virtualModels.delete(`${provider}/${id}`);
	}

	listProviders() {
		const providers = [];
		for (const entry of this.legacyProviders.values()) {
			providers.push(this._publicDescriptor(entry.descriptor));
		}
		for (const entry of this.nativeProviders.values()) {
			providers.push(this._publicDescriptor(entry.descriptor));
		}
		return {
			providers,
			unregistered: [...this.unregisteredIds],
		};
	}

	async refreshModels({ provider: providerId, auth = {} }) {
		const legacy = this.legacyProviders.get(providerId);
		if (legacy) {
			if (typeof legacy.config.refreshModels !== "function") {
				return {
					models: legacy.descriptor.models,
					...(legacy.descriptor.defaultModelId ? { defaultModelId: legacy.descriptor.defaultModelId } : {}),
				};
			}
			const refreshCtx = {
				auth: {
					apiKey: auth?.apiKey,
					headers: auth?.headers,
				},
				signal: undefined,
				publish: () => {},
			};
			const refreshed = await legacy.config.refreshModels(refreshCtx);
			const models = Array.isArray(refreshed)
				? refreshed.map((m) =>
						normalizeModelSpec(m, {
							api: legacy.config.api,
							baseUrl: legacy.config.baseUrl,
						}),
					)
				: legacy.descriptor.models;
			legacy.config = { ...legacy.config, models: refreshed };
			legacy.descriptor = serializeLegacyProvider(providerId, legacy.config, legacy.extensionPath);
			const defaultModelId =
				typeof legacy.config.getDefaultModelId === "function"
					? legacy.config.getDefaultModelId()
					: legacy.descriptor.defaultModelId || undefined;
			return {
				models,
				...(defaultModelId ? { defaultModelId } : {}),
			};
		}

		const native = this.nativeProviders.get(providerId);
		if (native) {
			if (typeof native.provider.refreshModels === "function") {
				const refreshed = await native.provider.refreshModels({
					auth: { apiKey: auth?.apiKey, headers: auth?.headers },
					publish: () => {},
				});
				const models = Array.isArray(refreshed)
					? refreshed.map((m) => normalizeModelSpec(m, { baseUrl: native.provider.baseUrl }))
					: native.descriptor.models;
				native.descriptor = { ...native.descriptor, models };
				return {
					models,
					...(native.descriptor.defaultModelId ? { defaultModelId: native.descriptor.defaultModelId } : {}),
				};
			}
			return {
				models: native.descriptor.models,
				...(native.descriptor.defaultModelId ? { defaultModelId: native.descriptor.defaultModelId } : {}),
			};
		}

		const builtin = this.builtinById.get(providerId);
		if (builtin) {
			const models = (typeof builtin.getModels === "function" ? builtin.getModels() : []).map((m) =>
				normalizeModelSpec(m, { baseUrl: builtin.baseUrl }),
			);
			const defaultModelId =
				typeof builtin.getDefaultModelId === "function" ? builtin.getDefaultModelId() : undefined;
			return {
				models,
				...(defaultModelId ? { defaultModelId } : {}),
			};
		}

		throw new RpcError(ERROR_CODES.NOT_FOUND, `Provider not found: ${providerId}`);
	}

	async authorize({ provider: providerId, credentials = {} }) {
		const legacy = this.legacyProviders.get(providerId);
		if (legacy) {
			let apiKey = credentials?.apiKey;
			if (!apiKey && credentials?.oauth && typeof legacy.config.oauth?.getApiKey === "function") {
				apiKey = legacy.config.oauth.getApiKey(fromOAuthCredentialsWire(credentials.oauth));
			}
			const headers = { ...(legacy.config.headers ?? {}) };
			if (legacy.config.authHeader && apiKey && !headers.Authorization) {
				headers.Authorization = `Bearer ${apiKey}`;
			}
			return {
				...(apiKey !== undefined ? { apiKey } : {}),
				...(Object.keys(headers).length > 0 ? { headers } : {}),
				...(legacy.config.baseUrl ? { baseUrl: legacy.config.baseUrl } : {}),
			};
		}

		const nativeProvider = this.nativeProviders.get(providerId)?.provider ?? this.builtinById.get(providerId);
		if (nativeProvider) {
			if (!credentials?.apiKey && credentials?.oauth && typeof nativeProvider.auth?.oauth?.toAuth === "function") {
				const resolved = await nativeProvider.auth.oauth.toAuth({
					type: "oauth",
					...fromOAuthCredentialsWire(credentials.oauth),
				});
				const headers = { ...(nativeProvider.headers ?? {}), ...(resolved?.headers ?? {}) };
				return {
					...(resolved?.apiKey !== undefined ? { apiKey: resolved.apiKey } : {}),
					...(Object.keys(headers).length > 0 ? { headers } : {}),
					...(resolved?.baseUrl || nativeProvider.baseUrl ? { baseUrl: resolved?.baseUrl ?? nativeProvider.baseUrl } : {}),
				};
			}
			const apiKey = credentials?.apiKey ?? credentials?.oauth?.access;
			const headers = { ...(nativeProvider.headers ?? {}) };
			return {
				...(apiKey !== undefined ? { apiKey } : {}),
				...(Object.keys(headers).length > 0 ? { headers } : {}),
				...(nativeProvider.baseUrl ? { baseUrl: nativeProvider.baseUrl } : {}),
			};
		}

		throw new RpcError(ERROR_CODES.NOT_FOUND, `Provider not found: ${providerId}`);
	}

	_createNativeOAuthInteraction(providerId, signal) {
		return {
			signal,
			notify: (event) => {
				if (!this.peer || this.peer.closed || !event) return;
				if (event.type === "auth_url") {
					this.peer.notifyHost("oauth.auth_url", {
						provider: providerId,
						url: String(event.url ?? ""),
						...(event.instructions ? { instructions: String(event.instructions) } : {}),
					});
				} else if (event.type === "progress" && event.message) {
					void this.peer
						.callHost("ui.notify", { message: String(event.message), level: "info" })
						.catch(() => {});
				}
			},
			prompt: async (req) => {
				if (!this.peer || this.peer.closed) {
					throw new RpcError(ERROR_CODES.CANCELLED, "Host transport unavailable for OAuth prompt");
				}
				if (req?.type === "select" && Array.isArray(req.options)) {
					const labels = req.options.map((o) => String(o?.label ?? o?.id ?? ""));
					const res = await this.peer.callHost("ui.dialog", {
						kind: "select",
						title: String(req.message ?? `Select login method for ${providerId}`),
						options: labels,
					});
					if (res?.cancelled) {
						throw new RpcError(ERROR_CODES.CANCELLED, "OAuth login cancelled by user");
					}
					const picked = req.options.find(
						(o) => String(o?.label ?? "") === res?.value || String(o?.id ?? "") === res?.value,
					);
					return picked ? String(picked.id) : String(res?.value ?? req.default ?? "");
				}
				const res = await this.peer.callHost("ui.dialog", {
					kind: "input",
					title: String(req?.message ?? `Authenticate ${providerId}`),
					...(req?.placeholder ? { placeholder: String(req.placeholder) } : {}),
				});
				if (res?.cancelled) {
					throw new RpcError(ERROR_CODES.CANCELLED, "OAuth login cancelled by user");
				}
				return String(res?.value ?? "");
			},
		};
	}

	async oauthLogin({ provider: providerId }) {
		const legacy = this.legacyProviders.get(providerId);
		if (legacy?.config?.oauth) {
			const abortController = new AbortController();
			const callbacks = {
				signal: abortController.signal,
				onAuth: (info) => {
					if (this.peer && !this.peer.closed) {
						this.peer.notifyHost("oauth.auth_url", {
							provider: providerId,
							url: String(info?.url ?? ""),
							...(info?.instructions ? { instructions: String(info.instructions) } : {}),
						});
					}
				},
				onPrompt: async (prompt) => {
					if (!this.peer || this.peer.closed) {
						throw new RpcError(ERROR_CODES.CANCELLED, "Host transport unavailable for OAuth prompt");
					}
					const res = await this.peer.callHost("ui.dialog", {
						kind: "input",
						title: String(prompt?.message ?? `Authenticate ${providerId}`),
						...(prompt?.placeholder ? { placeholder: String(prompt.placeholder) } : {}),
					});
					if (res?.cancelled) {
						throw new RpcError(ERROR_CODES.CANCELLED, "OAuth login cancelled by user");
					}
					return String(res?.value ?? "");
				},
				onProgress: (message) => {
					if (this.peer && !this.peer.closed) {
						void this.peer
							.callHost("ui.notify", { message: String(message ?? ""), level: "info" })
							.catch(() => {});
					}
				},
				onManualCodeInput: async () => {
					if (!this.peer || this.peer.closed) {
						throw new RpcError(ERROR_CODES.CANCELLED, "Host transport unavailable for OAuth code input");
					}
					const res = await this.peer.callHost("ui.dialog", {
						kind: "input",
						title: `Enter authorization code for ${providerId}`,
					});
					if (res?.cancelled) {
						throw new RpcError(ERROR_CODES.CANCELLED, "OAuth login cancelled by user");
					}
					return String(res?.value ?? "");
				},
			};

			const rawCreds = await legacy.config.oauth.login(callbacks);
			const credentials = toOAuthCredentialsWire(rawCreds);
			const apiKey =
				typeof legacy.config.oauth.getApiKey === "function"
					? legacy.config.oauth.getApiKey(rawCreds)
					: credentials.access;

			return {
				credentials,
				...(apiKey ? { apiKey } : {}),
			};
		}

		const nativeProvider = this.nativeProviders.get(providerId)?.provider ?? this.builtinById.get(providerId);
		const nativeOAuth = nativeProvider?.auth?.oauth;
		if (nativeOAuth && typeof nativeOAuth.login === "function") {
			const abortController = new AbortController();
			const interaction = this._createNativeOAuthInteraction(providerId, abortController.signal);
			const rawCreds = await nativeOAuth.login(interaction);
			const credentials = toOAuthCredentialsWire(rawCreds);
			const resolved =
				typeof nativeOAuth.toAuth === "function" ? await nativeOAuth.toAuth(rawCreds) : { apiKey: credentials.access };
			return {
				credentials,
				...(resolved?.apiKey ? { apiKey: resolved.apiKey } : {}),
			};
		}

		throw new RpcError(ERROR_CODES.NOT_FOUND, `OAuth provider not found: ${providerId}`);
	}

	async oauthRefresh({ provider: providerId, credentials: wireCreds }) {
		const legacy = this.legacyProviders.get(providerId);
		if (legacy?.config?.oauth?.refreshToken) {
			const abortController = new AbortController();
			const rawCreds = await legacy.config.oauth.refreshToken(
				fromOAuthCredentialsWire(wireCreds),
				abortController.signal,
			);
			const credentials = toOAuthCredentialsWire(rawCreds);
			const apiKey =
				typeof legacy.config.oauth.getApiKey === "function"
					? legacy.config.oauth.getApiKey(rawCreds)
					: credentials.access;

			return {
				credentials,
				...(apiKey ? { apiKey } : {}),
			};
		}

		const nativeProvider = this.nativeProviders.get(providerId)?.provider ?? this.builtinById.get(providerId);
		const nativeOAuth = nativeProvider?.auth?.oauth;
		if (nativeOAuth && typeof nativeOAuth.refresh === "function") {
			const abortController = new AbortController();
			const rawCreds = await nativeOAuth.refresh(
				{ type: "oauth", ...fromOAuthCredentialsWire(wireCreds) },
				abortController.signal,
			);
			const credentials = toOAuthCredentialsWire(rawCreds);
			const resolved =
				typeof nativeOAuth.toAuth === "function" ? await nativeOAuth.toAuth(rawCreds) : { apiKey: credentials.access };
			return {
				credentials,
				...(resolved?.apiKey ? { apiKey: resolved.apiKey } : {}),
			};
		}

		throw new RpcError(ERROR_CODES.NOT_FOUND, `OAuth refresh not available for provider: ${providerId}`);
	}

	async getUsage({ provider: providerId, auth = {} }) {
		const legacy = this.legacyProviders.get(providerId);
		if (legacy && typeof legacy.config.getUsage === "function") {
			const res = await legacy.config.getUsage(auth);
			return { available: true, ...res };
		}
		const native = this.nativeProviders.get(providerId);
		if (native && typeof native.provider.getUsage === "function") {
			const res = await native.provider.getUsage(auth);
			return { available: true, ...res };
		}
		return { available: false };
	}

	cancelStream(streamId) {
		const controller = this.activeStreams.get(streamId);
		if (controller) {
			controller.abort();
			this.activeStreams.delete(streamId);
			return true;
		}
		return false;
	}

	async streamRequest({ streamId, provider: providerId, api, model, context, options = {}, includeRawEvents = false }) {
		if (!streamId) {
			throw new RpcError(ERROR_CODES.INVALID_PARAMS, "provider.stream_request requires streamId");
		}
		if (!model || typeof model !== "object") {
			throw new RpcError(ERROR_CODES.INVALID_PARAMS, "provider.stream_request requires model");
		}

		const abortController = new AbortController();
		this.activeStreams.set(streamId, abortController);
		let seq = 0;

		const emitChunk = (event) => {
			if (this.peer && !this.peer.closed) {
				this.peer.notifyHost("provider.stream_chunk", {
					streamId,
					seq: ++seq,
					event,
				});
			}
		};

		const normalizedModel = {
			...model,
			api: api || model.api,
			provider: providerId || model.provider,
			...(options.baseUrl ? { baseUrl: options.baseUrl } : {}),
		};
		const transcript = toTranscriptContext(context);
		const wantRawEvents = includeRawEvents === true || options.includeRawEvents === true;
		const streamOptions = {
			apiKey: options.apiKey,
			headers: options.headers,
			reasoning: options.reasoning,
			maxTokens: options.maxTokens,
			temperature: options.temperature,
			serviceTier: options.serviceTier,
			sessionId: options.sessionId,
			signal: abortController.signal,
			onResponse: (meta) => {
				emitChunk({ type: "response_meta", status: meta?.status, headers: meta?.headers ?? {} });
			},
			...(wantRawEvents
				? {
						onProviderStreamEvent: (data, eventModel) => {
							emitChunk({
								type: "raw_event",
								provider: normalizedModel.provider,
								api: normalizedModel.api,
								model: eventModel?.id ?? normalizedModel.id,
								data,
							});
						},
					}
				: {}),
		};

		try {
			const legacy = this.legacyProviders.get(normalizedModel.provider);
			const native = this.nativeProviders.get(normalizedModel.provider);

			let eventStream;
			if (legacy?.config?.streamSimple) {
				eventStream = legacy.config.streamSimple(normalizedModel, transcript, streamOptions);
			} else if (native?.provider?.streamSimple) {
				eventStream = native.provider.streamSimple(normalizedModel, transcript, streamOptions);
			} else {
				eventStream = piAiCompat.streamSimple(normalizedModel, transcript, streamOptions);
			}

			let finalMessage = null;
			let stopReason = "stop";
			let errorMessage;

			for await (const event of eventStream) {
				emitChunk(event);
				if (event.type === "done" && event.message) {
					finalMessage = event.message;
					stopReason = event.reason ?? event.message.stopReason ?? "stop";
				} else if (event.type === "error") {
					finalMessage = event.error ?? finalMessage;
					stopReason = event.reason ?? "error";
					errorMessage = event.error?.errorMessage ?? "Stream error";
				}
			}

			if (!finalMessage && typeof eventStream.result === "function") {
				finalMessage = await eventStream.result();
				stopReason = finalMessage?.stopReason ?? stopReason;
				errorMessage = finalMessage?.errorMessage ?? errorMessage;
			}

			return {
				streamId,
				message: finalMessage ?? {
					role: "assistant",
					content: [],
					api: normalizedModel.api,
					provider: normalizedModel.provider,
					model: normalizedModel.id,
					stopReason,
					timestamp: Date.now(),
				},
				...(finalMessage?.usage ? { usage: finalMessage.usage } : {}),
				stopReason,
				...(errorMessage ? { errorMessage } : {}),
			};
		} finally {
			this.activeStreams.delete(streamId);
		}
	}

	/**
	 * Build a Pi 1.12.0 ModelRegistry-compatible facade exposed as `ctx.modelRegistry`.
	 */
	createModelRegistryFacade({ currentModels = [], getAuthForProvider = null } = {}) {
		const bridge = this;
		const extraModels = Array.isArray(currentModels) ? currentModels.slice() : [];

		const collectAllModels = () => {
			const seen = new Map();
			for (const m of piAiProviders.getAllBuiltinModels()) {
				seen.set(`${m.provider}/${m.id}`, m);
			}
			for (const m of extraModels) {
				if (m?.provider && m?.id) seen.set(`${m.provider}/${m.id}`, m);
			}
			for (const entry of bridge.legacyProviders.values()) {
				for (const m of entry.descriptor.models) {
					seen.set(`${entry.descriptor.id}/${m.id}`, { ...m, provider: entry.descriptor.id });
				}
			}
			for (const entry of bridge.nativeProviders.values()) {
				for (const m of entry.descriptor.models) {
					seen.set(`${entry.descriptor.id}/${m.id}`, { ...m, provider: entry.descriptor.id });
				}
			}
			return [...seen.values()];
		};

		return {
			async refresh() {
				return { providers: [], errors: [] };
			},
			getError() {
				return undefined;
			},
			getAll() {
				return collectAllModels();
			},
			getAvailable() {
				return collectAllModels();
			},
			find(provider, modelId) {
				return collectAllModels().find((m) => m.provider === provider && m.id === modelId);
			},
			findOfType(type, provider, modelId) {
				if (type === "chat") return this.find(provider, modelId);
				if (type === "classifier") return piAiProviders.getBuiltinClassifierModel(provider, modelId);
				if (type === "image") return piAiProviders.getBuiltinImageModel(provider, modelId);
				return undefined;
			},
			hasConfiguredAuth(model) {
				if (!model) return false;
				return Boolean(getAuthForProvider?.(model.provider) || bridge.legacyProviders.has(model.provider));
			},
			async getApiKeyAndHeaders(model) {
				const auth = getAuthForProvider ? await getAuthForProvider(model.provider) : undefined;
				if (!auth) {
					return { ok: false, error: `No API key found for "${model.provider}"` };
				}
				return { ok: true, apiKey: auth.apiKey, headers: auth.headers, baseUrl: auth.baseUrl };
			},
			getProviderAuthStatus(provider) {
				return getAuthForProvider?.(provider) ? "configured" : "missing";
			},
			getProvider(provider) {
				return bridge.nativeProviders.get(provider)?.provider ?? bridge.builtinById.get(provider);
			},
			stream(model, context, options) {
				return piAiCompat.stream(model, context, options);
			},
			streamSimple(model, context, options) {
				const legacy = bridge.legacyProviders.get(model.provider);
				if (legacy?.config?.streamSimple) {
					return legacy.config.streamSimple(model, context, options);
				}
				return piAiCompat.streamSimple(model, context, options);
			},
			complete(model, context, options) {
				return piAiCompat.complete(model, context, options);
			},
			getModelsOfType(type, provider) {
				if (type === "chat") {
					const all = collectAllModels();
					return provider ? all.filter((m) => m.provider === provider) : all;
				}
				if (type === "classifier") {
					const all = piAiProviders.getBuiltinClassifierModels();
					return provider ? all.filter((m) => m.provider === provider) : all;
				}
				if (type === "image") {
					const all = piAiProviders.getBuiltinImageModels();
					return provider ? all.filter((m) => m.provider === provider) : all;
				}
				return [];
			},
			async getAvailableOfType(type, provider) {
				return this.getModelsOfType(type, provider);
			},
			getModelOfType(type, provider, modelId) {
				return this.findOfType(type, provider, modelId);
			},
			async classify() {
				return { ok: false, error: "Classifier not configured in headless session host" };
			},
			async generateImages() {
				return { ok: false, error: "Image generation not configured in headless session host" };
			},
			getProviderDisplayName(provider) {
				return (
					bridge.legacyProviders.get(provider)?.descriptor.name ??
					bridge.nativeProviders.get(provider)?.descriptor.name ??
					bridge.builtinById.get(provider)?.name ??
					provider
				);
			},
			async getProviderAuth(provider) {
				const auth = getAuthForProvider ? await getAuthForProvider(provider) : undefined;
				return auth ? { auth, context: defaultProviderAuthContext() } : undefined;
			},
			async getApiKeyForProvider(provider) {
				const auth = getAuthForProvider ? await getAuthForProvider(provider) : undefined;
				return auth?.apiKey;
			},
			isUsingOAuth(model) {
				return Boolean(bridge.legacyProviders.get(model?.provider)?.descriptor.hasOAuth);
			},
			registerProvider(providerOrName, config) {
				if (typeof providerOrName === "string") {
					bridge.registerLegacyProvider(providerOrName, config);
				} else {
					bridge.registerNativeProvider(providerOrName);
				}
			},
			unregisterProvider(providerName) {
				bridge.unregisterProvider(providerName);
			},
			registerVirtualModel(definition) {
				bridge.registerVirtualModel(definition);
			},
			unregisterVirtualModel(providerName, id) {
				bridge.unregisterVirtualModel(providerName, id);
			},
			getRegisteredProviderConfig(providerName) {
				return bridge.legacyProviders.get(providerName)?.config;
			},
			getRegisteredNativeProvider(providerName) {
				return bridge.nativeProviders.get(providerName)?.provider;
			},
			getRegisteredProviderIds() {
				return [...new Set([...bridge.legacyProviders.keys(), ...bridge.nativeProviders.keys()])];
			},
		};
	}

	_publicDescriptor(descriptor) {
		const { extensionPath: _extPath, ...pub } = descriptor;
		return pub;
	}
}
