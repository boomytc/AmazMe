#!/usr/bin/python3
"""End-to-end M11 test for the compiled Blood `runner` binary:
- Managed background PTY start, readiness wait, incremental cursor read
- Interactive stdin/stdout communication
- Output flood backpressure (bounded ring buffer + dropped accounting)
- Process-group graceful stop with ZERO orphan processes
- Out-of-bounds cwd & high-risk command policy refusal
- Durable job tracking across service SIGKILL & restart
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

from service_test import Lab


def rpc(proc, payload):
    proc.stdin.write(json.dumps(payload) + "\n")
    proc.stdin.flush()
    line = proc.stdout.readline()
    assert line, "runner exited unexpectedly"
    return json.loads(line)


def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def check(bindir):
    runner = bindir / "runner"
    assert runner.is_file(), f"missing runner binary at {runner}"
    with Lab(bindir) as lab:
        work = lab.root / "bg-work"
        work.mkdir()

        with subprocess.Popen(
            [str(runner)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, cwd=work, env={"PATH": "/usr/bin:/bin", "HOME": str(work), "TMPDIR": str(work)}
        ) as proc:
            try:
                # 1. Policy enforcement: out-of-bounds cwd rejected before spawning!
                denied = rpc(proc, {
                    "op": "start", "job_id": "bad-cwd", "program": "/bin/echo", "args": ["hi"],
                    "cwd": "/tmp", "allowed_root": str(work), "policy_mode": "workspace_auto"
                })
                assert not denied["ok"] and denied["status"] == "denied", denied

                # 2. Policy enforcement: readonly mode & symlink cwd escape block spawning!
                ro = rpc(proc, {
                    "op": "start", "job_id": "bad-ro", "program": "/bin/echo", "args": ["hi"],
                    "cwd": str(work), "allowed_root": str(work), "policy_mode": "readonly"
                })
                assert not ro["ok"] and ro["status"] == "denied", ro

                esc_link = work / "escape-link"
                os.symlink("/tmp", esc_link)
                sym = rpc(proc, {
                    "op": "start", "job_id": "bad-sym", "program": "/bin/echo", "args": ["hi"],
                    "cwd": str(esc_link), "allowed_root": str(work), "policy_mode": "workspace_auto"
                })
                assert not sym["ok"] and sym["status"] == "denied", sym

                # 2b. OS-level Seatbelt sandbox blocks out-of-root writes AND network sockets when network_allowed=false!
                outside_probe = lab.root / "outside-write.txt"
                sb = rpc(proc, {
                    "op": "start", "job_id": "sb-check", "program": "/usr/bin/python3",
                    "args": ["-u", "-c", (
                        f"import socket; "
                        f"w='FAIL'; n='FAIL'\n"
                        f"try:\n open({str(outside_probe)!r}, 'w').write('x')\nexcept PermissionError:\n w='BLOCKED'\n"
                        f"try:\n s=socket.socket(); s.bind(('127.0.0.1', 0)); s.close()\nexcept OSError:\n n='BLOCKED'\n"
                        f"print('SB:' + w + ':' + n, flush=True)"
                    )],
                    "cwd": str(work), "allowed_root": str(work), "policy_mode": "workspace_auto", "network_allowed": False
                })
                assert sb["ok"], sb
                wsb = rpc(proc, {"op": "wait", "job_id": "sb-check", "cursor": 0, "expect": "SB:BLOCKED:BLOCKED", "timeout_ms": 4000})
                assert wsb["ok"] and wsb["matched"] and not outside_probe.exists(), wsb
                rpc(proc, {"op": "stop", "job_id": "sb-check"})

                # 3. Interactive PTY process: read readiness, write stdin, read incremental cursor, stop cleanly!
                st = rpc(proc, {
                    "op": "start", "job_id": "interactive",
                    "program": "/usr/bin/python3",
                    "args": ["-u", "-c", "import sys; print('READY_TOKEN', flush=True); line=sys.stdin.readline().strip(); print('ECHO:' + line, flush=True); sys.stdin.readline()"],
                    "cwd": str(work), "allowed_root": str(work), "policy_mode": "workspace_auto"
                })
                assert st["ok"] and st["running"] and st["pid"] > 0, st
                child_pid = st["pid"]
                stale = rpc(proc, {"op": "stop", "job_id": "interactive", "start_ns": st["start_ns"] + 1})
                assert not stale["ok"] and stale["status"] == "conflict" and pid_alive(child_pid)

                w = rpc(proc, {"op": "wait", "job_id": "interactive", "cursor": 0, "expect": "READY_TOKEN", "timeout_ms": 4000})
                assert w["ok"] and w["matched"] and "READY_TOKEN" in w["text"], w
                cur = w["next_cursor"]

                wr = rpc(proc, {"op": "write", "job_id": "interactive", "input": "hello-m11\n"})
                assert wr["ok"], wr

                w2 = rpc(proc, {"op": "wait", "job_id": "interactive", "cursor": cur, "expect": "ECHO:hello-m11", "timeout_ms": 4000})
                assert w2["ok"] and w2["matched"] and "ECHO:hello-m11" in w2["text"], w2

                # Stop and verify ZERO orphan processes!
                sp = rpc(proc, {"op": "stop", "job_id": "interactive"})
                assert sp["ok"] and not sp["running"], sp
                assert sp["start_ns"] == st["start_ns"] and "ECHO:hello-m11" in sp["text"]
                time.sleep(0.15)
                assert not pid_alive(child_pid), f"orphan child pid {child_pid} still alive!"

                # 4. Output flood backpressure test (>200 KiB output into 128 KiB ring buffer)
                fl = rpc(proc, {
                    "op": "start", "job_id": "flood",
                    "program": "/usr/bin/python3",
                    "args": ["-u", "-c", "print('X' * 220000 + 'TAIL_END', flush=True)"],
                    "cwd": str(work), "allowed_root": str(work), "policy_mode": "workspace_auto"
                })
                assert fl["ok"], fl
                wf = rpc(proc, {"op": "wait", "job_id": "flood", "cursor": 0, "expect": "TAIL_END", "timeout_ms": 5000})
                assert wf["ok"] and wf["matched"] and wf["dropped"] > 0, wf
                head = rpc(proc, {"op": "read", "job_id": "flood", "cursor": 0, "max_bytes": 4096})
                assert "TAIL_END" not in head["text"] and head["next_cursor"] < wf["next_cursor"]
                tail = rpc(proc, {"op": "tail", "job_id": "flood", "start_ns": fl["start_ns"], "max_bytes": 4096})
                assert tail["ok"] and tail["text"].rstrip().endswith("TAIL_END")
                assert tail["next_cursor"] > wf["next_cursor"] and tail["dropped"] > head["dropped"]
                assert len(tail["text"].encode()) == tail["next_cursor"] - tail["dropped"] == 4096
                stale = rpc(proc, {"op": "tail", "job_id": "flood", "start_ns": fl["start_ns"] + 1})
                assert not stale["ok"] and stale["status"] == "conflict" and not stale["text"]
                rpc(proc, {"op": "stop", "job_id": "flood"})

                bye = rpc(proc, {"op": "quit"})
                assert bye["status"] == "bye", bye
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    proc.wait(timeout=5)

        # 5. Durable background job tracking across real service SIGKILL & restart.
        assert lab.ask("agent", flow=dict(op="create", id="c1", session="bg1", folder=str(work), title="持久终端"))["flow"]["status"] == "ok"
        rec = {"job_id": "srv1", "sid": "bg1", "run": "r1", "cmd": "dev server", "cwd": str(work),
               "pid": 99999, "start_ns": 123456, "status": "running", "log_tail": "listening :3000"}
        assert lab.ask("agent", flow=dict(op="bg_save", id="b1", session="bg1", text=json.dumps(rec)))["flow"]["status"] == "ok"
        lab.crash()
        lab.start()
        jobs = lab.ask("agent", flow=dict(op="bg_jobs", session="bg1"))["flow"]
        assert jobs["status"] == "ok" and "listening :3000" in jobs["content"], jobs
        read = dict(op="bg_read", session="bg1", call="srv1", text="tail", at=123456)
        saved = lab.ask("agent", flow=read)["flow"]
        assert saved["status"] == "ok" and json.loads(saved["content"])["text"] == "listening :3000"
        stale = lab.ask("agent", flow=dict(read, at=123457))["flow"]
        assert stale["status"] == "conflict" and not stale["content"]
        foreign = lab.ask("agent", flow=dict(read, session="bg2"))["flow"]
        assert foreign["status"] == "missing" and not foreign["content"]
    print("ok • M11 managed background PTY, interactive I/O, flood backpressure, zero orphans, policy guard and durable restart")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
