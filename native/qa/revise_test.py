#!/usr/bin/python3
"""Exercise explicit single-file revisions on a private service. No provider calls."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys

from service_test import Lab, until


def digest(data):
    return sha256(data).hexdigest()


def check(lab):
    path = "说明/版本 1.md"
    file = lab.folder / path
    file.parent.mkdir()
    old = "初稿\r\n第二行\r\n".encode()
    new = "确认 👍\r\n\t末尾没有换行".encode()
    file.write_bytes(old)
    file.chmod(0o640)

    def ctl(*args, code=0, body=b""):
        proc = subprocess.run([lab.bin / "ctl", "agent", *args], cwd=lab.root, env=lab.env,
                              capture_output=True, input=body, timeout=14)
        assert proc.returncode == code, (args, proc.returncode, proc.stdout[-600:], proc.stderr[:400])
        if proc.stdout:
            return json.loads(proc.stdout.splitlines()[-1])

    def wait(phase):
        reply = ctl("watch", "s")
        view = reply["view"]
        assert view["phase"] == phase, (phase, view["phase"], view["detail"])
        assert not reply["messages"] and view["turn"] == view["budget"] == view["reserved"] == 0
        return view

    def decide(view, op="approve", idempotency=None, code=0):
        p = view["pending"]
        options = ["--id", idempotency] if idempotency else []
        return ctl(op, "s", view["run"], p["id"], "--seal", p["seal"], *options, code=code)

    def submit(run, data=new, orig=old, name=path, branch="main", code=0):
        return ctl("revise", "s", name, digest(orig), "-", "--branch", branch, "--id", run, code=code, body=data)

    ctl("create", lab.folder, "--session", "s")
    read = dict(op="inspect", session="s", call="read", text=json.dumps(dict(path=path, limit=500)))
    full = ctl("request", json.dumps(read))
    assert full["message"].encode() == old and not full["more"] and full["run"] == digest(old)
    assert submit("branch", branch="stale", code=1)["status"] == "conflict"
    for bad in ("../outside", ".git/config", ".env.local", "sub/id_rsa", ".ssh/private", "./first.txt",
                ".git-credentials", ".config/gh/hosts.yml", ".docker/config.json", ".kube/config",
                "Library/Application Support/AmazMe/store", ".local/state/pi/state"):
        submit("reject", name=bad, code=2)
    for data in (old, b"x" * 16385, b"nul\0byte", b"bad\xff"):
        submit("reject", data=data, code=2)
    assert not ctl("changes", "s")["changes"] and file.read_bytes() == old

    # Raw JSON cannot bypass path or size checks in the server.
    bad = dict(op="revise", session="s", id="bad", branch="main", title=".env", expected=digest(old), text="secret")
    assert ctl("request", json.dumps(bad), code=1)["status"] == "invalid"
    assert not (lab.folder / ".env").exists()
    hidden = lab.root / ".ssh"
    hidden.mkdir(mode=0o700)
    (hidden / "config").write_bytes(old)
    assert ctl("create", hidden, "--session", "sensitive", code=1)["status"] == "invalid"
    assert ctl("show", "sensitive", code=1)["status"] == "missing"
    assert (hidden / "config").read_bytes() == old
    hard = lab.folder / "hard"
    os.link(lab.secret, hard)
    large = lab.folder / "large"
    large.write_bytes(b"\n" * 16385)
    for i, name in enumerate(("missing", "third-link", "hard", "large", "second-中文.bin", "unreadable")):
        p = lab.folder / name
        original = p.read_bytes() if name not in ("missing", "unreadable") else old
        submit(f"check-{i}", orig=original, name=name)
        wait("failed")
    assert not (lab.folder / "missing").exists()
    assert lab.secret.read_bytes() == b"outside the granted folder"
    print("revise: complete read, scope, byte limits, links, binary and missing files", flush=True)

    submit("wrong-version", orig=b"not this file")
    wait("failed")
    submit("no")
    pending = wait("approval")
    cmd = pending["pending"]
    metadata = json.loads(cmd["arguments"])
    assert cmd["name"] == cmd["id"] == "revise"
    assert metadata == dict(path=path, expected=digest(old), version=digest(new), branch="main")
    assert "确认" in cmd["preview"] and "确认" not in cmd["arguments"] and file.read_bytes() == old
    ctl("approve", "s", "no", "revise", "--seal", "incorrect", code=1)
    assert submit("busy", code=1)["status"] == "conflict"
    ctl("steer", "s", "no", "do not send", code=1)
    ctl("pause", "s", "no", code=1)
    decide(pending, "deny")
    wait("stopped")
    ctl("retry", "s", "no", code=1)
    assert not ctl("changes", "s")["changes"] and file.read_bytes() == old
    submit("external")
    pending = wait("approval")
    file.write_bytes(b"external change")
    decide(pending)
    wait("failed")
    assert file.read_bytes() == b"external change"
    file.write_bytes(old)
    submit("inode")
    pending = wait("approval")
    moved = file.with_name("original")
    file.rename(moved)
    file.write_bytes(old)
    file.chmod(0o640)
    decide(pending)
    wait("failed")
    assert file.read_bytes() == old and not ctl("changes", "s")["changes"]
    moved.replace(file)
    submit("scope")
    pending = wait("approval")
    saved = lab.root / "previous"
    lab.folder.rename(saved)
    lab.folder.mkdir(mode=0o700)
    file.parent.mkdir()
    file.write_bytes(old)
    decide(pending)
    wait("failed")
    assert file.read_bytes() == old and (saved / path).read_bytes() == old
    lab.folder.rename(lab.root / "different")
    saved.rename(lab.folder)
    print("revise: manual denial, targeted grant, stale bytes, same-content replacement and root swap", flush=True)

    receipt = submit("accepted")
    pending = wait("approval")
    assert submit("accepted") == receipt
    assert submit("accepted", data=b"different", code=1)["status"] == "conflict"
    lab.crash()
    lab.start()
    assert wait("approval") == pending
    accepted = decide(pending, idempotency="once")
    wait("done")
    assert file.read_bytes() == new and file.stat().st_mode & 0o777 == 0o640
    lab.crash()
    lab.start()
    assert submit("accepted") == receipt and decide(pending, idempotency="once") == accepted
    wait("done")
    records = ctl("changes", "s")["changes"]
    assert len(records) == 1
    change = records[0]
    assert change["tool"] == "revise" and change["version"] == digest(new) and change["previous"] == digest(old)
    version = str(change["id"])
    assert ctl("artifacts", "s")["changes"] == records
    assert ctl("verify_artifact", "s", version)["verification"] == "current"
    assert "确认" in ctl("preview", "s", version)["patch"]
    ctl("undo", "s", version, "--branch", "main")
    decide(wait("approval"))
    wait("done")
    assert file.read_bytes() == old
    undo = ctl("changes", "s")["changes"][0]
    assert undo["reverses"] == change["id"]
    ctl("undo", "s", str(undo["id"]), "--branch", "main")
    decide(wait("approval"))
    wait("done")
    assert file.read_bytes() == new and len(ctl("changes", "s")["changes"]) == 3
    print("revise: CRLF, mode, idempotency after restart, snapshots, artifact, undo and redo", flush=True)

    submit("empty", data=b"", orig=new)
    decide(wait("approval"))
    wait("done")
    assert file.is_file() and not file.read_bytes()
    exact = ("稿x" * 4096).encode()
    submit("limit", data=exact, orig=b"")
    decide(wait("approval"))
    wait("done")
    assert file.read_bytes() == exact and len(exact) == 16384
    assert not any(item["work"] == "model" for item in ctl("timeline", "s")["timeline"])
    print("revise: empty string, exact 16 KiB UTF-8 boundary and no model activity", flush=True)

    submit("unconfirmed", data=new, orig=exact)
    pending = wait("approval")
    # Do not return the final frame until the parent exits. This forces an
    # actual service death between real publication and receipt persistence.
    exe = lab.bin / "executor"
    exe.rename(lab.bin / "executor-real")
    exe.write_text("""#!/usr/bin/python3
