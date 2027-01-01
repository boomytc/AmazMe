#!/usr/bin/python3
"""Exercise the model worker against a disposable local TLS server.

Compile a private copy with only the endpoint, CA file and test deadline
changed. Shipping binaries accept none of these options. No real key, host,
trust-store edit, or paid model call is involved.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import select
import shutil
import ssl
import subprocess
import tempfile
import threading


NATIVE = Path(__file__).resolve().parents[1]
TEXT = "逐字检查✓"
BODY = dict(model="deepseek-flash", stream=True, stream_options={"include_usage": True},
            messages=[{"role": "user", "content": "中文示例 " * 5000}])
POST = json.dumps(BODY, ensure_ascii=False).encode()
TOKEN = "isolated-probe-value"
PAYLOAD = (json.dumps({"key": TOKEN, "body": POST.decode()}, ensure_ascii=False) + "\n").encode()


def frame(obj):
    return ("data: " + json.dumps(obj, ensure_ascii=False) + "\r\n\r\n").encode()


def delta(text):
    return frame({"choices": [{"delta": {"content": text}}]})


def serve(server):
    server.records = []
    server.mode = "good"
    thread = threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True)
    thread.start()
    return thread


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        self.connection.settimeout(6)
        data = self.rfile.read(int(self.headers["Content-Length"]))
        ok = (self.path == "/chat/completions" and data == POST
              and self.headers.get("Content-Type") == "application/json"
              and self.headers.get("Accept") == "text/event-stream"
              and self.headers.get("Authorization") == "Bearer " + TOKEN)
        mode = self.server.mode
        self.server.records.append((mode, ok))
        code = {"auth": 401, "redirect": 307, "limit": 429}.get(mode, 200)
        self.send_response(code)
        self.send_header("Content-Type", "text/event-stream-extra" if mode == "mime"
                         else "TEXT/EVENT-STREAM; charset=UTF-8")
        if mode == "redirect":
            self.send_header("Location", "/wrong")
        self.end_headers()
        try:
            if mode == "stall":
                self.server.release.wait(8)
            elif code != 200:
                self.wfile.write(b"private-error-detail")
            elif mode == "cut":
                part = {"index": 0, "id": "partial", "type": "function",
                        "function": {"name": "edit", "arguments": '{"path":"a"}'}}
                self.wfile.write(frame({"choices": [{"delta": {"tool_calls": [part]},
                                                      "finish_reason": "tool_calls"}]}))
            elif mode == "malformed":
                self.wfile.write(b"data: {bad}\r\n\r\n")
            else:
                # Split a UTF-8 character. Deliver the rest as one large burst.
                start = delta(TEXT)
                n = start.index(TEXT.encode()) + 1
                self.wfile.write(start[:n])
                self.wfile.write(start[n:])
                if mode == "preview":
                    self.server.preview.wait(5)
                end = frame({"choices": [{"delta": {}, "finish_reason": "stop"}],
                             "usage": {"prompt_tokens": 12, "completion_tokens": 7}})
                self.wfile.write(delta(TEXT * 10) * 480 + end + b"data: [DONE]\r\n\r\n")
        except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
            pass


def certificate(base, env, name, address):
    cfg = base / (name + ".cnf")
    key = base / (name + ".key")
    cert = base / (name + ".crt")
    cfg.write_text("[req]\ndistinguished_name=dn\nprompt=no\nx509_extensions=san\n"
                   "[dn]\nCN=local-test\n[san]\nbasicConstraints=critical,CA:true\n"
                   f"subjectAltName=IP:{address}\nextendedKeyUsage=serverAuth\n")
    subprocess.run(["/usr/bin/openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                    "-days", "1", "-keyout", key, "-out", cert, "-config", cfg],
                   check=True, cwd=base, env=env, capture_output=True, timeout=30)
    return cert, key


def build(base, env, port):
    pinned = NATIVE.parent / ".blood/toolchains/0.0.30/blood"
    compiler = shutil.which(os.environ.get("BLOOD", str(pinned))) or shutil.which("blood")
    if not compiler:
        raise SystemExit("Set BLOOD to the Blood 0.0.30 compiler")
    package = base / "model"
    package.mkdir()
    for path in (NATIVE / "model").glob("*.blood"):
        shutil.copyfile(path, package / path.name)
    (base / "workspace.blood").write_text('Workspace {\n toolchain: "0.0.30"\n members: ["model"]\n}\n')
    (base / "package.lock").write_text("Lock { deps: [] }\n")
    path = package / "transport.blood"
    data = path.read_text()
    fixed = 'check_curl(Transport.string(h, CURLOPT_URL, c"https://api.deepseek.com/chat/completions"))?'
    assert data.count(fixed) == 1
    data = data.replace(fixed,
                        f'check_curl(Transport.string(h, CURLOPT_URL, c"https://127.0.0.1:{port}/chat/completions"))?\n'
                        '    check_curl(Transport.string(h, 10065, c"trusted.crt"))?')
    assert "api.deepseek.com" not in data
    path.write_text(data)
    source = package / "main.blood"
    source.write_text(source.read_text().replace("TOTAL_MS: u64 = 240_000", "TOTAL_MS: u64 = 2500"))
    for args in (["load", ".", "--frozen"], ["build", "model.main", "--offline", "--frozen", "-o", "worker"]):
        subprocess.run([compiler, *args], cwd=base, env=env, check=True, timeout=100)


def probe(base, env, server, mode, expected, payload=PAYLOAD):
    server.mode = mode
    before = len(server.records)
    p = subprocess.run([base / "worker", str(os.getpid())], input=payload, timeout=8, cwd=base,
                       env=env, capture_output=True)
    assert p.returncode == 0, (mode, p.returncode, p.stderr[:120])
    assert TOKEN.encode() not in p.stdout + p.stderr and b"private-error-detail" not in p.stdout + p.stderr
    rows = [json.loads(line) for line in p.stdout.splitlines()]
    assert rows and rows[-1]["kind"] == ("error" if expected else "done"), (mode, len(rows), rows[-1]["code"] if rows else None)
    result = rows[-1]
    assert result["code"] == expected, (mode, result["code"], result["status"])
    if expected in ("input", "tls"):
        assert len(server.records) == before
    else:
        assert server.records[before:] == [(mode, True)]
    if expected:
        assert not result["calls"] and not result["text"]
    else:
        assert result["status"] == 200 and result["finish"] == "stop" and result["usage"]
        assert (result["prompt"], result["completion"]) == (12, 7)
        assert result["text"] == TEXT * 4801
    print("ok", mode, expected or len(result["text"].encode()), flush=True)


def preview(base, env, server):
    server.mode = "preview"
    before = len(server.records)
    with subprocess.Popen([base / "worker", str(os.getpid())], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, cwd=base, env=env) as worker:
        try:
            worker.stdin.write(PAYLOAD)
            worker.stdin.flush()
            assert select.select([worker.stdout], [], [], 2)[0], "no preview before release"
            first = worker.stdout.readline()
            assert json.loads(first) == {"kind": "text", "text": TEXT}
            assert worker.poll() is None
            server.preview.set()
            rest, err = worker.communicate(timeout=6)
            assert worker.returncode == 0 and not err
            assert json.loads(rest.splitlines()[-1])["text"] == TEXT * 4801
            assert server.records[before:] == [("preview", True)]
        finally:
            server.preview.set()
            if worker.poll() is None:
                worker.kill()
    print("ok preview before response completed", flush=True)


def check():
    with tempfile.TemporaryDirectory(prefix="am-transport-", dir="/tmp") as tmp:
        base = Path(tmp).resolve() / "case"
        base.mkdir()
        env = dict(HOME=str(base), TMPDIR=str(base), PATH="/usr/bin:/bin:/usr/sbin:/sbin",
                   BLOOD_DB=str(base.parent / "db"), BLOOD_CACHE_DIR=str(base.parent / "cache"), BLOOD_THREADS="3",
                   BLOOD_JOBS="3", GIT_TERMINAL_PROMPT="0", GIT_CONFIG_NOSYSTEM="1",
                   GIT_CONFIG_GLOBAL="/dev/null")
        good = certificate(base, env, "server", "127.0.0.1")
        other = certificate(base, env, "other", "127.0.0.2")
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(*good)
        with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            server.socket = ctx.wrap_socket(server.socket, server_side=True)
            build(base, env, server.server_port)
            server.release = threading.Event()
            server.preview = threading.Event()
            thread = serve(server)
            try:
                # A worker presented with the wrong service PID must not
                # connect or release a provider frame, even with valid input.
                orphan = subprocess.run([base / "worker", str(os.getpid() + 1)], input=PAYLOAD, timeout=5,
                                        cwd=base, env=env, capture_output=True)
                assert orphan.returncode == 5 and not orphan.stdout and not server.records
                shutil.copyfile(other[0], base / "trusted.crt")
                probe(base, env, server, "untrusted", "tls")
                ctx.load_cert_chain(*other)
                probe(base, env, server, "wrong-host", "tls")
                ctx.load_cert_chain(*good)
                shutil.copyfile(good[0], base / "trusted.crt")
                preview(base, env, server)
                for mode, expected in [("good", ""), ("cut", "truncated"), ("mime", "protocol"),
                                       ("malformed", "protocol"), ("auth", "auth"),
                                       ("limit", "rate_limit"), ("redirect", "http"), ("stall", "timeout")]:
                    probe(base, env, server, mode, expected)
                probe(base, env, server, "invalid", "input", PAYLOAD.replace(TOKEN.encode(), b"bad\\nheader"))
            finally:
                server.release.set()
                server.shutdown()
                thread.join(3)
                assert not thread.is_alive()


if __name__ == "__main__":
    check()
