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

import json
import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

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


def ensure_binaries(bindir: Path):
    needed = ("service", "executor", "runner", "scan")
    if all((bindir / b).is_file() for b in needed):
        return bindir
    # Compile needed binaries into a private build dir if native/build is missing.
    blood = os.environ.get("BLOOD")
    if not blood:
        cand = REPO / ".blood/toolchains/0.0.26/blood"
        if cand.is_file():
            blood = str(cand)
        else:
            blood = shutil.which("blood")
    if not blood:
        raise RuntimeError("Set BLOOD=/path/to/blood or pass compiled binary directory")
    bindir.mkdir(parents=True, exist_ok=True)
    for target in needed:
        subprocess.run(
            [blood, "build", f"{target}.main", "--offline", "--frozen", "-o", str(bindir / target)],
            cwd=NATIVE,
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

            # 5a. Pi slash command `/pi-dialog` -> non-deadlocking ctx.ui.confirm() dialog round-trip!
            pi_cmd = client.agent("plugin_command_run", id="pcmd-1", session=s2, text=json.dumps({"name": "pi-dialog", "args": ""}))
            assert pi_cmd["status"] == "ok", pi_cmd
            pi_dlgs = until(
                lambda: [d for d in json.loads(client.agent("plugin_dialog_pending", session=s2)["content"])["dialogs"] if d["title"] == "Pi Confirm"],
                "Pi Confirm pending dialog",
            )
            dlg_id = pi_dlgs[0]["dialog_id"]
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

            print("plugins_e2e_test: ALL SCENARIOS PASSED")
        finally:
            client.shutdown()
            terminate(proc)


def main():
    if len(sys.argv) > 1:
        bindir = Path(sys.argv[1]).resolve()
    else:
        bindir = NATIVE / "build"
    ensure_binaries(bindir)
    run_e2e(bindir)


if __name__ == "__main__":
    main()
