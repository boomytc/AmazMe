#!/usr/bin/python3
"""Local, cross-session search. Reuse the isolated model-free native fixture."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from desktop_test import Workbench
from offline import build
from pause_test import PauseLab
from service_test import until


def check(fixture, clients, window):
    with PauseLab(fixture) as lab:
        lab.wait("first")
        lab.agent("stop", "s", "r")
        lab.agent("archive", "s")
        lab.agent("create", str(lab.folder), "--session", "dest")
        source = lab.agent("show", "s")
        destination = lab.agent("show", "dest")
        assert source["view"]["archived"]
        message = next(m for m in source["messages"] if m["role"] == "user")
        title, original = source["view"]["title"], message["text"]
        seq = message["seq"]
        query = original[:4]
        lab.crash()
        lab.start()
        hits = lab.agent("search", query)["hits"]
        assert len(hits) == 1
        h = hits[0]
        assert h["archived"] and h["session"] == "s" and h["branch"] == "main" and h["seq"] == seq
        assert lab.agent("locate", "s", "main", str(seq))["content"] == original
        assert lab.agent("locate", "s", "other", str(seq), ok=False)["status"] == "missing"
        assert not lab.agent("search", query, "--session", "dest")["hits"]
        console = subprocess.run([clients / "console", "--session", "dest"],
                                 input=f"/search {query}\n/locate s main {seq}\n/status\n",
                                 text=True, cwd=lab.root, env=lab.env, timeout=10, capture_output=True, check=True)
        assert f"/locate s main {seq}" in console.stdout and console.stdout.count(original) >= 2
        assert "会话 dest" in console.stdout.split(original)[-1]
        print("ok: located archived original after restart, terminal kept the destination session", flush=True)
        if window:
            shutil.copy2(clients / "desktop", lab.bin / "desktop")
            ui = Workbench(lab)
            with ui.open("--session", "dest"):
                ui.visible("工作区")
                ui.act("type", "新任务")
                until(lambda: ui.drafts() == ["新任务"], "initial task")
                ui.act("press", "搜索")
                ui.visible("查找正文   ⌘⌥F")
                ui.act("press", "查找正文   ⌘⌥F")
                ui.visible("关闭查找", "查找")
                until(lambda: ui.info().get("focused", {}).get("description") ==
                      "查找消息正文，包括已归档的会话", "focused search input")
                ui.act("type", query)
                until(lambda: ui.note() == query, "Unicode matches query")
                ui.act("return")
                row = f"{title}，分支 main，归档   ·   你   ·   #{seq}。{original}"
                ui.visible(row)
                ui.act("press", row)
                ui.visible("复制原文", "引用到草稿")
                ui.act("press", "引用到草稿")
                until(lambda: original in ui.note(), "original quoted")
                assert ui.note().startswith("新任务") and f"s/main  #{seq}" in ui.note()
                until(lambda: ui.drafts() == [ui.note()], "reference saved")
                assert json.loads(ui.book.read_text())["session"] == "dest"
            with ui.open():
                until(lambda: original in ui.note(), "draft recovered without sending")
                assert ui.note().count(original) == 1
            print("ok: window referenced original into an existing draft and recovered it without sending")
        assert lab.agent("show", "s") == source
        assert lab.agent("show", "dest") == destination


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3) or (len(sys.argv) == 3 and sys.argv[2] != "--window"):
        raise SystemExit("usage: history_search_test.py CLIENT_DIRECTORY [--window]")
    with tempfile.TemporaryDirectory(prefix="am-history-", dir="/tmp") as tmp:
        setup = Path(tmp).resolve() / "fixture"
        build(setup)
        check(setup, Path(sys.argv[1]).resolve(strict=True), len(sys.argv) == 3)
