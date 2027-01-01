#!/usr/bin/python3
"""Verify multi-protocol streaming (OpenAI Chat/Responses, Anthropic, Gemini) and
read-only balance queries against a disposable loopback TLS server.

Zero real keys, zero network calls, zero paid API usage.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import ssl
import subprocess
import tempfile
import threading

import transport_test as tls


TOKEN = "m8-loopback-secret-token"


class MultiHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.connection.settimeout(5)
        self.server.records.append(("GET", self.path, dict(self.headers)))
        if self.path == "/balance/redirect":
            self.send_response(302)
            self.send_header("Location", "/other")
            self.end_headers()
            return
        if self.path == "/balance/limit":
            self.send_response(429)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"error":"rate"}')
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.end_headers()
        self.wfile.write(b'{"balance_infos":[{"currency":"CNY","total_balance":"42.50"}]}')

    def do_POST(self):
        self.connection.settimeout(5)
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        body = json.loads(raw)
        self.server.records.append(("POST", self.path, dict(self.headers), body))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.end_headers()
        if self.path == "/v1/responses":
            assert self.headers.get("Authorization") == "Bearer " + TOKEN
            assert self.headers.get("x-cmd-zdr") == "1"
            assert body.get("service_tier") == "priority"
            self.wfile.write(
                b'data: {"type":"response.output_text.delta","delta":"GPT5-OK"}\r\n\r\n'
                b'data: {"type":"response.completed","response":{"usage":{"input_tokens":30,"output_tokens":6,"input_tokens_details":{"cached_tokens":10}}}}\r\n\r\n'
            )
        elif self.path == "/v1/messages":
            assert self.headers.get("x-api-key") == TOKEN
            assert self.headers.get("anthropic-version") == "2023-06-01"
            if body.get("model") == "claude-tool-zero":
                self.wfile.write(
                    b'data: {"type":"message_start","message":{"usage":{"input_tokens":12}}}\r\n\r\n'
                    b'data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tu-1","name":"git_status","input":{}}}\r\n\r\n'
                    b'data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":4}}\r\n\r\n'
                    b'data: {"type":"message_stop"}\r\n\r\n'
                )
            else:
                self.wfile.write(
                    b'data: {"type":"message_start","message":{"usage":{"input_tokens":40,"cache_read_input_tokens":20,"cache_creation_input_tokens":5}}}\r\n\r\n'
                    b'data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"CLAUDE-OK"}}\r\n\r\n'
                    b'data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":8}}\r\n\r\n'
                    b'data: {"type":"message_stop"}\r\n\r\n'
                )
        elif self.path.startswith("/v1beta/models/"):
            assert self.headers.get("x-goog-api-key") == TOKEN
            if "tool" in self.path:
                self.wfile.write(
                    b'data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"read","args":{"path":"demo.txt"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":15,"candidatesTokenCount":6}}\r\n\r\n'
                )
            else:
                self.wfile.write(
                    b'data: {"candidates":[{"content":{"parts":[{"text":"GEMINI-OK"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":25,"candidatesTokenCount":9,"cachedContentTokenCount":12}}\r\n\r\n'
                )
        else:
            self.wfile.write(
                b'data: {"choices":[{"delta":{"content":"CHAT-OK"}}]}\r\n\r\n'
                b'data: {"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":4}}\r\n\r\n'
                b'data: [DONE]\r\n\r\n'
            )


def build_worker(base, env):
    pinned = tls.NATIVE.parent / ".blood/toolchains/0.0.30/blood"
    compiler = shutil.which(os.environ.get("BLOOD", str(pinned))) or shutil.which("blood")
    assert compiler
    pkg = base / "model"
    pkg.mkdir()
    for p in (tls.NATIVE / "model").glob("*.blood"):
        shutil.copyfile(p, pkg / p.name)
    (base / "workspace.blood").write_text('Workspace {\n toolchain: "0.0.30"\n members: ["model"]\n}\n')
    (base / "package.lock").write_text("Lock { deps: [] }\n")
    tp = pkg / "transport.blood"
    src = tp.read_text()
    anchor = 'check_curl(Transport.body(h, CURLOPT_URL, u.view_of()))?'
    assert src.count(anchor) == 1
    src = src.replace(anchor, anchor + '\n        check_curl(Transport.string(h, 10065, c"trusted.crt"))?')
    tp.write_text(src)
    for args in (["load", ".", "--frozen"], ["build", "model.main", "--offline", "--frozen", "-o", "worker"]):
        subprocess.run([compiler, *args], cwd=base, env=env, check=True, timeout=100)


def run_req(base, env, payload):
    raw = (json.dumps(payload, ensure_ascii=False) + "\n").encode()
    p = subprocess.run([base / "worker", str(os.getpid())], input=raw, cwd=base, env=env,
                       capture_output=True, timeout=8)
    assert p.returncode == 0, (p.returncode, p.stderr)
    assert TOKEN.encode() not in p.stdout + p.stderr
    return [json.loads(line) for line in p.stdout.splitlines()][-1]


def check():
    with tempfile.TemporaryDirectory(prefix="am-providers-", dir="/tmp") as tmp:
        base = Path(tmp).resolve() / "case"
        base.mkdir()
        env = dict(HOME=str(base), TMPDIR=str(base), PATH="/usr/bin:/bin:/usr/sbin:/sbin",
                   BLOOD_DB=str(base.parent / "db"), BLOOD_CACHE_DIR=str(base.parent / "cache"),
                   BLOOD_THREADS="3", BLOOD_JOBS="3", GIT_TERMINAL_PROMPT="0")
        cert, key = tls.certificate(base, env, "server", "127.0.0.1")
        shutil.copyfile(cert, base / "trusted.crt")
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(cert, key)
        with ThreadingHTTPServer(("127.0.0.1", 0), MultiHandler) as server:
            server.socket = ctx.wrap_socket(server.socket, server_side=True)
            server.records = []
            build_worker(base, env)
            thread = threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True)
            thread.start()
            port = server.server_port
            try:
                # 1. OpenAI Responses + Fast + ZDR
                r1 = run_req(base, env, {
                    "protocol": "openai_responses", "url": f"https://127.0.0.1:{port}/v1/responses",
                    "key": TOKEN, "zdr": True,
                    "body": json.dumps({"model": "gpt-5", "stream": True, "service_tier": "priority",
                                        "input": [{"role": "user", "content": [{"type": "input_text", "text": "hi"}]}]})
                })
                assert r1["kind"] == "done" and r1["text"] == "GPT5-OK" and r1["cached"] == 10, r1

                # 2. Anthropic Messages + cache read/write
                r2 = run_req(base, env, {
                    "protocol": "anthropic", "url": f"https://127.0.0.1:{port}/v1/messages",
                    "key": TOKEN,
                    "body": json.dumps({"model": "claude-sonnet-4-5", "stream": True, "max_tokens": 64,
                                        "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}]}]})
                })
                assert r2["kind"] == "done" and r2["text"] == "CLAUDE-OK" and r2["cached"] == 20 and r2["cache_write"] == 5, r2

                # 3. Gemini SSE
                r3 = run_req(base, env, {
                    "protocol": "gemini", "url": f"https://127.0.0.1:{port}/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse",
                    "key": TOKEN,
                    "body": json.dumps({"contents": [{"role": "user", "parts": [{"text": "hi"}]}]})
                })
                assert r3["kind"] == "done" and r3["text"] == "GEMINI-OK" and r3["cached"] == 12, r3

                # 4. Read-only balance query + redirect blocked + 429 rate limit
                b_ok = run_req(base, env, {"protocol": "deepseek", "mode": "balance", "url": f"https://127.0.0.1:{port}/balance/ok", "key": TOKEN})
                assert b_ok["kind"] == "done" and "42.50" in b_ok["text"], b_ok
                b_redir = run_req(base, env, {"protocol": "deepseek", "mode": "balance", "url": f"https://127.0.0.1:{port}/balance/redirect", "key": TOKEN})
                assert b_redir["kind"] == "error" and b_redir["code"] == "http", b_redir
                b_lim = run_req(base, env, {"protocol": "deepseek", "mode": "balance", "url": f"https://127.0.0.1:{port}/balance/limit", "key": TOKEN})
                assert b_lim["kind"] == "error" and b_lim["code"] == "rate_limit", b_lim

                # 5. Disallowed external hosts, SSRF userinfo bypass & non-local plaintext HTTP rejected before connecting!
                for bad_url in (
                    "https://evil.example.com/v1/chat/completions",
                    "https://127.0.0.1:443@evil.example.com/v1/chat/completions",
                    f"http://127.0.0.1:{port}/v1/chat/completions",
                ):
                    bad = run_req(base, env, {"protocol": "openai", "url": bad_url, "key": TOKEN,
                                              "body": json.dumps({"model": "gpt-5", "stream": True, "messages": [{"role": "user", "content": "hi"}]})})
                    assert bad["kind"] == "error" and bad["code"] == "input", (bad_url, bad)

                # 6. Gemini functionCall preserves JSON arguments; Anthropic 0-arg tool_use defaults cleanly to "{}"!
                g_tool = run_req(base, env, {
                    "protocol": "gemini", "url": f"https://127.0.0.1:{port}/v1beta/models/gemini-tool:streamGenerateContent?alt=sse",
                    "key": TOKEN,
                    "body": json.dumps({"contents": [{"role": "user", "parts": [{"text": "read demo"}]}]})
                })
                assert g_tool["kind"] == "done" and g_tool["finish"] == "tool_calls", g_tool
                assert json.loads(g_tool["calls"][0]["arguments"]) == {"path": "demo.txt"}, g_tool

                a_tool = run_req(base, env, {
                    "protocol": "anthropic", "url": f"https://127.0.0.1:{port}/v1/messages",
                    "key": TOKEN,
                    "body": json.dumps({"model": "claude-tool-zero", "stream": True, "max_tokens": 64,
                                        "messages": [{"role": "user", "content": [{"type": "text", "text": "status"}]}]})
                })
                assert a_tool["kind"] == "done" and a_tool["finish"] == "tool_calls" and a_tool["calls"][0]["arguments"] == "{}", a_tool
            finally:
                server.shutdown()
                thread.join(3)
    print("ok • multi-protocol TLS (OpenAI Responses+Fast+ZDR, Anthropic, Gemini) and read-only balance checks")


if __name__ == "__main__":
    check()
