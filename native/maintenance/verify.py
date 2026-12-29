#!/usr/bin/python3
"""Process-level maintenance checks using a throwaway profile and a real service."""

import hashlib
import json
from pathlib import Path
import os
import signal
import stat
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "qa"))
from service_test import Lab, terminate


def fingerprint(folder):
    return {p.name: hashlib.sha256(p.read_bytes()).digest()
            for p in folder.glob("*.sqlite*") if p.is_file()}


def exercise(bindir):
    binary = bindir / "maintenance"
    with Lab(bindir) as lab:
        def call(op, *paths, code=0):
            job = subprocess.run([binary, op, *paths], cwd=lab.root, env=lab.env,
                                 capture_output=True, timeout=40)
            assert job.returncode == code, (op, job.returncode, job.stdout[:500], job.stderr[:100])
            assert not job.stderr and b"PRIVATE_" not in job.stdout
            result = json.loads(job.stdout)
            assert result["action"] == op and (result["status"] == "ok") == (code == 0)
            return result["stats"]

        def agent(op, **kwargs):
            result = lab.ask("agent", flow=dict(op=op, session="chat", **kwargs))["flow"]
            assert result["status"] == "ok"
            return result

        original = lab.home
        saved, restored = lab.root / "archive 示例", lab.root / "new instance"
        (original / ".amazme-native-v1").touch(mode=0o600)
        for relative in ("desktop/drafts.json", "mcp.json", "token", "temporary.part"):
            entry = original / relative
            entry.parent.mkdir(exist_ok=True)
            entry.write_text("PRIVATE_EXCLUDED")
        docs = {"prompts/example.md": "local prompt", "skills/审查/SKILL.md": "local skill"}
        for name, value in docs.items():
            entry = original / name
            entry.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
            entry.write_text(value)

        lab.create("inspection")
        agent("create", id="create", folder=str(lab.folder), title="PRIVATE_TITLE")
        agent("compact", id="summary", text="PRIVATE_HISTORY")
        agent("fork", id="branch", branch="review")
        gate = lab.arm(1)
        lab.submit("inspection", "reading")
        gate.wait(1)
        call("doctor", code=4)
        call("backup", saved, code=4)
        assert not saved.exists()
        lab.crash()
        gate.wait_exit()
        assert (original / "events.sqlite-wal").stat().st_size > 32
        assert (original / "conversations.sqlite-wal").stat().st_size > 32
        old_ep = lab.ep.copy()
        before = fingerprint(original)
        assert call("doctor")["active"] == 1
        call("backup", lab.folder / "unsafe", code=5)
        call("backup", original / "unsafe", code=5)
        assert not (lab.folder / "unsafe").exists()
        link = original / "prompts/linked.md"
        link.symlink_to(lab.secret)
        call("backup", saved, code=5)
        link.unlink()
        os.link(lab.secret, link)
        call("backup", saved, code=5)
        link.unlink()
        data = call("backup", saved)
        assert data["sessions"] == data["scans"] == data["messages"] == 1
        assert data == call("verify", saved)
        call("backup", saved, code=5)
        assert fingerprint(original) == before
        assert stat.S_IMODE(saved.stat().st_mode) == 0o700
        assert {p.name for p in saved.iterdir()} == {
            "events.sqlite", "conversations.sqlite", "prompts", "skills", "manifest.json"}
        assert old_ep["token"] not in (saved / "manifest.json").read_text()

        note = saved / "prompts/example.md"
        note.write_text("other prompt")
        call("verify", saved, code=5)
        call("restore", saved, restored, code=5)
        assert not restored.exists()
        note.write_text(docs["prompts/example.md"])
        extra = saved / "endpoint.json"
        extra.write_text("PRIVATE_EXCLUDED")
        call("verify", saved, code=5)
        extra.unlink()
        db = saved / "events.sqlite"
        body = db.read_bytes()
        db.write_bytes(body[:100] + bytes([body[100] ^ 1]) + body[101:])
        call("verify", saved, code=5)
        db.write_bytes(body)
        call("verify", saved)
        renamed = lab.root / "moved"
        lab.folder.rename(renamed)
        call("restore", saved, renamed / "nested", code=5)
        assert not (renamed / "nested").exists()
        renamed.rename(lab.folder)
        call("restore", saved, original, code=5)
        call("restore", saved, saved / "nested", code=5)
        assert not (saved / "nested").exists()
        assert call("restore", saved, restored)["active"] == 0
        call("restore", saved, restored, code=5)
        assert stat.S_IMODE(restored.stat().st_mode) == 0o700
        assert {p.name for p in restored.iterdir()} == {
            ".amazme-native-v1", "events.sqlite", "conversations.sqlite", "prompts", "skills"}
        for target in (saved, restored):
            for item in target.rglob("*"):
                assert stat.S_IMODE(item.stat().st_mode) == (0o700 if item.is_dir() else 0o600)
        for name, value in docs.items():
            assert (restored / name).read_text() == value
        assert fingerprint(original) == before

        # Force an actual race with an external editor after the backup has
        # copied the first resource. The service must also lose the kernel lock.
        for i in range(80):
            (original / f"prompts/z{i:03}.md").write_text("x" * 32768)
        for action in ("changed", "existing", "kill"):
            path = lab.root / action
            work = subprocess.Popen([binary, "backup", path], env=lab.env, cwd=lab.root,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            try:
                end = time.monotonic() + 10
                while time.monotonic() < end and work.poll() is None:
                    if list(original.glob(".amazme-stage-*/prompts/z005.md")):
                        work.send_signal(signal.SIGSTOP)
                        os.waitpid(work.pid, os.WUNTRACED)
                        break
                    time.sleep(.001)
                else:
                    raise AssertionError("maintenance staging was not reached")
                if action == "kill":
                    work.kill()
                    assert work.wait(timeout=3) == -signal.SIGKILL
                    assert not path.exists()
                else:
                    if action == "changed":
                        competitor = lab.launch()
                        try:
                            assert competitor.wait(timeout=4) == 4
                        finally:
                            terminate(competitor)
                        (original / "prompts/example.md").write_text("changed during backup")
                    else:
                        path.mkdir(mode=0o700)
                        (path / "keep").write_text("untouched")
                    work.send_signal(signal.SIGCONT)
                    output, err = work.communicate(timeout=20)
                    assert work.returncode == 5 and not err, (work.returncode, output[:200])
                    if action == "changed":
                        assert not path.exists()
                    else:
                        assert (path / "keep").read_text() == "untouched"
            finally:
                if work.poll() is None:
                    work.kill()
                    work.wait(timeout=4)
        assert call("doctor")["sessions"] == 1
        assert fingerprint(original) == before

        # No service is started by restore. Only this explicit launch may mint
        # an endpoint. The interrupted read must stay stopped after restart.
        lab.home = restored
        lab.env["AMAZME_NATIVE_HOME"] = str(restored)
        lab.start()
        assert lab.ep["token"] != old_ep["token"]
        assert lab.ask("show", session="inspection")["view"]["phase"] == "stopped"
        history = agent("show")
        assert history["view"]["branch"] == "review" and history["view"]["title"] == "PRIVATE_TITLE"
        assert history["messages"][-1]["text"] == "PRIVATE_HISTORY"
        # The client must observe lock release before reporting success.
        # Do not reap the process or add a delay before checking the profile.
        for attempt in range(4):
            if attempt:
                lab.start()
            assert lab.ctl("shutdown")["status"] == "ok"
            assert not (lab.home / "endpoint.json").exists()
            assert call("doctor")["active"] == 0
            assert lab.proc.wait(timeout=8) == 0
        assert call("verify", saved)["active"] == 1
    print("maintenance: live lock, process loss, WAL recovery, integrity, isolation, restore and restart passed")


if __name__ == "__main__":
    exercise(Path(sys.argv[1]).resolve(strict=True))
