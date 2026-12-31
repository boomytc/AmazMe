import { AsyncLocalStorage } from "node:async_hooks";
import { createInterface } from "node:readline";

const activeHostRequestId = new AsyncLocalStorage();

export const PROTOCOL_VERSION = "1.0";
export const MAX_FRAME_BYTES = 1_048_576;

export const ERROR_CODES = Object.freeze({
	PARSE_ERROR: -32700,
	INVALID_REQUEST: -32600,
	METHOD_NOT_FOUND: -32601,
	INVALID_PARAMS: -32602,
	INTERNAL_ERROR: -32603,
	CAPABILITY_DENIED: -32001,
	VERSION_MISMATCH: -32002,
	NOT_FOUND: -32003,
	CANCELLED: -32004,
	TIMEOUT: -32005,
	UNTRUSTED: -32006,
	CONTRACT_VERSION_MISMATCH: -32007,
	FACET_MISMATCH: -32008,
});

export class RpcError extends Error {
	constructor(code, message, data = undefined) {
		super(message);
		this.name = "RpcError";
		this.code = code;
		this.data = data;
	}
}

export const SERVICE_METHODS = new Set([
	"plugin.init",
	"plugin.shutdown",
	"provider.list",
	"provider.refresh_models",
	"provider.authorize",
	"provider.oauth_login",
	"provider.oauth_refresh",
	"provider.stream_request",
	"provider.stream_cancel",
	"provider.usage",
	"contract.call",
	"state.changed",
	"ui.event",
]);

export const SESSION_METHODS = new Set([
	"plugin.init",
	"plugin.shutdown",
	"session.init",
	"session.hook",
	"tool.execute",
	"tool.cancel",
	"command.execute",
	"shortcut.trigger",
	"ui.event",
	"render.message",
	"state.changed",
	"contract.call",
]);

/**
 * Bidirectional line-delimited JSON-RPC 2.0 transport over stdio.
 * Plugin -> Host requests use string IDs prefixed with "p:" ("p:1", "p:2", ...).
 */
export class JsonRpcPeer {
	constructor({ input = process.stdin, output = process.stdout, facet, logger = null } = {}) {
		this.input = input;
		this.output = output;
		this.facet = facet;
		this.logger = logger;
		this.requestHandlers = new Map();
		this.notificationHandlers = new Map();
		this.pendingOutgoing = new Map();
		this.nextRequestSeq = 1;
		this.closed = false;
		this.rl = null;
		this.onCloseCallbacks = new Set();
	}

	get currentRequestId() {
		return activeHostRequestId.getStore();
	}

	onRequest(method, handler) {
		this.requestHandlers.set(method, handler);
	}

	onNotification(method, handler) {
		this.notificationHandlers.set(method, handler);
	}

	onClose(callback) {
		this.onCloseCallbacks.add(callback);
		return () => this.onCloseCallbacks.delete(callback);
	}

	start() {
		if (this.rl) return;
		this.rl = createInterface({
			input: this.input,
			crlfDelay: Infinity,
			terminal: false,
		});

		this.rl.on("line", (line) => {
			void this._handleLine(line);
		});

		this.rl.on("close", () => {
			this._handleClose();
		});

		this.input.on("error", (err) => {
			this._log(`stdin error: ${err instanceof Error ? err.message : String(err)}`);
			this._handleClose();
		});
	}

	close() {
		if (this.closed) return;
		this.closed = true;
		if (this.rl) {
			this.rl.close();
			this.rl = null;
		}
		this._rejectAllPending(new RpcError(ERROR_CODES.CANCELLED, "Transport closed"));
	}

