#!/usr/bin/python3
"""M1 process checks. Only the throwaway copy of scan has a test barrier.

Import Lab for a window test. With a running lab, call gate = lab.arm(1)
before requesting a scan, then gate.wait(1) and gate.release(1). Zero
means the scanner has been started but no entry has been forwarded yet.
"""
import hashlib
import json
import os
from pathlib import Path
import selectors
import shutil
import signal
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import time


def until(probe, label, seconds=10):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(0.01)
    raise AssertionError("Timed out waiting for " + label)


def terminate(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=3)


def proxy():
    """Forward bytes from the real scanner. Never generate a result here."""
    base = Path(__file__).resolve().parent
    owner = os.getppid()
    if len(sys.argv) not in (4, 5) or owner != int(sys.argv[3]):
        return 5
    real = str(base / "scan-real")
    claimed = base / ("claimed-" + str(os.getpid()))
    try:
        (base / "armed").rename(claimed)
    except FileNotFoundError:
        os.execv(real, [real] + sys.argv[1:])
    points = json.loads(claimed.read_text())
    gate = claimed.parent / points["name"]
    deadline = time.monotonic() + 90

    def check():
        if os.getppid() != owner or time.monotonic() > deadline:
            raise SystemExit(5)

    def pause(n):
        if n in points["rows"]:
            (gate / ("at-" + str(n))).touch()
            while not (gate / ("go-" + str(n))).exists():
                check()
                child.poll()  # Reap a short-lived scanner while held.
                time.sleep(0.01)

    def stop(_sig, _frame):
        raise SystemExit(5)

    child = subprocess.Popen([real, *sys.argv[1:3], str(os.getpid()), *sys.argv[4:]], stdout=subprocess.PIPE)
    try:
        signal.signal(signal.SIGTERM, stop)
        (gate / "pids").write_text(f"{os.getpid()} {child.pid}")
        pause(0)
        n, pending = 0, b""
        with selectors.DefaultSelector() as sel:
            sel.register(child.stdout, selectors.EVENT_READ)
            while True:
                check()
                if not sel.select(0.05):
                    continue
                data = os.read(child.stdout.fileno(), 65536)
                if not data:
                    break
                pending += data
                while b"\n" in pending:
                    line, pending = pending.split(b"\n", 1)
                    sys.stdout.buffer.write(line + b"\n")
                    sys.stdout.buffer.flush()
                    n += 1
                    pause(n)
        if pending:
            return 4
        return child.wait(timeout=3)
    finally:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        terminate(child)
        child.stdout.close()


