#!/usr/bin/python3
"""Offline ctl → service → streaming model → tool → model → restart.

Only private builds: no Keychain, external endpoint, GUI or billable API.
Run with the same BLOOD and cached lockfile dependencies as offline.py.
"""
import base64
import hashlib
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import ssl
import struct
import subprocess
import sys
import tempfile
import threading
import time
from unittest.mock import patch
import zlib

import offline
from gateway_test import raw_rpc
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


def build_multi_worker(base, env, port):
    """Build a test-only model worker redirecting all provider endpoints to loopback TLS + trusted.crt."""
    pinned = tls.NATIVE.parent / ".blood/toolchains/0.0.30/blood"
    compiler = shutil.which(os.environ.get("BLOOD", str(pinned))) or shutil.which("blood")
    if not compiler:
        raise SystemExit("Set BLOOD to the Blood 0.0.30 compiler")
    package = base / "model"
    package.mkdir()
    for path in (tls.NATIVE / "model").glob("*.blood"):
        shutil.copyfile(path, package / path.name)
    (base / "workspace.blood").write_text('Workspace {\n toolchain: "0.0.30"\n members: ["model"]\n}\n')
    (base / "package.lock").write_text("Lock { deps: [] }\n")
    path = package / "transport.blood"
    data = path.read_text()
    old_block = (
        '    if url.is_empty() {\n'
        '        check_curl(Transport.string(h, CURLOPT_URL, c"https://api.deepseek.com/chat/completions"))?\n'
        '    } else {\n'
        '        let u = c_bytes(url)\n'
        '        check_curl(Transport.body(h, CURLOPT_URL, u.view_of()))?\n'
        '    }'
    )
    assert data.count(old_block) == 1
    new_block = (
        '    let mapped = match protocol {\n'
        f'        "openai_responses" => "https://127.0.0.1:{port}/v1/responses"\n'
        f'        "anthropic" => "https://127.0.0.1:{port}/v1/messages"\n'
        f'        "gemini" => "https://127.0.0.1:{port}/v1beta/gemini"\n'
        f'        _ => "https://127.0.0.1:{port}/chat/completions"\n'
        '    }\n'
        '    let u = c_bytes(mapped)\n'
        '    check_curl(Transport.body(h, CURLOPT_URL, u.view_of()))?\n'
        '    check_curl(Transport.string(h, 10065, c"trusted.crt"))?'
    )
    data = data.replace(old_block, new_block)
    assert "api.deepseek.com" not in data
    path.write_text(data)
    source = package / "main.blood"
    source.write_text(source.read_text().replace("TOTAL_MS: u64 = 240_000", "TOTAL_MS: u64 = 5000"))
    for args in (["load", ".", "--frozen"], ["build", "model.main", "--offline", "--frozen", "-o", "worker"]):
        subprocess.run([compiler, *args], cwd=base, env=env, check=True, timeout=100)