	/**
	 * Send a JSON-RPC request to the host and await its result.
	 */
	callHost(method, params = {}, options = {}) {
		if (this.closed) {
			return Promise.reject(new RpcError(ERROR_CODES.CANCELLED, "Transport is closed"));
		}

		const id = `p:${this.nextRequestSeq++}`;
		let effectiveParams = params;
		if (
			method === "ui.dialog" &&
			effectiveParams &&
			typeof effectiveParams === "object" &&
			!Array.isArray(effectiveParams) &&
			effectiveParams.parentRequestId === undefined
		) {
			const parentReqId = this.currentRequestId;
			if (parentReqId !== undefined) {
				effectiveParams = { ...effectiveParams, parentRequestId: parentReqId };
			}
		}
		const payload = {
			jsonrpc: "2.0",
			id,
			method,
			params: effectiveParams,
		};

		return new Promise((resolve, reject) => {
			let timeoutHandle = null;
			let abortHandler = null;
			const withdrawDialog = () => {
				if (method === "ui.dialog") this.notifyHost("ui.dialog_cancel", { id });
			};

			const cleanup = () => {
				if (timeoutHandle !== null) {
					clearTimeout(timeoutHandle);
					timeoutHandle = null;
				}
				if (abortHandler && options.signal) {
					options.signal.removeEventListener("abort", abortHandler);
					abortHandler = null;
				}
			};

			this.pendingOutgoing.set(id, {
				resolve: (value) => {
					cleanup();
					resolve(value);
				},
				reject: (err) => {
					cleanup();
					reject(err);
				},
			});

			if (typeof options.timeoutMs === "number" && options.timeoutMs > 0) {
				timeoutHandle = setTimeout(() => {
					const pending = this.pendingOutgoing.get(id);
					if (!pending) return;
					this.pendingOutgoing.delete(id);
					withdrawDialog();
					pending.reject(new RpcError(ERROR_CODES.TIMEOUT, `Host RPC "${method}" timed out`));
				}, options.timeoutMs);
			}

			if (options.signal) {
				if (options.signal.aborted) {
					this.pendingOutgoing.delete(id);
					cleanup();
					reject(new RpcError(ERROR_CODES.CANCELLED, `Host RPC "${method}" aborted`));
					return;
				}
				abortHandler = () => {
					const pending = this.pendingOutgoing.get(id);
					if (!pending) return;
					this.pendingOutgoing.delete(id);
					withdrawDialog();
					pending.reject(new RpcError(ERROR_CODES.CANCELLED, `Host RPC "${method}" aborted`));
				};
				options.signal.addEventListener("abort", abortHandler, { once: true });
			}

			try {
				this._sendFrame(payload);
			} catch (err) {
				this.pendingOutgoing.delete(id);
				cleanup();
				reject(err);
			}
		});
	}

	/**
	 * Send a JSON-RPC notification (no id, no response expected).
	 */
	notifyHost(method, params = {}) {
		if (this.closed) return;
		this._sendFrame({
			jsonrpc: "2.0",
			method,
			params,
		});
	}

	_sendFrame(obj) {
		if (this.closed) return;
		const serialized = JSON.stringify(obj);
		if (serialized.includes("\n") || serialized.includes("\r")) {
			throw new RpcError(ERROR_CODES.INTERNAL_ERROR, "Serialized JSON-RPC frame contains raw newline");
		}
		if (Buffer.byteLength(serialized, "utf8") > MAX_FRAME_BYTES) {
			throw new RpcError(
				ERROR_CODES.INTERNAL_ERROR,
				`Serialized JSON-RPC frame exceeds ${MAX_FRAME_BYTES} byte limit`,
			);
		}
		this.output.write(`${serialized}\n`);
	}

	_sendResult(id, result) {
		this._sendFrame({
			jsonrpc: "2.0",
			id,
			result: result === undefined ? {} : result,
		});
	}

	_sendError(id, code, message, data = undefined) {
		const error = { code, message };
		if (data !== undefined) {
			error.data = data;
		}
		this._sendFrame({
			jsonrpc: "2.0",
			id,
			error,
		});
	}