def gone(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return True
    return False


class Gate:
    def __init__(self, bindir, rows):
        self.path = Path(tempfile.mkdtemp(dir=bindir, prefix="gate-"))
        with (bindir / "armed").open("x") as f:
            json.dump({"name": self.path.name, "rows": rows}, f)

    def wait(self, n):
        until((self.path / f"at-{n}").exists, f"scanner at row {n}")

    def release(self, n):
        (self.path / f"go-{n}").touch()

    def wait_exit(self):
        for pid in (self.path / "pids").read_text().split():
            until(lambda: gone(int(pid)), "test scanner exit")


def frame(data):
    return struct.pack(">I", len(data)) + data


def receive(sock):
    def exact(n):
        buf = bytearray()
        while len(buf) < n:
            data = sock.recv(n - len(buf))
            if not data:
                raise EOFError("service closed before a full response")
            buf.extend(data)
        return bytes(buf)

    size, = struct.unpack(">I", exact(4))
    assert 0 < size <= 8_388_608, size
    return json.loads(exact(size).decode("utf-8"))


class Lab:
    """One private instance, no inherited user credentials or production data."""

    def __init__(self, bindir):
        self.source = Path(bindir).resolve(strict=True)
        self.proc = None
        self.gates = []

    def __enter__(self):
        self.temp = tempfile.TemporaryDirectory(prefix="am-qa-", dir="/tmp")
        try:
            self.root = Path(self.temp.name).resolve()
            self.home = self.root / "data"
            self.bin = self.root / "bin"
            self.folder = self.root / "project"
            for path in (self.home, self.bin, self.folder):
                path.mkdir(mode=0o700)
            self.env = {
                "AMAZME_NATIVE_HOME": str(self.home),
                "PATH": "/usr/bin:/bin",
                "HOME": str(self.root),
                "TMPDIR": str(self.root),
                "LANG": "en_US.UTF-8",
            }
            for binary in ("service", "ctl", "desktop", "executor", "runner", "gateway", "amazme-voice", "amazme-ax"):
                if (self.source / binary).is_file():
                    shutil.copy2(self.source / binary, self.bin / binary)
            shutil.copy2(self.source / "scan", self.bin / "scan-real")
            shutil.copyfile(__file__, self.bin / "scan")
            (self.bin / "scan").chmod(0o700)
            (self.folder / "first.txt").write_bytes(b"alpha\n")
            (self.folder / "second-中文.bin").write_bytes(bytes([0, 127, 255]))
            self.secret = self.root / "outside"
            self.secret.write_bytes(b"outside the granted folder")
            (self.folder / "third-link").symlink_to(self.secret)
            (self.folder / "unreadable").write_bytes(b"private")
            (self.folder / "unreadable").chmod(0)
            self.start()
            return self
        except BaseException:
            self.__exit__(*sys.exc_info())
            raise

    def __exit__(self, exc_type, exc, tb):
        try:
            if self.proc and self.proc.poll() is None:
                try:
                    if exc_type is None:
                        self.stop()
                finally:
                    terminate(self.proc)
            for gate in self.gates:
                if (gate.path / "pids").exists():
                    gate.wait_exit()
        finally:
            self.temp.cleanup()

    def launch(self):
        with (self.root / "service.log").open("ab") as log:
            return subprocess.Popen([self.bin / "service", self.bin / "scan"],
                                    cwd=self.root, env=self.env, stdout=log, stderr=log,
                                    stdin=subprocess.DEVNULL)

    def start(self):
        assert not self.proc or self.proc.poll() is not None
        self.proc = self.launch()
        endpoint = self.home / "endpoint.json"

        def ready():
            assert self.proc.poll() is None, f"service exited with {self.proc.returncode}"
            try:
                self.ep = json.loads(endpoint.read_text())
                return self.ep["pid"] == self.proc.pid and self.ask("status")["status"] == "ok"
            except (FileNotFoundError, ConnectionRefusedError, json.JSONDecodeError):
                return False

        until(ready, "service endpoint")
        assert self.ep["v"] == 1 and len(self.ep["token"]) == 64
        assert stat.S_IMODE(self.home.stat().st_mode) == 0o700
        assert not (endpoint.stat().st_mode & 0o077)

    def stop(self):
        assert self.ask("shutdown")["status"] == "ok"
        assert self.proc.wait(timeout=8) == 0

    def crash(self):
        assert self.proc.poll() is None
        self.proc.kill()
        assert self.proc.wait(timeout=8) == -signal.SIGKILL

    def arm(self, *counts):
        gate = Gate(self.bin, counts)
        self.gates.append(gate)
        return gate

    def connect(self):
        sock = socket.socket(socket.AF_UNIX)
        try:
            sock.settimeout(4)
            sock.connect(self.ep["socket"])
            return sock
        except BaseException:
            sock.close()
            raise

    def packet(self, op, token=None, version=1, **fields):
        req = {"op": op, **fields}
        obj = {"v": version, "token": self.ep["token"] if token is None else token, "request": req}
        return frame(json.dumps(obj, ensure_ascii=False).encode())

    def ask(self, op, **fields):
        with self.connect() as conn:
            conn.sendall(self.packet(op, **fields))
            return receive(conn)

    def wait_view(self, sid, predicate):
        def check():
            reply = self.ask("show", session=sid)
            if reply["status"] == "ok" and predicate(reply["view"]):
                return reply
            return None

        return until(check, f"session {sid}")

    def submit(self, session, run, note="本地检查"):
        return self.ask("check", session=session, id=run, note=note)

    def create(self, sid, folder=None):
        ack = self.ask("create", id="opened", session=sid, folder=str(folder or self.folder))
        assert ack["status"] == "ok" and ack["seq"] == 1
        return ack

    def agent(self, *args, ok=True):
        p = subprocess.run([self.bin / "ctl", "agent", *args], cwd=self.root, env=self.env,
                           text=True, capture_output=True, timeout=10)
        assert p.returncode == (0 if ok else 1), (args, p.stdout[-500:], p.stderr[-300:])
        return json.loads(p.stdout.strip().splitlines()[-1])

    def ctl(self, op, **fields):
        raw = json.dumps({"op": op, **fields}, ensure_ascii=False)
        result = subprocess.run([self.bin / "ctl", "request", raw], env=self.env, cwd=self.root,
                                check=True, stdout=subprocess.PIPE, timeout=8)
        return json.loads(result.stdout)


def files(lab):
    """Content, links, metadata and names must all be unchanged by inspection."""
    state = {}
    for p in [*lab.folder.iterdir(), lab.secret]:
        info = p.lstat()
        if p.is_symlink():
            data = os.readlink(p)
        elif info.st_mode & 0o444:
            data = p.read_bytes()
        else:
            data = None
        state[p.name] = (info.st_ino, info.st_mode, info.st_mtime_ns, info.st_size, data)
    return state


def verify_report(lab, reply):
    assert reply["status"] == "ok"
    view = reply["view"]
    assert (view["phase"], view["valid"], view["issues"]) == ("partial", 2, 2), view
    by_name = {item["path"]: item for item in reply["items"]}
    assert len(reply["items"]) == len(by_name) == 4
    assert by_name["third-link"]["status"] == "link"
    assert by_name["unreadable"]["status"] == "unreadable"
    for name in ("first.txt", "second-中文.bin"):
        data = (lab.folder / name).read_bytes()
        assert by_name[name]["status"] == "ok"
        assert by_name[name]["size"] == len(data)
        assert by_name[name]["version"] == "sha256:" + hashlib.sha256(data).hexdigest()
    assert b"outside the granted folder" not in json.dumps(reply).encode()


def protocol(lab):
    endpoint = lab.ep
    second = lab.launch()
    try:
        second.wait(timeout=5)
        assert json.loads((lab.home / "endpoint.json").read_text()) == endpoint
    finally:
        terminate(second)
    assert lab.ask("shutdown", token="0" * 64)["status"] == "denied"
    assert lab.ask("shutdown", version=2)["status"] == "version"
    for bad in [frame(b""), struct.pack(">I", 65537), frame(b"\xff")]:
        with lab.connect() as conn:
            conn.sendall(bad)
            try:
                assert conn.recv(1) == b""
            except ConnectionResetError:
                pass
    with lab.connect() as conn:
        conn.sendall(frame(b"{"))
        assert receive(conn)["status"] == "invalid"
    # A partial frame must not block another client. Complete an interrupted
    # UTF-8 character in the same send as two subsequent independent frames.
    packet = lab.packet("create", id="open", session="protocol", folder=str(lab.folder), note="测试")
    split = packet.index("测".encode()) + 1
    with lab.connect() as conn:
        for piece in [packet[:1], packet[1:3], packet[3:split]]:
            conn.sendall(piece)
            assert lab.ask("status")["status"] == "ok"
        conn.sendall(packet[split:] + lab.packet("list") + lab.packet("status", token=""))
        assert receive(conn)["seq"] == 1
        assert [s["id"] for s in receive(conn)["sessions"]] == ["protocol"]
        assert receive(conn)["status"] == "denied"
    assert lab.ctl("show", session="protocol")["view"]["note"] == "测试"


def retry_and_disconnect(lab):
    sid = "reconnect"
    lab.create(sid)
    gate = lab.arm(1)
    check = dict(session=sid, id="A", note="本地检查")
    with lab.connect() as conn:
        conn.sendall(lab.packet("check", **check))
        # Confirm the response reached the socket, then discard it unread.
        assert conn.recv(1, socket.MSG_PEEK)
    gate.wait(1)
    first = lab.wait_view(sid, lambda v: v["seq"] == 4)
    assert len(first["items"]) == 1
    copy = lab.ctl("check", **check)
    assert copy["status"] == "ok" and copy["seq"] == 2 and copy["run"] == "A"
    assert lab.ask("check", **check, folder=str(lab.root))["status"] == "conflict"
    assert lab.ask("show", session=sid, after=4)["status"] == "unchanged"
    # No client is connected. The service still has to drain the worker.
    gate.release(1)
    gate.wait_exit()
    last = lab.wait_view(sid, lambda v: v["phase"] == "partial")
    verify_report(lab, last)
    tail = lab.ask("events", session=sid, after=4)
    assert [e["seq"] for e in tail["events"]] == list(range(5, last["seq"] + 1))
    assert tail["events"][-1]["kind"] == "finished"
    assert lab.ask("check", **check) == copy
    assert lab.ctl("show", session=sid) == last


def competing_clients(lab):
    from concurrent.futures import ThreadPoolExecutor

    sid = "reconnect"
    previous = lab.ask("show", session=sid)
    gate = lab.arm(0)
    with ThreadPoolExecutor(max_workers=2) as pool:
        answers = list(pool.map(lambda _: lab.submit(sid, "B"), range(2)))
    assert answers[0] == answers[1] and answers[0]["status"] == "ok"
    gate.wait(0)
    lab.wait_view(sid, lambda v: v["phase"] == "running")
    assert lab.ask("stop", id="old", expected="A", session=sid)["status"] == "conflict"
    assert lab.submit(sid, "C")["status"] == "conflict"
    stopped = lab.ask("stop", id="current", expected="B", session=sid)
    assert stopped["status"] == "ok" and stopped["view"]["phase"] == "stopped"
    gate.wait_exit()
    assert lab.ask("show", session=sid)["view"] == stopped["view"]
    assert lab.ask("show", session=sid, expected="A") == previous

    # Both executor slots can run with a second session using the same
    # request ID. A third session must remain stoppable while queued.
    other = "parallel"
    lab.create(other)
    lab.create("queued")
    gate = lab.arm(1)
    assert lab.submit(sid, "next")["status"] == "ok"
    gate.wait(1)
    assert lab.ask("stop", id="current", expected="B", session=sid) == stopped
    second = lab.arm(1)
    assert lab.submit(other, "next")["status"] == "ok"
    second.wait(1)
    assert lab.submit("queued", "next")["status"] == "ok"
    assert lab.ask("show", session="queued")["view"]["phase"] == "queued"
    cancelled = lab.ask("stop", id="cancel", expected="next", session="queued")
    assert cancelled["view"]["phase"] == "stopped"
    second.release(1)
    gate.release(1)
    for key in (sid, other):
        final = lab.wait_view(key, lambda v: v["phase"] == "partial")
        verify_report(lab, final)
        assert final["run"] == "next"
    gate.wait_exit()
    second.wait_exit()
    assert lab.ask("show", session="queued")["view"] == cancelled["view"]


def restart(lab, cut):
    sid = f"recover-{cut}"
    lab.create(sid)
    gate = lab.arm(0) if cut == 0 else lab.arm(1, 2)
    ack = lab.submit(sid, "A")
    assert ack["status"] == "ok"
    for n in ([0] if cut == 0 else [1, 2]):
        gate.wait(n)
        before = lab.wait_view(sid, lambda v: v["seq"] == 3 + n)
        assert len(before["items"]) == n
        if n != cut:
            gate.release(n)
    old_token = lab.ep["token"]
    lab.crash()
    gate.wait_exit()
    lab.start()
    assert lab.ask("status", token=old_token)["status"] == "denied"
    final = lab.wait_view(sid, lambda v: v["phase"] == "partial")
    assert final["view"]["attempt"] == 2 and final["run"] == "A"
    stale = lab.ask("show", session=sid, offset=1, after=before["seq"])
    assert stale["status"] == "conflict"
    verify_report(lab, final)
    assert lab.submit(sid, "A") == ack
    events = lab.ask("events", session=sid)["events"]
    assert [e["seq"] for e in events] == list(range(1, final["seq"] + 1))
    attempts = [e["attempt"] for e in events if e["kind"] == "started"]
    assert attempts == [1, 2], attempts
    assert [e["kind"] for e in events].count("queued") == 1
    assert [e["kind"] for e in events].count("finished") == 1


def replaced_folder(lab):
    sid = "bound"
    project = lab.root / "original"
    project.mkdir()
    created = lab.create(sid, project)
    identity = created["view"]["root"]
    assert identity
    project.rename(lab.root / "moved")
    assert lab.create(sid, project) == created
    invalid = lab.ask("create", id="new", session="missing", folder=str(project))
    assert invalid["status"] == "invalid" and invalid["message"]
    for run in ("missing", "replaced"):
        if run == "replaced":
            project.mkdir()
            (project / "not-selected").write_text("must not be scanned")
        assert lab.create(sid, project) == created
        direct = subprocess.run([lab.bin / "scan-real", project, lab.home, str(os.getpid()), identity],
                                env={}, stdout=subprocess.PIPE, timeout=5)
        assert direct.returncode == 6 and not direct.stdout
        ack = lab.submit(sid, run)
        assert ack["status"] == "ok" and ack["view"]["root"] == identity
        failed = lab.wait_view(sid, lambda v: v["phase"] == "failed")
        assert failed["view"]["detail"] and not failed["items"]


def backpressure(lab):
    project = lab.root / "large"
    (project / "a").mkdir(parents=True)
    for i in range(129):
        (project / "a" / f"row-{i:03}").write_bytes(bytes([i]))
    # The last file in traversal would sort *before* "a/row-000" if an
    # implementation reordered the growing result set by full path.
    (project / "a-last").write_bytes(b"z")
    lab.create("large", project)
    gate = lab.arm(129)
    assert lab.submit("large", "A")["status"] == "ok"
    gate.wait(129)
    first = lab.wait_view("large", lambda v: v["valid"] == 129)
    gate.release(129)
    gate.wait_exit()
    lab.wait_view("large", lambda v: v["phase"] == "done")
    last = lab.ask("show", session="large", offset=128, after=first["seq"])
    assert first["more"] and not last["more"]
    assert len(first["items"]) == 128 and len(last["items"]) == 2
    paths = [e["path"] for e in first["items"] + last["items"]]
    assert paths == [f"a/row-{i:03}" for i in range(129)] + ["a-last"]
    with lab.connect() as slow:
        slow.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1024)
        slow.sendall(lab.packet("show", session="large") * 16)
        assert lab.ask("show", session="large", offset=128) == last
        assert lab.ask("status")["status"] == "ok"
    assert lab.ctl("show", session="large", offset=128) == last


