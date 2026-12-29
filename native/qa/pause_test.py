#!/usr/bin/python3
"""Offline pause/resume process tests and a gated desktop test fixture."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

QA = Path(__file__).resolve().parent
NATIVE = QA.parent
MANIFEST = """Package {
    name: "pauseseed"
    version: "0.1.0"
    entry: "pauseseed.main"
    caps: [.Env, .Fs, .Clock, .Stdio]
    deps: [
        Dep { name: "agent" }
        Dep { name: "agentdb", caps: [.Fs, .Clock, .Stdio] }
        Dep { name: "bsqlite", source: .Blood, caps: [.Fs, .Clock, .Stdio] }
    ]
}
"""
DISABLED = """namespace vault
pub fn read() -> Option<str> needs { std.sys.Process } { .None }
pub fn save(_key: str) -> bool needs { std.sys.Process } { false }
pub fn valid(_key: str) -> bool { false }
"""


def build(dest, *, review=False):
    """Compile only a private fixture. No repository or normal build output writes."""
    dest = Path(dest).resolve()
    if dest.exists():
        raise ValueError("Choose a new directory under a private temporary directory")
    compiler = Path(os.environ.get("BLOOD", NATIVE.parent / ".blood/toolchains/0.0.26/blood")).resolve(strict=True)
    default = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / "Library/Caches"))
    packages = Path(os.environ.get("BLOOD_CACHE_DIR", default / "AmazMe/native/blood-0.0.26/deps")) / "v1/pkgs"
    with tempfile.TemporaryDirectory(prefix="pause-build-", dir=dest.parent) as stage:
        stage = Path(stage)
        work = stage / "src"
        kind = "review" if review else "pause"
        target = kind + "seed"
        seed = work / target
        seed.mkdir(parents=True)
        source = (NATIVE / "workspace.blood").read_text()
        members = re.search(r"members:\s*\[([^\]]+)\]", source).group(1)
        for member in re.findall(r'"([a-z0-9_]+)"', members):
            (work / member).mkdir()
            for f in (NATIVE / member).iterdir():
                if not f.is_file() or f.suffix not in (".blood", ".c", ".h"):
                    continue
                if member != "vault" or f.name == "package.blood":
                    shutil.copyfile(f, work / member / f.name)
        (work / "vault/keychain.blood").write_text(DISABLED)
        shutil.copyfile(QA / (kind + "_seed.blood"), seed / "main.blood")
        manifest = MANIFEST.replace("pauseseed", target)
        if review:
            manifest = manifest.replace(".Env, .Fs,", ".Env, .Random, .Fs,", 1).replace(
                "    deps: [", '    ffi: Ffi {}\n    deps: [\n        Dep { name: "project", caps: [.Env, .Fs, .Random], allow_ffi: true }')
        (seed / "package.blood").write_text(manifest)
        (work / "workspace.blood").write_text(source.replace("members: [", f'members: ["{target}", ', 1))
        lock = (NATIVE / "package.lock").read_text()
        (work / "package.lock").write_text(lock)
        cache = stage / "cache/v1/pkgs"
        cache.mkdir(parents=True)
        for digest in re.findall(r'hash: "blake3:([0-9a-f]{64})"', lock):
            shutil.copytree(packages / digest, cache / digest, symlinks=True)
        for f in packages.iterdir():
            if re.fullmatch(r"\.(git|tag|ws)-[a-f0-9]{64}", f.name):
                shutil.copyfile(f, cache / f.name)
        if (packages / "ffi-symbols").exists():
            shutil.copytree(packages / "ffi-symbols", cache / "ffi-symbols")
        env = dict(PATH="/usr/bin:/bin:/Library/Developer/CommandLineTools/usr/bin", HOME=str(stage),
                   TMPDIR=str(stage), BLOOD_DB=str(stage / "db"), BLOOD_CACHE_DIR=str(stage / "cache"),
                   BLOOD_JOBS="3", BLOOD_THREADS="3", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
                   GIT_TERMINAL_PROMPT="0")

        def blood(*args):
            subprocess.run([compiler, *args], cwd=work, env=env, check=True)

        blood("pkg", "fetch", "--offline", "--frozen")
        blood("load", ".", "--frozen")
        out = stage / "bin"
        out.mkdir(mode=0o700)
        for name in [target, "ctl", "service", "executor", "scan"] + (["maintenance"] if review else []):
            blood("build", name + ".main", "--offline", "--frozen", "-o", out / name)
        (out / (".offline-" + kind)).touch()
        out.rename(dest)


def gate():
    """Delay, then exec the real read worker with original stdin and PID."""
    owner = int(sys.argv[1])
    if owner <= 1 or os.getppid() != owner:
        return 5
    here = Path(__file__).resolve().parent
    data = sys.stdin.buffer.read(8388609)
    w = json.loads(data)
    token = (w.get("call") or {}).get("id")
    if w["session"] == "s" and w["run"] == "r" and w["kind"] == "tool" and token in ("first", "second"):
        deadline = time.monotonic() + 180
        (here / ("at-" + token)).touch()
        while not (here / ("go-" + token)).exists():
            if os.getppid() != owner or time.monotonic() >= deadline:
                return 5
            time.sleep(0.02)
    with tempfile.TemporaryFile(dir=here) as f:
        f.write(data)
        f.seek(0)
        os.dup2(f.fileno(), 0)
        real = str(here / "executor-real")
        os.execv(real, [real, *sys.argv[1:]])


if __name__ == "__main__" and Path(__file__).name == "executor":
    raise SystemExit(gate())

from service_test import Lab, until


class PauseLab(Lab):
    """An isolated session s / run r with two reads and a write proposal."""

    def start(self):
        if self.proc is None:
            if not (self.source / ".offline-pause").is_file():
                raise ValueError("Expected the fixture built by pause_test.py build")
            subprocess.run([self.source / "pauseseed", self.home, self.folder], check=True, cwd=self.root,
                           env=self.env, timeout=10)
            exe = self.bin / "executor"
            exe.rename(self.bin / "executor-real")
            shutil.copyfile(__file__, exe)
            exe.chmod(0o700)
        super().start()

    def wait(self, token):
        until((self.bin / ("at-" + token)).exists, "worker at " + token)

    def release(self, token):
        (self.bin / ("go-" + token)).touch()

    def agent(self, *args, ok=True):
        p = subprocess.run([self.bin / "ctl", "agent", *args], cwd=self.root, env=self.env,
                           text=True, capture_output=True, timeout=10)
        assert p.returncode == (0 if ok else 1), (args, p.stdout[-500:], p.stderr[-300:])
        return json.loads(p.stdout.strip().splitlines()[-1])

    def view(self):
        return self.agent("show", "s")["view"]


def check(dest):
    with PauseLab(dest) as lab:
        lab.wait("first")
        assert lab.view()["phase"] == "executing"
        assert "active=1 checks=0 workers=1" in lab.ask("status")["message"]
        ledger = lab.agent("usage", "all")["usage"]
        assert ledger["settled"] == 1 and ledger["unconfirmed"] == 0 and ledger["pending"] == 0
        holding = lab.agent("pause", "s", "r", "--id", "p1")["view"]
        assert holding["phase"] == "executing" and holding["pause_id"] == "p1"
        lab.release("first")
        parked = lab.agent("watch", "s")["view"]
        assert parked["phase"] == "paused" and parked["pause_id"] == "p1"
        assert "active=0 checks=0 workers=0" in lab.ask("status")["message"]
        lab.crash()
        lab.start()
        assert lab.view() == parked
        resume = ("resume", "s", "r", "p1", "--id", "go1")
        ack = lab.agent(*resume)
        lab.wait("second")
        lab.agent("pause", "s", "r", "--id", "p2")
        lab.release("second")
        again = lab.agent("watch", "s")["view"]
        assert again["phase"] == "paused" and again["pause_id"] == "p2"
        assert lab.agent(*resume) == ack and lab.view() == again
        assert lab.agent("resume", "s", "r", "p1", ok=False)["status"] == "conflict"
        assert lab.view() == again
        lab.agent("resume", "s", "r", "p2")
        approval = lab.agent("watch", "s")
        assert approval["view"]["phase"] == "approval" and not approval["view"]["pause_id"]
        assert [m["call_id"] for m in approval["messages"] if m["role"] == "tool"] == ["first", "second"]
        assert lab.agent("usage", "all")["usage"]["settled"] == 1
        lab.agent("stop", "s", "r")
        assert lab.view()["phase"] == "stopped" and not (lab.folder / "proposal.txt").exists()
        print("ok: two reads, two pauses, process death/reopen, stale signal, preserved approval and stop")


def window(dest, clients):
    from desktop_test import Workbench
    from service_test import terminate

    with PauseLab(dest) as lab:
        lab.wait("first")
        for name in ("desktop", "console"):
            shutil.copy2(Path(clients) / name, lab.bin / name)
        ui = Workbench(lab)
        draft = "保留下一条消息"
        with ui.open("--session", "s"):
            ui.visible("执行工具", "暂停")
            ui.act("type", draft)
            until(lambda: ui.drafts() == [draft], "hold draft")
            ui.act("press", "暂停")
            key = until(lambda: lab.view()["pause_id"], "submitted pause")
            ui.visible("正在暂停")
        lab.release("first")
        parked = lab.agent("watch", "s")["view"]
        assert parked["phase"] == "paused" and parked["pause_id"] == key
        lab.crash()
        lab.start()
        assert lab.view() == parked
        command = [lab.bin / "console", "--session", "s"]
        with ui.open("--session", "s"):
            ui.visible("已暂停", "直接继续", "发送并继续")
            assert ui.drafts() == [draft]
            ui.act("press", "直接继续")
            lab.wait("second")
            ui.visible("执行工具", "暂停")
            assert ui.drafts() == [draft]
            proc = subprocess.Popen(command, cwd=lab.root, env=lab.env, stdin=subprocess.PIPE,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                proc.stdin.write("/pause\n")
                proc.stdin.flush()
                new = until(lambda: lab.view()["pause_id"], "terminal pause")
                assert new != key
                ui.visible("正在暂停")
                lab.release("second")
                out, _ = proc.communicate(timeout=12)
                assert proc.returncode == 4 and "/continue" in out
            finally:
                terminate(proc)
            ui.visible("已暂停", "直接继续")
            assert lab.agent("resume", "s", "r", key, ok=False)["status"] == "conflict"
            assert lab.view()["pause_id"] == new
            complete = subprocess.run(command, cwd=lab.root, env=lab.env, input="/continue\n",
                                      capture_output=True, text=True, timeout=15)
            assert complete.returncode == 4, (complete.returncode, complete.stdout[-300:])
            ui.visible("等待确认", "查看请求")
            assert lab.view()["pending"]["id"] == "proposal"
            assert ui.drafts() == [draft] and not (lab.folder / "proposal.txt").exists()
            lab.agent("stop", "s", "r")
            ui.visible("已停止")
            assert not (lab.folder / "proposal.txt").exists()
    print("ok: window closed while pausing, service killed, two clients resumed, stale ticket refused, draft and approval intact")


def exercise(clients=None):
    with tempfile.TemporaryDirectory(prefix="am-pauses-", dir="/tmp") as tmp:
        dest = Path(tmp).resolve() / "fixture"
        build(dest)
        check(dest)
        if clients is not None:
            window(dest, Path(clients).resolve(strict=True))


if __name__ == "__main__":
    if len(sys.argv) == 1:
        exercise()
    elif len(sys.argv) == 3 and sys.argv[1] == "--window":
        exercise(sys.argv[2])
    elif len(sys.argv) == 3 and sys.argv[1] == "build":
        build(sys.argv[2])
    elif len(sys.argv) == 2:
        check(sys.argv[1])
    else:
        raise SystemExit("usage: pause_test.py [--window CLIENT_DIRECTORY] | [build] PRIVATE_FIXTURE_DIR")
