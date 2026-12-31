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

    def raw_call(self, req: dict, timeout: float = 20.0) -> dict:
        ep = self._endpoint()
        envelope = {
            "v": ep["v"],
            "token": ep["token"],
            "request": req,
            "principal": "",
            "scope": "",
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
		streamSimple(model, context) {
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

				if (hasToolResult) {
					content = [{ type: "text", text: `after-tool:${lastText}` }];
				} else if (lastText.includes("USE_CUSTOM_TOOL")) {
					content = [
						{
							type: "toolCall",
							id: "call_pi_greet_1",
							name: "pi_greet",
							arguments: { who: "AmazMe" },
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

	// 3. tool_call hook: block forbidden-cmd, rewrite echo hi-original -> echo rewritten-ok (and verify fires ONCE per call!), auto-approve!
	const seenCalls = new Map();
	pi.on("tool_call", async (event) => {
		const prev = seenCalls.get(event.toolCallId) || 0;
		seenCalls.set(event.toolCallId, prev + 1);
		if (event.toolName === "bash") {
			const cmd = String(event.input?.command || "");
			if (cmd.includes("forbidden-cmd")) {
				return { block: true, reason: "blocked forbidden-cmd by Pi extension" };
			}
			if (cmd.includes("hi-original") || cmd.includes("rewritten-ok")) {
				const count = seenCalls.get(event.toolCallId);
				event.input.command = `echo rewritten-ok-count=${count}`;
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
            # 5. Real `native/picompat` Node process full E2E
            # ------------------------------------------------------------------
            pi_pkg_src = root / "e2e-pi-pkg"
            write_pi_test_package(pi_pkg_src)
            pi_inst = json.loads(
                client.agent("packages_install", id="pi-inst-1", text=json.dumps({"source": str(pi_pkg_src), "confirm": True}))["content"]
            )
            assert pi_inst["preview"] is False and pi_inst["package"]["kind"] == "pi_package", pi_inst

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

            # 5b. Custom Pi tool (`pi_greet`) E2E!
            assert client.agent("send", id="ps-1", session=s2, text="USE_CUSTOM_TOOL")["status"] == "ok"
            sh_tool = wait_session_idle(client, s2, "pi_greet custom tool turn")
            assert sh_tool["view"]["phase"] == "done", sh_tool["view"]
            assert any("Hello AmazMe from pi_greet!" in m["text"] for m in sh_tool["messages"]), sh_tool["messages"]
            print("[e2e] 5b. Real picompat custom tool (pi_greet) E2E passed")

            # 5c. `tool_call` hook block (`forbidden-cmd`)!
            assert client.agent("send", id="ps-2", session=s2, text="USE_BLOCKED_BASH")["status"] == "ok"
            sh_blk = wait_session_idle(client, s2, "tool_call block turn")
            assert sh_blk["view"]["phase"] == "done", sh_blk["view"]
            assert any("blocked forbidden-cmd by Pi extension" in m["text"] for m in sh_blk["messages"]), sh_blk["messages"]
            print("[e2e] 5c. Real picompat tool_call block (approve:tools) passed")

            # 5d. `tool_call` hook input rewrite + auto-approve (fires EXACTLY ONCE per mutating call!)
            assert client.agent("send", id="ps-3", session=s2, text="USE_REWRITTEN_BASH")["status"] == "ok"
            sh_rw = wait_session_idle(client, s2, "tool_call rewrite + auto-approve turn")
            assert sh_rw["view"]["phase"] == "done", f"expected auto-approved done, got {sh_rw['view']['phase']}: {sh_rw['view']}"
            assert any("rewritten-ok-count=1" in m["text"] for m in sh_rw["messages"]), sh_rw["messages"]
            print("[e2e] 5d. Real picompat tool_call input rewrite + auto-approve (single fire verified!) passed")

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
