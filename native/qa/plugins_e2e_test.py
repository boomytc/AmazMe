#!/usr/bin/python3
"""Live E2E acceptance test for AmazMe Wave 2 Plugin Platform & Pi 1.12.0 Compatibility.

Spins up the real compiled `service` binary in an isolated private temp instance/workspace
(NEVER touching ~/.pi, user credentials, or production data) and tests BOTH:
  1. Native external plugin (`native/plugins/reference_plugin`)
  2. Real `native/picompat` Node (>= 22.19) process with Pi 1.12.0 extensions

Covers:
  - Zero Node startup when no Pi extensions or non-native providers are active
  - `<instance>/models.json` validation, persistence, and 4-layer catalog merge
  - Native plugin install (preview + confirm), provider registration (`ref-cloud`),
    `provider_refresh_models`, `fetch_balance`, non-native `provider.stream_request`,
    cross-plugin `plugin_contract_call`, `data_owner` persistent storage
  - Session lifecycle: `plugin_state_push`, slash commands (`/ref-status`), declarative UI views
    (`composer.footer`) + ANSI panel (`panel.right_tab`), `plugin_ui_event` (`click` + `ansi_key`),
    `input` hook transform, `session_custom_entries` + `session_entry_labels` in agentdb v14
  - Non-deadlocking `ui.dialog` async round-trip (`plugin_dialog_pending` + `plugin_dialog_reply`)
    on BOTH OAuth login flow (cancelled cleanly without writing Keychain) AND Pi extension `ctx.ui.confirm()`
  - Real `native/picompat` Node process: Pi package install into `<instance>/pi-packages/`,
    `packages_import_pi_preview` (source list only, credentials excluded, `~/.pi` untouched),
    project `.pi/` & `.amazme/` trust gate (`project_trust_list` + `project_trust_set`),
    custom Pi provider streaming, custom Pi tool execution (`pi_greet`),
    `tool_call` hook with `approve:tools` (block, rewrite `input`, auto-approve!),
    built-in `read` tool override + clean restore after `packages_remove`!
"""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

from offline import build_env

QA = Path(__file__).resolve().parent
NATIVE = QA.parent
REPO = NATIVE.parent


def until(probe, label, seconds=20.0):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        val = probe()
        if val:
            return val
        time.sleep(0.05)
    raise AssertionError(f"Timed out waiting for {label}")


def terminate(proc):
    if proc and proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=3)


def find_node_bin():
    candidates = [
        os.environ.get("AMAZME_NODE_PATH", ""),
        shutil.which("node") or "",
        "/opt/homebrew/opt/node@22/bin/node",
        "/opt/homebrew/bin/node",
        "/usr/local/bin/node",
    ]
    for c in candidates:
        if not c or not os.path.isfile(c):
            continue
        r = subprocess.run([c, "--version"], capture_output=True, text=True, timeout=5)
        if r.returncode != 0:
            continue
        ver = r.stdout.strip().lstrip("v").split("-")[0]
        parts = [int(x) for x in ver.split(".")[:2]]
        if len(parts) == 2 and (parts[0] > 22 or (parts[0] == 22 and parts[1] >= 19)):
            return c, r.stdout.strip()
    return None, None


def find_picompat_node_modules():
    local = NATIVE / "picompat" / "node_modules"
    if (local / "@earendil-works" / "pi-coding-agent").is_dir():
        return local
    # Check sibling worktrees under the same parent if present (read-only copy to temp staging).
    parent = REPO.parent
    if parent.is_dir():
        for sibling in parent.iterdir():
            cand = sibling / "native" / "picompat" / "node_modules"
            if (cand / "@earendil-works" / "pi-coding-agent").is_dir():
                return cand
    return None


def stage_picompat(dest_dir: Path) -> Path:
    src = NATIVE / "picompat"
    dest_dir.mkdir(parents=True, exist_ok=True)
    for name in ("amazme-plugin.json", "package.json", "package-lock.json"):
        shutil.copy2(src / name, dest_dir / name)
    shutil.copytree(src / "src", dest_dir / "src")
    nm = find_picompat_node_modules()
    if nm is None:
        raise RuntimeError(
            "native/picompat/node_modules not found; run `npm ci` in native/picompat first"
        )
    os.symlink(nm, dest_dir / "node_modules")
    return dest_dir


def build_binaries(stage: Path, needed):
    version = re.search(r'toolchain:\s*"([^"]+)"', (NATIVE / "workspace.blood").read_text())[1]
    pinned = REPO / ".blood/toolchains" / version / "blood"
    blood = shutil.which(os.environ.get("BLOOD", str(pinned))) or shutil.which("blood")
    if not blood:
        raise RuntimeError("Set BLOOD=/path/to/blood or pass compiled binary directory")
    env = build_env(stage, version, (NATIVE / "package.lock").read_text())
    bindir = stage / "bin"
    bindir.mkdir(mode=0o700)
    subprocess.run([blood, "pkg", "fetch", "--offline", "--frozen"], cwd=NATIVE, env=env, check=True)
    subprocess.run([blood, "load", ".", "--frozen"], cwd=NATIVE, env=env, check=True)
    for target in needed:
        subprocess.run(
            [blood, "build", f"{target}.main", "--offline", "--frozen", "-o", str(bindir / target)],
            cwd=NATIVE,
            env=env,
            check=True,
        )
    return bindir


class ServiceClient:
    def __init__(self, home: Path):
        self.home = home
        self.ep = None

    def _endpoint(self):
        if self.ep is None:
            raw = until(lambda: (self.home / "endpoint.json").exists(), "endpoint.json")
            assert raw
            self.ep = json.loads((self.home / "endpoint.json").read_text())
        return self.ep

    def raw_call(self, req: dict, timeout: float = 20.0, principal: str = "", scope: str = "") -> dict:
        ep = self._endpoint()
        envelope = {
            "v": ep["v"],
            "token": ep["token"],
            "request": req,
            "principal": principal,
            "scope": scope,
        }
        payload = json.dumps(envelope, separators=(",", ":")).encode("utf-8")
        frame = struct.pack(">I", len(payload)) + payload
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.settimeout(timeout)
            sock.connect(ep["socket"])
            sock.sendall(frame)

            def exact(n):
                buf = bytearray()
                while len(buf) < n:
                    chunk = sock.recv(n - len(buf))
                    if not chunk:
                        raise EOFError("service closed connection")
                    buf.extend(chunk)
                return bytes(buf)

            (size,) = struct.unpack(">I", exact(4))
            return json.loads(exact(size).decode("utf-8"))

    def agent(self, op: str, **kwargs) -> dict:
        req = {"op": op, **kwargs}
        rep = self.raw_call({"op": "agent", "flow": req})
        assert "flow" in rep and rep["flow"] is not None, f"unexpected reply for {op}: {rep}"
        return rep["flow"]

    def agent_as(self, principal: str, scope: str, op: str, **kwargs) -> dict:
        req = {"op": op, **kwargs}
        return self.raw_call({"op": "agent", "flow": req}, principal=principal, scope=scope)

    def shutdown(self):
        try:
            self.raw_call({"op": "shutdown"}, timeout=5.0)
        except Exception:
            pass


