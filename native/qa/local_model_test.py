#!/usr/bin/python3
"""Offline ctl → service → streaming model → tool → model → restart.

Only private builds: no Keychain, external endpoint, GUI or billable API.
Run with the same BLOOD and cached lockfile dependencies as offline.py.
"""
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import re
import secrets
import shutil
import ssl
import tempfile
import threading
from unittest.mock import patch

import offline
from service_test import Lab, until
import transport_test as tls


PREFIX = "文件中的标记为 "
PRIVATE = "isolated-provider-state"
START = [{"title": "读取样例", "status": "in_progress"}, {"title": "核对标记", "status": "pending"}]
DONE = [dict(step, status="completed") for step in START]


def calls(*items):
    # The model can split several calls' arguments across the same SSE events.
    first, rest = [], []
    for i, (cid, name, args) in enumerate(items):
        raw = json.dumps(args, ensure_ascii=False)
        first.append(dict(index=i, type="function", id=cid, function=dict(name=name, arguments=raw[:6])))
        rest.append(dict(index=i, function=dict(arguments=raw[6:])))
    return b"".join(tls.frame({"choices": [{"delta": {"tool_calls": parts}}]}) for parts in (first, rest))


class Provider(tls.Handler):
    def do_POST(self):
        self.connection.settimeout(5)
        if self.path != "/chat/completions" or self.headers.get("Authorization") != "Bearer " + tls.TOKEN:
            self.send_error(403)
            return
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.records.append(body)
        if getattr(self.server, "policy_file", None):
            target = self.server.policy_file
            has_tool = any(m.get("role") == "tool" for m in body["messages"])
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            if not has_tool:
                self.wfile.write(calls(("w1", "write", {"path": target, "content": "auto-written\n"})))
                finish = "tool_calls"
            else:
                self.wfile.write(tls.delta("POLICY_DONE"))
                finish = "stop"
            self.wfile.write(tls.frame({"choices": [{"delta": {}, "finish_reason": finish}],
                                        "usage": {"prompt_tokens": 50, "completion_tokens": 4}}))
            self.wfile.write(b"data: [DONE]\r\n\r\n")
            return
        turn = len(self.server.records)
        if turn > 3:
            self.send_error(409)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if turn == 1:
            self.wfile.write(tls.frame({"choices": [{"delta": {"reasoning_content": PRIVATE}}]}))
            self.wfile.write(calls(("start", "update_plan", {"steps": START}),
                                   ("file", "read", {"path": "样例.txt"})))
        elif turn == 2:
            self.wfile.write(calls(("finish", "update_plan", {"steps": DONE})))
        else:
            # The only source of this value is the read receipt in the prompt.
            receipt = next((m["content"] for m in body["messages"] if m.get("tool_call_id") == "file"), "")
            code = re.search(r"sample-[a-f0-9]{12}", receipt)
            self.wfile.write(tls.delta(PREFIX))
            if not self.server.release.wait(4):
                return
            self.wfile.write(tls.delta(code.group() if code else "missing"))
        finish = "stop" if turn == 3 else "tool_calls"
        self.wfile.write(tls.frame({"choices": [{"delta": {}, "finish_reason": finish}],
                                    "usage": {"prompt_tokens": 100 + turn, "completion_tokens": 5}}))
        self.wfile.write(b"data: [DONE]\r\n\r\n")


