#!/usr/bin/python3
"""Offline pause/resume process tests and a gated desktop test fixture."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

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

from offline import build
from service_test import Lab, until


class PauseLab(Lab):
    """An isolated session s / run r with two reads and a write proposal."""

    fixture = "pause"
    seed_args = ()

    def start(self):
        if self.proc is None:
            if not (self.source / (".offline-" + self.fixture)).is_file():
                raise ValueError("Expected a private offline fixture")
            (self.home / ".amazme-native-v1").touch(mode=0o600, exist_ok=False)
            subprocess.run([self.source / (self.fixture + "seed"), self.home, self.folder, *self.seed_args], check=True, cwd=self.root,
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

    def view(self):
        return self.agent("show", "s")["view"]


class QuestionLab(PauseLab):
    seed_args = ("question",)


def question_window(dest, clients):
    from desktop_test import Workbench

    with QuestionLab(dest) as lab:
        shutil.copy2(Path(clients) / "desktop", lab.bin / "desktop")
        ui = Workbench(lab)
        draft = "保留下一条消息"
        with ui.open("--session", "s", isolated=True):
            ui.visible("回答问题", "直接答复", "答复「CSV」", "答复「JSON」")
            assert "待处理 (1)" not in ui.labels() and "提问" not in ui.labels()
            ui.act("type", draft)
            until(lambda: ui.drafts() == [draft], "ordinary draft persisted")
            ui.evidence("quick-reply")
            ui.act("press", "回答问题")
            ui.visible("发送回答")
            assert "直接答复" not in ui.labels()
            ui.act("escape")
            ui.visible("直接答复")
            until(lambda: ui.note() == draft, "Escape restores unsent chat text")
            assert lab.view()["phase"] == "question"
            ui.act("press", "回答问题")
            ui.visible("发送回答")
            ui.act("press", "返回对话")
            ui.visible("直接答复")
            ui.act("press", "答复「JSON」")
            until(lambda: lab.view()["phase"] != "question", "service accepted the selected answer")
            messages = lab.agent("show", "s")["messages"]
            assert [m["text"] for m in messages if m["role"] == "user"][-1] == "JSON"
            until(lambda: "直接答复" not in ui.labels(), "question no longer pending")
            assert ui.drafts() == [draft]
    print("ok • one-tap quick reply sent against the live question without consuming the draft")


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
            ui.visible("调用工具", "暂停")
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
        # Restore a private image draft without touching the pasteboard.
        from hashlib import sha256
        from local_model_test import png
        book = json.loads(ui.book.read_text())
        saved, = book["drafts"]
        pixels = png(48, 32)
        key_hash = sha256(pixels).hexdigest()
        cache = ui.book.parent / "attachments"
        cache.mkdir(mode=0o700, exist_ok=True)
        path = cache / key_hash
        path.write_bytes(pixels)
        path.chmod(0o600)
        item = dict(hash=key_hash, mime="image/png", name="图.png", width=48, height=32, bytes=len(pixels))
        saved["images"] = [dict(item=item, generation=book["generation"])]
        ui.book.write_text(json.dumps(book))
        with ui.open("--session", "s", "--width", "600", "--height", "520", isolated=True):
            ui.visible("已暂停", "直接继续", "预览图片 1", "图文将保留在草稿中")
            assert "发送并继续" not in ui.labels()
            ui.evidence("paused-image")
            ui.act("press", "预览图片 1")
            ui.visible("图片 1 / 1", "从草稿移除")
            ui.act("escape")
            ui.visible("直接继续", "移除图片 1")
            assert ui.drafts() == [draft] and lab.view() == parked
            ui.act("press", "直接继续")
            lab.wait("second")
            ui.visible("调用工具", "暂停", "移除图片 1")
            assert ui.drafts() == [draft]
            ui.act("press", "移除图片 1")
            until(lambda: not json.loads(ui.book.read_text())["drafts"][0].get("images"), "only the image removed")
        with ui.open("--session", "s", isolated=True):
            ui.visible("调用工具", "暂停")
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
            assert ui.labels().count("查看请求") == 1 and "待处理 (1)" not in ui.labels()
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