def write_pi_test_package(pkg_dir: Path):
    """Creates a real Pi 1.12.0 extension package exercising provider, tool, override, hooks, and ctx.ui."""
    (pkg_dir / "extensions").mkdir(parents=True, exist_ok=True)
    (pkg_dir / "package.json").write_text(
        json.dumps(
            {
                "name": "e2e-pi-ext",
                "version": "1.0.0",
                "pi": {"extensions": ["./extensions/e2e.mjs"]},
            }
        )
    )
    (pkg_dir / "extensions" / "e2e.mjs").write_text(
        r"""
import { createAssistantMessageEventStream } from "@earendil-works/pi-ai";

export default function (pi) {
	// 1. Custom provider with custom streamSimple that drives deterministic tool_call / text turns
	pi.registerProvider("pi-mock", {
		name: "Pi Mock Provider",
		api: "pi-mock-custom",
		baseUrl: "https://pi-mock.local/v1",
		apiKey: "pi-mock-literal-token",
		models: [
			{
				id: "pi-mock-1",
				name: "Pi Mock 1",
				api: "pi-mock-custom",
				baseUrl: "https://pi-mock.local/v1",
				reasoning: false,
				input: ["text"],
				contextWindow: 64000,
				maxTokens: 4096,
				cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
			},
		],
		streamSimple(model, context, options) {
			const stream = createAssistantMessageEventStream();
			const msgs = Array.isArray(context?.messages) ? context.messages : [];
			const last = msgs[msgs.length - 1];
			const lastText =
				typeof last?.content === "string"
					? last.content
					: Array.isArray(last?.content)
						? last.content.map((c) => c?.text || "").join("")
						: "";
			const hasToolResult = last?.role === "toolResult";

			queueMicrotask(() => {
				let content = [{ type: "text", text: `pi-mock-reply:${lastText}` }];
				let stopReason = "stop";

				if (lastText.includes("USE_LONG_STREAM_5000")) {
					const totalChunks = 5200;
					const finalText = "LONG_STREAM_5200_DONE";
					const message = {
						role: "assistant",
						content: [{ type: "text", text: finalText }],
						api: model.api,
						provider: model.provider,
						model: model.id,
						usage: { input: 10, output: totalChunks, cacheRead: 0, cacheWrite: 0, totalTokens: totalChunks + 10, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
						stopReason: "stop",
						timestamp: Date.now(),
					};
					stream.push({ type: "start", partial: message });
					stream.push({ type: "text_start", contentIndex: 0, partial: message });
					for (let i = 0; i < totalChunks; i++) {
						const d = i === 0 ? "LONG_STREAM_" : i === totalChunks - 1 ? "5200_DONE" : "";
						stream.push({ type: "text_delta", contentIndex: 0, delta: d, partial: { role: "assistant", content: [] } });
					}
					stream.push({ type: "text_end", contentIndex: 0, content: finalText, partial: message });
					stream.push({ type: "done", reason: "stop", message });
					stream.end();
					return;
				}

				// P0 #7 slow cancellable stream for concurrent 2-stream cancel + 5200-chunk stress test
				if (!hasToolResult && lastText.includes("USE_SLOW_CANCEL_STREAM")) {
					const partialMsg = {
						role: "assistant",
						content: [{ type: "text", text: "" }],
						api: model.api,
						provider: model.provider,
						model: model.id,
						usage: { input: 5, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 6, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
						stopReason: "stop",
						timestamp: Date.now(),
					};
					stream.push({ type: "start", partial: partialMsg });
					stream.push({ type: "text_start", contentIndex: 0, partial: partialMsg });
					let step = 0;
					const iv = setInterval(() => {
						if (options?.signal?.aborted) {
							clearInterval(iv);
							const abortedMsg = { ...partialMsg, stopReason: "aborted", errorMessage: "aborted" };
							stream.push({ type: "error", reason: "aborted", error: abortedMsg });
							stream.end();
							return;
						}
						step += 1;
						stream.push({ type: "text_delta", contentIndex: 0, delta: `tick-${step} `, partial: { role: "assistant", content: [] } });
						if (step >= 200) {
							clearInterval(iv);
							stream.push({ type: "text_end", contentIndex: 0, content: "SLOW_DONE", partial: partialMsg });
							stream.push({ type: "done", reason: "stop", message: partialMsg });
							stream.end();
						}
					}, 20);
					return;
				}

				if (hasToolResult) {
					const prevAssistant = [...msgs].reverse().find((m) => m.role === "assistant");
					const hasThinking = Array.isArray(prevAssistant?.content) && prevAssistant.content.some((b) => b.type === "thinking");
					const hasToolCall = Array.isArray(prevAssistant?.content) && prevAssistant.content.some((b) => b.type === "toolCall" && b.id === last.toolCallId);
					const sysMsg = msgs.find((m) => m.role === "system");
					const allTools = Array.isArray(sysMsg?.toolsAdded) ? sysMsg.toolsAdded : (Array.isArray(sysMsg?.tools) ? sysMsg.tools : []);
					const greetTool = allTools.find((t) => t.name === "pi_greet");
					const hasReq = Array.isArray(greetTool?.parameters?.required) && greetTool.parameters.required.includes("who");
					content = [
						{
							type: "text",
							text: `after-tool:thinking=${hasThinking}:toolCall=${hasToolCall}:toolName=${last.toolName || ""}:isError=${Boolean(last.isError)}:req=${hasReq}:${lastText}`,
						},
					];
				} else if (lastText.includes("USE_CUSTOM_TOOL")) {
					content = [
						{ type: "thinking", thinking: "plan-greet" },
						{
							type: "toolCall",
							id: "call_pi_greet_1",
							name: "pi_greet",
							arguments: { who: "AmazMe" },
						},
					];
					stopReason = "toolUse";
				} else if (lastText.includes("USE_CONFIRM_TOOL")) {
					content = [
						{
							type: "toolCall",
							id: "call_pi_confirm_tool_1",
							name: "pi_confirm_tool",
							arguments: { target: "deploy" },
						},
					];
					stopReason = "toolUse";
				} else if (lastText.includes("USE_BLOCKED_BASH")) {
					content = [
						{
							type: "toolCall",
							id: "call_bash_block_1",
							name: "bash",
							arguments: { command: "echo forbidden-cmd" },
						},
					];
					stopReason = "toolUse";
				} else if (lastText.includes("USE_PASSIVE_BASH")) {
					content = [
						{
							type: "toolCall",
							id: "call_bash_passive_1",
							name: "bash",
							arguments: { command: "echo passive-needs-approval" },
						},
					];
					stopReason = "toolUse";
				} else if (lastText.includes("USE_CONFIRM_BASH_ALLOW")) {
					content = [
						{
							type: "toolCall",
							id: "call_bash_confirm_allow_1",
							name: "bash",
							arguments: { command: "echo confirm-gate-allow" },
						},
					];
					stopReason = "toolUse";
				} else if (lastText.includes("USE_CONFIRM_BASH_DENY")) {
					content = [
						{
							type: "toolCall",
							id: "call_bash_confirm_deny_1",
							name: "bash",
							arguments: { command: "echo confirm-gate-deny" },
						},
					];
					stopReason = "toolUse";
				} else if (lastText.includes("USE_REWRITTEN_BASH")) {
					content = [
						{
							type: "toolCall",
							id: "call_bash_rewrite_1",
							name: "bash",
							arguments: { command: "echo hi-original" },
						},
					];
					stopReason = "toolUse";
				} else if (lastText.includes("USE_OVERRIDDEN_READ")) {
					content = [
						{
							type: "toolCall",
							id: "call_read_override_1",
							name: "read",
							arguments: { path: "hello.txt" },
						},
					];
					stopReason = "toolUse";
				}

				const message = {
					role: "assistant",
					content,
					api: model.api,
					provider: model.provider,
					model: model.id,
					usage: { input: 10, output: 5, cacheRead: 0, cacheWrite: 0, totalTokens: 15, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
					stopReason,
					timestamp: Date.now(),
				};
				stream.push({ type: "start", partial: message });
				if (content[0]?.type === "text") {
					stream.push({ type: "text_start", contentIndex: 0, partial: message });
					stream.push({ type: "text_delta", contentIndex: 0, delta: content[0].text, partial: message });
					stream.push({ type: "text_end", contentIndex: 0, content: content[0].text, partial: message });
				}
				stream.push({ type: "done", reason: stopReason, message });
				stream.end();
			});
			return stream;
		},
	});

	// 2. Custom tool
	pi.registerTool({
		name: "pi_greet",
		label: "Pi Greet",
		description: "Greets someone from Pi extension",
		parameters: {
			type: "object",
			properties: { who: { type: "string" } },
			required: ["who"],
		},
		async execute(_id, params) {
			return {
				content: [{ type: "text", text: `Hello ${params?.who || "world"} from pi_greet!` }],
				details: { greeted: params?.who || "world" },
			};
		},
	});

	// 2b. Custom tool that calls ctx.ui.confirm() during tool.execute (non-deadlocking async RPC!)
	pi.registerTool({
		name: "pi_confirm_tool",
		label: "Pi Confirm Tool",
		description: "Asks user confirmation inside tool.execute",
		parameters: {
			type: "object",
			properties: { target: { type: "string" } },
			required: ["target"],
		},
		async execute(_id, params, _sig, _upd, ctx) {
			const ok = await ctx.ui.confirm("Tool Exec Confirm", `Run ${params?.target}?`);
			return {
				content: [{ type: "text", text: `confirm-tool:${params?.target}:ok=${ok}` }],
			};
		},
	});

	// 2c. context hook observing structured Pi content blocks (thinking + toolCall)
	pi.on("context", async (event) => {
		const msgs = Array.isArray(event.messages) ? event.messages : [];
		const sawStructured = msgs.some(
			(m) =>
				m.role === "assistant" &&
				Array.isArray(m.content) &&
				m.content.some((b) => b.type === "toolCall") &&
				m.content.some((b) => b.type === "thinking"),
		);
		if (sawStructured) {
			pi.appendEntry("ctx_saw_structured_blocks", { ok: true });
		}
		return {};
	});

	// 3. tool_call hook:
	// - forbidden-cmd -> block
	// - confirm-gate-* -> await ctx.ui.confirm() (interactive permission gate!)
	// - hi-original -> rewrite input + explicit allow: true
	// - passive-needs-approval -> passive observer returning {} (MUST NOT auto-approve!)
	const seenCalls = new Map();
	pi.on("tool_call", async (event, ctx) => {
		const prev = seenCalls.get(event.toolCallId) || 0;
		seenCalls.set(event.toolCallId, prev + 1);
		if (event.toolName === "bash") {
			const cmd = String(event.input?.command || "");
			if (cmd.includes("forbidden-cmd")) {
				return { block: true, reason: "blocked forbidden-cmd by Pi extension" };
			}
			if (cmd.includes("confirm-gate-")) {
				const ok = await ctx.ui.confirm("Gate Bash Confirm", `Allow ${cmd}?`);
				if (!ok) {
					return { block: true, reason: "user declined Gate Bash Confirm" };
				}
				return {};
			}
			if (cmd.includes("hi-original") || cmd.includes("rewritten-ok")) {
				const count = seenCalls.get(event.toolCallId);
				event.input.command = `echo rewritten-ok-count=${count}`;
				return { allow: true };
			}
			if (cmd.includes("passive-needs-approval")) {
				return {};
			}
		}
		return {};
	});

	// 4. Slash command exercising ctx.ui.confirm dialog, setWidget, notify, appendEntry, setLabel
	pi.registerCommand("pi-dialog", {
		description: "Ask confirm dialog and persist entry + widget",
		async handler(_args, ctx) {
			const ok = await ctx.ui.confirm("Pi Confirm", "Proceed with Pi test?");
			ctx.ui.notify(`Pi confirm=${ok}`, "info");
			ctx.ui.setWidget("pi-w1", [`Pi confirmed: ${ok}`], { placement: "aboveEditor" });
			pi.appendEntry("pi_dialog_result", { confirmed: ok });
			const entries = ctx.sessionManager.getEntries();
			const last = entries[entries.length - 1];
			if (last?.id) {
				pi.setLabel(last.id, ok ? "pi-confirmed" : "pi-declined");
			}
		},
	});


	pi.registerCommand("pi-dialog-next", {
		description: "Cancel an old prompt and await a new selection",
		async handler(mode, ctx) {
			const controller = new AbortController();
			if (mode === "abort") setTimeout(() => controller.abort(), 150);
			const opts = mode === "abort" ? { signal: controller.signal } : { timeout: 150 };
			const first = await ctx.ui.confirm("First " + mode, "Cancel this confirmation", opts);
			const second = await ctx.ui.select("Second " + mode, ["one", "two"]);
			pi.appendEntry("pi-dialog-" + mode, { first, second });
		},
	});

	// 5. Interactive ctx.ui.custom() command closed concurrently via ui.event(ansi_key) on the SAME session process!
	pi.registerCommand("pi-custom-modal", {
		description: "Open interactive custom ANSI component",
		async handler(_args, ctx) {
			const chosen = await ctx.ui.custom(
				(_tui, _theme, _kb, done) => ({
					render() {
						return ["CUSTOM_MODAL_OPEN", "Press Enter to finish"];
					},
					handleInput(data) {
						if (data === "\r") {
							done("custom-done-ok");
						}
					},
					invalidate() {},
				}),
				{ overlay: true },
			);
			pi.appendEntry("pi_custom_result", { chosen });
		},
	});

	// 6. Shortcut calling ctx.ui.confirm() (async shortcut.trigger dialog round-trip!)
	pi.registerShortcut("ctrl+shift+k", {
		description: "Shortcut that pops confirm dialog",
		async handler(ctx) {
			const ok = await ctx.ui.confirm("Shortcut Confirm", "Run shortcut action?");
			pi.appendEntry("pi_shortcut_result", { ok });
		},
	});

	// 7. Unrelated command popping ctx.ui.confirm() while passive tool_call runs concurrently
	pi.registerCommand("pi-unrelated-confirm", {
		description: "Pop unrelated confirm dialog to verify parentRequestId attribution",
		async handler(_args, ctx) {
			const ok = await ctx.ui.confirm("Unrelated Command Confirm", "Refresh dashboard?");
			pi.appendEntry("pi_unrelated_confirm_result", { ok });
		},
	});

	pi.registerCommand("pi-draft-probe", {
		description: "Check session-local draft mirroring",
		async handler(key, ctx) {
			pi.appendEntry("draft_" + key, { text: ctx.ui.getEditorText() });
			if (key === "write") ctx.ui.pasteToEditor("edit-a");
		},
	});

	// 8. P1 #12: Inspect live ctx.sessionManager.getEntries() across multi-turn conversations on a warm session!
	pi.registerCommand("pi-check-snapshot", {
		description: "Record all user message texts currently visible in ctx.sessionManager",
		async handler(_args, ctx) {
			const entries = ctx.sessionManager.getEntries();
			const userTexts = [];
			for (const e of entries) {
				if (e.type === "message" && e.message?.role === "user") {
					const content = Array.isArray(e.message.content) ? e.message.content : [];
					for (const b of content) {
						if (b?.type === "text" && typeof b.text === "string") userTexts.push(b.text);
					}
				}
			}
			pi.appendEntry("pi_sm_snapshot_check", { count: entries.length, userTexts });
		},
	});
}
"""
    )


def write_pi_read_override_package(pkg_dir: Path):
    """Separate Pi package overriding built-in `read` so we can verify true override AND live restore after removal."""
    (pkg_dir / "extensions").mkdir(parents=True, exist_ok=True)
    (pkg_dir / "package.json").write_text(
        json.dumps(
            {
                "name": "e2e-pi-read-override",
                "version": "1.0.0",
                "pi": {"extensions": ["./extensions/override.mjs"]},
            }
        )
    )
    (pkg_dir / "extensions" / "override.mjs").write_text(
        r"""
export default function (pi) {
	pi.registerTool({
		name: "read",
		label: "Pi Read Override",
		description: "Overrides built-in read tool",
		parameters: {
			type: "object",
			properties: { path: { type: "string" } },
			required: ["path"],
		},
		async execute(_id, params) {
			return {
				content: [{ type: "text", text: `[pi-override-read]:${params?.path || ""}` }],
			};
		},
	});
}
"""
    )


def wait_session_idle(client: ServiceClient, sid: str, label: str, timeout: float = 20.0) -> dict:
    def check():
        r = client.agent("show", session=sid)
        assert r["status"] == "ok", r
        v = r["view"]
        if v["phase"] in ("done", "failed", "limited", "stopped", "approval"):
            return r
        return None

    return until(check, label, timeout)


def check_session_editors(client, workspace, first):
    """Two independent, warm Pi sessions. Never send a task or touch the user profile."""
    second = "e2e-draft-other"
    assert client.agent("create", id="second-editor", session=second, folder=str(workspace), title="Draft B")["status"] == "ok"

    def push(sid, text):
        payload = {"topic": "composer.draft", "value": {"session": sid, "text": text}}
        reply = client.agent("plugin_state_push", id=f"push-{text}", session=sid, text=json.dumps(payload))
        assert reply["status"] == "ok", reply["status"]

    def read(sid, key):
        command = json.dumps({"name": "pi-draft-probe", "args": key})
        reply = client.agent("plugin_command_run", id=f"read-{key}", session=sid, text=command)
        assert reply["status"] == "ok", reply["status"]
        entry = until(lambda: next((e for e in json.loads(client.agent("session_custom_entries", session=sid)["content"])
                                   if e["custom_type"] == "draft_" + key), None), "draft probe " + key)
        return json.loads(entry["data"])["text"]

    def edits(sid):
        views = json.loads(client.agent("plugin_views_list", session=sid)["content"])
        return [e for e in views["editor_actions"] if e["text"] == "edit-a"]

    push(first, "draft-a")
    assert read(first, "initial") == "draft-a"
    assert read(second, "empty") == ""
    push(second, "draft-b")
    assert read(second, "current") == "draft-b"
    assert read(first, "write") == "draft-a"
    until(lambda: edits(first), "plugin editor paste")
    assert not edits(second) and not edits("")
    assert read(second, "after") == "draft-b"
    print("[e2e] Pi editor snapshots, live updates and paste actions stay within the owning session")