import json, os, subprocess, sys, time
from pathlib import Path
owner = int(sys.argv[1])
base = Path(__file__).resolve().parent
worker = subprocess.run([base / "executor-real", str(os.getpid()), sys.argv[2]],
                        input=sys.stdin.buffer.read(), stdout=subprocess.PIPE, env={}, check=True, timeout=10)
assert not json.loads(worker.stdout)["failed"]
(base / "wrote").touch()
deadline = time.monotonic() + 20
while os.getppid() == owner and time.monotonic() < deadline:
    time.sleep(0.01)
(base / "gone").touch()
""")
    exe.chmod(0o700)
    decide(pending)
    until((lab.bin / "wrote").exists, "actual publication")
    lab.crash()
    until((lab.bin / "gone").exists, "fixture stopped")
    (lab.bin / "executor-real").replace(exe)
    lab.start()
    unknown = wait("unknown")
    assert unknown["pending"] == pending["pending"] and file.read_bytes() == new
    assert submit("blocked", data=old, orig=new, code=1)["status"] == "conflict"
    ctl("resolve", "s", "unconfirmed", "revise", "--seal", unknown["pending"]["seal"], "--reason", "已核实")
    wait("stopped")
    assert file.read_bytes() == new and len(ctl("changes", "s")["changes"]) == 5
    print("revise: SIGKILL after publication, unknown barrier, manual reconciliation with no replay", flush=True)


if __name__ == "__main__":
    with Lab(sys.argv[1]) as lab:
        check(lab)
