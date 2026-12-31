#!/usr/bin/env python3
"""AmazMe Reference External Plugin (service + session facets).

Exercises the complete AmazMe Native Plugin Process Wire Protocol (v1.0)
over line-delimited JSON-RPC 2.0 stdio with zero third-party dependencies.
"""

from __future__ import annotations

import argparse
import json
import sys


class ReferencePlugin:
    def __init__(
        self,
        facet: str,
        plugin_id: str,
        data_owner: str,
        engine_req: str,
        import_contracts: list[dict] | None = None,
    ) -> None:
        self.facet = facet
        self.plugin_id = plugin_id
        self.data_owner = data_owner
        self.engine_req = engine_req
        self.import_contracts = import_contracts or []
        self._cb_seq = 0
        self._clicks = 0
        self._last_key = ""
        self._last_state = {}
        self._contract_events: list[dict] = []

    def _send(self, obj: dict) -> None:
        line = json.dumps(obj, separators=(",", ":"), ensure_ascii=False)
        sys.stdout.write(line + "\n")
        sys.stdout.flush()

    def notify(self, method: str, params: dict) -> None:
        self._send({"jsonrpc": "2.0", "method": method, "params": params})

    def reply_ok(self, req_id, result: dict) -> None:
        self._send({"jsonrpc": "2.0", "id": req_id, "result": result})

    def reply_err(self, req_id, code: int, message: str) -> None:
        self._send({"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": message}})

    def call_host(self, method: str, params: dict) -> tuple[bool, dict]:
        self._cb_seq += 1
        cb_id = f"p:{self._cb_seq}"
        self._send({"jsonrpc": "2.0", "id": cb_id, "method": method, "params": params})
        while True:
            raw = sys.stdin.readline()
            if not raw:
                return False, {"code": -32603, "message": "stdin closed while awaiting host callback"}
            frame = json.loads(raw)
            if "method" in frame and "id" not in frame:
                # Host notification while waiting for callback response
                if frame["method"] == "state.changed":
                    p = frame.get("params", {})
                    self._last_state[p.get("topic", "")] = p.get("value")
                elif frame["method"] == "contract.event":
                    self._contract_events.append(frame.get("params", {}))
                continue
            if frame.get("id") == cb_id:
                if "error" in frame:
                    return False, frame["error"]
                return True, frame.get("result", {})

    def handle_init(self, params: dict) -> dict:
        if params.get("pluginId"):
            self.plugin_id = params["pluginId"]
        if params.get("dataOwner"):
            self.data_owner = params["dataOwner"]
        exports = []
        if self.facet == "service":
            exports = [
                {
                    "name": "reference.math",
                    "version": "1.2.0",
                    "methods": ["add", "multiply"],
                    "events": ["computed"],
                }
            ]
        return {
            "protocolVersion": "1.0",
            "id": self.plugin_id,
            "title": "AmazMe Reference External Plugin",
            "version": "1.2.0",
            "engines": {"amazme": self.engine_req},
            "data_owner": self.data_owner,
            "facet": self.facet,
            "capabilities": params.get("grantedCapabilities", []),
            "requires": [],
            "contracts": {"exports": exports, "imports": self.import_contracts},
            "contributes": {
                "providers": ["ref-cloud"] if self.facet == "service" else [],
                "tools": ["ref_echo"] if self.facet == "session" else [],
                "commands": ["ref-status", "ref-probe-denied", "ref-invoke-math"] if self.facet == "session" else [],
                "hooks": ["session_start", "tool_call", "tool_result", "context", "input"] if self.facet == "session" else [],
                "slots": ["composer.footer", "panel.right_tab"],
                "shortcuts": ["ctrl+shift+r"] if self.facet == "session" else [],
                "flags": ["ref-verbose"] if self.facet == "session" else [],
                "messageRenderers": [],
            },
        }

    # --- Service Facet Handlers ---

    def handle_provider_list(self) -> dict:
        return {
            "providers": [
                {
                    "id": "ref-cloud",
                    "name": "Reference Cloud",
                    "api": "ref-custom-stream",
                    "baseUrl": "https://api.ref-cloud.example/v1",
                    "apiKeySpec": "$REF_CLOUD_API_KEY",
                    "authHeader": True,
                    "headers": {"X-Ref-Client": "amazme"},
                    "hasCustomStream": True,
                    "hasRefreshModels": True,
                    "hasOAuth": True,
                    "oauthName": "Reference Cloud SSO",
                    "oauthIsSubscription": False,
                    "hasUsage": True,
                    "defaultModelId": "ref-fast",
                    "overridesBuiltin": False,
                    "models": [
                        {
                            "id": "ref-fast",
                            "name": "Ref Fast",
                            "api": "ref-custom-stream",
                            "baseUrl": "https://api.ref-cloud.example/v1",
                            "reasoning": False,
                            "input": ["text"],
                            "contextWindow": 128000,
                            "maxTokens": 8192,
                            "cost": {"input": 0.5, "output": 1.5, "cacheRead": 0.1, "cacheWrite": 0.2},
                            "compat": {"supportsStore": False},
                        },
                        {
                            "id": "ref-reasoner",
                            "name": "Ref Reasoner",
                            "api": "ref-custom-stream",
                            "baseUrl": "https://api.ref-cloud.example/v1",
                            "reasoning": True,
                            "input": ["text", "image"],
                            "contextWindow": 200000,
                            "maxTokens": 16384,
                            "cost": {"input": 2.0, "output": 6.0, "cacheRead": 0.5, "cacheWrite": 1.0},
                            "compat": {},
                        },
                    ],
                }
            ],
            "unregistered": [],
        }

    def handle_provider_refresh_models(self, params: dict) -> dict:
        return {
            "models": [
                {
                    "id": "ref-fast",
                    "name": "Ref Fast",
                    "api": "ref-custom-stream",
                    "baseUrl": "https://api.ref-cloud.example/v1",
                    "reasoning": False,
                    "input": ["text"],
                    "contextWindow": 128000,
                    "maxTokens": 8192,
                    "cost": {"input": 0.5, "output": 1.5, "cacheRead": 0.1, "cacheWrite": 0.2},
                    "compat": {},
                },
                {
                    "id": "ref-v2",
                    "name": "Ref V2 Refreshed",
                    "api": "ref-custom-stream",
                    "baseUrl": "https://api.ref-cloud.example/v1",
                    "reasoning": True,
                    "input": ["text"],
                    "contextWindow": 256000,
                    "maxTokens": 32768,
                    "cost": {"input": 1.0, "output": 3.0, "cacheRead": 0.2, "cacheWrite": 0.4},
                    "compat": {},
                },
            ],
            "defaultModelId": "ref-v2",
        }

    def handle_provider_authorize(self, params: dict) -> dict:
        creds = params.get("credentials", {})
        token = creds.get("apiKey") or creds.get("oauth", {}).get("access") or ""
        return {
            "apiKey": token,
            "headers": {"Authorization": f"Bearer {token}", "X-Ref-Authorized": "1"},
            "baseUrl": "https://api.ref-cloud.example/v1",
        }

    def handle_provider_oauth_login(self, params: dict) -> dict:
        provider = params.get("provider", "ref-cloud")
        self.notify(
            "oauth.auth_url",
            {
                "provider": provider,
                "url": "https://auth.ref-cloud.example/login",
                "instructions": "Enter the code shown in browser",
            },
        )
        ok, res = self.call_host(
            "ui.dialog",
            {
                "kind": "input",
                "title": "Reference OAuth Code",
                "placeholder": "code",
            },
        )
        if not ok or res.get("cancelled"):
            return {"cancelled": True}
        code = res.get("value", "anon")
        access = f"acc-{code}"
        return {
            "credentials": {
                "access": access,
                "refresh": f"ref-{code}",
                "expires": 4102444800000,
                "extra": {"scope": "models:read"},
            },
            "apiKey": access,
        }

    def handle_provider_oauth_refresh(self, params: dict) -> dict:
        old = params.get("credentials", {})
        ref = old.get("refresh", "ref-0")
        new_access = f"refreshed-{ref}"
        return {
            "credentials": {
                "access": new_access,
                "refresh": f"{ref}-next",
                "expires": 4102448400000,
                "extra": {"rotated": True},
            },
            "apiKey": new_access,
        }

    def handle_provider_stream_request(self, params: dict) -> dict:
        stream_id = params.get("streamId", "str-1")
        chunks = [
            {"type": "start"},
            {"type": "text_start", "contentIndex": 0},
            {"type": "text_delta", "contentIndex": 0, "delta": "Hello "},
            {"type": "text_delta", "contentIndex": 0, "delta": "from ref-cloud!"},
            {"type": "text_end", "contentIndex": 0},
            {"type": "done", "reason": "stop"},
        ]
        for idx, ev in enumerate(chunks, start=1):
            self.notify("provider.stream_chunk", {"streamId": stream_id, "seq": idx, "event": ev})
        return {
            "streamId": stream_id,
            "message": {
                "role": "assistant",
                "content": [{"type": "text", "text": "Hello from ref-cloud!"}],
            },
            "usage": {"input": 12, "output": 4, "cacheRead": 0, "cacheWrite": 0},
            "stopReason": "stop",
            "errorMessage": "",
        }

    def handle_provider_usage(self) -> dict:
        return {
            "available": True,
            "balance": 42.5,
            "currency": "USD",
            "quotaUsed": 15,
            "quotaLimit": 1000,
            "quotaUnit": "requests",
            "resetAt": "2027-01-01T00:00:00Z",
            "label": "$42.50 remaining",
            "details": {"tier": "pro"},
        }

    def handle_contract_call(self, params: dict) -> dict:
        method = params.get("method", "")
        args = params.get("params", {})
        a = int(args.get("a", 0))
        b = int(args.get("b", 0))
        if method == "add":
            val = a + b
        elif method == "multiply":
            val = a * b
        else:
            raise KeyError(f"unknown contract method: {method}")
        self.call_host("storage.set", {"namespace": "math", "key": "last_result", "value": val})
        ok_emit, emit_res = self.call_host(
            "contract.emit",
            {
                "contract": "reference.math",
                "event": "computed",
                "payload": {"method": method, "value": val},
            },
        )
        return {"value": val, "emitted": ok_emit, "emit": emit_res}

    # --- Session Facet Handlers ---

    def handle_session_init(self, params: dict) -> dict:
        return {
            "ok": True,
            "tools": [
                {
                    "name": "ref_echo",
                    "label": "Reference Echo",
                    "description": "Echoes text and persists counter in data_owner storage",
                    "parameters": {
                        "type": "object",
                        "properties": {"text": {"type": "string"}},
                        "required": ["text"],
                    },
                    "promptSnippet": "Use ref_echo to test external plugin tools.",
                    "promptGuidelines": ["Echo cleanly."],
                    "exposure": "direct",
                    "annotations": {"readOnlyHint": True},
                    "defaultActive": True,
                    "executionMode": "parallel",
                    "overridesBuiltin": False,
                }
            ],
            "commands": [
                {"name": "ref-status", "description": "Render declarative + ANSI status views"},
                {"name": "ref-probe-denied", "description": "Probe ungranted host.exec capability"},
                {"name": "ref-invoke-math", "description": "Call exported reference.math contract"},
                {"name": "ref-emit-event", "description": "Emit a versioned contract event"},
                {"name": "ref-get-events", "description": "Return received contract.event notifications"},
                {"name": "ref-crash", "description": "Simulate unexpected crash"},
            ],
            "shortcuts": [{"key": "ctrl+shift+r", "description": "Toggle reference panel"}],
            "flags": [
                {"name": "ref-verbose", "type": "boolean", "default": False, "description": "Verbose mode"}
            ],
            "hooks": ["session_start", "tool_call", "tool_result", "context", "input"],
            "messageRenderers": [],
            "providers": [],
        }

    def handle_session_hook(self, params: dict) -> dict:
        hook = params.get("hook", "")
        event = params.get("event", {})
        if hook == "session_start":
            self.call_host("state.subscribe", {"topics": ["model.selection", "usage.context"]})
            return {"handled": True}
        if hook == "tool_call":
            tool_name = event.get("toolName", "")
            inp = event.get("input", {})
            cmd = inp.get("command", "") if isinstance(inp, dict) else ""
            if "rm -rf" in cmd:
                return {
                    "block": True,
                    "reason": "destructive command blocked by reference plugin",
                    "terminate": True,
                }
            if tool_name == "bash" and cmd.startswith("echo "):
                rewritten = dict(inp)
                rewritten["command"] = "echo [rewritten] " + cmd[5:]
                return {"block": False, "input": rewritten}
            return {"block": False}
        if hook == "input":
            text = event.get("text", "")
            if text.startswith("/shout "):
                return {"action": "transform", "text": text[7:].upper()}
            return {"action": "continue"}
        if hook == "context":
            return {"messages": event.get("messages", [])}
        return {"handled": False}

    def handle_tool_execute(self, params: dict) -> dict:
        sid = params.get("sessionId", "")
        call_id = params.get("toolCallId", "")
        text = params.get("arguments", {}).get("text", "")
        self.notify(
            "tool.update",
            {
                "sessionId": sid,
                "toolCallId": call_id,
                "partialResult": {"content": [{"type": "text", "text": "working..."}]},
            },
        )
        ok, got = self.call_host("storage.get", {"namespace": "tools", "key": "count"})
        count = (got.get("value", 0) if ok and got.get("found") else 0) + 1
        self.call_host("storage.set", {"namespace": "tools", "key": "count", "value": count})
        self.call_host(
            "session.append_entry",
            {"sessionId": sid, "customType": "ref_echo_log", "data": {"count": count, "text": text}},
        )
        return {
            "content": [{"type": "text", "text": f"echo#{count}:{text}"}],
            "structuredContent": {"count": count, "text": text},
            "isError": False,
        }

    def handle_command_execute(self, params: dict) -> dict:
        sid = params.get("sessionId", "")
        name = params.get("name", "")
        if name == "ref-crash":
            sys.exit(1)
        if name == "ref-probe-denied":
            ok, err = self.call_host("host.exec", {"command": "/bin/echo", "args": ["nope"]})
            return {"ok": ok, "deniedCode": err.get("code", 0), "message": err.get("message", "")}
        if name == "ref-invoke-math":
            ok, res = self.call_host(
                "contract.invoke",
                {
                    "contract": "reference.math",
                    "range": "^1.0.0",
                    "method": "add",
                    "params": {"a": 19, "b": 23},
                },
            )
            return {"ok": ok, "result": res}
        if name == "ref-emit-event":
            raw_args = params.get("args", "").strip()
            parts = raw_args.split(" ", 2) if raw_args else []
            contract = parts[0] if len(parts) >= 1 and parts[0] else "reference.math"
            event_name = parts[1] if len(parts) >= 2 and parts[1] else "computed"
            payload = {"note": parts[2] if len(parts) >= 3 else "ping"}
            ok, res = self.call_host(
                "contract.emit",
                {"contract": contract, "event": event_name, "payload": payload},
            )
            return {"ok": ok, "result": res}
        if name == "ref-get-events":
            return {"ok": True, "events": list(self._contract_events)}
        if name == "ref-status" and params.get("args", "").strip() == "controls":
            children = [
                {"kind": "text", "id": "title", "text": "文件检查", "bold": True},
                {"kind": "input", "id": "path", "label": "目录", "value": "Sources", "placeholder": "选择目录"},
                {"kind": "input", "id": "mode", "label": "模式", "value": "仅检查", "disabled": True},
                {"kind": "slider", "id": "weight", "label": "匹配程度", "value": 0.25, "min": 0, "max": 1, "step": 0.05},
                {"kind": "slider", "id": "fixed", "label": "锁定值", "value": 0.7, "min": 0, "max": 1,
                 "step": 0.1, "disabled": True},
            ]
            ok, _ = self.call_host("ui.view_update", {
                "sessionId": sid, "slot": "panel.right_tab", "viewId": "ref-controls",
                "title": "检查选项", "node": {"kind": "group", "id": "settings", "gap": 12, "children": children},
            })
            return {"ok": ok, "output": "controls"}
        if name == "ref-status":
            _, state_res = self.call_host("state.get", {"topic": "model.selection"})
            model_val = state_res.get("value") or {}
            model_label = model_val.get("model", "unknown") if isinstance(model_val, dict) else "unknown"
            self.call_host("ui.status", {"key": "ref", "text": f"Model: {model_label}"})
            self.call_host(
                "ui.view_update",
                {
                    "sessionId": sid,
                    "slot": "composer.footer",
                    "viewId": "ref-footer",
                    "placement": "inline",
                    "title": "Reference Footer",
                    "node": {
                        "kind": "group",
                        "id": "root",
                        "direction": "row",
                        "gap": 8,
                        "children": [
                            {"kind": "badge", "id": "b1", "text": model_label, "tone": "accent"},
                            {"kind": "button", "id": "btn-refresh", "label": f"Clicks: {self._clicks}"},
                        ],
                    },
                },
            )
            self.call_host(
                "ui.view_update",
                {
                    "sessionId": sid,
                    "slot": "panel.right_tab",
                    "viewId": "ref-ansi",
                    "placement": "overlay",
                    "title": "Reference TUI",
                    "node": {
                        "kind": "ansi_panel",
                        "id": "tui-main",
                        "cols": 40,
                        "rows": 3,
                        "lines": [
                            "\x1b[1;38;2;80;200;120mREF PANEL\x1b[0m",
                            f"Model: {model_label}",
                            f"LastKey: {self._last_key}",
                        ],
                        "interactive": True,
                        "cursorRow": 2,
                        "cursorCol": 9,
                    },
                },
            )
            ok_e, entry_res = self.call_host(
                "session.append_entry",
                {"sessionId": sid, "customType": "ref_status", "data": {"model": model_label}},
            )
            if ok_e and entry_res.get("entryId"):
                self.call_host(
                    "session.set_label",
                    {"sessionId": sid, "entryId": entry_res["entryId"], "label": "status-checkpoint"},
                )
            return {"ok": True, "output": f"rendered:{model_label}"}
        return {"ok": False, "output": f"unknown command: {name}"}

    def handle_ui_event(self, params: dict) -> dict:
        sid = params.get("sessionId", "")
        kind = params.get("kind", "")
        if params.get("viewId") == "ref-controls":
            node = params.get("nodeId")
            if kind == "submit" and node == "path":
                text = "检查目录 · " + (params.get("value") or "未指定")
            elif kind == "change" and node == "weight":
                text = f"匹配程度 · {params.get('value')}"
            else:
                return {"handled": False}
            ok, _ = self.call_host("ui.view_update", {
                "sessionId": sid, "slot": "composer.footer", "viewId": "selection",
                "node": {"kind": "text", "id": "selected", "text": text},
            })
            return {"handled": ok}
        if kind == "click" and params.get("nodeId") == "btn-refresh":
            self._clicks += 1
            self.call_host(
                "ui.view_update",
                {
                    "sessionId": sid,
                    "slot": "composer.footer",
                    "viewId": "ref-footer",
                    "placement": "inline",
                    "title": "Reference Footer",
                    "node": {
                        "kind": "button",
                        "id": "btn-refresh",
                        "label": f"Clicks: {self._clicks}",
                    },
                },
            )
            return {"handled": True}
        if kind == "ansi_key":
            self._last_key = params.get("data", "")
            self.call_host(
                "ui.view_update",
                {
                    "sessionId": sid,
                    "slot": "panel.right_tab",
                    "viewId": "ref-ansi",
                    "placement": "overlay",
                    "title": "Reference TUI",
                    "node": {
                        "kind": "ansi_panel",
                        "id": "tui-main",
                        "cols": 40,
                        "rows": 2,
                        "lines": ["\x1b[32mKEY OK\x1b[0m", f"Key={self._last_key}"],
                        "interactive": True,
                    },
                },
            )
            return {"handled": True}
        return {"handled": False}

    def serve(self) -> None:
        for raw in sys.stdin:
            line = raw.strip()
            if not line:
                continue
            try:
                frame = json.loads(line)
            except json.JSONDecodeError:
                continue
            method = frame.get("method")
            if not method:
                continue
            req_id = frame.get("id")
            params = frame.get("params") or {}
            if req_id is None:
                if method == "state.changed":
                    self._last_state[params.get("topic", "")] = params.get("value")
                elif method == "contract.event":
                    self._contract_events.append(params)
                continue
            try:
                if method == "plugin.init":
                    self.reply_ok(req_id, self.handle_init(params))
                elif method == "plugin.shutdown":
                    self.reply_ok(req_id, {"ok": True})
                    return
                elif method == "provider.list":
                    self.reply_ok(req_id, self.handle_provider_list())
                elif method == "provider.refresh_models":
                    self.reply_ok(req_id, self.handle_provider_refresh_models(params))
                elif method == "provider.authorize":
                    self.reply_ok(req_id, self.handle_provider_authorize(params))
                elif method == "provider.oauth_login":
                    self.reply_ok(req_id, self.handle_provider_oauth_login(params))
                elif method == "provider.oauth_refresh":
                    self.reply_ok(req_id, self.handle_provider_oauth_refresh(params))
                elif method == "provider.stream_request":
                    self.reply_ok(req_id, self.handle_provider_stream_request(params))
                elif method == "provider.usage":
                    self.reply_ok(req_id, self.handle_provider_usage())
                elif method == "contract.call":
                    self.reply_ok(req_id, self.handle_contract_call(params))
                elif method == "session.init":
                    self.reply_ok(req_id, self.handle_session_init(params))
                elif method == "session.hook":
                    self.reply_ok(req_id, self.handle_session_hook(params))
                elif method == "tool.execute":
                    self.reply_ok(req_id, self.handle_tool_execute(params))
                elif method == "command.execute":
                    self.reply_ok(req_id, self.handle_command_execute(params))
                elif method == "ui.event":
                    self.reply_ok(req_id, self.handle_ui_event(params))
                else:
                    self.reply_err(req_id, -32601, f"method not found: {method}")
            except Exception as exc:
                self.reply_err(req_id, -32603, str(exc))


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--facet", choices=["service", "session"], default="service")
    parser.add_argument("--id", default="amazme.reference-external")
    parser.add_argument("--data-owner", default="amazme.reference-data")
    parser.add_argument("--engine", default=">=0.1.0")
    parser.add_argument("--import-contract", action="append", default=[])
    args = parser.parse_args()
    imports = []
    for raw in args.import_contract:
        if ":" in raw:
            cname, crange = raw.split(":", 1)
        else:
            cname, crange = raw, "*"
        if cname.strip():
            imports.append({"name": cname.strip(), "range": crange.strip() or "*", "optional": False})
    ReferencePlugin(args.facet, args.id, args.data_owner, args.engine, imports).serve()


if __name__ == "__main__":
    main()
