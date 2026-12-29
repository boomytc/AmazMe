#!/usr/bin/python3
"""Queue recall against an offline service, ctl, private PTY and real workers."""
from contextlib import contextmanager
import os
from pathlib import Path
import pty
import select
import shutil
import subprocess
import sys
import tempfile
import time


# Arm this only after PauseLab has the second read in flight. Leave the
# preview worker's stdin untouched and exec the original binary in-place.
if __name__ == "__main__" and Path(__file__).name == "executor":
    parent = int(sys.argv[1])
    here = Path(__file__).resolve().parent
    deadline = time.monotonic() + 30
    (here / "at-preview").touch()
    while not (here / "go-preview").exists():
        if parent <= 1 or os.getppid() != parent or time.monotonic() >= deadline:
            raise SystemExit(5)
        time.sleep(0.02)
    real = str(here / "executor-real")
    os.execv(real, [real, *sys.argv[1:]])


from offline import build
from pause_test import PauseLab
from service_test import terminate


@contextmanager
def terminal(lab):
    master, slave = pty.openpty()
    try:
        proc = subprocess.Popen([lab.bin / "console", "--session", "s"], cwd=lab.root, env=lab.env,
                                stdin=slave, stdout=slave, stderr=slave, start_new_session=True)

        def ask(command, marker):
            os.write(master, (command + "\n").encode())
            data = bytearray()
            deadline = time.monotonic() + 8
            while marker.encode() not in data:
                assert proc.poll() is None and time.monotonic() < deadline, (command, bytes(data[-500:]))
                if select.select([master], [], [], 0.1)[0]:
                    data.extend(os.read(master, 16384))
            return data.decode(errors="replace")

        try:
            yield ask
            os.write(master, b"/quit\n")
            assert proc.wait(timeout=5) == 0
        finally:
            terminate(proc)
    finally:
        os.close(slave)
        os.close(master)


def check(fixture, clients):
    with PauseLab(fixture) as lab:
        assert not (lab.bin / "model").exists()
        shutil.copy2(Path(clients) / "console", lab.bin / "console")
        lab.wait("first")
        shared = "重复内容，保留一条"
        follow = "稍后再做"
        queue = ("queue", "s", "--run", "r", "--branch", "main")

        def items():
            page = lab.agent(*queue)
            assert page["branches"] == ["main"] and page["run"] == "r"
            return [(i["kind"], i["path"], i["text"]) for i in page["entries"]]

        def take(item, key, lane="steer", run="r", branch="main"):
            return ("withdraw", "s", run, lane, item, "--branch", branch, "--id", key)

        for item in ("a", "b"):
            lab.agent("steer", "s", "r", shared, "--id", item)
        assert items() == [("steer", "a", shared), ("steer", "b", shared)]
        assert lab.view()["queued"] == 2 and shared not in str(lab.agent("list"))
        pipe = subprocess.run([lab.bin / "console", "--session", "s"], cwd=lab.root, env=lab.env,
                              input="/queue\n/withdraw 1\n", capture_output=True, text=True, timeout=10)
        assert pipe.returncode == 1 and "ctl agent withdraw" in pipe.stdout
        assert lab.view()["queued"] == 2 and not lab.view()["drafts"]
        first = take("a", "take-a")
        with terminal(lab) as ask:
            shown = ask("/queue", "/withdraw 序号")
            assert shown.count(shared) == 2 and "1  插话" in shown and "2  插话" in shown
            for target in (take("a", "wrong", lane="followup"), take("a", "wrong", run="stale"),
                           take("a", "wrong", branch="other")):
                assert lab.agent(*target, ok=False)["status"] == "conflict"
            ack = lab.agent(*first)
            assert ack["view"]["phase"] == "executing" and ack["view"]["drafts"] == [shared]
            # The displayed first item is gone. A stale console index cannot
            # take the identical message that moved into its position.
            ask("/withdraw 1", "[conflict]")
            assert items() == [("steer", "b", shared)]
            assert lab.agent(*take("b", "take-a"), ok=False)["status"] == "conflict"

        lab.agent("pause", "s", "r", "--id", "p1")
        lab.release("first")
        parked = lab.agent("watch", "s")["view"]
        assert parked["phase"] == "paused" and parked["queued"] == 1 and parked["drafts"] == [shared]
        assert "active=0 checks=0 workers=0" in lab.ask("status")["message"]
        lab.crash()
        lab.start()
        assert lab.view() == parked and items() == [("steer", "b", shared)]
        assert lab.agent(*first) == ack and lab.view() == parked
        assert lab.agent(*take("b", "while-paused"), ok=False)["status"] == "conflict"

        lab.agent("resume", "s", "r", "p1")
        lab.wait("second")
        lab.agent("followup", "s", "r", follow, "--id", "later")
        with terminal(lab) as ask:
            assert "2  排队" in ask("/queue", "/withdraw 序号")
            ask("/withdraw 2", "已取回")
            drafts = ask("/drafts", follow)
            assert shared in drafts and "草稿 2" in drafts
        assert items() == [("steer", "b", shared)] and lab.view()["drafts"] == [shared, follow]
        assert lab.agent(*take("later", "twice", lane="followup"), ok=False)["status"] == "conflict"

        # A pending correction supersedes the write proposal at prepare.
        # Pause that step so its user message reaches history before the
        # next model turn can be dispatched. Neither approval nor key access.
        proxy = lab.bin / "next-executor"
        shutil.copyfile(__file__, proxy)
        proxy.chmod(0o700)
        proxy.replace(lab.bin / "executor")
        lab.release("second")
        lab.wait("preview")
        assert lab.view()["phase"] == "preparing"
        lab.agent("pause", "s", "r", "--id", "p2")
        lab.release("preview")
        reply = lab.agent("watch", "s")
        v = reply["view"]
        assert v["phase"] == "paused" and v["pause_id"] == "p2" and not v["pending"] and not v["queued"]
        tools = [m for m in reply["messages"] if m["role"] == "tool"]
        assert [m["call_id"] for m in tools] == ["first", "second", "proposal"]
        assert all("first.txt" in m["text"] and "alpha" in m["text"] for m in tools[:2])
        assert "Cancelled before execution" in tools[2]["text"]
        user = [m["text"] for m in reply["messages"] if m["role"] == "user"]
        assert user.count(shared) == 1 and follow not in user and not items()
        assert lab.agent(*take("b", "consumed"), ok=False)["status"] == "conflict"
        assert lab.view() == v and v["drafts"] == [shared, follow]
        assert "active=0 checks=0 workers=0" in lab.ask("status")["message"]
        assert lab.agent("usage", "all")["usage"]["settled"] == 1 and v["turn"] == 1
        lab.agent("stop", "s", "r")
        assert lab.view()["drafts"] == [shared, follow] and not (lab.folder / "proposal.txt").exists()
    print("ok: queued duplicates, stale PTY index, ctl replay, crash recovery and one consumed steer")