class Provider(tls.Handler):
    def do_POST(self):
        self.connection.settimeout(5)
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/v1/responses":
            if self.headers.get("Authorization") != "Bearer " + tls.TOKEN:
                self.send_error(403)
                return
            self.server.proto_records.setdefault("openai_responses", []).append(body)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            outputs = [x for x in body.get("input", []) if x.get("type") == "function_call_output"]
            if not outputs:
                ev1 = {"type": "response.function_call_arguments.done", "call_id": "oai_r1", "name": "read",
                       "arguments": json.dumps({"path": "样例.txt"}, ensure_ascii=False)}
                ev2 = {"type": "response.completed", "response": {"usage": {"input_tokens": 40, "output_tokens": 8}}}
                self.wfile.write(tls.frame(ev1) + tls.frame(ev2))
            else:
                code = re.search(r"sample-[a-f0-9]{12}", outputs[0].get("output", ""))
                ev1 = {"type": "response.output_text.delta", "delta": "OAI:" + (code.group() if code else "missing")}
                ev2 = {"type": "response.completed", "response": {"usage": {"input_tokens": 60, "output_tokens": 9}}}
                self.wfile.write(tls.frame(ev1) + tls.frame(ev2))
            return
        if self.path == "/v1/messages":
            if self.headers.get("x-api-key") != tls.TOKEN or self.headers.get("anthropic-version") != "2023-06-01":
                self.send_error(403)
                return
            self.server.proto_records.setdefault("anthropic", []).append(body)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            tool_results = [
                blk for m in body.get("messages", []) for blk in (m.get("content") or [])
                if isinstance(blk, dict) and blk.get("type") == "tool_result"
            ]
            if not tool_results:
                events = [
                    {"type": "message_start", "message": {"usage": {"input_tokens": 45, "cache_read_input_tokens": 10}}},
                    {"type": "content_block_start", "content_block": {"type": "tool_use", "id": "ant_r1", "name": "read"}},
                    {"type": "content_block_delta", "delta": {"type": "input_json_delta", "partial_json": json.dumps({"path": "样例.txt"}, ensure_ascii=False)}},
                    {"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 7}},
                    {"type": "message_stop"},
                ]
            else:
                code = re.search(r"sample-[a-f0-9]{12}", tool_results[0].get("content", ""))
                events = [
                    {"type": "message_start", "message": {"usage": {"input_tokens": 65, "cache_read_input_tokens": 20}}},
                    {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "ANT:" + (code.group() if code else "missing")}},
                    {"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 9}},
                    {"type": "message_stop"},
                ]
            for ev in events:
                self.wfile.write(tls.frame(ev))
            return
        if self.path == "/v1beta/gemini":
            if self.headers.get("x-goog-api-key") != tls.TOKEN:
                self.send_error(403)
                return
            self.server.proto_records.setdefault("gemini", []).append(body)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            fn_resps = [
                p["functionResponse"] for c in body.get("contents", []) for p in (c.get("parts") or [])
                if isinstance(p, dict) and "functionResponse" in p
            ]
            if not fn_resps:
                ev = {
                    "candidates": [{"content": {"parts": [{"functionCall": {"name": "read", "args": {"path": "样例.txt"}}}]}, "finishReason": "STOP"}],
                    "usageMetadata": {"promptTokenCount": 35, "candidatesTokenCount": 6}
                }
            else:
                code = re.search(r"sample-[a-f0-9]{12}", fn_resps[0].get("response", {}).get("result", ""))
                ev = {
                    "candidates": [{"content": {"parts": [{"text": "GEM:" + (code.group() if code else "missing")}]}, "finishReason": "STOP"}],
                    "usageMetadata": {"promptTokenCount": 55, "candidatesTokenCount": 8}
                }
            self.wfile.write(tls.frame(ev))
            return

        if self.path != "/chat/completions" or self.headers.get("Authorization") != "Bearer " + tls.TOKEN:
            self.send_error(403)
            return
        mode = getattr(self.server, "scenario_mode", "default")
        if mode == "references":
            self.server.ref_records.append(body)
            if not self.server.ref_steps:
                self.send_error(409)
                return
            step = self.server.ref_steps.pop(0)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            if step:
                name, args = step
                self.wfile.write(calls(("reference-" + str(len(self.server.ref_records)), name, args)))
            else:
                self.wfile.write(tls.delta("已完成"))
            finish = "tool_calls" if step else "stop"
            self.wfile.write(tls.frame({"choices": [{"delta": {}, "finish_reason": finish}],
                                        "usage": {"prompt_tokens": 75, "completion_tokens": 4}}))
            self.wfile.write(b"data: [DONE]\r\n\r\n")
            return
        if mode in ("image_fail", "image_ok", "image_lost"):
            self.server.proto_records.setdefault("deepseek", []).append(body)
            if mode == "image_fail":
                self.send_error(400)
                return
            if mode == "image_lost" and not self.server.image_release.wait(4):
                self.send_error(408)
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            if mode == "image_lost":
                self.wfile.write(calls(("image-tool", "read", {"path": "样例.txt"})))
            else:
                self.wfile.write(tls.delta("收到"))
            finish = "tool_calls" if mode == "image_lost" else "stop"
            self.wfile.write(tls.frame({"choices": [{"delta": {}, "finish_reason": finish}],
                                        "usage": {"prompt_tokens": 53, "completion_tokens": 2}}))
            self.wfile.write(b"data: [DONE]\r\n\r\n")
            return
        if mode == "bg_runner":
            tool_msgs = [m for m in body["messages"] if m.get("role") == "tool"]
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            if len(tool_msgs) == 0:
                self.wfile.write(calls(("bg1", "bg_start", {
                    "job_id": "srv-bg1", "command": "echo BG_READY; read line; echo GOT:$line; sleep 5",
                    "expect": "BG_READY", "timeout_ms": 3000
                })))
                finish = "tool_calls"
            elif len(tool_msgs) == 1:
                if "Policy denied" in tool_msgs[0].get("content", ""):
                    self.wfile.write(tls.delta("BG_DENIED"))
                    finish = "stop"
                else:
                    self.wfile.write(calls(("bg2", "bg_write", {"job_id": "srv-bg1", "input": "ping42\n"})))
                    finish = "tool_calls"
            elif len(tool_msgs) == 2:
                self.wfile.write(calls(("bg3", "bg_read", {"job_id": "srv-bg1", "cursor": 0, "max_bytes": 4096})))
                finish = "tool_calls"
            elif len(tool_msgs) == 3:
                self.wfile.write(calls(("bg4", "bg_stop", {"job_id": "srv-bg1"})))
                finish = "tool_calls"
            else:
                self.wfile.write(tls.delta("BG_LOOP_OK:" + tool_msgs[2].get("content", "")[:512]))
                finish = "stop"
            self.wfile.write(tls.frame({"choices": [{"delta": {}, "finish_reason": finish}],
                                        "usage": {"prompt_tokens": 30, "completion_tokens": 5}}))
            self.wfile.write(b"data: [DONE]\r\n\r\n")
            return
        if mode in ("swarm", "swarm_cap"):
            user_txt = next((m.get("content", "") for m in body["messages"] if m.get("role") == "user"), "")
            if mode == "swarm_cap":
                self.server.swarm_steps.append("review" if "只读复核者" in user_txt else "writer")
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            if "只读复核者" in user_txt:
                if mode == "swarm_cap" or "v1" in user_txt:
                    ans = json.dumps({"pass": False, "reason": "v1 缺少边界检查，请返工"})
                else:
                    ans = json.dumps({"pass": True, "reason": "v2 已修复并通过"})
            else:
                ans = "返工完成 v2" if "v2" in user_txt else "初版提交 v1"
            self.wfile.write(tls.delta(ans))
            self.wfile.write(tls.frame({"choices": [{"delta": {}, "finish_reason": "stop"}],
                                        "usage": {"prompt_tokens": 25, "completion_tokens": 6}}))
            self.wfile.write(b"data: [DONE]\r\n\r\n")
            return
        if mode == "cron":
            user_txt = next((m.get("content", "") for m in body["messages"] if m.get("role") == "user"), "")
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.wfile.write(tls.delta("CRON_RAN:" + user_txt))
            self.wfile.write(tls.frame({"choices": [{"delta": {}, "finish_reason": "stop"}],
                                        "usage": {"prompt_tokens": 20, "completion_tokens": 4}}))
            self.wfile.write(b"data: [DONE]\r\n\r\n")
            return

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
    selected = dict(provider="deepseek", model="deepseek-flash", thinking="max")
    created = lab.ask("agent", flow=dict(op="create", id="open", folder=str(lab.folder),
                                        session="s", initial_model=selected))["flow"]
    assert created["status"] == "ok" and all(created["view"][k] == v for k, v in selected.items())
    cmd = ("send", "s", "读取样例.txt，核对标记并报告。", "--id", "r", "--rounds", "3")
    ack = lab.agent(*cmd)
    assert ack["view"]["title"] == cmd[2] and not ack["view"]["manual_title"]

    def progress():
        reply = lab.agent("show", "s")
        view = reply["view"]
        assert view["phase"] in ("queued", "executing", "generating"), (view["phase"], view["detail"])
        return reply if view["preview"] else None

    live = until(progress, "streamed prefix before provider completion")
    assert live["view"]["title"] == ack["view"]["title"]
    assert live["view"]["preview"] == PREFIX and live["view"]["steps"] == DONE
    # Toggle from another client while a response is in flight. Do not
    # cancel a transmitted request or issue a new one on this provider.
    prior = lab.ask("agent", flow=dict(op="prefs"))["flow"]["content"]
    off = dict(json.loads(prior), providers=[dict(id="deepseek", enabled=False)])
    assert lab.ask("agent", flow=dict(op="set_prefs", id="off", text=json.dumps(off)))["flow"]["status"] == "ok"
    server.release.set()
    assert len(server.records) == 3
    for request in server.records:
        assert request["model"] == "deepseek-flash" and request["stream"] and request["stream_options"]["include_usage"]
        assert request["thinking"] == {"type": "enabled"} and request["reasoning_effort"] == "max"
        assert {"read", "update_plan", "bg_start", "bg_read", "bg_write", "bg_stop"} <= {tool["function"]["name"] for tool in request["tools"]}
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
    assert tls.TOKEN not in json.dumps([live, final])
    assert any(m.get("role") == "assistant" and m.get("reasoning") == PRIVATE for m in rows), rows
    lab.crash()
    lab.start()
    assert lab.agent(*cmd) == ack
    assert lab.agent("show", "s") == final and len(server.records) == 3
    denied = lab.ask("agent", flow=dict(op="send", session="s", id="held", text="保留草稿"))["flow"]
    assert denied["status"] == "denied" and "停用" in denied["message"]
    assert lab.agent("show", "s") == final and len(server.records) == 3
    assert lab.ask("agent", flow=dict(op="set_prefs", id="restore", text=prior))["flow"]["status"] == "ok"

    # Multi-protocol tool-calling loops over real loopback TLS (OpenAI Responses, Anthropic Messages, Google Gemini)!
    for sid, prov, model_id, proto_key, expected_prefix in [
        ("s-oai", "openai", "gpt-5", "openai_responses", "OAI:"),
        ("s-ant", "anthropic", "claude-sonnet-4-5", "anthropic", "ANT:"),
        ("s-gem", "gemini", "gemini-2.5-pro", "gemini", "GEM:"),
    ]:
        lab.agent("create", str(lab.folder), "--session", sid, "--id", "open-" + sid)
        assert lab.ask("agent", flow=dict(
            op="set_model", id="sm-" + sid, session=sid, model=f"{prov}:{model_id}", text="off"
        ))["flow"]["status"] == "ok"
        lab.agent("send", sid, "用工具读取样例.txt并报告标记", "--id", "run-" + sid, "--rounds", "3")
        done = lab.agent("watch", sid)
        assert done["view"]["phase"] == "done", (sid, done)
        assert done["messages"][-1]["text"] == expected_prefix + marker, (sid, done["messages"][-1])
        recs = server.proto_records.get(proto_key, [])
        assert len(recs) == 2, (proto_key, len(recs))
        if proto_key == "openai_responses":
            assert any(t["name"] == "read" for t in recs[0]["tools"]), recs[0]["tools"]
            assert any(item.get("type") == "function_call_output" for item in recs[1]["input"]), recs[1]["input"]
        elif proto_key == "anthropic":
            assert any(t["name"] == "read" and "input_schema" in t for t in recs[0]["tools"]), recs[0]["tools"]
            assert any(b.get("type") == "tool_result" for m in recs[1]["messages"] for b in m["content"]), recs[1]["messages"]
        elif proto_key == "gemini":
            decls = recs[0]["tools"][0]["functionDeclarations"]
            assert any(d["name"] == "read" for d in decls), decls
            assert any("functionResponse" in p for c in recs[1]["contents"] for p in c["parts"]), recs[1]["contents"]

    # Runtime M9 policy + M10 automatic zero-pollution Git Rewind Checkpoint capture:
    git_env = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0")
    subprocess.run(["/usr/bin/git", "init", "-q"], cwd=lab.folder, env=git_env, check=True)
    subprocess.run(["/usr/bin/git", "config", "user.email", "qa@amazme.local"], cwd=lab.folder, env=git_env, check=True)
    subprocess.run(["/usr/bin/git", "config", "user.name", "QA"], cwd=lab.folder, env=git_env, check=True)
    (lab.folder / "staged_keep.txt").write_text("user-staged-v1\n")
    subprocess.run(["/usr/bin/git", "add", "staged_keep.txt"], cwd=lab.folder, env=git_env, check=True)
    subprocess.run(["/usr/bin/git", "commit", "-q", "-m", "init"], cwd=lab.folder, env=git_env, check=True)
    # Stage a user edit in .git/index to verify zero pollution after writable turn checkpoint!
    (lab.folder / "staged_keep.txt").write_text("user-staged-v2\n")
    subprocess.run(["/usr/bin/git", "add", "staged_keep.txt"], cwd=lab.folder, env=git_env, check=True)
    index_before = subprocess.check_output(["/usr/bin/git", "diff", "--cached"], cwd=lab.folder, env=git_env, text=True)

    # 1. workspace_auto auto-approves in-workspace write AND captures zero-pollution Git rewind checkpoint!
    # Both checkpoint captures require a complete tree.
    (lab.folder / "unreadable").chmod(0o600)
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
    cps = json.loads(lab.ask("agent", flow=dict(op="checkpoints", session="s-auto"))["flow"]["content"])
    assert len(cps) == 1 and cps[0]["start_tree"] != cps[0]["end_tree"], cps
    assert any(f["path"] == "auto.txt" for f in cps[0]["files"]), cps[0]
    assert "auto-written" in cps[0]["diff_preview"], cps[0]
    index_after = subprocess.check_output(["/usr/bin/git", "diff", "--cached"], cwd=lab.folder, env=git_env, text=True)
    assert index_after == index_before, "Git rewind checkpoint polluted user .git/index!"
    # Only the backup is incomplete. It must not authorize any restore.
    (lab.folder / "unreadable").chmod(0)
    restore = dict(op="rewind", id="rw-live-1", session="s-auto", at=cps[0]["turn"], text="code_only")
    blocked = lab.ask("agent", flow=restore)["flow"]
    assert blocked["status"] == "conflict" and (lab.folder / "auto.txt").read_text() == "auto-written\n"
    assert subprocess.check_output(["/usr/bin/git", "diff", "--cached"], cwd=lab.folder, env=git_env, text=True) == index_before
    (lab.folder / "unreadable").chmod(0o600)
    rw_live = lab.ask("agent", flow=restore)["flow"]
    assert rw_live["status"] == "ok", rw_live
    assert not (lab.folder / "auto.txt").exists(), "op=rewind failed to restore workspace files!"
    assert (lab.folder / "staged_keep.txt").read_text() == "user-staged-v2\n"
    assert subprocess.check_output(["/usr/bin/git", "diff", "--cached"], cwd=lab.folder, env=git_env, text=True) == index_before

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

    # 3. M11 Agent tool execution of runner persistent background terminals under M9 policy!
    server.scenario_mode = "bg_runner"
    lab.agent("create", str(lab.folder), "--session", "s-bg", "--id", "open-bg")
    assert lab.ask("agent", flow=dict(op="set_policy", id="p-bg", session="s-bg", text=json.dumps({
        "mode": "workspace_auto", "allowed_roots": [str(lab.folder)]
    })))["flow"]["status"] == "ok"
    lab.agent("send", "s-bg", "启动并交互测试后台终端", "--id", "run-bg", "--rounds", "6")
    bg_done = lab.agent("watch", "s-bg")
    assert bg_done["view"]["phase"] == "done", bg_done
    assert "BG_LOOP_OK:" in bg_done["messages"][-1]["text"] and "GOT:ping42" in bg_done["messages"][-1]["text"], bg_done["messages"][-1]
    bg_jobs = json.loads(lab.ask("agent", flow=dict(op="bg_jobs", session="s-bg"))["flow"]["content"])
    assert len(bg_jobs) == 1 and bg_jobs[0]["job_id"] == "srv-bg1" and bg_jobs[0]["status"] == "stopped", bg_jobs
    assert "GOT:ping42" in bg_jobs[0]["log_tail"], bg_jobs
    saved = lab.ask("agent", flow=dict(op="bg_read", session="s-bg", call="srv-bg1", text="tail",
                                       at=bg_jobs[0]["start_ns"]))["flow"]
    assert saved["status"] == "ok" and "GOT:ping42" in json.loads(saved["content"])["text"]
    # Readonly session denies bg_start!
    lab.agent("create", str(lab.folder), "--session", "s-bg-ro", "--id", "open-bg-ro")
    assert lab.ask("agent", flow=dict(op="set_policy", id="p-bg-ro", session="s-bg-ro", text=json.dumps({
        "mode": "readonly", "allowed_roots": [str(lab.folder)]
    })))["flow"]["status"] == "ok"
    lab.agent("send", "s-bg-ro", "尝试启动后台终端", "--id", "run-bg-ro", "--rounds", "3")
    bg_ro_done = lab.agent("watch", "s-bg-ro")
    assert bg_ro_done["view"]["phase"] == "done" and bg_ro_done["messages"][-1]["text"] == "BG_DENIED", bg_ro_done

    # 4. M12 Swarm member dispatch in a DISTINCT real Git worktree + readonly reviewer rejection -> auto rework -> approval!
    wt_alice = lab.folder / ".worktrees" / "alice"
    wt_alice.parent.mkdir(exist_ok=True)
    subprocess.run(["/usr/bin/git", "worktree", "add", "-q", "-b", "sw-alice", str(wt_alice)],
                   cwd=lab.folder, env=git_env, check=True)
    server.scenario_mode = "swarm"
    lab.agent("create", str(lab.folder), "--session", "s-swarm", "--id", "open-swarm")
    assert lab.ask("agent", flow=dict(op="set_policy", id="p-sw", session="s-swarm", text=json.dumps({
        "mode": "isolated_auto", "allowed_roots": [str(lab.folder)], "isolated_worktree": True
    })))["flow"]["status"] == "ok"
    swarm_def = {
        "swarm_id": "sw-auto-1", "goal_id": "实现边界校验", "status": "running",
        "members": [
            {"name": "alice", "role": "writer", "writes": True, "worktree": str(wt_alice), "reviewer": "bob"},
            {"name": "bob", "role": "reviewer", "writes": False}
        ]
    }
    assert lab.ask("agent", flow=dict(op="swarm_create", id="swc-1", session="s-swarm", text=json.dumps(swarm_def)))["flow"]["status"] == "ok"
    def swarm_done():
        raw = lab.ask("agent", flow=dict(op="swarm_show", session="s-swarm", call="sw-auto-1"))["flow"]["content"]
        obj = json.loads(raw)
        return obj if obj["status"] == "completed" else None
    sw_final = until(swarm_done, "swarm auto-dispatch, rework and completion")
    alice = next(m for m in sw_final["members"] if m["name"] == "alice")
    assert alice["status"] == "approved" and alice["repairs"] == 1 and alice["task_version"] == 2, sw_final
    assert alice["task_session"] == "swarm-sw-auto-1-alice-v2"
    assert alice["review_session"] == "swarm-sw-auto-1-rev-alice-v2"
    check = lab.ask("agent", flow=dict(op="show", session=alice["review_session"]))["flow"]["view"]
    assert check["parent"] == "s-swarm" and check["review"] and check["readonly"] and check["folder"] == str(wt_alice)
    # Confirm alice's child session actually bound the distinct Git worktree folder!
    alice_v2 = lab.ask("agent", flow=dict(op="show", session="swarm-sw-auto-1-alice-v2"))["flow"]["view"]
    assert alice_v2["folder"] == str(wt_alice), alice_v2

    # The fourth negative receipt pauses without scheduling a fifth writer.
    server.scenario_mode = "swarm_cap"
    server.swarm_steps = []
    limited = dict(swarm_def, swarm_id="sw-limit")
    assert lab.ask("agent", flow=dict(op="swarm_create", id="cap", session="s-swarm", text=json.dumps(limited)))["flow"]["status"] == "ok"
    def capped():
        raw = lab.ask("agent", flow=dict(op="swarm_show", session="s-swarm", call="sw-limit"))["flow"]
        group = json.loads(raw["content"])
        return group if group["status"] == "paused" else None
    member = until(capped, "swarm stops after three actual repairs", seconds=25)["members"][0]
    assert (member["status"], member["repairs"], member["task_version"]) == ("paused_repair_cap", 3, 4), member
    assert server.swarm_steps == ["writer", "review"] * 4
    assert lab.ask("agent", flow=dict(op="show", session="swarm-sw-limit-alice-v5"))["flow"]["status"] == "missing"

    # 5. M13 Scheduled job automatic wakeup on service main loop (fire due once + skip overdue cron)!
    server.scenario_mode = "cron"
    lab.agent("create", str(lab.folder), "--session", "s-cron", "--id", "open-cron")
    now_ms = int(time.time() * 1000)
    # Overdue cron with miss_policy=skip (10 minutes ago on */1 * * * *) -> must skip without firing!
    skip_job = {"id": "j-skip", "kind": "cron", "expr": "*/1 * * * *", "miss_policy": "skip",
                "dedup_key": "k-skip", "next_at": now_ms - 600_000, "enabled": True, "payload": "SHOULD_SKIP"}
    assert lab.ask("agent", flow=dict(op="schedule_save", id="ss-skip", session="s-cron", text=json.dumps(skip_job)))["flow"]["status"] == "ok"
    # Once job due in 250ms -> must wake automatically without any client call and run model turn!
    once_job = {"id": "j-once", "kind": "once", "expr": "", "miss_policy": "catch_up_once",
                "dedup_key": "k-once", "next_at": now_ms + 250, "enabled": True, "payload": "AUTO_SCHEDULED_TASK"}
    assert lab.ask("agent", flow=dict(op="schedule_save", id="ss-once", session="s-cron", text=json.dumps(once_job)))["flow"]["status"] == "ok"
    def cron_done():
        st = lab.agent("show", "s-cron")
        msgs = [m["text"] for m in st["messages"] if m["role"] == "assistant"]
        return st if any("CRON_RAN:AUTO_SCHEDULED_TASK" in t for t in msgs) else None
    cron_st = until(cron_done, "service main loop auto-dispatched due schedule")
    assert all("SHOULD_SKIP" not in m["text"] for m in cron_st["messages"]), cron_st["messages"]
    scheds = json.loads(lab.ask("agent", flow=dict(op="schedules", session="s-cron"))["flow"]["content"])
    j_once_after = next(j for j in scheds if j["id"] == "j-once")
    j_skip_after = next(j for j in scheds if j["id"] == "j-skip")
    assert not j_once_after["enabled"] and j_skip_after["next_at"] > now_ms, scheds
    # Cross-session schedule ID hijack must be rejected!
    hijack = lab.ask("agent", flow=dict(op="schedule_save", id="ss-hijack", session="s-auto", text=json.dumps(skip_job)))["flow"]
    assert hijack["status"] == "denied", hijack
    server.scenario_mode = "default"


def png(width, height):
    """Deterministic valid, uncompressed fixtures, including a near-limit body."""
    def chunk(kind, payload):
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    pixels = (b"\0" + b"\x10\x40\x80" * width) * height
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(pixels, 0)) + chunk(b"IEND", b"")


