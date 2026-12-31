import { readFileSync } from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import { loadPiExtensions, summarizeExtensions } from "./loader.mjs";
import { ERROR_CODES, JsonRpcPeer, PROTOCOL_VERSION, RpcError } from "./protocol.mjs";
import { ProviderBridge } from "./provider_bridge.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const MANIFEST = JSON.parse(readFileSync(path.join(__dirname, "..", "amazme-plugin.json"), "utf8"));

/**
 * Shared instance process (`--mode=service`):
 * - Loads enabled Pi 1.12.0 extensions
 * - Collects registerProvider / unregisterProvider (tracking built-in overrides)
 * - Runs refreshModels, authorize, oauth.login / oauth.refreshToken (via host JSON-RPC UI callbacks, never writing secrets to disk)
 * - Executes custom streamSimple / non-native pi-ai API streaming calls using per-request auth from host
 */
export class ServiceHost {
	constructor({ input = process.stdin, output = process.stdout, defaultExtensions = [], defaultCwd = process.cwd(), exitOnShutdown = false } = {}) {
		this.defaultExtensions = defaultExtensions;
		this.defaultCwd = defaultCwd;
		this.exitOnShutdown = exitOnShutdown;
		this.initialized = false;
		this.instanceHome = "";
		this.cwd = defaultCwd;
		this.extensions = [];
		this.runtime = null;
		this.loadErrors = [];
		this.mirroredState = new Map();

		this.peer = new JsonRpcPeer({ input, output, facet: "service" });
		this.providerBridge = new ProviderBridge({
			peer: this.peer,
			onRegister: (descriptor) => {
				if (this.initialized && !this.peer.closed) {
					void this.peer.callHost("provider.register", { provider: descriptor }).catch(() => {});
				}
			},
			onUnregister: (id) => {
				if (this.initialized && !this.peer.closed) {
					void this.peer.callHost("provider.unregister", { id }).catch(() => {});
				}
			},
		});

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
		this.peer.onRequest("provider.list", async () => this.providerBridge.listProviders());
		this.peer.onRequest("provider.refresh_models", async (params) => this.providerBridge.refreshModels(params));
		this.peer.onRequest("provider.authorize", async (params) => this.providerBridge.authorize(params));
		this.peer.onRequest("provider.oauth_login", async (params) => this.providerBridge.oauthLogin(params));
		this.peer.onRequest("provider.oauth_refresh", async (params) => this.providerBridge.oauthRefresh(params));
		this.peer.onRequest("provider.stream_request", async (params) => this.providerBridge.streamRequest(params));
		this.peer.onRequest("provider.usage", async (params) => this.providerBridge.getUsage(params));
		this.peer.onRequest("contract.call", async (params) => {
			throw new RpcError(ERROR_CODES.NOT_FOUND, `Contract not found: ${params?.contract ?? ""}`);
		});

		this.peer.onNotification("provider.stream_cancel", (params) => {
			if (params?.streamId) {
				this.providerBridge.cancelStream(params.streamId);
			}
		});
		this.peer.onNotification("state.changed", (params) => {
			if (params?.topic) {
				this.mirroredState.set(params.topic, params.value);
			}
		});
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
		if (params?.facet && params.facet !== "service") {
			throw new RpcError(
				ERROR_CODES.FACET_MISMATCH,
				`Service host received facet "${params.facet}"`,
			);
		}

		this.instanceHome = typeof params?.instanceHome === "string" ? params.instanceHome : "";
		const config = params?.config && typeof params.config === "object" ? params.config : {};
		this.cwd = typeof config.cwd === "string" && config.cwd.length > 0 ? config.cwd : this.defaultCwd;
		const extensionPaths = Array.isArray(config.extensions) ? config.extensions : this.defaultExtensions;
		const flagValues = config.flags && typeof config.flags === "object" ? config.flags : {};

		const loaded = await loadPiExtensions({
			paths: extensionPaths,
			cwd: this.cwd,
			flagValues,
		});

		this.extensions = loaded.extensions;
		this.runtime = loaded.runtime;
		this.loadErrors = loaded.errors;

		// Flush queued provider registrations from extension loading
		for (const reg of this.runtime.pendingProviderRegistrations) {
			this.providerBridge.registerLegacyProvider(reg.name, reg.config, reg.extensionPath);
		}
		this.runtime.pendingProviderRegistrations = [];

		for (const reg of this.runtime.pendingNativeProviderRegistrations) {
			this.providerBridge.registerNativeProvider(reg.provider, reg.extensionPath);
		}
		this.runtime.pendingNativeProviderRegistrations = [];

		for (const reg of this.runtime.pendingVirtualModelRegistrations) {
			this.providerBridge.registerVirtualModel(reg.definition);
		}
		this.runtime.pendingVirtualModelRegistrations = [];

		// Bind live provider registration/unregistration after initial load
		this.runtime.registerProvider = (name, providerConfig, extPath) => {
			this.providerBridge.registerLegacyProvider(name, providerConfig, extPath);
		};
		this.runtime.registerNativeProvider = (provider, extPath) => {
			this.providerBridge.registerNativeProvider(provider, extPath);
		};
		this.runtime.unregisterProvider = (name) => {
			this.providerBridge.unregisterProvider(name);
		};

		this.initialized = true;

		const summary = summarizeExtensions(this.extensions);
		const providerIds = this.providerBridge.listProviders().providers.map((p) => p.id);

		return {
			protocolVersion: PROTOCOL_VERSION,
			id: MANIFEST.id,
			title: MANIFEST.title,
			version: MANIFEST.version,
			engines: MANIFEST.engines,
			data_owner: MANIFEST.data_owner || MANIFEST.id,
			facet: "service",
			capabilities: MANIFEST.capabilities,
			requires: [],
			contracts: { exports: [], imports: [] },
			contributes: {
				providers: providerIds,
				tools: summary.tools.map((t) => t.name),
				commands: summary.commands.map((c) => c.name),
				hooks: summary.hooks,
				slots: [],
				shortcuts: summary.shortcuts.map((s) => s.key),
				flags: summary.flags.map((f) => f.name),
				messageRenderers: summary.messageRenderers,
			},
			...(this.loadErrors.length > 0 ? { loadErrors: this.loadErrors } : {}),
		};
	}

	async _handleShutdown(_params) {
		this._cleanup();
		setImmediate(() => {
			this.peer.close();
			if (this.exitOnShutdown) {
				process.exit(0);
			}
		});
		return { ok: true };
	}

	_cleanup() {
		for (const streamId of [...this.providerBridge.activeStreams.keys()]) {
			this.providerBridge.cancelStream(streamId);
		}
		if (this.runtime) {
			try {
				this.runtime.invalidate("Service host shut down");
			} catch {
				// Ignore
			}
		}
	}
}
