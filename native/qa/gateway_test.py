#!/usr/bin/python3
"""End-to-end M14 test for the compiled Blood `gateway` binary + real `service`:
- Default OFF (refuses launch without --enable) and refuses non-loopback --host 0.0.0.0
- Strictly binds 127.0.0.1 only
- Unpaired request rejected (401)
- 120s single-use pairing code works once; replay rejected (401)
- Readonly device can view sessions/SSE, cannot mutate/approve (403_scope)
- CSRF & Origin checks reject missing CSRF or evil Origin (403)
- approve_and_send device talks through private Unix Socket to core service & dual-client idempotency holds
- SSE cursor catch-up works, instant revoke terminates access (401), shutdown leaves zero listening ports
"""
import json
from pathlib import Path
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request

from service_test import Lab, frame, receive


def raw_rpc(lab, request, principal="", scope=""):
    ep = json.loads((lab.home / "endpoint.json").read_text())
    env = {"v": ep["v"], "token": ep["token"], "request": request, "principal": principal, "scope": scope}
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(5)
        s.connect(ep["socket"])
        s.sendall(frame(json.dumps(env, ensure_ascii=False).encode("utf-8")))
        return receive(s)


def http_req(url, method="GET", body=None, headers=None):
    data = json.dumps(body).encode() if body is not None else None
    hdrs = dict(headers or {})
    if data is not None:
        hdrs.setdefault("Content-Type", "application/json")
    req = urllib.request.Request(url, data=data, method=method, headers=hdrs)
    try:
        with urllib.request.urlopen(req, timeout=5) as r:
            return r.status, r.headers.get("Content-Type", ""), r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("Content-Type", ""), e.read().decode()