def watch_signals(lab):
    # Open a watch stream, verify idle quietness, live push on agent and check mutations,
    # cursor catch-up on reconnect, watcher cap isolation, and clean disconnect.
    with lab.connect() as watcher:
        watcher.sendall(lab.packet("watch"))
        handshake = receive(watcher)
        assert handshake["status"] == "ok"
        base_seq = handshake["seq"]
        watcher.settimeout(0.15)
        try:
            extra = watcher.recv(1)
            raise AssertionError(f"unexpected idle traffic on watch socket: {extra!r}")
        except socket.timeout:
            pass
        watcher.settimeout(4)

        created = lab.agent("create", str(lab.folder), "--title", "监听测试")
        assert created["status"] == "ok"
        sid = created["view"]["id"]
        notice = receive(watcher)
        assert notice["seq"] > base_seq
        assert notice["kind"] == "agent" and notice["list"] and notice["attention"]
        assert notice["session"] == sid and notice["session_seq"] >= 1
        after_create = notice["seq"]

        pinned = lab.agent("pin", sid)
        assert pinned["status"] == "ok"
        notice2 = receive(watcher)
        assert notice2["seq"] > after_create and notice2["session"] == sid
        assert notice2["list"] and "seal" not in notice2

    # Cursor catch-up when reconnecting with an older cursor.
    with lab.connect() as catchup:
        catchup.sendall(lab.packet("watch", after=after_create))
        ack = receive(catchup)
        assert ack["status"] == "ok" and ack["seq"] >= notice2["seq"]
        missed = receive(catchup)
        assert missed["seq"] == ack["seq"] and missed["list"] and missed["attention"]

    # Pipelined stray bytes after watch must close cleanly without spinning or leaking a watcher slot.
    with lab.connect() as stray:
        stray.sendall(lab.packet("watch") + lab.packet("status"))
        assert receive(stray)["status"] == "ok"
        stray.settimeout(2)
        try:
            assert stray.recv(1) == b""
        except ConnectionResetError:
            pass

    # Fill MAX_WATCHERS (8) and verify 9th watch is rejected cleanly without blocking normal RPCs.
    holders = []
    try:
        for _ in range(8):
            conn = lab.connect()
            conn.sendall(lab.packet("watch"))
            assert receive(conn)["status"] == "ok"
            holders.append(conn)
        assert lab.ask("watch")["status"] == "busy"
        assert lab.ask("status")["status"] == "ok"
    finally:
        for conn in holders:
            conn.close()
    until(lambda: lab.ask("status")["status"] == "ok", "status after watchers close")


def main(bindir):
    if not __debug__:
        raise RuntimeError("QA requires Python assertions")
    with Lab(bindir) as lab:
        before = files(lab)
        protocol(lab)
        print("ok • single instance, credentials, version, framing", flush=True)
        watch_signals(lab)
        print("ok • lightweight change notices, catch-up and watcher cap", flush=True)
        retry_and_disconnect(lab)
        print("ok • lost ACK, disconnected execution, catch-up and versions", flush=True)
        competing_clients(lab)
        print("ok • concurrent submission, targeted stop and historical views", flush=True)
        replaced_folder(lab)
        print("ok • missing and replaced directory identities", flush=True)
        for cut in (0, 2):
            restart(lab, cut)
            print(f"ok • service killed after seq {3 + cut}, recovered same run", flush=True)
        backpressure(lab)
        assert files(lab) == before
        print("ok • slow reader, paging and read-only inspection", flush=True)


if __name__ == "__main__":
    if Path(__file__).name == "scan":
        sys.exit(proxy())
    if len(sys.argv) != 2 or not Path(sys.argv[1]).is_absolute():
        sys.exit("Usage: python3 native/qa/service_test.py /absolute/bin")
    main(sys.argv[1])
