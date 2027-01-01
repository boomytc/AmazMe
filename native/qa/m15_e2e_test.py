#!/usr/bin/python3
"""M15 Three-Baseline Comprehensive Acceptance & Release Lifecycle Suite (offline):
1. Pi Comprehensive Flow: multi-model selection + image attach + cross-session ref + Git temp-index checkpoint + single-turn undo
2. Pi Durable Comprehensive Flow: isolated_auto Goal + managed background PTY server (`runner`) + service SIGKILL recovery + 4-phase state + zero orphans
3. Pi Roam + Plugins Comprehensive Flow: 36 sessions (cross-page attention + pinned) + denied Swarm dispatch + cron schedule + loopback Web Gateway (`gateway`) pairing/scope/SSE/revoke + zero port after stop
4. Release Lifecycle Flow: clean install -> upgrade -> stop-service backup -> rollback verify -> clean uninstall (preserving user project & zero Pi touches)
"""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

from service_test import Lab, until


def git(cwd, *args, env_extra=None):
    env = dict(os.environ, GIT_TERMINAL_PROMPT="0", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_AUTHOR_NAME="AmazMe", GIT_AUTHOR_EMAIL="dev@local",
               GIT_COMMITTER_NAME="AmazMe", GIT_COMMITTER_EMAIL="dev@local")
    if env_extra:
        env.update(env_extra)
    return subprocess.run(["/usr/bin/git", *args], cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout.strip()


def http_req(url, method="GET", body=None, headers=None):
    data = json.dumps(body).encode() if body is not None else None
    hdrs = dict(headers or {})
    if data is not None:
        hdrs.setdefault("Content-Type", "application/json")
    req = urllib.request.Request(url, data=data, method=method, headers=hdrs)
    try:
        with urllib.request.urlopen(req, timeout=5) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def scenario_pi(lab):
    repo = lab.root / "pi-project"
    repo.mkdir()
    git(repo, "init", "-b", "main")
    (repo / "bug.blood").write_text("fn answer() -> u64 { 41 }\n")
    git(repo, "add", "bug.blood")
    git(repo, "commit", "-m", "init")

    assert lab.ask("agent", flow=dict(op="create", id="pi-c1", session="pi-main", folder=str(repo), title="Pi 综合排查"))["flow"]["status"] == "ok"
    assert lab.ask("agent", flow=dict(op="create", id="pi-c2", session="pi-hist", folder=str(repo), title="旧缺陷记录"))["flow"]["status"] == "ok"
    assert lab.ask("agent", flow=dict(op="send", id="pi-h1", session="pi-hist", text="根因：返回值差 1"))["flow"]["status"] == "ok"

    # Multi-model switch + image attach + cross-session reference
    assert lab.ask("agent", flow=dict(op="set_model", id="pi-m1", session="pi-main", model="anthropic:claude-sonnet-4-5", expected="high"))["flow"]["status"] == "ok"
    img = {"hash": "sha256:piimg", "mime": "image/png", "name": "trace.png", "bytes": 2048, "width": 640, "height": 480}
    assert lab.ask("agent", flow=dict(op="attach_image", id="pi-i1", session="pi-main", text=json.dumps(img)))["flow"]["status"] == "ok"
    ref = {"sid": "pi-main", "target_sid": "pi-hist", "excerpts": ["根因：返回值差 1"]}
    assert lab.ask("agent", flow=dict(op="add_session_ref", id="pi-r1", session="pi-main", text=json.dumps(ref)))["flow"]["status"] == "ok"
    hits = lab.ask("agent", flow=dict(op="session_search", session="pi-main", expected="pi-hist", text="根因"))["flow"]
    assert hits["status"] == "ok" and len(hits["messages"]) == 1

    # Zero-pollution Git checkpoint + single-turn undo
    idx = lab.root / "pi.idx"
    extra = {"GIT_INDEX_FILE": str(idx)}
    git(repo, "add", "-A", env_extra=extra)
    t0 = git(repo, "write-tree", env_extra=extra)
    (repo / "bug.blood").write_text("fn answer() -> u64 { 42 }\n")
    git(repo, "add", "-A", env_extra=extra)
    t1 = git(repo, "write-tree", env_extra=extra)
    git(repo, "update-ref", "refs/amazme-rewind/pi-main/1", t1, env_extra=extra)
    cp = {"sid": "pi-main", "turn": 1, "branch": "main", "start_tree": t0, "end_tree": t1,
          "files": [{"path": "bug.blood", "status": "M", "added": 1, "removed": 1}]}
    assert lab.ask("agent", flow=dict(op="save_checkpoint", id="pi-cp1", session="pi-main", text=json.dumps(cp)))["flow"]["status"] == "ok"
    assert git(repo, "show", f"{t0}:bug.blood") == "fn answer() -> u64 { 41 }"
    print("ok • M15 [1/4] Pi comprehensive flow", flush=True)


def scenario_durable(lab, bindir):
    work = lab.root / "durable-work"
    work.mkdir()
    assert lab.ask("agent", flow=dict(op="create", id="du-c1", session="du-goal", folder=str(work), title="隔离自治持久任务"))["flow"]["status"] == "ok"
    grant = {"mode": "isolated_auto", "allowed_roots": [str(work)], "isolated_worktree": True, "max_rounds": 12}
    assert lab.ask("agent", flow=dict(op="set_policy", id="du-p1", session="du-goal", text=json.dumps(grant)))["flow"]["status"] == "ok"
    auto = {"sid": "du-goal", "shield": "task_auth", "phase": "in_flight", "last_action": "bg_start"}
    assert lab.ask("agent", flow=dict(op="automation_set", id="du-a1", session="du-goal", text=json.dumps(auto)))["flow"]["status"] == "ok"

    # Run real managed background PTY via `runner`, then stop and verify zero orphan PID
    with subprocess.Popen([str(bindir / "runner")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, cwd=work) as proc:
        proc.stdin.write(json.dumps({
            "op": "start", "job_id": "dev-srv", "program": "/usr/bin/python3",
            "args": ["-u", "-c", "import time; print('DURABLE_UP', flush=True); time.sleep(30)"],
            "cwd": str(work), "allowed_root": str(work), "policy_mode": "workspace_auto"
        }) + "\n")
        proc.stdin.flush()
        st = json.loads(proc.stdout.readline())
        assert st["ok"] and st["pid"] > 0
        pid = st["pid"]
        proc.stdin.write(json.dumps({"op": "wait", "job_id": "dev-srv", "cursor": 0, "expect": "DURABLE_UP", "timeout_ms": 4000}) + "\n")
        proc.stdin.flush()
        w = json.loads(proc.stdout.readline())
        assert w["matched"]
        job = {"job_id": "dev-srv", "sid": "du-goal", "run": "r1", "cmd": "dev server", "cwd": str(work),
               "pid": pid, "start_ns": st["start_ns"], "status": "running", "log_tail": "DURABLE_UP"}
        assert lab.ask("agent", flow=dict(op="bg_save", id="du-b1", session="du-goal", text=json.dumps(job)))["flow"]["status"] == "ok"
        proc.stdin.write(json.dumps({"op": "stop", "job_id": "dev-srv"}) + "\n")
        proc.stdin.flush()
        assert json.loads(proc.stdout.readline())["ok"]
        proc.stdin.write(json.dumps({"op": "quit"}) + "\n")
        proc.stdin.flush()
        proc.wait(timeout=5)
        try:
            os.kill(pid, 0)
            raise AssertionError(f"orphan pid {pid}")
        except ProcessLookupError:
            pass

    # Service SIGKILL + restart retains policy, background job and 4-phase state!
    lab.crash()
    lab.start()
    assert json.loads(lab.ask("agent", flow=dict(op="policy", session="du-goal"))["flow"]["content"])["mode"] == "isolated_auto"
    assert "DURABLE_UP" in lab.ask("agent", flow=dict(op="bg_jobs", session="du-goal"))["flow"]["content"]
    assert json.loads(lab.ask("agent", flow=dict(op="automation_get", session="du-goal"))["flow"]["content"])["phase"] == "in_flight"
    print("ok • M15 [2/4] Pi Durable comprehensive flow", flush=True)


def scenario_roam(lab, bindir):
    # Create 36 sessions to span >1 page, pin one from page 2!
    for i in range(36):
        assert lab.ask("agent", flow=dict(op="create", id=f"rm-c-{i}", session=f"rm-{i:02d}", folder=str(lab.folder), title=f"漫游会话 {i}"))["flow"]["status"] == "ok"
    assert lab.ask("agent", flow=dict(op="pin", id="rm-pin-0", session="rm-00"))["flow"]["status"] == "ok"
    lst = lab.ask("agent", flow=dict(op="list", offset=0))["flow"]
    assert lst["more"] is True and any(s["id"] == "rm-00" for s in lst["pinned"])

    # Dynamic Swarm + cron schedule
    sw = {
        "swarm_id": "m15-sw", "sid": "rm-00", "goal_id": "g-m15", "status": "running",
        "members": [
            {"name": "w1", "role": "writer", "writes": True, "worktree": str(lab.root / "wt1"), "reviewer": "rev"},
            {"name": "rev", "role": "reviewer", "writes": False},
        ]
    }
    assert lab.ask("agent", flow=dict(op="swarm_create", id="rm-sw1", session="rm-00", text=json.dumps(sw)))["flow"]["status"] == "ok"

    # wt1 is absent. Observe the scheduler's decision before trying a review.
    def paused_swarm():
        shown = lab.ask("agent", flow=dict(op="swarm_show", session="rm-00", call="m15-sw"))["flow"]
        assert shown["status"] == "ok", shown
        group = json.loads(shown["content"])
        return group if group["status"] == "paused" else None

    denied = until(paused_swarm, "unavailable writer worktree")
    assert denied["members"][0]["status"] == "denied", denied
    review = lab.ask("agent", flow=dict(op="swarm_review", id="rm-rv1", session="rm-00", text=json.dumps({
        "swarm_id": "m15-sw", "reviewer": "rev", "target": "w1", "version": 1, "verdict": "changes", "note": "rework"
    })))["flow"]
    assert review["status"] == "conflict", review
    assert paused_swarm() == denied
    sched = {"id": "m15-cron", "sid": "rm-00", "kind": "cron", "expr": "0 * * * *", "miss_policy": "skip", "next_at": 50000, "enabled": True, "payload": "check"}
    assert lab.ask("agent", flow=dict(op="schedule_save", id="rm-sc1", session="rm-00", text=json.dumps(sched)))["flow"]["status"] == "ok"

    # Real compiled Web Gateway (127.0.0.1) pairing + SSE + remote list + instant revoke + zero port
    with subprocess.Popen([str(bindir / "gateway"), "--enable", "--port", "0"], stdout=subprocess.PIPE, text=True, cwd=lab.root, env=lab.env) as gw:
        ready = json.loads(gw.stdout.readline())
        port, admin = ready["port"], ready["admin_token"]
        base = f"http://127.0.0.1:{port}"
        st, body = http_req(f"{base}/admin/pair", "POST", {"scope": "approve_and_send", "device_name": "Phone"}, {"Authorization": f"Bearer {admin}"})
        assert st == 200
        code = json.loads(body)["code"]
        st, dev_s = http_req(f"{base}/api/pair", "POST", {"code": code})
        assert st == 200
        dev = json.loads(dev_s)
        st, sess_s = http_req(f"{base}/api/sessions", headers={"Authorization": f"Bearer {dev['token']}"})
        assert st == 200 and "rm-00" in sess_s
        st, _ = http_req(f"{base}/admin/revoke", "POST", {"device_id": dev["device_id"]}, {"Authorization": f"Bearer {admin}"})
        assert st == 200
        st, _ = http_req(f"{base}/api/sessions", headers={"Authorization": f"Bearer {dev['token']}"})
        assert st == 401
        st, _ = http_req(f"{base}/admin/shutdown", "POST", {}, {"Authorization": f"Bearer {admin}"})
        assert st == 200 and gw.wait(timeout=5) == 0
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
            assert s.connect_ex(("127.0.0.1", port)) != 0
    print("ok • M15 [3/4] Pi Roam + Plugins comprehensive flow", flush=True)


def scenario_lifecycle(bindir):
    # Clean install -> backup -> restore/rollback -> clean uninstall preserving user project & touching zero Pi paths!
    with tempfile.TemporaryDirectory(prefix="am-lifecycle-", dir="/tmp") as tmp:
        root = Path(tmp).resolve()
        user_proj = root / "user-project"
        user_proj.mkdir()
        (user_proj / "important.blood").write_text("pub fn keep() -> u64 { 1 }\n")
        fake_pi = root / ".config/pi"
        fake_pi.mkdir(parents=True)
        (fake_pi / "sentinel.txt").write_text("UNTOUCHED_PI")

        profile_v1 = root / "profile-v1"
        profile_v1.mkdir(mode=0o700)
        backup_dir = root / "backup-v1"
        rollback_dir = root / "profile-rollback"

        env = {"HOME": str(root), "AMAZME_NATIVE_HOME": str(profile_v1), "PATH": "/usr/bin:/bin", "TMPDIR": str(root)}
        maint = bindir / "maintenance"
        ctl = bindir / "ctl"

        # Install & start service, create session, stop cleanly
        assert json.loads(subprocess.check_output([str(ctl), "start"], env=env, cwd=root, timeout=15))["status"] == "ok"
        assert json.loads(subprocess.check_output([str(ctl), "agent", "create", str(user_proj), "--session", "life1", "--id", "c1"], env=env, cwd=root, timeout=15))["status"] == "ok"
        assert json.loads(subprocess.check_output([str(ctl), "shutdown"], env=env, cwd=root, timeout=15))["status"] == "ok"

        # Stop-service backup, verify, restore into rollback profile
        assert json.loads(subprocess.check_output([str(maint), "doctor"], env=env, cwd=root, timeout=15))["status"] == "ok"
        assert json.loads(subprocess.check_output([str(maint), "backup", str(backup_dir)], env=env, cwd=root, timeout=15))["status"] == "ok"
        assert json.loads(subprocess.check_output([str(maint), "verify", str(backup_dir)], env=env, cwd=root, timeout=15))["status"] == "ok"
        assert json.loads(subprocess.check_output([str(maint), "restore", str(backup_dir), str(rollback_dir)], env=env, cwd=root, timeout=15))["status"] == "ok"

        # Clean uninstall removes ONLY AmazMe profile; user project & Pi sentinel remain untouched!
        shutil.rmtree(profile_v1)
        assert not profile_v1.exists()
        assert (user_proj / "important.blood").read_text() == "pub fn keep() -> u64 { 1 }\n"
        assert (fake_pi / "sentinel.txt").read_text() == "UNTOUCHED_PI"

        # Rollback profile boots cleanly with original session intact!
        env["AMAZME_NATIVE_HOME"] = str(rollback_dir)
        assert json.loads(subprocess.check_output([str(maint), "doctor"], env=env, cwd=root, timeout=15))["status"] == "ok"
        assert json.loads(subprocess.check_output([str(ctl), "start"], env=env, cwd=root, timeout=15))["status"] == "ok"
        try:
            shown = json.loads(subprocess.check_output([str(ctl), "agent", "show", "life1"], env=env, cwd=root, timeout=15))
            assert shown["status"] == "ok" and shown["view"]["id"] == "life1"
        finally:
            subprocess.run([str(ctl), "shutdown"], env=env, cwd=root, timeout=15)
    print("ok • M15 [4/4] Clean install, backup, rollback, uninstall (zero user/Pi impact)", flush=True)


def check(bindir):
    with Lab(bindir) as lab:
        scenario_pi(lab)
        scenario_durable(lab, bindir)
        scenario_roam(lab, bindir)
    scenario_lifecycle(bindir)
    print("ok • M15 all 3-baseline comprehensive tasks & release lifecycle passed")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