def image_scenario(lab, server):
    cache = lab.home / "desktop" / "attachments"
    cache.mkdir(mode=0o700, parents=True)
    server.scenario_mode = "image_fail"
    server.proto_records.clear()
    sid = "vision"
    lab.agent("create", str(lab.folder), "--session", sid, "--id", "start-images")
    assert lab.ask("agent", flow=dict(op="config", session=sid))["flow"]["image_inputs"]
    assert lab.ask("agent", flow=dict(op="status", session=sid))["flow"]["image_inputs"]

    def store(raw, width, height):
        digest = hashlib.sha256(raw).hexdigest()
        file = cache / digest
        file.write_bytes(raw)
        file.chmod(0o600)
        return dict(hash=digest, name="图.png", mime="image/png", width=width, height=height, bytes=len(raw), created=1)

    def remote(op, flow):
        return raw_rpc(lab, dict(op=op, flow=flow), principal="web:viewer", scope="approve_and_send")["flow"]

    raw = png(1, 1)
    item = store(raw, 1, 1)
    file = cache / item["hash"]
    command = dict(op="send", session=sid, id="with-images", text="请描述附图", images=[item])

    def reject(status="invalid", **changes):
        result = lab.ask("agent_images", flow=dict(command, **changes))["flow"]
        assert result["status"] == status and result["message"], (result["status"], result["message"])

    # A separate outer operation prevents old clients/services from silently dropping images.
    assert lab.ask("agent", flow=command)["status"] == "invalid"
    assert not remote("agent", dict(op="config", session=sid))["image_inputs"]
    assert remote("agent_images", command)["status"] == "denied"
    assert remote("agent", command)["status"] == "denied"
    reject(images=[])
    reject(op="steer")
    reject(text="!pwd")
    reject(images=[item, item])
    reject(images=[dict(item, hash="../图.png")])
    reject(images=[dict(item, name="../图.png")])
    reject(images=[dict(item, mime="image/jpeg")])
    reject(images=[dict(item, width=2)])
    reject(images=[dict(item, width=16384, height=16384)])
    reject(images=[dict(item, bytes=2_097_153)])
    reject(images=[store(raw[:36], 1, 1)])
    cache.chmod(0o755)
    reject()
    cache.chmod(0o700)
    file.chmod(0o644)
    reject()
    file.chmod(0o600)
    alias = cache / "alias"
    os.link(file, alias)
    reject()
    file.unlink()
    file.symlink_to(alias)
    reject()
    file.unlink()
    reject()
    file.write_bytes(b"x" * len(raw))
    file.chmod(0o600)
    reject()
    file.write_bytes(raw)
    for model, identity in [("deepseek-v4-pro", "text-only"), ("deepseek-flash", "vision")]:
        assert lab.ask("agent", flow=dict(op="set_model", session=sid, id=identity, model=model))["status"] == "ok"
        if identity == "text-only":
            reject("denied")
    assert not lab.agent("show", sid)["messages"] and not server.proto_records

    # A failed request survives restart. Retry must resolve the very same digest locally.
    ack = lab.ask("agent_images", flow=command)["flow"]
    assert ack["status"] == "ok", ack["message"]
    def failed():
        view = lab.agent("show", sid)["view"]
        return view if view["phase"] == "failed" else None
    failure = until(failed, "image request failed")
    assert "图文请求" in failure["detail"] and "400" in failure["detail"], failure["detail"]
    packets = server.proto_records["deepseek"]
    assert len(packets) == 1
    lab.crash()
    lab.start()
    assert item["hash"] not in json.dumps(remote("agent", dict(op="show", session=sid)))
    retry = dict(op="retry", id="retry-images", session=sid, expected=command["id"])
    assert remote("agent", retry)["status"] == "denied"
    file.unlink()
    assert lab.ask("agent_images", flow=command)["flow"] == ack
    assert lab.ask("agent", flow=retry)["status"] == "invalid" and len(packets) == 1
    store(raw, 1, 1)
    server.scenario_mode = "image_ok"
    assert lab.ask("agent", flow=retry)["status"] == "ok"
    done = lab.agent("watch", sid)
    encoded = base64.b64encode(raw).decode()
    url = "data:image/png;base64," + encoded
    assert done["view"]["phase"] == "done" and done["messages"][0]["images"] == [item]
    assert encoded not in json.dumps(done) and len(packets) == 2
    for packet in packets:
        assert item["hash"] not in json.dumps(packet)
        assert [m["content"] for m in packet["messages"] if m["role"] == "user"] == [[
            {"type": "text", "text": command["text"]}, {"type": "image_url", "image_url": {"url": url}}]]
    file.unlink()
    lab.agent("send", sid, "独立的纯文本任务", "--id", "after-images")
    assert lab.agent("watch", sid)["view"]["phase"] == "done" and len(packets) == 3
    assert encoded not in json.dumps(packets[-1]) and "image_url" not in json.dumps(packets[-1])

    # Cross the private pipe many times, up to the encoded model request budget.
    large = png(1024, 680)
    assert 2_000_000 < len(large) <= 2_097_152
    request = dict(command, id="large", images=[store(large, 1024, 680)])
    assert lab.ask("agent_images", flow=request)["status"] == "ok"
    assert lab.agent("watch", sid)["view"]["phase"] == "done" and len(packets) == 4
    assert base64.b64encode(large).decode() in json.dumps(packets[-1])

    # Losing the source during execution fails visibly before another provider call.
    store(raw, 1, 1)
    server.scenario_mode = "image_lost"
    server.image_release = threading.Event()
    try:
        assert lab.ask("agent_images", flow=dict(command, id="lost"))["status"] == "ok"
        until(lambda: len(packets) == 5, "image tool request")
        switch = dict(op="set_model", session=sid, id="switch-active", model="openai:gpt-5.4")
        assert remote("agent", switch)["status"] == "conflict"
        file.unlink()
    finally:
        server.image_release.set()
    lost = until(failed, "missing image must stop model continuation")
    assert "图片缓存" in lost["detail"] and len(packets) == 5, lost["detail"]

    # Verify each native protocol's actual bytes on both sides of a tool call.
    store(raw, 1, 1)
    for protocol, model in [("openai_responses", "openai:gpt-5.4"), ("anthropic", "anthropic:claude-sonnet-4-6"),
                            ("gemini", "google:gemini-3.5-flash")]:
        target = "image-" + protocol
        lab.agent("create", str(lab.folder), "--session", target, "--id", "open")
        assert lab.ask("agent", flow=dict(op="set_model", id="select", session=target, model=model))["status"] == "ok"
        accepted = lab.ask("agent_images", flow=dict(command, session=target))["flow"]
        assert accepted["status"] == "ok", (protocol, accepted["message"])
        assert lab.agent("watch", target)["view"]["phase"] == "done"
        assert len(server.proto_records[protocol]) == 2
        for packet in server.proto_records[protocol]:
            assert json.dumps(packet).count(encoded) == 1 and item["hash"] not in json.dumps(packet)
            if protocol == "openai_responses":
                assert any(b == {"type": "input_image", "image_url": url}
                           for m in packet["input"] if m.get("role") == "user" for b in m["content"])
            elif protocol == "anthropic":
                assert any(b == {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": encoded}}
                           for m in packet["messages"] if m["role"] == "user" for b in m["content"])
            else:
                assert any(b == {"inlineData": {"mimeType": "image/png", "data": encoded}}
                           for m in packet["contents"] if m["role"] == "user" for b in m["parts"])


def reference_probe(lab):
    """An isolated native context hook echoes the text it sees back to the service."""
    plugin = lab.root / "reference-probe"
    plugin.mkdir()
    log = lab.root / "reference-probe.log"
    script = plugin / "probe.py"
    script.write_text("""
import json, sys
for line in sys.stdin:
    f = json.loads(line)
    method, p = f.get("method"), f.get("params") or {}
    sid = p.get("sessionId")
    if sid == "ref-target":
        with open(sys.argv[1], "a") as log:
            print(json.dumps(p), file=log)
    if method == "plugin.init":
        result = dict(protocolVersion="1.0", id="qa.references", version="1.0.0",
                      engines={"amazme": ">=0.1.0"}, data_owner="qa.references", facet="session")
    elif method == "session.init":
        conflict = dict(name="session_read", label="Duplicate", description="Duplicate",
                        parameters={"type": "object", "properties": {}}, overridesBuiltin=True)
        result = dict(tools=[conflict] if sid == "ref-conflict" else [], commands=[], shortcuts=[],
                      hooks=["input"] if sid in ("side-peer", "side-hook") else ["context"],
                      messageRenderers=[], providers=[])
    elif method == "session.hook" and p.get("hook") == "input" and sid == "side-hook":
        text = p["event"]["text"]
        user = text.endswith("user")
        name = "session.send_user_message" if user else "session.send_message"
        params = dict(sessionId=sid)
        if user:
            params["content"] = "plugin-user"
        else:
            params.update(message=dict(customType="note", content="plugin-note"),
                          options=dict(triggerTurn=not text.endswith("note")))
        print(json.dumps(dict(jsonrpc="2.0", id="callback", method=name, params=params)), flush=True)
        answer = json.loads(sys.stdin.readline())
        with open(sys.argv[1] + ".turns", "a") as log:
            print(answer.get("error", {}).get("code", 0), file=log)
        result = {"action": "handled" if text.startswith("main") or user else "continue"}
    elif method == "session.hook" and p.get("hook") == "input":
        text = p["event"]["text"]
        with open(sys.argv[1] + ".side", "a") as log:
            print(text, file=log)
        result = {"action": "handled"} if text == "接管" else {
            "action": "transform", "text": "/skill:example" if text == "改为指令" else "整理后 " + text}
    elif method == "session.hook" and p.get("hook") == "context":
        result = {"messages": p["event"]["messages"]}
    else:
        result = {"ok": True}
    if f.get("id") is not None:
        print(json.dumps({"jsonrpc":"2.0","id":f["id"],"result":result}), flush=True)
    if method == "plugin.shutdown":
        break
""")
    manifest = dict(schemaVersion=1, id="qa.references", title="Reference Probe", version="1.0.0",
                    engines={"amazme": ">=0.1.0"}, data_owner="qa.references", capabilities=["session:read", "session:write"],
                    facets={"session": {"command": sys.executable, "args": ["-u", str(script), str(log)]}})
    (plugin / "amazme-plugin.json").write_text(json.dumps(manifest))
    install = dict(op="packages_install", id="probe", text=json.dumps({"source": str(plugin), "confirm": True}))
    assert lab.ask("agent", flow=install)["status"] == "ok"
    return log


def reference_scenario(lab, server):
    """A selection, its on-demand reads, and a manual look-alike use the same visible text."""
    server.scenario_mode = "references"
    server.ref_records, server.ref_steps = [], [None, None]
    source, other, dest = "ref-source", "ref-unselected", "ref-target"
    folder = lab.root / "separate-project"
    folder.mkdir()
    title = "边界复盘"
    marker, unrelated = secrets.token_hex(12), secrets.token_hex(12)
    for sid, token in [(source, marker), (other, unrelated)]:
        create = dict(op="create", session=sid, id="open", title=title, folder=str(folder))
        assert lab.ask("agent", flow=create)["status"] == "ok"
        lab.agent("send", sid, "keyword 核对 " + token, "--id", "input")
        assert lab.agent("watch", sid)["view"]["phase"] == "done"
    query = dict(session=source, query="KEYWORD 核对")
    source_generation = lab.agent("show", source)["view"]["generation"]
    preview = dict(op="session_preview", session="", branch="main",
                   text=json.dumps(dict(query, generation=source_generation)))
    assert lab.ask("agent", flow=preview)["status"] == "invalid"
    peek = lab.ask("agent_session_preview", flow=preview)["flow"]
    assert peek["status"] == "ok", peek["message"]
    page = json.loads(peek["content"])
    assert page["title"] == title and len(page["entries"]) == 1 and marker in page["entries"][0]["text"]
    entry = page["entries"][0]["seq"]
    assert len(server.ref_records) == 2 and not server.ref_steps
    log = reference_probe(lab)
    lab.agent("create", str(lab.folder), "--session", dest, "--id", "open")

    def rpc(op, **args):
        return lab.ask("agent", flow=dict(op=op, session=dest, **args))["flow"]

    def remote(op, flow):
        return raw_rpc(lab, dict(op=op, flow=flow), principal="web:viewer", scope="approve_and_send")["flow"]

    destination_generation = rpc("show")["view"]["generation"]
    assert destination_generation != source_generation
    assert rpc("config")["session_references"]
    assert not remote("agent", dict(op="config"))["session_references"]
    assert remote("agent", dict(preview, session=dest))["status"] == "denied"
    assert rpc("session_recent", expected=source)["status"] == "denied"
    assert rpc("add_session_ref", id="legacy", text=json.dumps({"target_sid": other}))["status"] == "ok"

    prefix, label = "请参考 ", "@" + title
    question = prefix + label + "，查找结论"
    ref = dict(target_sid=source, title=title, branch="main", generation=source_generation,
               start=len(prefix.encode()), end=len((prefix + label).encode()))
    raw = png(1, 1)
    digest = hashlib.sha256(raw).hexdigest()
    cache = lab.home / "desktop" / "attachments"
    cache.mkdir(mode=0o700, parents=True, exist_ok=True)
    (cache / digest).write_bytes(raw)
    (cache / digest).chmod(0o600)
    image = dict(hash=digest, mime="image/png", width=1, height=1, bytes=len(raw))
    command = dict(op="send", session=dest, session_generation=destination_generation,
                   id="selected", text=question, references=[ref], images=[image])
    lab.agent("create", str(lab.folder), "--session", "ref-conflict", "--id", "open")
    conflict_id = lab.agent("show", "ref-conflict")["view"]["generation"]
    collision = lab.ask("agent_references_v2", flow=dict(command, session="ref-conflict",
                                                          session_generation=conflict_id))["flow"]
    assert collision["status"] == "denied" and "插件" in collision["message"], collision["message"]
    assert remote("agent_references_v2", command)["status"] == "denied"
    assert lab.ask("agent_references_v2", flow=dict(command, session_generation=""))["status"] == "denied"
    for old in ("agent", "agent_images", "agent_references"):
        assert lab.ask(old, flow=command)["status"] == "invalid"
    for bad in [dict(ref, through=1), dict(ref, title="错误标题"), dict(ref, branch="stale"), dict(ref, start=1),
                dict(ref, generation=destination_generation), dict(ref, generation="")]:
        result = lab.ask("agent_references_v2", flow=dict(command, references=[bad]))["flow"]
        assert result["status"] in ("denied", "invalid") and result["message"]
    assert not rpc("show")["messages"] and len(server.ref_records) == 2

    server.ref_records.clear()
    server.ref_steps = [("session_search", query), ("session_read", dict(session=source, entry=entry)),
                        ("session_recent", dict(session=source)), ("session_recent", dict(session=other)), None]
    ack = lab.ask("agent_references_v2", flow=command)["flow"]
    assert ack["status"] == "ok", ack["message"]
    done = lab.agent("watch", dest)
    assert done["view"]["phase"] == "done" and not server.ref_steps, done["view"]["detail"]
    assert len(server.ref_records) == 5 and done["messages"][0]["text"] == question
    link = done["messages"][0]["references"][0]
    assert link["target_sid"] == source and link["generation"] == source_generation
    locate = dict(op="session_preview", session=dest, expected="locate", branch="main",
                  session_generation=destination_generation, at=done["messages"][0]["seq"], text=json.dumps(link))
    assert lab.ask("agent_session_preview", flow=locate)["flow"]["view"]["generation"] == source_generation
    assert lab.ask("agent_session_preview", flow=dict(locate, session_generation=""))["status"] == "denied"
    assert marker not in json.dumps(remote("agent", dict(op="show", session=dest)))
    assert rpc("session_recent", expected=source)["status"] == "denied"
    for index, packet in enumerate(server.ref_records):
        names = {t["function"]["name"] for t in packet["tools"]}
        assert {"session_search", "session_read", "session_recent"} <= names
        serialized = json.dumps(packet, ensure_ascii=False)
        assert (marker in serialized) == (index > 0) and unrelated not in serialized
        assert source_generation not in serialized and destination_generation not in serialized
        assert question in serialized and source in serialized and base64.b64encode(raw).decode() in serialized
    assert "无法读取" in server.ref_records[-1]["messages"][-1]["content"]
    observed = log.read_text()
    assert "Local session excerpt omitted" in observed
    assert marker not in observed and base64.b64encode(raw).decode() not in observed

    # A restart, a previous transcript, a typed token and an old durable
    # reference record must not give a new model turn access.
    lab.stop()
    lab.start()
    assert lab.ask("agent_references_v2", flow=command)["flow"] == ack
    server.ref_records.clear()
    server.ref_steps = [("session_recent", dict(session=source)), None]
    assert rpc("send", id="manual", text=question)["status"] == "ok"
    assert lab.agent("watch", dest)["view"]["phase"] == "done" and not server.ref_steps
    for packet in server.ref_records:
        assert not any(t["function"]["name"].startswith("session_") for t in packet["tools"])
        assert marker not in json.dumps(packet) and unrelated not in json.dumps(packet)
    assert "unavailable" in server.ref_records[-1]["messages"][-1]["content"]
    assert lab.ask("agent", flow=dict(op="archive", id="archive", session=source))["status"] == "ok"
    assert lab.ask("agent_session_preview", flow=preview)["status"] == "denied"
    assert lab.ask("agent_references_v2", flow=dict(command, id="stale"))["status"] == "denied"
    assert lab.ask("agent", flow=dict(op="delete", session=source, id="gone"))["status"] == "ok"
    again = dict(op="create", session=source, id="open", title=title, folder=str(folder))
    replacement = lab.ask("agent", flow=again)["flow"]
    assert replacement["view"]["generation"] != source_generation
    assert lab.ask("agent", flow=again)["flow"] == replacement
    assert lab.ask("agent_session_preview", flow=preview)["status"] == "denied"
    assert lab.ask("agent_session_preview", flow=locate)["status"] == "denied"
    assert lab.ask("agent_references_v2", flow=dict(command, id="new-run"))["status"] == "denied"
    assert lab.ask("agent_references_v2", flow=command)["flow"] == ack
    assert len(server.ref_records) == 2


def side_chat_scenario(lab, server):
    """The side pane is a local peer, never the host's queue, branch or approval surface."""
    server.scenario_mode = "references"
    server.ref_records, server.ref_steps = [], [None, None]
    hook_log = lab.root / "reference-probe.log.side"
    folder = lab.root / "side-project"
    folder.mkdir()

    def ordinary(**flow):
        return lab.ask("agent", flow=flow)["flow"]

    def side(flow):
        return lab.ask("agent_side_chat_v2", flow=flow)["flow"]

    def remote(flow, op="agent_side_chat_v2"):
        return raw_rpc(lab, dict(op=op, flow=flow), principal="web:viewer", scope="approve_and_send")["flow"]

    def model(view):
        return {key: view[key] for key in ("provider", "model", "thinking", "fast_mode", "zdr")}

    host = ordinary(op="create", session="side-host", id="host", folder=str(folder),
                    initial_model=dict(provider="deepseek", model="deepseek-flash", thinking="high"))["view"]
    peer = ordinary(op="create", session="side-peer", id="peer", folder=str(folder))["view"]
    ordinary(op="create", session="side-outside", id="elsewhere", folder=str(lab.folder))
    assert re.fullmatch(r"[a-f0-9]{32}", host["generation"]) and peer["generation"] != host["generation"]
    bind = dict(host=host["id"], host_branch=host["branch"], host_generation=host["generation"],
                folder=str(folder), root=host["root"])
    show = dict(op="show", session=peer["id"], call="ticket",
                side_chat=dict(bind, target_generation=peer["generation"]))
    assert lab.ask("agent_side_chat", flow=show)["status"] == "invalid"
    assert side(dict(show, side_chat=bind))["status"] == "denied"
    assert ordinary(op="config")["side_chat"] and not remote(dict(op="config"), "agent")["side_chat"]
    assert remote(show)["status"] == "denied" and ordinary(**show)["status"] == "invalid"
    assert side(dict(show, session=host["id"]))["status"] != "ok"
    assert side(dict(show, session="side-outside"))["status"] == "denied"
    current = side(show)
    assert current["status"] == "ok" and current["view"]["id"] == peer["id"]
    assert side(dict(show, after=current["seq"]))["status"] == "invalid"
    assert side(dict(show, at=current["view"]["updated"], after=current["seq"]))["status"] == "unchanged"

    def send(v, text):
        return dict(op="send", session=v["id"], branch=v["branch"], id="once", at=v["updated"], text=text,
                    side_chat=dict(bind, seq=v["seq"], selection=model(v), target_generation=v["generation"]))

    first = send(current["view"], "普通消息")
    assert remote(first)["status"] == "denied" and ordinary(**first)["status"] == "invalid"
    missing = ordinary(op="create", session="side-unavailable", id="unavailable", folder=str(folder),
                       initial_model=dict(provider="qa-missing", model="unavailable"))["view"]
    assert side(send(missing, "模型不可用"))["status"] == "conflict"
    for field in ("host_generation", "target_generation"):
        assert side(dict(first, side_chat=dict(first["side_chat"], **{field: ""})))["status"] == "denied"
    assert side(dict(first, at=first["at"] - 1))["status"] == "conflict"
    assert side(dict(first, text="/skill:test"))["status"] == "invalid"
    assert side(dict(first, op="followup"))["status"] == "invalid"
    assert side(dict(first, side_chat=dict(first["side_chat"], selection=model(host))))["status"] == "conflict"
    saved = folder.rename(lab.root / "side-original")
    folder.mkdir()
    assert side(show)["status"] == side(first)["status"] == "denied"
    folder.rmdir()
    saved.rename(folder)
    assert not hook_log.exists() and not server.ref_records
    assert side(dict(first, text="接管"))["status"] == "conflict"
    assert side(dict(first, text="改为指令"))["status"] == "conflict"
    assert not ordinary(op="show", session=peer["id"])["messages"] and not server.ref_records
    ack = side(first)
    assert ack["status"] == "ok", ack["message"]
    assert lab.agent("watch", peer["id"])["view"]["phase"] == "done"
    assert side(first) == ack and len(server.ref_records) == 1
    assert server.ref_records[0]["messages"][-1]["content"] == "整理后 普通消息"
    assert [m["text"] for m in side(show)["messages"]] == ["整理后 普通消息", "已完成"]
    assert side(dict(first, id="stale"))["status"] == "conflict"
    assert side(dict(first, text="同号异文"))["status"] == "conflict"
    assert hook_log.read_text().splitlines() == ["接管", "改为指令", "普通消息"]

    choice = model(host)
    create = dict(op="create", session="side-new", id="open", expected=host["root"], folder=str(folder),
                  initial_model=choice, side_chat=dict(bind, selection=choice))
    assert ordinary(**create)["status"] == "invalid"
    assert side(dict(create, initial_model=model(peer)))["status"] == "invalid"
    made = side(create)
    assert made["status"] == "ok" and side(create) == made and len(server.ref_records) == 1
    v = made["view"]
    assert v["seq"] > 0 and v["branch"] == "main" and model(v) == choice and v["phase"] == "idle"
    assert re.fullmatch(r"[a-f0-9]{32}", v["generation"]) and v["generation"] != host["generation"]
    second = send(v, "新会话")
    accepted = side(second)
    assert accepted["status"] == "ok" and lab.agent("watch", v["id"])["view"]["phase"] == "done"
    assert not ordinary(op="show", session=host["id"])["messages"]
    lab.stop()
    lab.start()
    assert side(first) == ack and side(create) == made and side(second) == accepted
    assert len(server.ref_records) == 2 and not server.ref_steps and len(hook_log.read_text().splitlines()) == 3

    # A synchronous input callback may annotate the session but must not start an
    # extra turn. Normal commands retain this ability after a rejection or success.
    server.ref_records, server.ref_steps = [], [None] * 4
    turns = lab.root / "reference-probe.log.turns"
    sid = "side-hook"
    view = ordinary(op="create", session=sid, id="hook", folder=str(folder))["view"]
    for text, code, expected in [("side-user", -32001, None), ("main-user", 0, "plugin-user"),
                                 ("side-trigger", -32001, "side-trigger"), ("main-trigger", 0, "plugin-note"),
                                 ("side-note", 0, "side-note")]:
        if text.startswith("side"):
            reply = side(dict(send(view, text), id=text))
        else:
            reply = ordinary(op="send", session=sid, id=text, text=text)
        if expected is None:
            assert reply["status"] == "conflict"
            now = ordinary(op="show", session=sid)
            assert not now["messages"] and now["view"] == view, [m["text"] for m in now["messages"]]
        else:
            assert reply["status"] == "ok", reply["message"]
            view = lab.agent("watch", sid)["view"]
            assert view["phase"] == "done"
            assert server.ref_records[-1]["messages"][-1]["content"] == expected
        assert int(turns.read_text().splitlines()[-1]) == code
    assert len(server.ref_records) == 4 and not server.ref_steps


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
            server.proto_records = {}
            server.scenario_mode = "default"
            build_multi_worker(base, env, server.server_port)
            server.release = threading.Event()
            thread = tls.serve(server)
            try:
                with Lab(base / "bin") as lab:
                    shutil.copy2(base / "worker", lab.bin / "model")
                    shutil.copyfile(cert, lab.home / "trusted.crt")
                    scenario(lab, server)
                    image_scenario(lab, server)
                    reference_scenario(lab, server)
                    side_chat_scenario(lab, server)
            finally:
                server.release.set()
                server.shutdown()
                thread.join(3)
                assert not thread.is_alive()
    print("ok • loopback TLS multi-protocol tools & images (DeepSeek/OpenAI/Anthropic/Gemini), session references, side chat, auto git rewind, live runner, swarm dispatch/rework & cron auto-wake")


if __name__ == "__main__":
    check()
