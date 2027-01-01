#!/usr/bin/python3
"""Offline instance ownership, startup, races and restart. Only self-created fixtures."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import select
import socket
import stat
import subprocess
import sys
import tempfile

from service_test import until, terminate


MARK = ".amazme-native-v1"


def exercise(bind, root):
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), TMPDIR=str(root), LANG="en_US.UTF-8")

    def custom(path):
        return dict(env, AMAZME_NATIVE_HOME=str(path))

    def call(variables, name, *args, code=0):
        p = subprocess.run([bind / name, *args], cwd=root, env=variables, text=True, capture_output=True,
                           stdin=subprocess.DEVNULL, timeout=20)
        if p.returncode != code:
            if name == "ctl" and args == ("start",) and p.returncode == 0:
                call(variables, "ctl", "shutdown")
            raise AssertionError((name, args, p.returncode, p.stdout[-200:], p.stderr[-200:]))
        return json.loads(p.stdout) if p.stdout and name in ("ctl", "maintenance") else None

    def directory(name):
        path = root / name
        path.mkdir(mode=0o700)
        return path

    def marked(name):
        path = directory(name)
        (path / MARK).touch(mode=0o600)
        return path

    def reject(path):
        variables = custom(path)
        # Check direct service first. A regressed daemon cannot get detached
        # on the invalid path before this assertion fails.
        call(variables, "service", bind / "scan", code=2)
        assert call(variables, "ctl", "start", code=1)["status"] == "error"
        assert call(variables, "ctl", "status", code=3)["status"] == "offline"

    for i, name in enumerate((".config/pi/session", "Library/Application Support/PI/test", "Library/Logs/Pi/w",
                              "Library/Caches/pi/new", "Applications/Pi Roam.app/Contents/native",
                              "Library/Keychains/test", ".pi/session", "untrusted/../safe", "deep//path",
                              "sub/./leaf", "tab\tname/sub", "trailing/")):
        prefix = root / f"case-{i}"
        reject(str(prefix) + "/" + name)
        assert not prefix.exists()
    reject("relative")
    assert not (root / "relative").exists()
    absent = root / "absent"
    assert call(custom(absent), "ctl", "shutdown", code=3)["status"] == "offline"
    assert call(custom(absent), "maintenance", "doctor", code=5)["status"] == "error"
    call(custom(absent), "desktop", "--snap", str(root / "unexpected.png"), code=2)
    assert not absent.exists() and not (root / "unexpected.png").exists()
    print("profile: reserved names, traversal and read-only lookup refused before directory creation", flush=True)

    damaged = marked("bad-draft")
    desktop = damaged / "desktop"
    desktop.mkdir(mode=0o700)
    book = desktop / "drafts.json"
    book.write_bytes(b'{"drafts":[')
    book.chmod(0o600)
    try:
        call(custom(damaged), "desktop", code=2)
        assert not (damaged / "endpoint.json").exists()
        assert not (damaged / "events.sqlite").exists() and not (damaged / "conversations.sqlite").exists()
        assert book.read_bytes() == b'{"drafts":['
    finally:
        if (damaged / "endpoint.json").is_file():
            call(custom(damaged), "ctl", "shutdown")
    print("profile: damaged draft rejected before any startup or database creation", flush=True)

    unknown = directory("occupied")
    (unknown / "keep").write_text("unrelated")
    reject(unknown)
    call(custom(unknown), "desktop", "--snap", str(root / "unexpected.png"), code=2)
    assert list(unknown.iterdir()) == [unknown / "keep"] and (unknown / "keep").read_text() == "unrelated"
    loose = directory("other-writable")
    loose.chmod(0o770)
    reject(loose / "child")
    reject(loose)
    assert not list(loose.iterdir())
    loose.chmod(0o755)
    reject(loose)
    assert not list(loose.iterdir())
    target = directory("private")
    alias = root / "alias"
    alias.symlink_to(target)
    reject(alias)
    reject(alias / "missing" / "instance")
    assert not list(target.iterdir())
    other_name = root / "PRIVATE"
    if other_name.exists() and other_name.samefile(target):
        reject(other_name / "new")
        assert not list(target.iterdir())
    for i, kind in enumerate(("directory", "link", "hard", "not-empty", "public")):
        path = directory(f"invalid-marker-{i}")
        marker = path / MARK
        blank = root / f"blank-{i}"
        blank.touch(mode=0o600)
        if kind == "directory":
            marker.mkdir()
        elif kind == "link":
            marker.symlink_to(blank)
        elif kind == "hard":
            os.link(blank, marker)
        elif kind == "not-empty":
            marker.touch(mode=0o600)
            marker.write_text("wrong")
        else:
            marker.touch()
            marker.chmod(0o644)
        reject(path)
        assert blank.read_bytes() == b"" and list(path.iterdir()) == [marker]
    for i, name in enumerate(("events.sqlite", "conversations.sqlite-wal", ".service.lock", "endpoint.json", "am.sock", "desktop")):
        path = marked(f"link-{i}")
        (path / name).symlink_to(target)
        reject(path)
        assert sorted(p.name for p in path.iterdir()) == sorted([MARK, name])
    assert not list(target.iterdir())
    drafts = marked("desk") / "desktop"
    drafts.mkdir(mode=0o700)
    (drafts / "drafts.json").symlink_to(target)
    reject(drafts.parent)
    call(custom(drafts.parent), "desktop", "--snap", root / "unsafe.png", code=2)
    assert not (root / "unsafe.png").exists()
    print("profile: empty-only claim, no chmod, no alias, private single-link marker and safe file types", flush=True)

    forged = marked("forged")
    with socket.socket(socket.AF_UNIX) as server:
        endpoint = forged / "endpoint.json"
        foreign = root / "elsewhere.sock"
        server.bind(str(foreign))
        server.listen(1)
        endpoint.touch(mode=0o600)
        endpoint.write_text(json.dumps(dict(v=1, pid=os.getpid(), socket=str(foreign), token="a"*64)))
        assert call(custom(forged), "ctl", "status", code=3)["status"] == "offline"
        assert not select.select([server], [], [], 0)[0]
    # Blood 0.0.27+ reports the connected macOS Unix peer PID. A valid path
    # and owner must not be enough to send an endpoint token to a wrong peer.
    wrong_peer = marked("wrong-peer")
    with socket.socket(socket.AF_UNIX) as server:
        peer_socket = wrong_peer / "am.sock"
        server.bind(str(peer_socket))
        peer_socket.chmod(0o600)
        server.listen(1)
        server.settimeout(2)
        endpoint = wrong_peer / "endpoint.json"
        endpoint.touch(mode=0o600)
        endpoint.write_text(json.dumps(dict(v=1, pid=os.getppid(), socket=str(peer_socket), token="a"*64)))
        assert call(custom(wrong_peer), "ctl", "status", code=3)["status"] == "offline"
        with server.accept()[0] as connection:
            connection.settimeout(2)
            assert connection.recv(1) == b""
    replacement = marked("replacement")
    st = replacement.stat()
    replacement.rename(root / "saved")
    marked("replacement")
    variables = dict(custom(replacement), AMAZME_NATIVE_BINDING=f"{st.st_dev}:{st.st_ino}")
    call(variables, "service", bind / "scan", code=2)
    assert list(replacement.iterdir()) == [replacement / MARK]
    print("profile: forged endpoint and swapped service handoff rejected", flush=True)

    assert call(dict(env, AMAZME_NATIVE_INSTANCE="bad/name"), "ctl", "start", code=1)["status"] == "error"
    assert call(dict(env, AMAZME_NATIVE_INSTANCE="_leading"), "ctl", "start", code=1)["status"] == "error"
    default = root / "Library/Application Support/AmazMe/native/v1/dev"
    assert not default.exists()
    with ThreadPoolExecutor(6) as pool:
        replies = list(pool.map(lambda _: call(env, "ctl", "start"), range(6)))
    try:
        assert all(r["status"] == "ok" for r in replies)
        assert len({r["message"] for r in replies}) == 1
        assert stat.S_IMODE(default.stat().st_mode) == 0o700
        assert stat.S_IMODE((default / MARK).stat().st_mode) == 0o600
        assert (default / MARK).stat().st_nlink == 1
        assert call(env, "ctl", "status")["status"] == "ok"
    finally:
        call(env, "ctl", "shutdown")
    assert call(env, "maintenance", "doctor")["status"] == "ok"
    # Read-only snapshots may render an offline profile. There is no
    # endpoint and hence no process which could query provider credentials.
    assert not (default / "endpoint.json").exists()
    png = root / "offline.png"
    call(env, "desktop", "--snap", png)
    assert png.stat().st_size > 100 and not (default / "desktop").exists()
    archive = root / "snapshot"
    assert call(env, "maintenance", "backup", archive)["status"] == "ok"
    # Archive verification does not consult or create the local live profile.
    assert call(custom(unknown), "maintenance", "verify", archive)["status"] == "ok"
    assert call(custom(unknown), "maintenance", "restore", archive, root / "restored")["status"] == "ok"
    assert call(custom(root / "restored"), "maintenance", "doctor")["status"] == "ok"
    assert list(unknown.iterdir()) == [unknown / "keep"]
    print("profile: six cold launchers, one endpoint, default doctor and backup, independent verification", flush=True)

    path = root / "中文 临时目录" / ("long" * 14)
    alias_path = "/tmp/" + root.name + "/" + str(path.relative_to(root))
    variables = custom(alias_path)
    proc = subprocess.Popen([bind / "service", bind / "scan"], cwd=root, env=variables, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        until(lambda: (path / "endpoint.json").exists(), "long profile endpoint")
        before = json.loads((path / "endpoint.json").read_text())
        assert before["pid"] == proc.pid and before["socket"].startswith("/tmp/amazme-v1-")
        assert call(custom(path), "ctl", "status")["status"] == "ok"
        proc.kill()
        proc.wait(timeout=8)
    finally:
        terminate(proc)
    assert call(variables, "ctl", "start")["status"] == "ok"
    try:
        after = json.loads((path / "endpoint.json").read_text())
        assert after["pid"] != before["pid"] and after["token"] != before["token"]
        assert after["socket"] == before["socket"]
    finally:
        call(custom(path), "ctl", "shutdown")
    assert not Path(before["socket"]).parent.exists()
    with tempfile.TemporaryDirectory(prefix="am-var-", dir="/var/tmp") as folder:
        temp = Path(folder) / "data"
        assert call(custom(temp), "ctl", "start")["status"] == "ok"
        call(custom(temp.resolve()), "ctl", "shutdown")
    print("profile: /tmp and /var aliases, spaces, Unicode, short-socket recovery after SIGKILL", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="am-instance-", dir="/tmp") as scratch:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(scratch).resolve())
