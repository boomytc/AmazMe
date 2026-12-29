#!/usr/bin/python3
"""Drive a real, isolated desktop -> manual terminal -> PTY, without a model."""
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time

from desktop_test import Workbench
from service_test import Lab, until


def processes():
    rows = subprocess.check_output(["/bin/ps", "-ax", "-o", "pid=,ppid=,comm="], text=True).splitlines()
    return {int(pid): (int(parent), path) for pid, parent, path in
            (row.split(None, 2) for row in rows if len(row.split(None, 2)) == 3)}


def child_of(parent, name):
    return next((pid for pid, (ppid, cmd) in processes().items()
                 if ppid == parent and Path(cmd).name == name), None)


def check(bindir):
    with Lab(bindir) as lab:
        terminal = lab.bin / "terminal"
        shutil.copy2(lab.source / "terminal", terminal)
        lab.env["QA_SENTINEL"] = "must-not-be-inherited"
        for f in (".zshenv", ".zshrc"):
            (lab.root / f).write_text('touch "$HOME/startup-was-read"\n')
        args = [terminal, "--folder", lab.folder, "--root"]
        st = lab.folder.stat()
        identity = str(st.st_dev) + ":" + str(st.st_ino)
        for suffix, expected in [(["1:1"], 3), ([identity, "-c", "touch forbidden"], 2)]:
            p = subprocess.run([*args, *suffix], cwd=lab.root, env=lab.env, timeout=6, capture_output=True)
            assert p.returncode == expected and not (lab.folder / "forbidden").exists()

        original = lab.folder.rename(lab.root / "original")
        lab.folder.mkdir()
        try:
            p = subprocess.run([*args, identity], env=lab.env, cwd=lab.root, timeout=6, capture_output=True)
            assert p.returncode == 3
        finally:
            lab.folder.rmdir()
            original.rename(lab.folder)
        ui = Workbench(lab)

        def helpers():
            return [pid for pid, (_, path) in processes().items() if path == str(terminal)]

        def act(pid, *op):
            assert pid in helpers()
            return subprocess.check_output([ui.helper, str(pid), terminal, *op], text=True, timeout=15)

        def line(pid, text):
            act(pid, "type", text)
            act(pid, "return")

        def launch():
            assert not helpers()
            ui.visible("打开终端")
            ui.act("press", "打开终端")
            pid = until(lambda: next(iter(helpers()), None), "new manual terminal")
            act(pid, "wait")
            act(pid, "activate")
            shell = until(lambda: child_of(pid, "zsh"), "PTY shell")
            return pid, shell

        try:
            with ui.open("--folder", lab.folder, isolated=True):
                ui.visible("工作区")
                ui.act("type", "不发给模型")
                ui.act("press", "工作区")
                ui.visible("first.txt")
                before = lab.agent("list")["sessions"]
                assert len(before) == 1 and not before[0]["turn"]
                pid, shell = launch()
                line(pid, 'print -l "$PWD" "$HOME" "$QA_SENTINEL" "$AMAZME_NATIVE_HOME" "中文" > proof')
                proof = lab.folder / "proof"
                until(lambda: proof.is_file() and proof.stat().st_size > 0, "manual Unicode command")
                assert proof.read_text().splitlines() == [str(lab.folder), str(lab.root), "", "", "中文"]
                assert not (lab.root / "startup-was-read").exists()
                line(pid, "tty > device && stty size > grid")
                until((lab.folder / "grid").is_file, "PTY geometry")
                assert (lab.folder / "device").read_text().startswith("/dev/tty")
                assert all(int(n) > 0 for n in (lab.folder / "grid").read_text().split())
                line(pid, "sleep 45")
                foreground = until(lambda: child_of(shell, "sleep"), "interruptible foreground command")
                act(pid, "ctrl-c")
                until(lambda: foreground not in processes(), "Ctrl+C delivered to PTY")
                line(pid, "touch resumed")
                until((lab.folder / "resumed").exists, "next command after Ctrl+C")
                line(pid, "exit 7")
                until(lambda: shell not in processes(), "shell exit")
                time.sleep(0.3)
                act(pid, "return")
                until(lambda: pid not in processes(), "dismissed and reaped finished session")
                ui.act("activate")
                assert lab.agent("list")["sessions"] == before
                assert "不发给模型" in ui.drafts()
                pid, shell = launch()
                line(pid, "sleep 45")
                foreground = until(lambda: child_of(shell, "sleep"), "foreground command before close")
                act(pid, "close")
                until(lambda: {pid, shell, foreground}.isdisjoint(processes()), "terminal process tree reaped")
                ui.act("activate")
                assert lab.agent("list")["sessions"] == before
                assert "不发给模型" in ui.drafts()
                pid, shell = launch()
                ui.act("activate")
            # The window that owns the interactive shell is independent
            # from the conversation window. No text or draft is replayed.
            act(pid, "activate")
            line(pid, "touch after-close")
            until((lab.folder / "after-close").exists, "terminal survives workbench close")
            act(pid, "close")
            until(lambda: {pid, shell}.isdisjoint(processes()), "reap detached terminal and shell")
            assert lab.agent("list")["sessions"] == before
            print("ok • project terminal, isolated zsh, Unicode, PTY, Ctrl+C, shell exit, both close orders")
        finally:
            for pid in helpers():
                try:
                    act(pid, "close")
                    until(lambda: pid not in helpers(), "teardown", 3)
                except (AssertionError, subprocess.SubprocessError):
                    if pid in helpers():
                        os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(strict=True))