def check(bindir):
    gw_bin = bindir / "gateway"
    assert gw_bin.is_file(), f"missing gateway binary at {gw_bin}"

    # 1. Default OFF and non-loopback bind MUST fail with exit code 2!
    p_off = subprocess.run([str(gw_bin)], capture_output=True, timeout=5)
    assert p_off.returncode == 2, p_off.returncode
    p_any = subprocess.run([str(gw_bin), "--enable", "--host", "0.0.0.0"], capture_output=True, timeout=5)
    assert p_any.returncode == 2, p_any.returncode

    with Lab(bindir) as lab:
        with subprocess.Popen(
            [str(gw_bin), "--enable", "--port", "0", "--lan-origin", "https://mac.local:8443"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, cwd=lab.root, env=lab.env
        ) as proc:
            try:
                ready = json.loads(proc.stdout.readline())
                assert ready["status"] == "listening" and ready["host"] == "127.0.0.1", ready
                port = ready["port"]
                admin = ready["admin_token"]
                base = f"http://127.0.0.1:{port}"

                # 2. Serves lightweight zero-external-dep HTML & health; slowloris client does NOT block gateway!
                st, ct, html = http_req(f"{base}/")
                assert st == 200 and "text/html" in ct and "AmazMe" in html
                for needle in ("prefers-color-scheme", "待处理抽屉", "交付成果", "验收报告", "amazme-view", "继续运行", "checkQueryPair"):
                    assert needle in html, f"missing mobile roaming landmark: {needle}"
                assert "cdn." not in html and "https://unpkg" not in html
                st, _, _ = http_req(f"{base}/api/sessions")
                assert st == 401

                slow = socket.create_connection(("127.0.0.1", port), timeout=5)
                slow.sendall(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n")
                try:
                    # While slow client holds an incomplete HTTP request open, normal requests still succeed immediately!
                    st_h, _, _ = http_req(f"{base}/health")
                    assert st_h == 200, st_h
                finally:
                    slow.close()

                # 3. Issue readonly & approve_and_send pairing codes via admin API
                st, _, ro_code_body = http_req(f"{base}/admin/pair", "POST", {"scope": "readonly", "device_name": "Phone"},
                                               {"Authorization": f"Bearer {admin}"})
                assert st == 200, ro_code_body
                ro_code = json.loads(ro_code_body)["code"]

                st, _, rw_code_body = http_req(f"{base}/admin/pair", "POST", {"scope": "approve_and_send", "device_name": "iPad"},
                                               {"Authorization": f"Bearer {admin}"})
                assert st == 200, rw_code_body
                rw_code = json.loads(rw_code_body)["code"]

                # Evil Origin rejected even on /api/pair (including .ts.net path/userinfo bypasses)!
                for bad_origin in ("https://evil.com/.ts.net", "http://127.0.0.1:80@evil.com", "https://evil.example"):
                    st_po, _, b_po = http_req(f"{base}/api/pair", "POST", {"code": ro_code}, {"Origin": bad_origin})
                    assert st_po == 403 and "403_origin" in b_po, (bad_origin, st_po, b_po)

                # Redeem once succeeds, replay fails!
                st, _, ro_dev_s = http_req(f"{base}/api/pair", "POST", {"code": ro_code})
                assert st == 200, ro_dev_s
                ro_dev = json.loads(ro_dev_s)
                st_replay, _, _ = http_req(f"{base}/api/pair", "POST", {"code": ro_code})
                assert st_replay == 401

                st, _, rw_dev_s = http_req(f"{base}/api/pair", "POST", {"code": rw_code}, {"Origin": "https://mac.local:8443"})
                assert st == 200, rw_dev_s
                rw_dev = json.loads(rw_dev_s)

                # 4. Readonly device can list sessions & read one-shot SSE, CANNOT create/send/approve!
                st, _, sess = http_req(f"{base}/api/sessions", headers={"Authorization": f"Bearer {ro_dev['token']}"})
                assert st == 200 and json.loads(sess)["status"] == "ok", sess
                st, ct, sse = http_req(f"{base}/api/events?after=0&once=1", headers={"Authorization": f"Bearer {ro_dev['token']}"})
                assert st == 200 and "text/event-stream" in ct and "event: snapshot" in sse, sse
                st, _, ro_mut = http_req(
                    f"{base}/api/agent", "POST",
                    {"op": "create", "id": "ro-try", "session": "s-ro", "folder": str(lab.folder)},
                    {"Authorization": f"Bearer {ro_dev['token']}", "X-AmazMe-CSRF": ro_dev["csrf"], "Origin": "https://mac.ts.net"}
                )
                assert st == 403 and "403_scope" in ro_mut, (st, ro_mut)

                # 5. Evil Origin (incl. bypass tricks) & wrong CSRF rejected even for approve_and_send device!
                for bad_origin in ("https://evil.example", "https://evil.com/.ts.net", "http://127.0.0.1:80@evil.com"):
                    st_org, _, b_org = http_req(
                        f"{base}/api/agent", "POST",
                        {"op": "create", "id": "bad-org", "session": "s-org", "folder": str(lab.folder)},
                        {"Authorization": f"Bearer {rw_dev['token']}", "X-AmazMe-CSRF": rw_dev["csrf"], "Origin": bad_origin}
                    )
                    assert st_org == 403 and "403_origin" in b_org, (bad_origin, st_org, b_org)
                st_csrf, _, b_csrf = http_req(
                    f"{base}/api/agent", "POST",
                    {"op": "create", "id": "bad-csrf", "session": "s-csrf", "folder": str(lab.folder)},
                    {"Authorization": f"Bearer {rw_dev['token']}", "X-AmazMe-CSRF": "wrong", "Origin": "https://mac.ts.net"}
                )
                assert st_csrf == 403 and "403_csrf" in b_csrf, (st_csrf, b_csrf)

                # 6. Open a TRUE live long-lived SSE stream for rw_dev, receive live update, then verify instant revoke breaks active SSE!
                sse_sock = socket.create_connection(("127.0.0.1", port), timeout=5)
                sse_sock.settimeout(3)
                try:
                    sse_req = (
                        f"GET /api/events?after=0 HTTP/1.1\r\n"
                        f"Host: 127.0.0.1:{port}\r\n"
                        f"Authorization: Bearer {rw_dev['token']}\r\n"
                        f"Origin: https://mac.ts.net\r\n\r\n"
                    ).encode()
                    sse_sock.sendall(sse_req)
                    init_buf = b""
                    while b"event: auth\n" not in init_buf:
                        chunk = sse_sock.recv(4096)
                        assert chunk, "SSE closed before initial auth event"
                        init_buf += chunk
                    assert b"text/event-stream" in init_buf and b"event: snapshot" in init_buf, init_buf

                    # Legitimate approve_and_send mutation proxies to real core service & pushes live SSE `event: update`!
                    create_cmd = {"op": "create", "id": "web-c1", "session": "web-s1", "folder": str(lab.folder), "title": "移动漫游任务"}
                    hdrs = {"Authorization": f"Bearer {rw_dev['token']}", "X-AmazMe-CSRF": rw_dev["csrf"], "Origin": "https://mac.ts.net"}
                    st1, _, r1 = http_req(f"{base}/api/agent", "POST", create_cmd, hdrs)
                    assert st1 == 200 and json.loads(r1)["flow"]["status"] == "ok", r1
                    # Replay same idempotent command from local Unix Socket client -> identical receipt!
                    local_dup = lab.ask("agent", flow=create_cmd)["flow"]
                    assert local_dup["seq"] == json.loads(r1)["flow"]["seq"]

                    upd_buf = b""
                    while b"event: update\n" not in upd_buf:
                        chunk = sse_sock.recv(4096)
                        assert chunk, "SSE closed before update event"
                        upd_buf += chunk

                    # 6b. Mac/CLI direct mutation on core service immediately wakes IDLE Web SSE via live `watch`!
                    mac_cmd = {"op": "create", "id": "mac-c1", "session": "mac-s1", "folder": str(lab.folder), "title": "桌面端发起"}
                    assert lab.ask("agent", flow=mac_cmd)["flow"]["status"] == "ok"
                    mac_upd = b""
                    while b"event: update\n" not in mac_upd:
                        chunk = sse_sock.recv(4096)
                        assert chunk, "SSE closed before Mac/CLI live watch update"
                        mac_upd += chunk

                    # 6c. Core service restart -> gateway cleanly reconnects watch & forwards subsequent Mac/CLI mutation!
                    lab.crash()
                    lab.start()
                    time.sleep(0.45)
                    # Drain any reconnect catch-up update, then trigger a fresh Mac/CLI mutation.
                    sse_sock.settimeout(0.2)
                    try:
                        while sse_sock.recv(4096):
                            pass
                    except socket.timeout:
                        pass
                    sse_sock.settimeout(4)
                    mac_ren = {"op": "rename", "id": "mac-r1", "session": "mac-s1", "title": "重启后桌面更新"}
                    assert lab.ask("agent", flow=mac_ren)["flow"]["status"] == "ok"
                    post_restart_upd = b""
                    while b"event: update\n" not in post_restart_upd:
                        chunk = sse_sock.recv(4096)
                        assert chunk, "SSE closed before post-restart Mac/CLI update"
                        post_restart_upd += chunk

                    # 6d. Core service direct principal enforcement (zero bypass even if gateway were buggy!)
                    for bad_req in (
                        {"op": "shutdown"},
                        {"op": "agent", "flow": {"op": "approve", "id": "direct-app", "session": "mac-s1", "call": "c1", "seal": "s1"}},
                        {"op": "agent", "flow": {"op": "send", "id": "direct-send", "session": "mac-s1", "text": "bypass"}},
                        {"op": "agent", "flow": {"op": "create", "id": "direct-cr", "session": "ro-bypass", "folder": str(lab.folder)}},
                    ):
                        res = raw_rpc(lab, bad_req, principal="web:ro-phone", scope="readonly")
                        assert res["status"] == "denied", (bad_req, res)
                    # `approve` scope allows only approval/control ops; refuses send/set_policy/schedule_save directly in core service!
                    for bad_app in (
                        {"op": "agent", "flow": {"op": "send", "id": "ap-send", "session": "mac-s1", "text": "escalate"}},
                        {"op": "agent", "flow": {"op": "set_policy", "id": "ap-pol", "session": "mac-s1", "text": '{"mode":"full_auto"}'}},
                        {"op": "agent", "flow": {"op": "schedule_save", "id": "ap-sch", "session": "mac-s1", "text": "{}"}},
                    ):
                        res = raw_rpc(lab, bad_app, principal="web:ap-phone", scope="approve")
                        assert res["status"] == "denied", (bad_app, res)
                    # Even `approve_and_send` refuses local privilege escalation (set_policy/schedule_save/bg_write) directly in core service!
                    for bad_rw in (
                        {"op": "agent", "flow": {"op": "set_policy", "id": "rw-pol", "session": "mac-s1", "text": '{"mode":"full_auto"}'}},
                        {"op": "agent", "flow": {"op": "schedule_save", "id": "rw-sch", "session": "mac-s1", "text": "{}"}},
                        {"op": "agent", "flow": {"op": "bg_write", "id": "rw-bg", "session": "mac-s1", "call": "b1", "text": "ls\n"}},
                    ):
                        res = raw_rpc(lab, bad_rw, principal="web:rw-phone", scope="approve_and_send")
                        assert res["status"] == "denied", (bad_rw, res)
                    # Verify per-device audit principal recorded directly in core policy_audit!
                    # Also perform a legitimate web rename on mac-s1 to confirm allowed web principal audit.
                    st_ren, _, r_ren = http_req(
                        f"{base}/api/agent", "POST",
                        {"op": "rename", "id": "web-ren1", "session": "mac-s1", "title": "远程重命名"},
                        hdrs
                    )
                    assert st_ren == 200 and json.loads(r_ren)["flow"]["status"] == "ok", r_ren
                    audits = json.loads(lab.ask("agent", flow={"op": "policy_audit", "session": "mac-s1"})["flow"]["content"])
                    assert any(a["action"] == "principal:web:ro-phone:op:approve" and a["decision"] == "deny" for a in audits), audits
                    assert any(a["action"] == f"principal:web:{rw_dev['device_id']}:op:rename" and a["decision"] == "allow" for a in audits), audits

                    # Admin devices endpoint lists paired devices without leaking secrets!
                    st_devs, _, devs_body = http_req(f"{base}/admin/devices", headers={"Authorization": f"Bearer {admin}"})
                    assert st_devs == 200 and rw_dev["device_id"] in devs_body and rw_dev["token"] not in devs_body, devs_body

                    # 7. Instant revocation immediately breaks the ACTIVE open SSE socket!
                    st_rev, _, _ = http_req(f"{base}/admin/revoke", "POST", {"device_id": rw_dev["device_id"]},
                                            {"Authorization": f"Bearer {admin}"})
                    assert st_rev == 200
                    tail = b""
                    while True:
                        chunk = sse_sock.recv(4096)
                        if not chunk:
                            break
                        tail += chunk
                    assert b"event: revoked" in tail, tail
                finally:
                    sse_sock.close()

                st_after, _, _ = http_req(f"{base}/api/sessions", headers={"Authorization": f"Bearer {rw_dev['token']}"})
                assert st_after == 401
                st_sse_after, _, _ = http_req(f"{base}/api/events?after=1&once=1", headers={"Authorization": f"Bearer {rw_dev['token']}"})
                assert st_sse_after == 401

                # 8. Shutdown gateway and verify zero listening port remains!
                st_sd, _, _ = http_req(f"{base}/admin/shutdown", "POST", {}, {"Authorization": f"Bearer {admin}"})
                assert st_sd == 200
                assert proc.wait(timeout=5) == 0
                with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
                    assert sock.connect_ex(("127.0.0.1", port)) != 0
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    proc.wait(timeout=5)
    print("ok • M14 loopback-only Web Gateway, single-use pairing, CSRF/Origin/scope guards, SSE catch-up, instant revoke and zero port on stop")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
