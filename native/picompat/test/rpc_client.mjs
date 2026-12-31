import { spawn } from "node:child_process";
import * as path from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const PICOMPAT_ROOT = path.resolve(__dirname, "..");
export const CLI_PATH = path.join(PICOMPAT_ROOT, "src", "cli.mjs");

/**
 * Host-side JSON-RPC 2.0 stdio test driver for spawning `src/cli.mjs` in service or session mode.
 */
export class HostRpcClient {
	constructor(proc) {
		this.proc = proc;
		this.nextId = 1;
		this.pending = new Map();
		this.notifications = [];
		this.hostCallbacks = [];
		this.callbackHandlers = new Map();
		this.stderrChunks = [];
		this.exitPromise = new Promise((resolve) => {
			proc.once("exit", (code, signal) => {
				for (const [id, p] of this.pending.entries()) {
					this.pending.delete(id);
					p.reject(new Error(`Child process exited (code=${code}, signal=${signal}) while RPC id=${id} was pending\nstderr: ${this.stderr()}`));
				}
				resolve({ code, signal });
			});
		});

		this.rl = createInterface({ input: proc.stdout, crlfDelay: Infinity, terminal: false });
		this.rl.on("line", (line) => {
			void this._onLine(line);
		});
		proc.stderr.on("data", (chunk) => {
			this.stderrChunks.push(chunk.toString("utf8"));
		});
	}

	static spawn({ mode = "service", cwd = PICOMPAT_ROOT, env = {}, extraArgs = [] } = {}) {
		const mergedEnv = {
			...process.env,
			NODE_PATH: path.join(PICOMPAT_ROOT, "node_modules"),
			...env,
		};
		const proc = spawn(process.execPath, [CLI_PATH, `--mode=${mode}`, ...extraArgs], {
			cwd,
			env: mergedEnv,
			stdio: ["pipe", "pipe", "pipe"],
		});
		return new HostRpcClient(proc);
	}

	onHostCallback(method, handler) {
		this.callbackHandlers.set(method, handler);
	}

	call(method, params = {}, timeoutMs = 15000) {
		const id = this.nextId++;
		const frame = JSON.stringify({ jsonrpc: "2.0", id, method, params });
		return new Promise((resolve, reject) => {
			const timer = setTimeout(() => {
				this.pending.delete(id);
				reject(new Error(`RPC call "${method}" (id=${id}) timed out after ${timeoutMs}ms\nstderr: ${this.stderr()}`));
			}, timeoutMs);
			this.pending.set(id, {
				resolve: (v) => {
					clearTimeout(timer);
					resolve(v);
				},
				reject: (e) => {
					clearTimeout(timer);
					reject(e);
				},
			});
			this.proc.stdin.write(`${frame}\n`);
		});
	}

	sendRaw(line) {
		this.proc.stdin.write(`${line}\n`);
	}

	notify(method, params = {}) {
		const frame = JSON.stringify({ jsonrpc: "2.0", method, params });
		this.proc.stdin.write(`${frame}\n`);
	}

	async waitForCallback(predicate, timeoutMs = 5000) {
		const start = Date.now();
		while (Date.now() - start < timeoutMs) {
			const found = this.hostCallbacks.find(predicate);
			if (found) return found;
			await new Promise((r) => setTimeout(r, 15));
		}
		throw new Error(`Timed out waiting for host callback. Received: ${JSON.stringify(this.hostCallbacks.map((c) => c.method))}`);
	}

	async waitForNotification(predicate, timeoutMs = 5000) {
		const start = Date.now();
		while (Date.now() - start < timeoutMs) {
			const found = this.notifications.find(predicate);
			if (found) return found;
			await new Promise((r) => setTimeout(r, 15));
		}
		throw new Error(`Timed out waiting for notification. Received: ${JSON.stringify(this.notifications.map((n) => n.method))}`);
	}

	stderr() {
		return this.stderrChunks.join("");
	}

	async shutdown(reason = "quit") {
		try {
			await this.call("plugin.shutdown", { reason }, 5000);
		} catch {
			// Process may already be exiting
		}
		try {
			this.proc.stdin.end();
		} catch {
			// Ignore
		}
		const exit = await Promise.race([
			this.exitPromise,
			new Promise((resolve) =>
				setTimeout(() => {
					this.proc.kill("SIGKILL");
					resolve({ code: -1, signal: "SIGKILL" });
				}, 3000),
			),
		]);
		this.rl.close();
		return exit;
	}

	async _onLine(line) {
		if (!line) return;
		let msg;
		try {
			msg = JSON.parse(line);
		} catch {
			return;
		}

		// Response to host request
		if (msg.method === undefined && "id" in msg) {
			const p = this.pending.get(msg.id);
			if (!p) return;
			this.pending.delete(msg.id);
			if (msg.error) {
				const err = new Error(msg.error.message || "RPC error");
				err.code = msg.error.code;
				err.data = msg.error.data;
				p.reject(err);
			} else {
				p.resolve(msg.result);
			}
			return;
		}

		// Notification from plugin
		if (msg.method && !("id" in msg)) {
			this.notifications.push({ method: msg.method, params: msg.params });
			return;
		}

		// Host callback request from plugin (id: "p:...")
		if (msg.method && "id" in msg) {
			this.hostCallbacks.push({ id: msg.id, method: msg.method, params: msg.params });
			const handler = this.callbackHandlers.get(msg.method);
			if (!handler) {
				// Default benign ack for fire-and-forget UI / session callbacks
				const defaultResult = this._defaultCallbackResult(msg.method);
				if (defaultResult !== undefined) {
					this.proc.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: defaultResult })}\n`);
				} else {
					this.proc.stdin.write(
						`${JSON.stringify({
							jsonrpc: "2.0",
							id: msg.id,
							error: { code: -32601, message: `Host callback not mocked: ${msg.method}` },
						})}\n`,
					);
				}
				return;
			}
			try {
				const result = await handler(msg.params, msg.id);
				this.proc.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: result ?? { ok: true } })}\n`);
			} catch (err) {
				this.proc.stdin.write(
					`${JSON.stringify({
						jsonrpc: "2.0",
						id: msg.id,
						error: { code: err.code ?? -32603, message: err instanceof Error ? err.message : String(err) },
					})}\n`,
				);
			}
		}
	}

	_defaultCallbackResult(method) {
		switch (method) {
			case "ui.notify":
			case "ui.status":
			case "ui.title":
			case "ui.view_update":
			case "session.append_entry":
			case "session.append_usage":
			case "session.set_label":
			case "session.set_name":
			case "session.send_message":
			case "session.send_user_message":
			case "session.set_model":
			case "session.set_thinking_level":
			case "provider.register":
			case "provider.unregister":
				return { ok: true };
			case "ui.editor_text":
				return { text: "" };
			case "session.set_active_tools":
				return { tools: [] };
			case "ui.dialog":
				return { cancelled: true };
			default:
				return undefined;
		}
	}
}