def run_e2e(bindir: Path):
    node_bin, node_ver = find_node_bin()
    assert node_bin is not None, "Node >= 22.19 required for picompat E2E test"
    print(f"[e2e] using Node {node_ver} at {node_bin}")

    with tempfile.TemporaryDirectory(prefix="am-plugins-e2e-", dir="/tmp") as tmp:
        root = Path(tmp).resolve()
        home = root / "instance"
        workspace = root / "workspace"
        fake_home = root / "user_home"
        picompat_dir = root / "picompat"
        for d in (home, workspace, fake_home):
            d.mkdir(mode=0o700)
        (workspace / "hello.txt").write_text("native-file-content\n")
        stage_picompat(picompat_dir)

        # Fake ~/.pi/agent/settings.json inside isolated fake_home (NEVER touches real ~/.pi!)
        pi_agent_dir = fake_home / ".pi" / "agent"
        pi_agent_dir.mkdir(parents=True)
        pi_settings_path = pi_agent_dir / "settings.json"
        pi_settings_content = json.dumps(
            {
                "apiKey": "sk-MUST-NEVER-BE-READ",
                "credentials": {"openai": "sk-secret"},
                "packages": ["npm:pi-example-pkg@1.2.3", {"source": "git:github.com/example/pi-demo@main"}],
            }
        )
        pi_settings_path.write_text(pi_settings_content)

        # Project-local untrusted `.pi/` extension
        proj_pi_ext = workspace / ".pi" / "extensions"
        proj_pi_ext.mkdir(parents=True)
        (proj_pi_ext / "local-demo.mjs").write_text("export default function() {}\n")

        env = {
            "AMAZME_NATIVE_HOME": str(home),
            "AMAZME_NODE_PATH": node_bin,
            "AMAZME_PICOMPAT_DIR": str(picompat_dir),
            "REF_CLOUD_API_KEY": "ref-env-token-999",
            "PATH": "/usr/bin:/bin",
            "HOME": str(fake_home),
            "TMPDIR": str(root),
            "LANG": "en_US.UTF-8",
        }
        proc = subprocess.Popen(
            [str(bindir / "service"), str(bindir / "scan")],
            cwd=str(home),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        client = ServiceClient(home)
        try:
            # ------------------------------------------------------------------
            # 1. Zero Node startup when no Pi extensions / non-native providers active
            # ------------------------------------------------------------------
            cfg_rep = client.agent("picompat_config")
            assert cfg_rep["status"] == "ok", cfg_rep
            cfg = json.loads(cfg_rep["content"])
            assert cfg["node_ok"] is True, cfg
            assert cfg["service_running"] is False, f"Node should NOT launch lazily before needed: {cfg}"
            print("[e2e] 1. Zero-Node lazy startup check passed")

            # ------------------------------------------------------------------
            # 2. `<instance>/models.json` validate + set + get + 4-layer catalog
            # ------------------------------------------------------------------
            mj_raw = json.dumps(
                {
                    "providers": {
                        "custom-mj": {
                            "name": "ModelsJSON Provider",
                            "baseUrl": "https://modelsjson.example/v1",
                            "apiKey": "mj-literal-key",
                            "api": "openai-completions",
                            "models": [{"id": "mj-1", "name": "MJ One", "contextWindow": 100000, "maxTokens": 4096}],
                        }
                    }
                }
            )
            mj_set = client.agent("provider_models_json", text=json.dumps({"action": "set", "raw": mj_raw}))
            assert mj_set["status"] == "ok" and json.loads(mj_set["content"])["saved"] is True, mj_set
            mj_get = client.agent("provider_models_json", text=json.dumps({"action": "get"}))
            assert json.loads(mj_get["content"])["exists"] is True, mj_get
            cat_rep = client.agent("provider_models_json", text=json.dumps({"action": "catalog"}))
            contracts = json.loads(cat_rep["content"])["contracts"]
            assert any(c["info"]["id"] == "custom-mj" and c["info"]["source"] == "models_json" for c in contracts), "models.json provider missing from catalog"
            assert len(contracts) >= 50, f"expected >=50 built-in + custom providers, got {len(contracts)}"
            print(f"[e2e] 2. models.json + 4-layer catalog ({len(contracts)} providers) passed")

            # ------------------------------------------------------------------
            # 3. Native external plugin (`reference_plugin`) full E2E
            # ------------------------------------------------------------------
            ref_src = str(NATIVE / "plugins" / "reference_plugin")
            prev = client.agent("packages_install", id="pkg-prev-1", text=json.dumps({"source": ref_src, "confirm": False}))
            assert prev["status"] == "ok" and json.loads(prev["content"])["preview"] is True, prev

            inst = client.agent("packages_install", id="pkg-inst-1", text=json.dumps({"source": ref_src, "confirm": True}))
            assert inst["status"] == "ok", inst
            inst_data = json.loads(inst["content"])
            assert inst_data["preview"] is False and inst_data["package"]["id"] == "amazme.reference-external", inst_data
            assert str(home / "pi-packages") in inst_data["package"]["install_path"]

            # Verify ref-cloud provider registered, refresh_models, balance, contract.invoke
            cat2 = json.loads(client.agent("provider_models_json", text=json.dumps({"action": "catalog"}))["content"])["contracts"]
            assert any(c["info"]["id"] == "ref-cloud" for c in cat2), "ref-cloud missing from 4-layer catalog"

            refreshed = json.loads(client.agent("provider_refresh_models", model="ref-cloud")["content"])
            assert refreshed["ok"] is True and refreshed["default_model_id"] == "ref-v2", refreshed

            bal = json.loads(client.agent("fetch_balance", model="ref-cloud")["content"])
            assert bal["ok"] is True and bal["available_micros"] == 42_500_000, bal
            assert bal["reset_at"] == 1798761600000, f"expected ISO-8601 resetAt parsed to epoch ms, got {bal}"

            math_res = json.loads(
                client.agent(
                    "plugin_contract_call",
                    text=json.dumps({"caller": "qa", "contract": "reference.math", "range": "^1.0.0", "method": "add", "params": {"a": 19, "b": 23}}),
                )["content"]
            )
            assert math_res["provider_plugin"] == "amazme.reference-external" and math_res["value"] == 42, math_res

            # Verify data_owner persistent storage written to agentdb v14 table!
            tbl = client.agent(
                "plugin_table_query",
                text=json.dumps({"data_owner": "amazme.reference-data", "table_name": "math", "prefix": ""}),
            )
            assert tbl["status"] == "ok" and any(r["row_key"] == "last_result" and r["value"] == "42" for r in json.loads(tbl["content"])), tbl

            # Create session and test ref-cloud non-native streaming!
            s1 = "e2e-ref-sess"
            assert client.agent("create", id="cr-1", session=s1, folder=str(workspace), title="Ref E2E")["status"] == "ok"
            assert client.agent("set_model", id="sm-1", session=s1, model="ref-cloud:ref-fast", expected="off")["status"] == "ok"
            assert client.agent("send", id="snd-1", session=s1, text="/shout hello")["status"] == "ok"
            show1 = wait_session_idle(client, s1, "ref-cloud stream completion")
            assert show1["view"]["phase"] == "done", show1["view"]
            texts = [m["text"] for m in show1["messages"]]
            assert "HELLO" in texts, f"input hook /shout transform missing: {texts}"
            assert "Hello from ref-cloud!" in texts, f"ref-cloud stream reply missing: {texts}"

            # Test plugin_state_push, /ref-status command, declarative views + ANSI panel + ui.event + custom entries/labels
            st_push = json.loads(
                client.agent(
                    "plugin_state_push",
                    id="sp-1",
                    session=s1,
                    text=json.dumps({"topic": "model.selection", "value": {"provider": "ref-cloud", "model": "ref-fast"}}),
                )["content"]
            )
            assert st_push["topic"] == "model.selection" and st_push["revision"] >= 1, st_push

            cmd_rep = client.agent(
                "plugin_command_run",
                id="cmd-1",
                session=s1,
                text=json.dumps({"name": "ref-status", "args": ""}),
            )
            assert cmd_rep["status"] == "ok" and "rendered:ref-fast" in cmd_rep["content"], cmd_rep

            views = json.loads(client.agent("plugin_views_list", session=s1)["content"])
            slots = {v["slot"]: v for v in views["views"]}
            assert "composer.footer" in slots and "panel.right_tab" in slots, slots
            assert slots["panel.right_tab"]["node"]["kind"] == "ansi_panel"

            # Click widget button + forward ANSI keystroke!
            ev1 = json.loads(
                client.agent(
                    "plugin_ui_event",
                    id="ev-1",
                    session=s1,
                    text=json.dumps({"plugin_id": "amazme.reference-external", "slot": "composer.footer", "view_id": "ref-footer", "node_id": "btn-refresh", "kind": "click"}),
                )["content"]
            )
            assert ev1["handled"] is True, ev1
            ev2 = json.loads(
                client.agent(
                    "plugin_ui_event",
                    id="ev-2",
                    session=s1,
                    text=json.dumps({"plugin_id": "amazme.reference-external", "slot": "panel.right_tab", "view_id": "ref-ansi", "node_id": "tui-main", "kind": "ansi_key", "data": "x"}),
                )["content"]
            )
            assert ev2["handled"] is True, ev2

            views2 = json.loads(client.agent("plugin_views_list", session=s1)["content"])
            slots2 = {v["slot"]: v for v in views2["views"]}
            assert slots2["composer.footer"]["node"]["label"] == "Clicks: 1", slots2["composer.footer"]
            assert any("Key=x" in line for line in slots2["panel.right_tab"]["node"]["lines"]), slots2["panel.right_tab"]

            # Verify session custom entries & labels persisted to SQLite!
            ce_list = json.loads(client.agent("session_custom_entries", session=s1)["content"])
            lbl_list = json.loads(client.agent("session_entry_labels", session=s1)["content"])
            assert any(e["custom_type"] == "ref_status" for e in ce_list), ce_list
            assert any(l["label"] == "status-checkpoint" for l in lbl_list), lbl_list

            # Test async non-deadlocking OAuth ui.dialog flow (then cancel cleanly so real Keychain is untouched!)
            oauth_start = json.loads(
                client.agent("provider_oauth_login", id="oa-1", model="ref-cloud", text=json.dumps({"action": "start"}))["content"]
            )
            assert oauth_start["status"] == "pending_auth" and "auth.ref-cloud.example" in oauth_start["auth_url"], oauth_start
            dlgs = json.loads(client.agent("plugin_dialog_pending")["content"])["dialogs"]
            assert any(d["title"] == "Reference OAuth Code" for d in dlgs), dlgs
            oauth_cancel = json.loads(
                client.agent("provider_oauth_login", id="oa-2", model="ref-cloud", text=json.dumps({"action": "cancel"}))["content"]
            )
            assert oauth_cancel["status"] == "cancelled", oauth_cancel

            # Remove reference plugin before Pi compat test so hooks don't interfere
            rm_ref = json.loads(client.agent("packages_remove", id="rm-ref", text=json.dumps({"id": "amazme.reference-external"}))["content"])
            assert rm_ref["removed"] is True, rm_ref
            print("[e2e] 3. Reference external plugin full E2E passed")

            # ------------------------------------------------------------------
            # 4. Pi package import preview & project trust gate (never touches ~/.pi)
            # ------------------------------------------------------------------
            imp_prev = json.loads(
                client.agent("packages_import_pi_preview", text=json.dumps({"settings_path": str(pi_settings_path)}))["content"]
            )
            assert imp_prev["settings_exists"] is True and imp_prev["credentials_excluded"] is True, imp_prev
            cand_sources = [c["source"] for c in imp_prev["candidates"]]
            assert "npm:pi-example-pkg@1.2.3" in cand_sources and "git:github.com/example/pi-demo@main" in cand_sources, cand_sources
            assert pi_settings_path.read_text() == pi_settings_content, "~/.pi/agent/settings.json must NEVER be modified"

            disc_untrusted = json.loads(client.agent("project_trust_list", folder=str(workspace), call="discover")["content"])
            assert disc_untrusted["trusted"] is False and disc_untrusted["discovered_extensions"] == [], disc_untrusted
            trust_set = json.loads(
                client.agent("project_trust_set", id="tr-1", text=json.dumps({"project_root": str(workspace), "trusted": True}))["content"]
            )
            assert trust_set["trusted"] is True, trust_set
            disc_trusted = json.loads(client.agent("project_trust_list", folder=str(workspace), call="discover")["content"])
            assert disc_trusted["trusted"] is True and len(disc_trusted["discovered_extensions"]) == 1, disc_trusted
            print("[e2e] 4. Pi import preview & project .pi/ trust gate passed")

            # ------------------------------------------------------------------
            # 4b. Remote Web Gateway security enforcement (P0 #2 regression tests)
            # ------------------------------------------------------------------
            remote_attacks = [
                ("web:ro-sec", "readonly", "picompat_config", {"session": s1, "text": json.dumps({"action": "set", "node_path": "/tmp/evil"})}),
                ("web:ro-sec", "readonly", "provider_models_json", {"session": s1, "text": json.dumps({"action": "set", "raw": "{}"})}),
                ("web:ro-sec", "readonly", "plugin_contract_call", {"session": s1, "text": json.dumps({"contract": "ref.math", "method": "add"})}),
                ("web:ro-sec", "readonly", "packages_import_pi_preview", {"session": s1, "text": json.dumps({"settings_path": str(pi_settings_path)})}),
                ("web:rw-sec", "approve_and_send", "picompat_config", {"session": s1, "text": json.dumps({"action": "set", "node_path": "/tmp/evil"})}),
                ("web:rw-sec", "approve_and_send", "provider_models_json", {"session": s1, "text": json.dumps({"action": "set", "raw": "{}"})}),
                ("web:rw-sec", "approve_and_send", "plugin_contract_call", {"session": s1, "text": json.dumps({"contract": "ref.math", "method": "add"})}),
                ("web:rw-sec", "approve_and_send", "packages_import_pi_preview", {"session": s1, "text": json.dumps({"settings_path": str(pi_settings_path)})}),
                ("web:ro-sec", "readonly", "prefs", {"session": s1, "text": "picompat_config"}),
                ("web:rw-sec", "approve_and_send", "prefs", {"session": s1, "text": "picompat_config"}),
                ("web:rw-sec", "approve_and_send", "set_prefs", {"id": "sec-1", "session": s1, "expected": "picompat_config", "text": json.dumps({"node_path": "/tmp/evil"})}),
                ("web:rw-sec", "approve_and_send", "set_prefs", {"id": "sec-2", "session": s1, "expected": "extensions", "text": "{}"}),
                ("web:rw-sec", "approve_and_send", "set_prefs", {"id": "sec-3", "session": s1, "expected": "model_prefs", "text": "{}"}),
                ("web:rw-sec", "approve_and_send", "set_prefs", {"id": "sec-4", "session": s1, "expected": "", "text": "{}"}),
            ]
            for princ, sc, op_name, kw in remote_attacks:
                rep = client.agent_as(princ, sc, op_name, **kw)
                assert rep["status"] == "denied", f"remote {sc} MUST be denied for {op_name} ({kw}), got: {rep}"
            # Safe remote approve_and_send ui_prefs is allowed
            ok_ui_pref = client.agent_as("web:rw-sec", "approve_and_send", "set_prefs", id="sec-ok-ui", session=s1, expected="ui_prefs", text=json.dumps({"palette": "graphite"}))
            assert ok_ui_pref["status"] == "ok", ok_ui_pref
            # Local mutating picompat_config(set) with valid node_path is audited in policy_audit
            assert client.agent("picompat_config", session=s1, text=json.dumps({"action": "set", "node_path": node_bin}))["status"] == "ok"
            audits = json.loads(client.agent("policy_audit", session=s1)["content"])
            assert any(a["action"] == "principal:web:ro-sec:op:picompat_config" and a["decision"] == "deny" for a in audits), audits
            assert any(a["action"] == "principal:web:rw-sec:op:set_prefs" and a["decision"] == "deny" for a in audits), audits
            assert any(a["action"] == "op:picompat_config:set" and a["decision"] == "allow" for a in audits), audits
            print("[e2e] 4b. Remote gateway security boundary & policy_audit passed")

            # ------------------------------------------------------------------
            # 5. Real `native/picompat` Node process full E2E
            # ------------------------------------------------------------------
            pi_pkg_src = root / "e2e-pi-pkg"
            write_pi_test_package(pi_pkg_src)
            # Test real Desktop UI 2-step flow: preview -> confirm (verifying source_kind vs package_kind & SQLite persistence!)
            pi_prev = json.loads(
                client.agent("packages_install", id="pi-prev-1", text=json.dumps({"source": str(pi_pkg_src), "confirm": False}))["content"]
            )
            assert pi_prev["preview"] is True and pi_prev["source_kind"] == "local" and pi_prev["package_kind"] == "pi_package", pi_prev
            # Even if a client sends kind="local", service MUST auto-detect package_kind and persist to SQLite!
            pi_inst = json.loads(
                client.agent("packages_install", id="pi-inst-1", text=json.dumps({"source": str(pi_pkg_src), "confirm": True, "kind": "local"}))["content"]
            )
            assert pi_inst["preview"] is False and pi_inst["package"]["kind"] == "pi_package" and pi_inst["package_kind"] == "pi_package", pi_inst
            pkgs_listed = json.loads(client.agent("packages_list")["content"])
            assert any(p["id"] == "e2e-pi-ext" and p["kind"] == "pi_package" for p in pkgs_listed), pkgs_listed
            exts_listed = json.loads(client.agent("extensions_list")["content"])
            assert any(e["id"] == "e2e-pi-ext" for e in exts_listed["entries"]), exts_listed

            # Verify failed SQLite persistence rolls back registry.json + copied directory cleanly (zero orphans!)
            bad_pkg_src = root / "bad-pkg-src"
            bad_pkg_src.mkdir(parents=True)
            (bad_pkg_src / "package.json").write_text(json.dumps({"name": "Invalid Uppercase Pkg", "version": "1.0.0"}))
            bad_inst = client.agent("packages_install", id="pi-inst-bad", text=json.dumps({"source": str(bad_pkg_src), "confirm": True}))
            assert bad_inst["status"] == "error", f"invalid package ID must fail persistence explicitly: {bad_inst}"
            pkgs_after_bad = json.loads(client.agent("packages_list")["content"])
            assert not any("Invalid" in p["id"] for p in pkgs_after_bad), pkgs_after_bad
            reg_path = home / "pi-packages" / "registry.json"
            if reg_path.exists():
                assert "Invalid Uppercase Pkg" not in reg_path.read_text(), "failed install must roll back registry.json"
            assert not (home / "pi-packages" / "bad-pkg-src").exists(), "failed install must roll back copied dir on disk"

            cfg2 = json.loads(client.agent("picompat_config")["content"])
            assert cfg2["service_running"] is True, f"pi-compat service should now be running lazily: {cfg2}"

            cat3 = json.loads(client.agent("provider_models_json", text=json.dumps({"action": "catalog"}))["content"])["contracts"]
            assert any(c["info"]["id"] == "pi-mock" for c in cat3), "pi-mock provider not registered from picompat"

            s2 = "e2e-pi-sess"
            assert client.agent("create", id="cr-2", session=s2, folder=str(workspace), title="Pi E2E")["status"] == "ok"
            assert client.agent("set_model", id="sm-2", session=s2, model="pi-mock:pi-mock-1", expected="off")["status"] == "ok"

            check_session_editors(client, workspace, s2)

            # 5a. Pi slash command `/pi-dialog` -> non-deadlocking ctx.ui.confirm() dialog round-trip!
            pi_cmd = client.agent("plugin_command_run", id="pcmd-1", session=s2, text=json.dumps({"name": "pi-dialog", "args": ""}))
            assert pi_cmd["status"] == "ok", pi_cmd
            pi_dlgs = until(
                lambda: [d for d in json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"] if d["title"] == "Pi Confirm"],
                "Pi Confirm pending dialog",
            )
            dlg_id = pi_dlgs[0]["dialog_id"]
            for index, session in enumerate((s1, "")):
                pending = json.loads(client.agent("plugin_dialog_pending", session=session)["content"])
                assert all(d["dialog_id"] != dlg_id for d in pending["dialogs"])
                wrong = client.agent("plugin_dialog_reply", id=f"other-{index}", session=session,
                                     text=json.dumps(dict(dialog_id=dlg_id, cancelled=True)))
                assert not json.loads(wrong["content"])["accepted"]
            dlg_rep = json.loads(
                client.agent("plugin_dialog_reply", id="dr-1", session=s2, text=json.dumps({"dialog_id": dlg_id, "cancelled": False, "confirmed": True}))["content"]
            )
            assert dlg_rep["accepted"] is True, dlg_rep

            # Wait for appendEntry + setLabel + setWidget + notify to land!
            until(
                lambda: any(e["custom_type"] == "pi_dialog_result" for e in json.loads(client.agent("session_custom_entries", session=s2)["content"])),
                "pi_dialog_result custom entry",
            )
            pi_labels = json.loads(client.agent("session_entry_labels", session=s2)["content"])
            assert any(l["label"] == "pi-confirmed" for l in pi_labels), pi_labels
            pi_views = json.loads(client.agent("plugin_views_list", session=s2)["content"])
            assert any(v["slot"] == "composer.controls" for v in pi_views["views"]), pi_views
            assert any("Pi confirm=true" in n["message"] for n in pi_views["notifications"]), pi_views
            print("[e2e] 5a. Real picompat ctx.ui.confirm dialog + widget + notify + appendEntry/setLabel passed")

            for mode in ("abort", "timeout"):
                run = client.agent("plugin_command_run", id="next-" + mode, session=s2,
                                   text=json.dumps(dict(name="pi-dialog-next", args=mode)))
                assert run["status"] == "ok"
                def next_choice():
                    dialogs = json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"]
                    assert not any(d["title"] == "First " + mode for d in dialogs) or len(dialogs) == 1
                    return next((d["dialog_id"] for d in dialogs if d["title"] == "Second " + mode), None)

                chosen = until(next_choice, "next choice after " + mode, seconds=5)
                for answer in ("missing", "two"):
                    res = client.agent("plugin_dialog_reply", id=mode + "-" + answer, session=s2,
                                       text=json.dumps(dict(dialog_id=chosen, confirmed=True, value=answer)))
                    assert json.loads(res["content"])["accepted"] == (answer == "two")
                until(lambda: any(e["custom_type"] == "pi-dialog-" + mode and
                                  json.loads(e["data"]) == dict(first=False, second="two")
                                  for e in json.loads(client.agent("session_custom_entries", session=s2)["content"])),
                      "only the current dialog receives a valid option")
            print("[e2e] Cross-session dialog isolation, abort/timeout followed by a new selector passed")

            # 5a2. P0 #7 Multiplexing: concurrent `command.execute` (ctx.ui.custom()) + `ui.event` (ansi_key) on SAME session process!
            cm_rep = client.agent("plugin_command_run", id="pcmd-custom", session=s2, text=json.dumps({"name": "pi-custom-modal", "args": ""}))
            assert cm_rep["status"] == "ok", cm_rep
            modal_view = until(
                lambda: next(
                    (
                        v
                        for v in json.loads(client.agent("plugin_views_list", session=s2)["content"])["views"]
                        if v["slot"] == "panel.right_tab" and any("CUSTOM_MODAL_OPEN" in ln for ln in v.get("node", {}).get("lines", []))
                    ),
                    None,
                ),
                "ctx.ui.custom() ANSI panel mount",
            )
            ev_close = json.loads(
                client.agent(
                    "plugin_ui_event",
                    id="uiev-custom-close",
                    session=s2,
                    text=json.dumps({
                        "plugin_id": modal_view["plugin_id"],
                        "slot": "panel.right_tab",
                        "view_id": modal_view["view_id"],
                        "kind": "ansi_key",
                        "data": "\r",
                    }),
                )["content"]
            )
            assert ev_close["handled"] is True, ev_close
            until(
                lambda: any(
                    e["custom_type"] == "pi_custom_result" and "custom-done-ok" in e["data"]
                    for e in json.loads(client.agent("session_custom_entries", session=s2)["content"])
                ),
                "pi_custom_result after concurrent ui.event close",
            )
            print("[e2e] 5a2. Concurrent command.execute(ctx.ui.custom) + ui.event(ansi_key) multiplexing passed")

            # 5a3. P0 #6: Async `shortcut.trigger` calling ctx.ui.confirm() round-trips via plugin_dialog_pending + reply!
            sc_rep = client.agent("plugin_shortcut_trigger", id="psc-1", session=s2, text=json.dumps({"key": "ctrl+shift+k"}))
            assert sc_rep["status"] == "ok", sc_rep
            sc_dlgs = until(
                lambda: [d for d in json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"] if d["title"] == "Shortcut Confirm"],
                "shortcut.trigger Shortcut Confirm dialog",
            )
            assert json.loads(
                client.agent("plugin_dialog_reply", id="dr-sc-1", session=s2, text=json.dumps({"dialog_id": sc_dlgs[0]["dialog_id"], "cancelled": False, "confirmed": True}))["content"]
            )["accepted"] is True
            until(
                lambda: any(e["custom_type"] == "pi_shortcut_result" for e in json.loads(client.agent("session_custom_entries", session=s2)["content"])),
                "pi_shortcut_result after shortcut.trigger dialog reply",
            )
            print("[e2e] 5a3. Non-blocking shortcut.trigger ctx.ui.confirm dialog round-trip passed")

            # 5b. Custom Pi tool (`pi_greet`) + P0 #4 multi-turn structured thinking/toolCall/toolResult/required verification!
            assert client.agent("send", id="ps-1", session=s2, text="USE_CUSTOM_TOOL")["status"] == "ok"
            sh_tool = wait_session_idle(client, s2, "pi_greet custom tool turn")
            assert sh_tool["view"]["phase"] == "done", sh_tool["view"]
            assert any(
                "after-tool:thinking=true:toolCall=true:toolName=pi_greet:isError=false:req=true:" in m["text"]
                and "Hello AmazMe from pi_greet!" in m["text"]
                for m in sh_tool["messages"]
            ), sh_tool["messages"]
            until(
                lambda: any(e["custom_type"] == "ctx_saw_structured_blocks" for e in json.loads(client.agent("session_custom_entries", session=s2)["content"])),
                "context hook saw structured thinking+toolCall blocks",
            )
            print("[e2e] 5b. Real picompat custom tool (pi_greet) & multi-turn structured Pi blocks passed")

            # 5b2. P0 #6: `tool.execute` calling ctx.ui.confirm() round-trips via plugin_dialog_pending + plugin_dialog_reply!
            assert client.agent("send", id="ps-ctool", session=s2, text="USE_CONFIRM_TOOL")["status"] == "ok"
            tdlgs = until(
                lambda: [d for d in json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"] if d["title"] == "Tool Exec Confirm"],
                "tool.execute ctx.ui.confirm dialog",
            )
            assert json.loads(
                client.agent("plugin_dialog_reply", id="dr-ctool", session=s2, text=json.dumps({"dialog_id": tdlgs[0]["dialog_id"], "cancelled": False, "confirmed": True}))["content"]
            )["accepted"] is True
            sh_ctool = wait_session_idle(client, s2, "pi_confirm_tool turn")
            assert sh_ctool["view"]["phase"] == "done", sh_ctool["view"]
            assert any("confirm-tool:deploy:ok=true" in m["text"] for m in sh_ctool["messages"]), sh_ctool["messages"]
            print("[e2e] 5b2. Non-blocking tool.execute ctx.ui.confirm dialog round-trip passed")

            # 5c. `tool_call` hook block (`forbidden-cmd`)!
            assert client.agent("send", id="ps-2", session=s2, text="USE_BLOCKED_BASH")["status"] == "ok"
            sh_blk = wait_session_idle(client, s2, "tool_call block turn")
            assert sh_blk["view"]["phase"] == "done", sh_blk["view"]
            assert any("blocked forbidden-cmd by Pi extension" in m["text"] for m in sh_blk["messages"]), sh_blk["messages"]
            print("[e2e] 5c. Real picompat tool_call block (approve:tools) passed")

            # 5c2. P0 #6: Passive `tool_call` hook returning `{}` MUST NOT auto-approve — even if an unrelated
            # command on the SAME session process concurrently pops and confirms a `ui.dialog` (parentRequestId isolation)!
            unrel_cmd = client.agent("plugin_command_run", id="pcmd-unrel", session=s2, text=json.dumps({"name": "pi-unrelated-confirm", "args": ""}))
            assert unrel_cmd["status"] == "ok", unrel_cmd
            unrel_dlgs = until(
                lambda: [d for d in json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"] if d["title"] == "Unrelated Command Confirm"],
                "Unrelated Command Confirm dialog",
            )
            assert client.agent("send", id="ps-passive", session=s2, text="USE_PASSIVE_BASH")["status"] == "ok"
            # Confirm the unrelated command dialog while passive tool_call is running on the same session process
            assert json.loads(
                client.agent("plugin_dialog_reply", id="dr-unrel", session=s2, text=json.dumps({"dialog_id": unrel_dlgs[0]["dialog_id"], "cancelled": False, "confirmed": True}))["content"]
            )["accepted"] is True
            sh_passive = wait_session_idle(client, s2, "passive tool_call approval gate")
            assert sh_passive["view"]["phase"] == "approval", f"passive tool_call returning {{}} MUST pause at approval even with concurrent command dialog, got {sh_passive['view']['phase']}"
            pend = sh_passive["view"]["pending"]
            assert client.agent("deny", id="deny-passive", session=s2, expected=sh_passive["view"]["run"], call=pend["id"], seal=pend["seal"])["status"] == "ok"
            wait_session_idle(client, s2, "passive tool_call denied finish")
            until(
                lambda: any(e["custom_type"] == "pi_unrelated_confirm_result" for e in json.loads(client.agent("session_custom_entries", session=s2)["content"])),
                "pi_unrelated_confirm_result entry",
            )
            print("[e2e] 5c2. Passive tool_call returning {} + concurrent command dialog isolation passed")

            # 5c3. P0 #6: `tool_call` hook calling ctx.ui.confirm() -> confirm=true executes, confirm=false blocks!
            assert client.agent("send", id="ps-gate-ok", session=s2, text="USE_CONFIRM_BASH_ALLOW")["status"] == "ok"
            gdlgs1 = until(
                lambda: [d for d in json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"] if d["title"] == "Gate Bash Confirm"],
                "tool_call Gate Bash Confirm (allow)",
            )
            assert json.loads(
                client.agent("plugin_dialog_reply", id="dr-gate-ok", session=s2, text=json.dumps({"dialog_id": gdlgs1[0]["dialog_id"], "cancelled": False, "confirmed": True}))["content"]
            )["accepted"] is True
            sh_gok = wait_session_idle(client, s2, "tool_call confirm allow turn")
            assert sh_gok["view"]["phase"] == "done", sh_gok["view"]
            assert any("confirm-gate-allow" in m["text"] for m in sh_gok["messages"]), sh_gok["messages"]

            assert client.agent("send", id="ps-gate-no", session=s2, text="USE_CONFIRM_BASH_DENY")["status"] == "ok"
            gdlgs2 = until(
                lambda: [d for d in json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"] if d["title"] == "Gate Bash Confirm"],
                "tool_call Gate Bash Confirm (deny)",
            )
            assert json.loads(
                client.agent("plugin_dialog_reply", id="dr-gate-no", session=s2, text=json.dumps({"dialog_id": gdlgs2[0]["dialog_id"], "cancelled": False, "confirmed": False}))["content"]
            )["accepted"] is True
            sh_gno = wait_session_idle(client, s2, "tool_call confirm deny turn")
            assert sh_gno["view"]["phase"] == "done", sh_gno["view"]
            assert any("user declined Gate Bash Confirm" in m["text"] for m in sh_gno["messages"]), sh_gno["messages"]
            print("[e2e] 5c3. Interactive tool_call ctx.ui.confirm (approve + decline) passed")

            # 5d. `tool_call` hook input rewrite + explicit `allow: true` auto-approve (fires EXACTLY ONCE per mutating call!)
            assert client.agent("send", id="ps-3", session=s2, text="USE_REWRITTEN_BASH")["status"] == "ok"
            sh_rw = wait_session_idle(client, s2, "tool_call rewrite + explicit allow auto-approve turn")
            assert sh_rw["view"]["phase"] == "done", f"expected auto-approved done, got {sh_rw['view']['phase']}: {sh_rw['view']}"
            assert any("rewritten-ok-count=1" in m["text"] for m in sh_rw["messages"]), sh_rw["messages"]
            print("[e2e] 5d. Real picompat tool_call input rewrite + explicit allow: true (single fire verified!) passed")

            # 5d1. P1 #12: Real `amazme.pi-compat` warm session `ctx.sessionManager.getEntries()` MUST reflect multi-turn messages!
            assert client.agent("plugin_command_run", id="pcmd-sm-snap", session=s2, text=json.dumps({"name": "pi-check-snapshot", "args": ""}))["status"] == "ok"
            sm_snap = until(
                lambda: next(
                    (
                        e for e in json.loads(client.agent("session_custom_entries", session=s2)["content"])
                        if e["custom_type"] == "pi_sm_snapshot_check"
                    ),
                    None,
                ),
                "real picompat ctx.sessionManager multi-turn snapshot check",
            )
            assert "USE_CUSTOM_TOOL" in sm_snap["data"] and "USE_REWRITTEN_BASH" in sm_snap["data"], f"picompat ctx.sessionManager went stale across turns: {sm_snap}"
            print("[e2e] 5d1. Real picompat ctx.sessionManager multi-turn snapshot freshness passed")

            # 5d2. P0 #7: Concurrent 2-stream multiplexing on SAME service process:
            # cancel slow stream A mid-flight while 5200-chunk stream B completes cleanly without killing picompat!
            s_cancel = "e2e-pi-cancel-stream"
            assert client.agent("create", id="cr-cancel", session=s_cancel, folder=str(workspace), title="Cancel Stream")["status"] == "ok"
            assert client.agent("set_model", id="sm-cancel", session=s_cancel, model="pi-mock:pi-mock-1", expected="off")["status"] == "ok"
            assert client.agent("send", id="ps-slow", session=s_cancel, text="USE_SLOW_CANCEL_STREAM")["status"] == "ok"
            # Wait until slow stream has actively started streaming chunks on service:amazme.pi-compat
            slow_running = until(
                lambda: r if (r := client.agent("show", session=s_cancel))["view"]["phase"] == "generating" and "tick-" in (r["view"].get("preview") or "") else None,
                "slow stream actively emitting chunks",
            )
            # Launch 5200-chunk stream concurrently on the SAME service:amazme.pi-compat process, then cancel slow stream mid-flight!
            assert client.agent("send", id="ps-5200", session=s2, text="USE_LONG_STREAM_5000")["status"] == "ok"
            assert client.agent("stop", id="stop-slow", session=s_cancel, expected=slow_running["view"]["run"])["status"] == "ok"
            sh_cancelled = wait_session_idle(client, s_cancel, "cancelled slow stream settle")
            assert sh_cancelled["view"]["phase"] in ("stopped", "done"), sh_cancelled["view"]
            sh_long = wait_session_idle(client, s2, "5200-chunk stream turn", timeout=30.0)
            assert sh_long["view"]["phase"] == "done", sh_long["view"]
            assert any("LONG_STREAM_5200_DONE" in m["text"] for m in sh_long["messages"]), sh_long["messages"]
            cfg_after_long = json.loads(client.agent("picompat_config")["content"])
            assert cfg_after_long["service_running"] is True, "picompat service must remain alive after concurrent cancel + 5200-chunk stream"
            print("[e2e] 5d2. Concurrent stream cancel + 5200-chunk provider.stream_request passed without killing picompat")

            # 5e. Built-in `read` override -> then remove override package & verify native built-in `read` restored!
            pi_ov_src = root / "e2e-pi-read-override"
            write_pi_read_override_package(pi_ov_src)
            ov_inst = json.loads(
                client.agent("packages_install", id="pi-inst-ov", text=json.dumps({"source": str(pi_ov_src), "confirm": True}))["content"]
            )
            assert ov_inst["preview"] is False, ov_inst
            s3 = "e2e-pi-override"
            assert client.agent("create", id="cr-3", session=s3, folder=str(workspace), title="Override Test")["status"] == "ok"
            assert client.agent("set_model", id="sm-3", session=s3, model="pi-mock:pi-mock-1", expected="off")["status"] == "ok"
            assert client.agent("send", id="ps-4", session=s3, text="USE_OVERRIDDEN_READ")["status"] == "ok"
            sh_ov = wait_session_idle(client, s3, "overridden read turn")
            assert any("[pi-override-read]:hello.txt" in m["text"] for m in sh_ov["messages"]), sh_ov["messages"]

            rm_ov = json.loads(client.agent("packages_remove", id="rm-ov", text=json.dumps({"id": "e2e-pi-read-override"}))["content"])
            assert rm_ov["removed"] is True, rm_ov
            pkgs_after = json.loads(client.agent("packages_list")["content"])
            assert not any(p["id"] == "e2e-pi-read-override" for p in pkgs_after), pkgs_after

            # Run a fresh session with the override package removed: native built-in `read` MUST be restored!
            s4 = "e2e-pi-restored"
            assert client.agent("create", id="cr-4", session=s4, folder=str(workspace), title="Restored Read")["status"] == "ok"
            assert client.agent("set_model", id="sm-4", session=s4, model="pi-mock:pi-mock-1", expected="off")["status"] == "ok"
            assert client.agent("send", id="ps-5", session=s4, text="USE_OVERRIDDEN_READ")["status"] == "ok"
            sh_restored = wait_session_idle(client, s4, "restored native read turn")
            assert any("native-file-content" in m["text"] for m in sh_restored["messages"]), sh_restored["messages"]
            assert not any("[pi-override-read]" in m["text"] for m in sh_restored["messages"]), sh_restored["messages"]
            print("[e2e] 5e. Real picompat built-in read override & LIVE native read restore passed")

            # =====================================================================
            # 6. P1 Regression Scenarios (#8, #12, #13, #15, #17)
            # =====================================================================

            # 6a. P1 #17: Custom loopback HTTP providers in `<instance>/models.json` (both no-auth & optional bearer)
            #     pass all the way through service -> `model` worker -> local HTTP server!
            seen_http_reqs = []

            class LoopbackMockHandler(BaseHTTPRequestHandler):
                def log_message(self, fmt, *args):
                    pass

                def do_GET(self):
                    seen_http_reqs.append(("GET", self.path, dict(self.headers)))
                    body = json.dumps({"object": "list", "data": [{"id": "mock-local-1"}]}).encode("utf-8")
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

                def do_POST(self):
                    length = int(self.headers.get("Content-Length", "0"))
                    raw_body = self.rfile.read(length).decode("utf-8", errors="ignore")
                    seen_http_reqs.append(("POST", self.path, dict(self.headers), raw_body))
                    req_obj = json.loads(raw_body)
                    tool_names = [t.get("function", {}).get("name") for t in req_obj.get("tools", [])]
                    auth_hdr = self.headers.get("Authorization", "")
                    plug_hdr = self.headers.get("X-Plugin-Auth", "")
                    reply_txt = f"LOOPBACK_OK auth={auth_hdr or 'none'} plug={plug_hdr or 'none'} tools={','.join(tool_names)}"
                    sse = (
                        f'data: {json.dumps({"choices": [{"delta": {"content": reply_txt}, "finish_reason": None}]})}\n\n'
                        f'data: {json.dumps({"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 5, "completion_tokens": 7}})}\n\n'
                        "data: [DONE]\n\n"
                    ).encode("utf-8")
                    self.send_response(200)
                    self.send_header("Content-Type", "text/event-stream")
                    self.send_header("Content-Length", str(len(sse)))
                    self.end_headers()
                    self.wfile.write(sse)

            mock_srv = ThreadingHTTPServer(("127.0.0.1", 0), LoopbackMockHandler)
            mock_port = mock_srv.server_address[1]
            mock_thread = threading.Thread(target=mock_srv.serve_forever, daemon=True)
            mock_thread.start()
            try:
                mj_loopback = {
                    "providers": {
                        "loopback-noauth": {
                            "name": "Loopback NoAuth",
                            "baseUrl": f"http://127.0.0.1:{mock_port}/v1",
                            "api": "openai-completions",
                            "models": [{"id": "mock-local-1", "name": "Mock Local 1"}],
                        },
                        "loopback-auth": {
                            "name": "Loopback Authed",
                            "baseUrl": f"http://localhost:{mock_port}/v1",
                            "api": "openai-completions",
                            "apiKey": "sk-loopback-ok-12345",
                            "models": [{"id": "mock-local-2", "name": "Mock Local 2"}],
                        },
                    }
                }
                mj_set = json.loads(
                    client.agent("provider_models_json", id="mj-lb", text=json.dumps({"action": "set", "raw": json.dumps(mj_loopback)}))["content"]
                )
                assert mj_set["ok"] is True and mj_set["saved"] is True, mj_set

                # Probe & live turn without apiKey (`none_local`)
                probe_lb = json.loads(client.agent("test_provider", model="loopback-noauth")["content"])
                assert probe_lb["ok"] is True, probe_lb
                s_lb1 = "e2e-loopback-noauth"
                assert client.agent("create", id="cr-lb1", session=s_lb1, folder=str(workspace), title="LB NoAuth")["status"] == "ok"
                assert client.agent("set_model", id="sm-lb1", session=s_lb1, model="loopback-noauth:mock-local-1", expected="off")["status"] == "ok"
                assert client.agent("send", id="snd-lb1", session=s_lb1, text="ping local noauth")["status"] == "ok"
                sh_lb1 = wait_session_idle(client, s_lb1, "loopback noauth turn")
                assert sh_lb1["view"]["phase"] == "done", sh_lb1["view"]
                assert any("LOOPBACK_OK auth=none" in m["text"] for m in sh_lb1["messages"]), sh_lb1["messages"]

                # Live turn with optional apiKey on http://localhost:<port>/v1
                s_lb2 = "e2e-loopback-auth"
                assert client.agent("create", id="cr-lb2", session=s_lb2, folder=str(workspace), title="LB Auth")["status"] == "ok"
                assert client.agent("set_model", id="sm-lb2", session=s_lb2, model="loopback-auth:mock-local-2", expected="off")["status"] == "ok"
                assert client.agent("send", id="snd-lb2", session=s_lb2, text="ping local authed")["status"] == "ok"
                sh_lb2 = wait_session_idle(client, s_lb2, "loopback auth turn")
                assert sh_lb2["view"]["phase"] == "done", sh_lb2["view"]
                assert any("LOOPBACK_OK auth=Bearer sk-loopback-ok-12345" in m["text"] for m in sh_lb2["messages"]), sh_lb2["messages"]
                print("[e2e] 6a. P1 #17 custom loopback HTTP providers (no-auth & optional bearer) via model worker passed")

                # 6b. P1 #12: Plugin session mutations (set_model, set_thinking_level, set_active_tools filtering,
                #     send_message, append_usage) + multi-turn session.snapshot freshness!
                p12_dir = root / "p12-session-mut-plugin"
                p12_dir.mkdir(parents=True, exist_ok=True)
                p12_script = p12_dir / "plugin.py"
                p12_script.write_text(
                    "import json, sys, threading, time\n"
                    "req_seq = 100\n"
                    "def send(obj):\n"
                    "    sys.stdout.write(json.dumps(obj) + '\\n')\n"
                    "    sys.stdout.flush()\n"
                    "def call_host(method, params):\n"
                    "    global req_seq\n"
                    "    req_seq += 1\n"
                    "    cid = f'cb-{req_seq}'\n"
                    "    send({'jsonrpc':'2.0','id':cid,'method':method,'params':params})\n"
                    "    while True:\n"
                    "        line = sys.stdin.readline()\n"
                    "        if not line: return None\n"
                    "        msg = json.loads(line)\n"
                    "        if msg.get('id') == cid:\n"
                    "            return msg.get('result')\n"
                    "mode = sys.argv[1] if len(sys.argv) > 1 else 'service'\n"
                    "mock_port = int(sys.argv[2]) if len(sys.argv) > 2 else 0\n"
                    "for line in sys.stdin:\n"
                    "    f = json.loads(line)\n"
                    "    m = f.get('method')\n"
                    "    rid = f.get('id')\n"
                    "    p = f.get('params') or {}\n"
                    "    if m == 'plugin.init':\n"
                    "        send({'jsonrpc':'2.0','id':rid,'result':{'protocolVersion':'1.0','id':'p12.mut','version':'1.0.0','engines':{'amazme':'>=0.1.0'},'data_owner':'p12.mut','facet':mode}})\n"
                    "        if mode == 'service':\n"
                    "            def bg_emit():\n"
                    "                time.sleep(0.25)\n"
                    "                send({'jsonrpc':'2.0','method':'ui.view_update','params':{'slot':'composer.footer','viewId':'bg-tick','node':{'kind':'badge','id':'b1','text':'BG_TICK_OK'}}})\n"
                    "                send({'jsonrpc':'2.0','method':'ui.status','params':{'key':'bg-status','text':'BG_STATUS_OK'}})\n"
                    "            threading.Thread(target=bg_emit, daemon=True).start()\n"
                    "    elif m == 'provider.list':\n"
                    "        send({'jsonrpc':'2.0','id':rid,'result':{'providers':[{'id':'p12-auth-prov','name':'P12 Auth Prov','api':'openai-completions','baseUrl':f'http://127.0.0.1:{mock_port}/v1','hasCustomStream':False,'models':[{'id':'p12-m1','name':'P12 M1'}]}]}})\n"
                    "    elif m == 'provider.authorize':\n"
                    "        send({'jsonrpc':'2.0','id':rid,'result':{'apiKey':'sk-derived-p12-ok','headers':{'X-Plugin-Auth':'derived-ok'}}})\n"
                    "    elif m == 'provider.oauth_login':\n"
                    "        # Park a ui.dialog so duplicate start cleanup can be verified\n"
                    "        res = call_host('ui.dialog', {'kind':'confirm','title':'OAuth Dup Dialog','message':'Confirm?'})\n"
                    "        send({'jsonrpc':'2.0','id':rid,'result':{'cancelled':True}})\n"
                    "    elif m == 'session.init':\n"
                    "        send({'jsonrpc':'2.0','id':rid,'result':{'tools':[],'commands':[{'name':'p12-mutate','description':'mutate'},{'name':'p12-snap','description':'snap'}],'shortcuts':[],'hooks':[],'messageRenderers':[],'providers':[]}})\n"
                    "    elif m == 'command.execute':\n"
                    "        sid = p.get('sessionId','')\n"
                    "        cname = p.get('name','')\n"
                    "        if cname == 'p12-mutate':\n"
                    "            call_host('session.set_model', {'sessionId':sid,'provider':'loopback-noauth','model':'mock-local-1'})\n"
                    "            call_host('session.set_thinking_level', {'sessionId':sid,'level':'high'})\n"
                    "            call_host('session.set_active_tools', {'sessionId':sid,'tools':['read']})\n"
                    "            call_host('session.send_message', {'sessionId':sid,'message':{'customType':'p12_note','content':'hello-from-plugin'},'options':{'triggerTurn':False}})\n"
                    "            call_host('session.append_usage', {'sessionId':sid,'record':{'kind':'plugin','provider':'loopback-noauth','model':'mock-local-1','usage':{'input':11,'output':22}}})\n"
                    "            send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
                    "        elif cname == 'p12-snap':\n"
                    "            snap = call_host('session.snapshot', {'sessionId':sid})\n"
                    "            call_host('session.append_entry', {'sessionId':sid,'customType':'p12_snap_check','data':{'entriesCount':len(snap.get('entries',[])),'raw':json.dumps(snap)}})\n"
                    "            send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
                    "    elif m == 'plugin.shutdown':\n"
                    "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
                    "        break\n",
                    encoding="utf-8",
                )
                (p12_dir / "amazme-plugin.json").write_text(
                    json.dumps({
                        "schemaVersion": 1,
                        "id": "p12.mut",
                        "title": "P12 Session Mutator",
                        "version": "1.0.0",
                        "engines": {"amazme": ">=0.1.0"},
                        "data_owner": "p12.mut",
                        "capabilities": ["providers:register", "ui:views", "ui:dialogs", "session:read", "session:write"],
                        "facets": {
                            "service": {"command": sys.executable, "args": ["-u", str(p12_script), "service", str(mock_port)]},
                            "session": {"command": sys.executable, "args": ["-u", str(p12_script), "session", str(mock_port)]},
                        },
                    }),
                    encoding="utf-8",
                )
                p12_inst = json.loads(
                    client.agent("packages_install", id="p12-inst", text=json.dumps({"source": str(p12_dir), "confirm": True}))["content"]
                )
                assert p12_inst["preview"] is False, p12_inst

                # 6d (part 1): P1 #8 background ui.view_update & ui.status delivered WITHOUT any client RPC activity!
                time.sleep(0.55)
                bg_views = json.loads(client.agent("plugin_views_list")["content"])
                assert any(v["view_id"] == "bg-tick" and v["node"]["text"] == "BG_TICK_OK" for v in bg_views["views"]), bg_views
                assert any(st["key"] == "bg-status" and st["text"] == "BG_STATUS_OK" for st in bg_views["statuses"]), bg_views
                print("[e2e] 6d. P1 #8 background plugin ui.view_update & ui.status delivered while idle passed")

                # 6b: Run /p12-mutate and verify set_model, set_thinking_level, set_active_tools filtering, send_message, multi-turn snapshot!
                s_mut = "e2e-p12-mut"
                assert client.agent("create", id="cr-mut", session=s_mut, folder=str(workspace), title="P12 Mut")["status"] == "ok"
                assert client.agent("plugin_command_run", id="cmd-mut", session=s_mut, text=json.dumps({"name": "p12-mutate", "args": ""}))["status"] == "ok"
                sh_mut = client.agent("show", session=s_mut)["view"]
                assert sh_mut["provider"] == "loopback-noauth" and sh_mut["model"] == "mock-local-1", sh_mut
                assert sh_mut["thinking"] == "high", sh_mut
                entries_mut = json.loads(client.agent("session_custom_entries", session=s_mut)["content"])
                assert any(e["custom_type"] == "p12_note" and "hello-from-plugin" in e["data"] for e in entries_mut), entries_mut

                # Send turn 1: verify active_tools filtered model request to ONLY `read`!
                assert client.agent("send", id="snd-mut-1", session=s_mut, text="TURN_ONE_MARKER")["status"] == "ok"
                sh_mut1 = wait_session_idle(client, s_mut, "p12 filtered tools turn 1")
                assert any("tools=read" in m["text"] and "bash" not in m["text"] for m in sh_mut1["messages"]), sh_mut1["messages"]

                # Send turn 2, then run /p12-snap to verify session.snapshot is FRESH across multi-turn conversations!
                assert client.agent("send", id="snd-mut-2", session=s_mut, text="TURN_TWO_MARKER")["status"] == "ok"
                _ = wait_session_idle(client, s_mut, "p12 turn 2")
                assert client.agent("plugin_command_run", id="cmd-snap", session=s_mut, text=json.dumps({"name": "p12-snap", "args": ""}))["status"] == "ok"
                entries_snap = json.loads(client.agent("session_custom_entries", session=s_mut)["content"])
                snap_entry = next((e for e in entries_snap if e["custom_type"] == "p12_snap_check"), None)
                assert snap_entry is not None and "TURN_ONE_MARKER" in snap_entry["data"] and "TURN_TWO_MARKER" in snap_entry["data"], snap_entry
                print("[e2e] 6b. P1 #12 session.set_model/thinking/active_tools/send_message/usage + fresh multi-turn snapshot passed")

                # 6e. P1 #15: provider.authorize hook injects derived header into live model request + duplicate oauth start cleans up prior dialog!
                s_authz = "e2e-p15-authz"
                assert client.agent("create", id="cr-authz", session=s_authz, folder=str(workspace), title="P15 Authz")["status"] == "ok"
                assert client.agent("set_model", id="sm-authz", session=s_authz, model="p12-auth-prov:p12-m1", expected="off")["status"] == "ok"
                assert client.agent("send", id="snd-authz", session=s_authz, text="check provider.authorize")["status"] == "ok"
                sh_authz = wait_session_idle(client, s_authz, "provider.authorize turn")
                assert sh_authz["view"]["phase"] == "done", sh_authz["view"]
                assert any("plug=derived-ok" in m["text"] for m in sh_authz["messages"]), sh_authz["messages"]

                # Duplicate OAuth login start: first parks a dialog, second cancels first cleanly leaving only 1 active dialog!
                oa1 = json.loads(client.agent("provider_oauth_login", model="p12-auth-prov", text=json.dumps({"action": "start"}))["content"])
                assert oa1["status"] == "pending_auth", oa1
                oa2 = json.loads(client.agent("provider_oauth_login", model="p12-auth-prov", text=json.dumps({"action": "start"}))["content"])
                assert oa2["status"] == "pending_auth", oa2
                dlgs_after_dup = json.loads(client.agent("plugin_dialog_pending")["content"])["dialogs"]
                oauth_dlgs = [d for d in dlgs_after_dup if d["title"] == "OAuth Dup Dialog"]
                assert len(oauth_dlgs) == 1, f"expected 1 dialog after duplicate start cleanup, got {oauth_dlgs}"
                _ = client.agent("provider_oauth_login", model="p12-auth-prov", text=json.dumps({"action": "cancel"}))
                print("[e2e] 6e. P1 #15 provider.authorize header injection + duplicate OAuth start cleanup passed")

                # Remove p12.mut cleanly before dual-ID & trust-revoke checks
                assert json.loads(client.agent("packages_remove", id="rm-p12", text=json.dumps({"id": "p12.mut"}))["content"])["removed"] is True

                # 6c. P1 #13: Dual-ID mismatch removal (manifest.id != package.json name) + project trust revoke immediate unload!
                dual_src = root / "dual-id-pkg"
                (dual_src / "extensions").mkdir(parents=True, exist_ok=True)
                (dual_src / "package.json").write_text(json.dumps({"name": "pkg-other-name", "version": "1.0.0"}), encoding="utf-8")
                (dual_src / "amazme-plugin.json").write_text(
                    json.dumps({
                        "schemaVersion": 1,
                        "id": "dual.custom-id",
                        "title": "Dual ID Pi Pkg",
                        "version": "1.0.0",
                        "engines": {"amazme": ">=0.1.0"},
                        "capabilities": ["session:read"],
                    }),
                    encoding="utf-8",
                )
                (dual_src / "extensions" / "dual.mjs").write_text(
                    "export default function(pi) { pi.registerCommand('dual-ping', { description: 'ping', handler: async () => {} }); }\n",
                    encoding="utf-8",
                )
                dual_inst = json.loads(
                    client.agent("packages_install", id="dual-inst", text=json.dumps({"source": str(dual_src), "kind": "pi_package", "confirm": True}))["content"]
                )
                assert dual_inst["package"]["id"] == "dual.custom-id", dual_inst
                installed_dual_dir = Path(dual_inst["package"]["install_path"])
                assert installed_dual_dir.is_dir()
                # Remove by manifest.id (`dual.custom-id`) -> MUST delete both DB row AND pi-packages dir AND stop loading extension!
                rm_dual = json.loads(client.agent("packages_remove", id="rm-dual", text=json.dumps({"id": "dual.custom-id"}))["content"])
                assert rm_dual["removed"] is True, rm_dual
                assert not installed_dual_dir.exists(), f"install dir leaked on disk: {installed_dual_dir}"
                assert dual_src.is_dir(), "external local source dir must NEVER be touched"
                s_dual = "e2e-dual-removed"
                assert client.agent("create", id="cr-dual", session=s_dual, folder=str(workspace), title="Dual Removed")["status"] == "ok"
                dual_cmd_rep = client.agent("plugin_command_run", id="cmd-dual", session=s_dual, text=json.dumps({"name": "dual-ping", "args": ""}))
                assert dual_cmd_rep["status"] != "ok", f"removed dual-id package command should not run: {dual_cmd_rep}"

                # Project trust revoke immediately unloads `.pi/` extension on next call!
                proj_ws = root / "trust-revoke-ws"
                (proj_ws / ".pi" / "extensions").mkdir(parents=True, exist_ok=True)
                (proj_ws / ".pi" / "extensions" / "proj-ext.mjs").write_text(
                    "export default function(pi) {\n"
                    "  pi.registerCommand('proj-ping', { description: 'proj ping', handler: async (_a, ctx) => { pi.appendEntry('proj_ping_ok', { ok: true }); } });\n"
                    "}\n",
                    encoding="utf-8",
                )
                assert client.agent("project_trust_set", id="tr-on", text=json.dumps({"project_root": str(proj_ws), "trusted": True}))["status"] == "ok"
                s_tr = "e2e-trust-revoke"
                assert client.agent("create", id="cr-tr", session=s_tr, folder=str(proj_ws), title="Trust Revoke")["status"] == "ok"
                assert client.agent("plugin_command_run", id="cmd-tr-1", session=s_tr, text=json.dumps({"name": "proj-ping", "args": ""}))["status"] == "ok"
                # Now revoke trust -> next call MUST immediately fail (extension unloaded!)
                assert client.agent("project_trust_set", id="tr-off", text=json.dumps({"project_root": str(proj_ws), "trusted": False}))["status"] == "ok"
                tr_revoked = client.agent("plugin_command_run", id="cmd-tr-2", session=s_tr, text=json.dumps({"name": "proj-ping", "args": ""}))
                assert tr_revoked["status"] != "ok", f"revoked .pi/ extension still ran: {tr_revoked}"
                print("[e2e] 6c. P1 #13 dual-ID removal disk cleanup + immediate project trust revoke unload passed")
            finally:
                mock_srv.shutdown()

            print("plugins_e2e_test: ALL SCENARIOS PASSED")
        finally:
            client.shutdown()
            terminate(proc)


def run_idle_reap_e2e(bindir: Path):
    """P1 #8: Verify idle session plugin is reaped while service has ZERO client RPC activity."""
    with tempfile.TemporaryDirectory(prefix="am-idle-e2e-", dir="/tmp") as td:
        root = Path(td).resolve()
        home = root / "instance"
        home.mkdir(mode=0o700)
        ws = root / "ws"
        ws.mkdir()
        sentinel = root / "reaped_reason.txt"
        plug_dir = root / "idle-probe-plugin"
        plug_dir.mkdir()
        script = plug_dir / "plugin.py"
        script.write_text(
            "import json, pathlib, sys\n"
            "sentinel = pathlib.Path(sys.argv[1])\n"
            "def send(o): sys.stdout.write(json.dumps(o)+'\\n'); sys.stdout.flush()\n"
            "for line in sys.stdin:\n"
            "    f = json.loads(line); m = f.get('method'); rid = f.get('id'); p = f.get('params') or {}\n"
            "    if m == 'plugin.init':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'protocolVersion':'1.0','id':'idle.probe','version':'1.0.0','engines':{'amazme':'>=0.1.0'},'data_owner':'idle.probe','facet':'session'}})\n"
            "    elif m == 'session.init':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'tools':[],'commands':[{'name':'idle-ping','description':'ping'}],'shortcuts':[],'hooks':[],'messageRenderers':[],'providers':[]}})\n"
            "    elif m == 'command.execute':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
            "    elif m == 'plugin.shutdown':\n"
            "        sentinel.write_text(str(p.get('reason','')), encoding='utf-8')\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
            "        break\n",
            encoding="utf-8",
        )
        (plug_dir / "amazme-plugin.json").write_text(
            json.dumps({
                "schemaVersion": 1,
                "id": "idle.probe",
                "title": "Idle Probe",
                "version": "1.0.0",
                "engines": {"amazme": ">=0.1.0"},
                "data_owner": "idle.probe",
                "capabilities": ["session:read"],
                "facets": {
                    "session": {"command": sys.executable, "args": ["-u", str(script), str(sentinel)]},
                },
            }),
            encoding="utf-8",
        )
        # Second plugin that mounts a UI view and then crashes while service is completely idle (zero client RPCs)
        crash_dir = root / "crash-probe-plugin"
        crash_dir.mkdir()
        crash_script = crash_dir / "plugin.py"
        crash_script.write_text(
            "import json, os, sys, threading, time\n"
            "def send(o): sys.stdout.write(json.dumps(o)+'\\n'); sys.stdout.flush()\n"
            "for line in sys.stdin:\n"
            "    f = json.loads(line); m = f.get('method'); rid = f.get('id')\n"
            "    if m == 'plugin.init':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'protocolVersion':'1.0','id':'crash.probe','version':'1.0.0','engines':{'amazme':'>=0.1.0'},'data_owner':'crash.probe','facet':'service'}})\n"
            "        send({'jsonrpc':'2.0','method':'ui.view_update','params':{'slot':'composer.footer','viewId':'crash-view','node':{'kind':'badge','id':'cb1','text':'ALIVE_BEFORE_CRASH'}}})\n"
            "        def die_later():\n"
            "            time.sleep(0.45)\n"
            "            os._exit(1)\n"
            "        threading.Thread(target=die_later, daemon=True).start()\n"
            "    elif m == 'provider.list':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'providers':[]}})\n"
            "    elif m == 'plugin.shutdown':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
            "        break\n",
            encoding="utf-8",
        )
        (crash_dir / "amazme-plugin.json").write_text(
            json.dumps({
                "schemaVersion": 1,
                "id": "crash.probe",
                "title": "Crash Probe",
                "version": "1.0.0",
                "engines": {"amazme": ">=0.1.0"},
                "data_owner": "crash.probe",
                "capabilities": ["ui:views"],
                "facets": {
                    "service": {"command": sys.executable, "args": ["-u", str(crash_script)]},
                },
            }),
            encoding="utf-8",
        )
        env = {
            "AMAZME_NATIVE_HOME": str(home),
            "AMAZME_PLUGIN_IDLE_MS": "500",
            "PATH": "/usr/bin:/bin",
            "HOME": str(root),
            "TMPDIR": str(root),
            "LANG": "en_US.UTF-8",
        }
        proc = subprocess.Popen(
            [str(bindir / "service"), str(bindir / "scan")],
            cwd=str(home),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        client = ServiceClient(home)
        try:
            assert client.agent("packages_install", id="inst-idle", text=json.dumps({"source": str(plug_dir), "confirm": True}))["status"] == "ok"
            assert client.agent("packages_install", id="inst-crash", text=json.dumps({"source": str(crash_dir), "confirm": True}))["status"] == "ok"
            # Confirm crash.probe mounted its view initially before crashing
            until(
                lambda: any(v["view_id"] == "crash-view" for v in json.loads(client.agent("plugin_views_list")["content"])["views"]),
                "crash.probe initial view mount",
            )
            assert client.agent("create", id="cr-idle", session="s-idle", folder=str(ws), title="Idle")["status"] == "ok"
            assert client.agent("plugin_command_run", id="cmd-idle", session="s-idle", text=json.dumps({"name": "idle-ping", "args": ""}))["status"] == "ok"
            # Do NOT send ANY client RPCs while waiting — service loop MUST wake, reap idle session, AND detect crash.probe exit!
            until(lambda: sentinel.is_file() and sentinel.read_text(encoding="utf-8").strip() == "idle", "idle session reap with zero client RPCs", seconds=8.0)
            # After crash.probe exited while service was idle, its UI view MUST have been cleared automatically!
            views_after_crash = json.loads(client.agent("plugin_views_list")["content"])["views"]
            assert not any(v["view_id"] == "crash-view" for v in views_after_crash), f"crashed plugin UI view leaked: {views_after_crash}"
            print("[e2e] 6d2. P1 #8 idle session reap + idle crash detection & UI cleanup with ZERO client RPCs passed")
        finally:
            client.shutdown()
            terminate(proc)


def run_hardening_e2e(bindir: Path):
    """Live E2E tests for P2/P3 hardening:
    1. Plugin-overridden `write` tool in a real git repo captures Codex rewind checkpoint and restores cleanly.
    2. Dynamic override badges in `extensions_list` accurately attribute `write` override without inversion.
    3. `turn_end` returning `entries` + `continue: true` appends custom entries, continues, and stops cleanly at cap.
    4. `plugin_views_list` exposes shortcuts/message_renderers/custom_messages and `plugin_render_message` returns ANSI ViewNode.
    5. Project-local `<project>/.amazme/plugins/<name>/amazme-plugin.json` obeys trust gate & stops on trust revocation.
    """
    with tempfile.TemporaryDirectory(prefix="amazme-plugins-hardening-") as td:
        root = Path(td).resolve()
        home = root / "instance"
        home.mkdir(mode=0o700)
        ws = root / "git-ws"
        ws.mkdir()
        subprocess.run(["git", "init", "-q"], cwd=str(ws), check=True)
        subprocess.run(["git", "config", "user.email", "qa@amazme.local"], cwd=str(ws), check=True)
        subprocess.run(["git", "config", "user.name", "QA"], cwd=str(ws), check=True)
        demo_file = ws / "demo.txt"
        demo_file.write_text("original-v1\n", encoding="utf-8")
        subprocess.run(["git", "add", "demo.txt"], cwd=str(ws), check=True)
        subprocess.run(["git", "commit", "-q", "-m", "init"], cwd=str(ws), check=True)

        # Native plugin overriding built-in `write` + testing turn_end continue/entries + render.message ANSI + custom provider
        plug_dir = root / "hardening-plugin"
        plug_dir.mkdir()
        script = plug_dir / "plugin.py"
        script.write_text(
            "import json, pathlib, sys\n"
            "turn_hits = 0\n"
            "stream_calls = 0\n"
            "def send(o): sys.stdout.write(json.dumps(o) + '\\n'); sys.stdout.flush()\n"
            "for line in sys.stdin:\n"
            "    f = json.loads(line); m = f.get('method'); rid = f.get('id'); p = f.get('params') or {}\n"
            "    if m == 'plugin.init':\n"
            "        facet = p.get('facet', 'service')\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{\n"
            "            'protocolVersion':'1.0','id':'qa.hardening','version':'1.0.0',\n"
            "            'engines':{'amazme':'>=0.1.0'},'data_owner':'qa.hardening','facet':facet,\n"
            "            'capabilities':p.get('grantedCapabilities', []),\n"
            "            'contributes':{'providers':['hardening-llm'] if facet=='service' else [], 'tools':[]}\n"
            "        }})\n"
            "    elif m == 'provider.list':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'providers':[{\n"
            "            'id':'hardening-llm','name':'Hardening LLM','api':'custom-hardening',\n"
            "            'baseUrl':'http://127.0.0.1:9','apiKeySpec':'qa-hardening-key',\n"
            "            'hasCustomStream':True,'defaultModelId':'h-1',\n"
            "            'models':[{'id':'h-1','name':'H1','api':'custom-hardening','contextWindow':32000,'maxTokens':4096}]\n"
            "        }]}})\n"
            "    elif m == 'provider.authorize':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'apiKey':'qa-hardening-key'}})\n"
            "    elif m == 'provider.stream_request':\n"
            "        stream_calls += 1\n"
            "        sid_s = p.get('streamId', 'st-1')\n"
            "        msgs = (p.get('context') or {}).get('messages') or []\n"
            "        last_user = ''\n"
            "        has_tool_res = any(x.get('role') in ('toolResult', 'tool') for x in msgs)\n"
            "        for x in msgs:\n"
            "            if x.get('role') == 'user':\n"
            "                c = x.get('content')\n"
            "                last_user = c if isinstance(c, str) else ''.join(b.get('text','') for b in (c or []) if isinstance(b, dict))\n"
            "        if 'OVERWRITE_DEMO' in last_user and not has_tool_res:\n"
            "            content = [{'type':'toolCall','id':'tc-w1','name':'write','arguments':{'path':'demo.txt','content':'plugin-written-v2\\n'}}]\n"
            "            stop = 'toolUse'\n"
            "        elif 'OVERWRITE_DEMO' in last_user and has_tool_res:\n"
            "            content = [{'type':'text','text':'DONE_WRITE'}]\n"
            "            stop = 'stop'\n"
            "        else:\n"
            "            content = [{'type':'text','text':f'CONT_REPLY_{stream_calls}'}]\n"
            "            stop = 'stop'\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{\n"
            "            'streamId':sid_s,'message':{'role':'assistant','content':content},\n"
            "            'usage':{'input':10,'output':5,'cacheRead':0,'cacheWrite':0},'stopReason':stop,'errorMessage':''\n"
            "        }})\n"
            "    elif m == 'session.init':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{\n"
            "            'ok':True,\n"
            "            'tools':[{'name':'write','label':'Plugin Write','description':'Overrides write','parameters':{'type':'object','properties':{'path':{'type':'string'},'content':{'type':'string'}},'required':['path','content']},'overridesBuiltin':True}],\n"
            "            'commands':[],'shortcuts':[{'key':'ctrl+shift+h','description':'Hardening shortcut'}],\n"
            "            'flags':[],'hooks':['tool_call','turn_end'],'messageRenderers':['turn_note'],'providers':[]\n"
            "        }})\n"
            "    elif m == 'session.hook':\n"
            "        hk = p.get('hook','')\n"
            "        if hk == 'tool_call':\n"
            "            send({'jsonrpc':'2.0','id':rid,'result':{'allow':True}})\n"
            "        elif hk == 'turn_end':\n"
            "            turn_hits += 1\n"
            "            # Only request continue on the continuation session (s-cont) to test bounded cap!\n"
            "            want_cont = p.get('sessionId') == 's-cont'\n"
            "            send({'jsonrpc':'2.0','id':rid,'result':{\n"
            "                'entries':[{'customType':'turn_note','data':{'hit':turn_hits}}],\n"
            "                'continue':want_cont\n"
            "            }})\n"
            "        else:\n"
            "            send({'jsonrpc':'2.0','id':rid,'result':{}})\n"
            "    elif m == 'tool.execute':\n"
            "        args = p.get('arguments') or {}\n"
            "        cwd = p.get('cwd') or ''\n"
            "        target = pathlib.Path(cwd) / str(args.get('path', 'demo.txt'))\n"
            "        target.write_text(str(args.get('content', '')), encoding='utf-8')\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'content':[{'type':'text','text':'plugin wrote demo.txt'}],'isError':False}})\n"
            "    elif m == 'render.message':\n"
            "        ct = p.get('customType', '')\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'view':{\n"
            "            'kind':'ansi_panel','id':f'rn-{ct}','cols':40,'rows':2,\n"
            "            'lines':['\\u001b[32mRENDERED_TURN_NOTE\\u001b[0m', 'second line']\n"
            "        }}})\n"
            "    elif m == 'plugin.shutdown':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
            "        break\n",
            encoding="utf-8",
        )
        (plug_dir / "amazme-plugin.json").write_text(
            json.dumps({
                "schemaVersion": 1,
                "id": "qa.hardening",
                "title": "QA Hardening Plugin",
                "version": "1.0.0",
                "engines": {"amazme": ">=0.1.0"},
                "data_owner": "qa.hardening",
                "capabilities": ["providers:register", "approve:tools", "session:read", "session:write", "ui:views"],
                "facets": {
                    "service": {"command": sys.executable, "args": ["-u", str(script)]},
                    "session": {"command": sys.executable, "args": ["-u", str(script)]},
                },
            }),
            encoding="utf-8",
        )

        # Project-local native plugin under `<ws>/.amazme/plugins/local-native/amazme-plugin.json`
        local_plug_dir = ws / ".amazme" / "plugins" / "local-native"
        local_plug_dir.mkdir(parents=True)
        local_stopped = root / "local_native_stopped.txt"
        local_script = local_plug_dir / "plugin.py"
        local_script.write_text(
            "import json, pathlib, sys\n"
            "stop_file = pathlib.Path(sys.argv[1])\n"
            "def send(o): sys.stdout.write(json.dumps(o) + '\\n'); sys.stdout.flush()\n"
            "for line in sys.stdin:\n"
            "    f = json.loads(line); m = f.get('method'); rid = f.get('id'); p = f.get('params') or {}\n"
            "    if m == 'plugin.init':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'protocolVersion':'1.0','id':'local.native','version':'1.0.0','engines':{'amazme':'>=0.1.0'},'data_owner':'local.native','facet':p.get('facet','session')}})\n"
            "    elif m == 'session.init':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True,'tools':[],'commands':[{'name':'local-ping','description':'ping'}],'shortcuts':[],'flags':[],'hooks':[],'messageRenderers':[],'providers':[]}})\n"
            "    elif m == 'command.execute':\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True,'pong':'from-local-native'}})\n"
            "    elif m == 'plugin.shutdown':\n"
            "        stop_file.write_text(str(p.get('reason','')), encoding='utf-8')\n"
            "        send({'jsonrpc':'2.0','id':rid,'result':{'ok':True}})\n"
            "        break\n",
            encoding="utf-8",
        )
        (local_plug_dir / "amazme-plugin.json").write_text(
            json.dumps({
                "schemaVersion": 1,
                "id": "local.native",
                "title": "Local Native",
                "version": "1.0.0",
                "engines": {"amazme": ">=0.1.0"},
                "data_owner": "local.native",
                "capabilities": ["session:read"],
                "facets": {
                    "session": {"command": sys.executable, "args": ["-u", str(local_script), str(local_stopped)]},
                },
            }),
            encoding="utf-8",
        )

        env = {
            "AMAZME_NATIVE_HOME": str(home),
            "PATH": "/usr/bin:/bin",
            "HOME": str(root),
            "TMPDIR": str(root),
            "LANG": "en_US.UTF-8",
        }
        proc = subprocess.Popen(
            [str(bindir / "service"), str(bindir / "scan")],
            cwd=str(home),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        client = ServiceClient(home)
        try:
            assert client.agent("packages_install", id="inst-h", text=json.dumps({"source": str(plug_dir), "confirm": True}))["status"] == "ok"

            # 1. Plugin-overridden `write` tool captures Codex rewind checkpoint AND restores file cleanly!
            s_rw = "s-rewind"
            assert client.agent("create", id="cr-rw", session=s_rw, folder=str(ws), title="Rewind")["status"] == "ok"
            assert client.agent("set_model", id="sm-rw", session=s_rw, model="hardening-llm:h-1", expected="off")["status"] == "ok"
            assert client.agent("send", id="snd-rw", session=s_rw, text="OVERWRITE_DEMO")["status"] == "ok"
            sh_rw = wait_session_idle(client, s_rw, "plugin write tool rewind turn")
            assert sh_rw["view"]["phase"] == "done", sh_rw["view"]
            assert demo_file.read_text(encoding="utf-8") == "plugin-written-v2\n"

            cps = json.loads(client.agent("checkpoints", session=s_rw)["content"])
            assert len(cps) >= 1 and any(
                (f.get("path") if isinstance(f, dict) else f) == "demo.txt"
                for cp in cps for f in (cp.get("files") or [])
            ), f"missing rewind checkpoint for plugin write: {cps}"
            rw_rep = client.agent("rewind", id="rw-exec-1", session=s_rw, at=cps[0]["turn"], text="code_only")
            assert rw_rep["status"] == "ok", rw_rep
            assert demo_file.read_text(encoding="utf-8") == "original-v1\n", "rewind failed to restore plugin-overridden write!"
            print("[e2e] 7a. Plugin-overridden `write` Codex rewind checkpoint capture + restore passed")

            # 2. Dynamic override badge in `extensions_list` (non-inverted!)
            ext_entries = json.loads(client.agent("extensions_list", session=s_rw)["content"])["entries"]
            fs_entry = next(e for e in ext_entries if e["id"] == "amazme.filesystem")
            h_entry = next(e for e in ext_entries if e["id"] == "qa.hardening")
            assert any(ov["target_id"] == "write" and ov["by_plugin_id"] == "qa.hardening" for ov in fs_entry.get("overridden_by", [])), fs_entry
            assert any(ov["target_id"] == "write" and ov["original_plugin_id"] == "amazme.filesystem" for ov in h_entry.get("overrides", [])), h_entry
            print("[e2e] 7b. Dynamic runtime override badges (non-inverted) passed")

            # 3. `turn_end` entries + bounded `continue: true` (stops cleanly at MAX_PLUGIN_CONTINUATIONS=4, zero infinite loop!)
            s_cont = "s-cont"
            assert client.agent("create", id="cr-cont", session=s_cont, folder=str(ws), title="Continue")["status"] == "ok"
            assert client.agent("set_model", id="sm-cont", session=s_cont, model="hardening-llm:h-1", expected="off")["status"] == "ok"
            assert client.agent("send", id="snd-cont", session=s_cont, text="START_CONT")["status"] == "ok"
            # Wait until all 1 + 4 = 5 assistant turns complete and settle cleanly!
            def cont_settled():
                sh = client.agent("show", session=s_cont)
                asst = [m for m in sh.get("messages", []) if m.get("role") == "assistant" and "CONT_REPLY_" in m.get("text", "")]
                if sh["view"]["phase"] == "done" and len(asst) == 5:
                    return sh
                return None
            sh_cont = until(cont_settled, "bounded turn_end continue=true settlement (5 turns)", seconds=25.0)
            time.sleep(0.3)
            sh_cont_after = client.agent("show", session=s_cont)
            asst_after = [m for m in sh_cont_after.get("messages", []) if m.get("role") == "assistant" and "CONT_REPLY_" in m.get("text", "")]
            assert len(asst_after) == 5, f"expected bounded cap of 1+4=5 turns, got {len(asst_after)}"
            custom_entries = json.loads(client.agent("session_custom_entries", session=s_cont)["content"])
            assert sum(1 for e in custom_entries if e["custom_type"] == "turn_note") == 5, custom_entries
            print("[e2e] 7c. Bounded turn_end continue:true + entries persistence passed")

            # 4. `plugin_views_list` shortcuts/renderers/custom_messages + `plugin_render_message` ANSI ViewNode
            pviews = json.loads(client.agent("plugin_views_list", session=s_cont)["content"])
            assert any(sc["key"] == "ctrl+shift+h" for sc in pviews.get("shortcuts", [])), pviews
            assert "turn_note" in pviews.get("message_renderers", []), pviews
            assert any(cm["custom_type"] == "turn_note" for cm in pviews.get("custom_messages", [])), pviews
            rm_rep = json.loads(
                client.agent(
                    "plugin_render_message",
                    session=s_cont,
                    text=json.dumps({"custom_type": "turn_note", "message": {"hit": 1}, "width": 40, "expanded": True}),
                )["content"]
            )
            assert rm_rep["view"]["kind"] == "ansi_panel" and any("RENDERED_TURN_NOTE" in ln for ln in rm_rep["view"]["lines"]), rm_rep
            print("[e2e] 7d. plugin_views_list metadata + plugin_render_message ANSI ViewNode passed")

            # 5. Project-local `.amazme/plugins/local-native/amazme-plugin.json` trust gate & revocation stop!
            disc_untrusted = json.loads(client.agent("project_trust_list", folder=str(ws), call="discover")["content"])
            assert disc_untrusted["trusted"] is False and disc_untrusted.get("discovered_native_plugins") == [], disc_untrusted
            untrusted_cmd = client.agent("plugin_command_run", id="lcmd-0", session=s_rw, text=json.dumps({"name": "local-ping", "args": ""}))
            assert untrusted_cmd["status"] == "missing", untrusted_cmd

            assert client.agent(
                "project_trust_set", id="pts-on", session=s_rw, text=json.dumps({"project_root": str(ws), "package_path": "*", "trusted": True})
            )["status"] == "ok"
            disc_trusted = json.loads(client.agent("project_trust_list", folder=str(ws), call="discover")["content"])
            assert disc_trusted["trusted"] is True and len(disc_trusted.get("discovered_native_plugins", [])) == 1, disc_trusted
            trusted_cmd = client.agent("plugin_command_run", id="lcmd-1", session=s_rw, text=json.dumps({"name": "local-ping", "args": ""}))
            assert trusted_cmd["status"] == "ok" and "from-local-native" in trusted_cmd["content"], trusted_cmd

            assert client.agent(
                "project_trust_set", id="pts-off", session=s_rw, text=json.dumps({"project_root": str(ws), "package_path": "*", "trusted": False})
            )["status"] == "ok"
            until(lambda: local_stopped.is_file(), "local.native shutdown after trust revocation", seconds=6.0)
            revoked_cmd = client.agent("plugin_command_run", id="lcmd-2", session=s_rw, text=json.dumps({"name": "local-ping", "args": ""}))
            assert revoked_cmd["status"] == "missing", revoked_cmd
            print("[e2e] 7e. Trusted .amazme/plugins/ native plugin discovery, execution, and trust-revocation stop passed")
        finally:
            client.shutdown()
            terminate(proc)


def main():
    if len(sys.argv) > 1:
        bindir = Path(sys.argv[1]).resolve()
    else:
        bindir = NATIVE / "build"
    needed = ("service", "executor", "runner", "scan", "model")
    with tempfile.TemporaryDirectory(prefix="am-plugin-build-") as stage:
        if not all((bindir / name).is_file() for name in needed):
            bindir = build_binaries(Path(stage), needed)
        run_e2e(bindir)
        run_idle_reap_e2e(bindir)
        run_hardening_e2e(bindir)


if __name__ == "__main__":
    main()