def window(fixture, clients):
    """Optional, explicitly foreground-only check for the gated offline session."""
    import json
    from desktop_test import Workbench
    from service_test import until

    with PauseLab(fixture) as lab:
        lab.wait("first")
        shutil.copy2(Path(clients) / "desktop", lab.bin / "desktop")
        ui = Workbench(lab)
        draft = "保留当前输入"
        queued = "稍后核对第二个文件"
        merged = draft + "\n" + queued
        lab.agent("followup", "s", "r", queued, "--id", "queued-for-window")
        with ui.open("--session", "s"):
            ui.visible("消息队列")
            ui.act("type", draft)
            until(lambda: ui.drafts() == [draft], "initial chat draft")
            ui.act("press", "消息队列")
            ui.visible(queued, "撤回", "本地草稿")
            ui.evidence("message-queue")
            ui.act("press", "撤回")
            until(lambda: lab.view()["drafts"] == [queued], "return queued body without editing the composer")
            ui.visible(queued, "加入草稿", "本地草稿")
            assert ui.drafts() == [draft] and not lab.view()["queued"]
        # Closing before insertion must leave the two independent copies:
        # ordinary input in the local Book, withdrawn message in the service.
        with ui.open("--session", "s"):
            ui.visible("消息队列")
            ui.act("press", "消息队列")
            ui.visible("加入草稿", queued, "本地草稿")
            ui.act("press", "加入草稿")
            until(lambda: ui.drafts() == [merged] and not json.loads(ui.book.read_text()).get("outgoing"),
                  "committed draft and acknowledged take")
            ui.visible("队列为空", "本地草稿")
            ui.act("cmd-return")
            assert ui.drafts() == [merged]
        with ui.open("--session", "s"):
            until(lambda: ui.note() == merged, "returned draft survives reopening")
            assert "消息队列" not in ui.labels()
        view = lab.view()
        assert view["phase"] == "executing" and not view["queued"] and not view["drafts"] and view["turn"] == 1
        transcript = lab.agent("show", "s")["messages"]
        assert all(queued not in m["text"] and draft not in m["text"] for m in transcript)
        lab.agent("pause", "s", "r", "--id", "end-queue-test")
        lab.release("first")
        assert lab.agent("watch", "s")["view"]["phase"] == "paused"
        lab.agent("stop", "s", "r")
        assert not (lab.folder / "proposal.txt").exists()
    print("ok: desktop queue withdrawal, independent drafts, acknowledged insertion, reopen and no send")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: queue_test.py CLIENT_DIRECTORY")
    with tempfile.TemporaryDirectory(prefix="am-queue-", dir="/tmp") as tmp:
        target = Path(tmp).resolve() / "fixture"
        build(target)
        check(target, Path(sys.argv[1]).resolve(strict=True))