def scenario(lab, server):
    # The first marker is beyond 8 KiB. A multibyte character straddles 32 KiB.
    rules = ("a" * 8192 + "after-8k").ljust(32767, "b")
    (lab.folder / "AGENTS.md").write_text(rules + "跨omitted-tail")
    marker = "sample-" + secrets.token_hex(6)
    (lab.folder / "样例.txt").write_text(marker + "\n")
    lab.agent("create", str(lab.folder), "--session", "s", "--id", "open")
    cmd = ("send", "s", "读取样例.txt，核对标记并报告。", "--id", "r", "--rounds", "3")
    ack = lab.agent(*cmd)

    def progress():
        reply = lab.agent("show", "s")
        view = reply["view"]
        assert view["phase"] in ("queued", "executing", "generating"), (view["phase"], view["detail"])
        return reply if view["preview"] else None

    live = until(progress, "streamed prefix before provider completion")
    assert live["view"]["preview"] == PREFIX and live["view"]["steps"] == DONE
    server.release.set()
    assert len(server.records) == 3
    for request in server.records:
        assert request["model"] == "deepseek-flash" and request["stream"] and request["stream_options"]["include_usage"]
        assert {"read", "update_plan"} <= {tool["function"]["name"] for tool in request["tools"]}
        assert tls.TOKEN not in json.dumps(request)
    first, second, third = [request["messages"] for request in server.records]
    system = first[0]["content"]
    assert f'Project guidance: "{rules}"\n[Guidance truncated.' in system
    assert "omitted-tail" not in system
    assert marker not in json.dumps(first) and second[:-3] == first and third[:-2] == second
    action, report, receipt = second[-3:]
    assert action["reasoning_content"] == PRIVATE
    called = [(c["id"], c["function"]["name"]) for c in action["tool_calls"]]
    assert called == [("start", "update_plan"), ("file", "read")]
    assert json.loads(action["tool_calls"][0]["function"]["arguments"]) == {"steps": START}
    assert all(m["role"] == "tool" for m in (report, receipt, third[-1]))
    assert [m["tool_call_id"] for m in (report, receipt, third[-1])] == ["start", "file", "finish"]
    assert "not evidence" in report["content"] and "Plan recorded" in third[-1]["content"]
    assert marker in receipt["content"] and "sha256:" in receipt["content"]
    final = lab.agent("watch", "s")
    v = final["view"]
    assert v["phase"] == "done" and v["turn"] == 3 and not v["preview"]
    assert v["steps_run"] == "r" and v["steps"] == DONE and v["evidence"] == ["file"]
    assert v["usage_known"] and (v["input"], v["output"], v["used"], v["reserved"]) == (306, 15, 321, 0)
    # Verify M8 usage_ledger is populated live by service/agentdb!
    ud = lab.ask("agent", flow=dict(op="usage_detail", session="s"))["flow"]
    assert ud["status"] == "ok" and ud["usage_detail"]["session_input"] == 306 and ud["usage_detail"]["session_output"] == 15, ud
    assert ud["usage_detail"]["global_tokens"] >= 321, ud
    rows = final["messages"]
    assert [m["call_id"] for m in rows if m["role"] == "tool"] == ["start", "file", "finish"]
    assert rows[-1]["role"] == "assistant" and rows[-1]["text"] == PREFIX + marker
    assert final["seq"] > live["seq"]
    for value in (tls.TOKEN, PRIVATE):
        assert value not in json.dumps([live, final])
    lab.crash()
    lab.start()
    assert lab.agent(*cmd) == ack
    assert lab.agent("show", "s") == final and len(server.records) == 3

    # Runtime M9 policy enforcement inside live service loop:
    # 1. workspace_auto auto-approves in-workspace write without manual approve RPC!
    server.policy_file = "auto.txt"
    lab.agent("create", str(lab.folder), "--session", "s-auto", "--id", "open-auto")
    assert lab.ask("agent", flow=dict(op="set_policy", id="p-auto", session="s-auto", text=json.dumps({
        "mode": "workspace_auto", "allowed_roots": [str(lab.folder)]
    })))["flow"]["status"] == "ok"
    lab.agent("send", "s-auto", "写入 auto.txt", "--id", "run-auto", "--rounds", "3")
    auto_done = lab.agent("watch", "s-auto")
    assert auto_done["view"]["phase"] == "done" and (lab.folder / "auto.txt").read_text() == "auto-written\n", auto_done
    audit_auto = json.loads(lab.ask("agent", flow=dict(op="policy_audit", session="s-auto"))["flow"]["content"])
    assert any(a["action"] == "tool:write" and a["decision"] == "allow" for a in audit_auto), audit_auto

    # 2. readonly policy denies write at runtime and never creates file!
    server.policy_file = "ro-blocked.txt"
    lab.agent("create", str(lab.folder), "--session", "s-ro", "--id", "open-ro")
    assert lab.ask("agent", flow=dict(op="set_policy", id="p-ro", session="s-ro", text=json.dumps({
        "mode": "readonly", "allowed_roots": [str(lab.folder)]
    })))["flow"]["status"] == "ok"
    lab.agent("send", "s-ro", "写入 ro-blocked.txt", "--id", "run-ro", "--rounds", "3")
    ro_done = lab.agent("watch", "s-ro")
    assert ro_done["view"]["phase"] == "done" and not (lab.folder / "ro-blocked.txt").exists(), ro_done
    assert any("Policy denied" in m.get("text", "") for m in ro_done["messages"]), ro_done["messages"]
    audit_ro = json.loads(lab.ask("agent", flow=dict(op="policy_audit", session="s-ro"))["flow"]["content"])
    assert any(a["action"] == "tool:write" and a["decision"] == "deny" for a in audit_ro), audit_ro
    server.policy_file = None


def check():
    if not __debug__:
        raise SystemExit("Assertions must be enabled for offline tests")
    with tempfile.TemporaryDirectory(prefix="am-local-model-", dir="/tmp") as tmp:
        base = Path(tmp).resolve() / "case"
        base.mkdir()
        # Reuse the isolated, credential-free build. Change only the fixture's
        # vault.read return value, never a production source or executable.
        stub = offline.DISABLED.replace(".None", f'.Some("{tls.TOKEN}")')
        assert tls.TOKEN in stub
        with patch.object(offline, "DISABLED", stub):
            offline.build(base / "bin")
        env = dict(HOME=str(base), TMPDIR=str(base), PATH="/usr/bin:/bin:/usr/sbin:/sbin",
                   BLOOD_DB=str(base.parent / "db"), BLOOD_CACHE_DIR=str(base.parent / "cache"),
                   BLOOD_JOBS="3", BLOOD_THREADS="3", GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
                   GIT_TERMINAL_PROMPT="0")
        cert, key = tls.certificate(base, env, "server", "127.0.0.1")
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(cert, key)
        with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
            server.socket = ctx.wrap_socket(server.socket, server_side=True)
            tls.build(base, env, server.server_port)
            server.release = threading.Event()
            thread = tls.serve(server)
            try:
                with Lab(base / "bin") as lab:
                    shutil.copy2(base / "worker", lab.bin / "model")
                    shutil.copyfile(cert, lab.home / "trusted.crt")
                    scenario(lab, server)
            finally:
                server.release.set()
                server.shutdown()
                thread.join(3)
                assert not thread.is_alive()
    print("ok • loopback TLS, streamed plan and read, tool context, preview, usage and durable replay")


if __name__ == "__main__":
    check()