	async _handleLine(rawLine) {
		if (rawLine.length === 0) return;
		if (Buffer.byteLength(rawLine, "utf8") > MAX_FRAME_BYTES) {
			this._sendError(null, ERROR_CODES.INVALID_REQUEST, `Frame exceeds ${MAX_FRAME_BYTES} byte limit`);
			return;
		}

		let msg;
		try {
			msg = JSON.parse(rawLine);
		} catch (err) {
			this._sendError(null, ERROR_CODES.PARSE_ERROR, `Invalid JSON: ${err instanceof Error ? err.message : String(err)}`);
			return;
		}

		if (typeof msg !== "object" || msg === null || Array.isArray(msg) || msg.jsonrpc !== "2.0") {
			this._sendError(msg?.id ?? null, ERROR_CODES.INVALID_REQUEST, "Invalid JSON-RPC 2.0 envelope");
			return;
		}

		// Response to an outgoing plugin -> host request
		if (msg.method === undefined) {
			if (!("id" in msg) || (!("result" in msg) && !("error" in msg))) {
				return;
			}
			const pending = this.pendingOutgoing.get(msg.id);
			if (!pending) return;
			this.pendingOutgoing.delete(msg.id);
			if (msg.error) {
				pending.reject(
					new RpcError(
						typeof msg.error.code === "number" ? msg.error.code : ERROR_CODES.INTERNAL_ERROR,
						typeof msg.error.message === "string" ? msg.error.message : "Host RPC error",
						msg.error.data,
					),
				);
			} else {
				pending.resolve(msg.result);
			}
			return;
		}

		if (typeof msg.method !== "string" || msg.method.length === 0) {
			if ("id" in msg) {
				this._sendError(msg.id, ERROR_CODES.INVALID_REQUEST, "Method must be a non-empty string");
			}
			return;
		}

		const hasId = "id" in msg && msg.id !== undefined;
		const params = msg.params ?? {};

		// Enforce facet method allowlist if facet is configured
		if (this.facet) {
			const allowed = this.facet === "service" ? SERVICE_METHODS : SESSION_METHODS;
			if (!allowed.has(msg.method)) {
				if (hasId) {
					this._sendError(
						msg.id,
						ERROR_CODES.FACET_MISMATCH,
						`Method "${msg.method}" is not allowed on facet "${this.facet}"`,
					);
				}
				return;
			}
		}

		if (!hasId) {
			const handler = this.notificationHandlers.get(msg.method);
			if (!handler) return;
			try {
				await handler(params);
			} catch (err) {
				this._log(`Notification "${msg.method}" failed: ${err instanceof Error ? err.message : String(err)}`);
			}
			return;
		}

		const handler = this.requestHandlers.get(msg.method);
		if (!handler) {
			this._sendError(msg.id, ERROR_CODES.METHOD_NOT_FOUND, `Method not found: ${msg.method}`);
			return;
		}

		try {
			const result = await activeHostRequestId.run(String(msg.id), () => handler(params, msg.id));
			this._sendResult(msg.id, result);
		} catch (err) {
			if (err instanceof RpcError) {
				this._sendError(msg.id, err.code, err.message, err.data);
			} else {
				const message = err instanceof Error ? err.message : String(err);
				this._sendError(msg.id, ERROR_CODES.INTERNAL_ERROR, message);
			}
		}
	}

	_handleClose() {
		if (this.closed) return;
		this.closed = true;
		this._rejectAllPending(new RpcError(ERROR_CODES.CANCELLED, "Input stream closed"));
		for (const cb of this.onCloseCallbacks) {
			try {
				cb();
			} catch {
				// Ignore close callback errors
			}
		}
	}

	_rejectAllPending(error) {
		for (const pending of this.pendingOutgoing.values()) {
			pending.reject(error);
		}
		this.pendingOutgoing.clear();
	}

	_log(message) {
		if (this.logger) {
			this.logger(message);
		} else {
			process.stderr.write(`[pi-compat] ${message}\n`);
		}
	}
}
