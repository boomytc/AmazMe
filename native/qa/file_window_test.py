#!/usr/bin/python3
"""Test local typing, preview, approval, stale contents and separate chat drafts."""
import json
from pathlib import Path
import sys

from service_test import Lab, until
from desktop_test import Workbench


def check(bindir):
    with Lab(bindir) as lab:
        ui = Workbench(lab)
        target = lab.folder / "first.txt"
        initial = "原文\r\n第二行\r\n".encode()
        final = "替换为中文\r\nsecond line\r\n".encode()
        target.write_bytes(initial)
        sid = "editor"
        lab.agent("create", str(lab.folder), "--session", sid)
        chat = "不应成为文件内容"

        def edit(first, *, docked=True):
            ui.visible("工作区")
            ui.act("press", "工作区")
            if docked:
                ui.visible("预览文件，first.txt")
                ui.act("press", "预览文件，first.txt")
                ui.visible("在工作区打开文件")
                ui.act("press", "在工作区打开文件")
            else:
                ui.visible("first.txt")
                rows = [r for r in ui.info()["ax"] if r["role"] == "AXButton"]
                label, = [r.get("title") or r.get("value") for r in rows
                          if "first.txt" in (r.get("title") or r.get("value") or "")]
                ui.act("press", label)
            action = "编辑文件" if first else "继续编辑"
            ui.visible(action)
            ui.act("press", action)
            ui.visible("预览修改", "返回预览")
            until(lambda: ui.info().get("focused", {}).get("description") == "文件正文", "file focus")

        def drafts():
            return [e["text"].encode() for e in json.loads(ui.book.read_text())["edits"]]

        def verify():
            r = lab.agent("show", sid)
            assert not r["messages"] and r["view"]["turn"] == 0
            assert ui.drafts() == [chat]
            return r["view"]

        with ui.open("--session", sid, "--width", "600", "--height", "520", isolated=True):
            until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "chat focus")
            ui.visible("工作区")
            assert ui.note() == "" and ui.drafts() == []
            ui.act("type", chat)
            until(lambda: ui.drafts() == [chat], "chat draft")
            edit(True, docked=False)
            assert ui.note() == "原文\n第二行\n"
            ui.act("select-all")
            ui.act("type", "替换为中文")
            ui.act("return")
            ui.act("type", "second line")
            ui.act("return")
            until(lambda: drafts() == [final], "local CRLF file draft")
            assert ui.note() == "替换为中文\nsecond line\n"
            assert verify()["phase"] == "idle" and target.read_bytes() == initial
        with ui.open("--session", sid, "--dark", isolated=True):
            edit(False)
            assert ui.note() == "替换为中文\nsecond line\n"
            ui.act("press", "预览修改")
            ui.visible("查看请求")
            gate = verify()
            assert gate["phase"] == "approval" and gate["pending"]["name"] == "revise"
            assert target.read_bytes() == initial and drafts() == [final]
            ui.act("press", "查看请求")
            ui.visible("允许一次", "拒绝")
            ui.act("return")
            ui.act("tab")
            until(lambda: ui.info().get("focused", {}).get("title") == "返回对话", "neutral first review step")
            for _ in range(9):
                ui.act("tab")
                if ui.info().get("focused", {}).get("title") == "允许一次":
                    break
            else:
                raise AssertionError("approval control not reachable by Tab")
            for key in ("repeat-return", "repeat-space"):
                ui.act(key)
                assert verify()["seq"] == gate["seq"] and target.read_bytes() == initial
            ui.act("shift-tab")
            until(lambda: ui.info().get("focused", {}).get("title") == "拒绝", "backwards review step")
            ui.act("escape")
            until(lambda: ui.note() == chat, "review returned to the unchanged draft")
            ui.act("press", "查看请求")
            ui.visible("允许一次", "拒绝")
            ui.act("press", "允许一次")
            until(lambda: target.read_bytes() == final and not drafts(), "approved local edit")
            assert verify()["phase"] == "done"
            history = lab.agent("changes", sid)["changes"]
            assert len(history) == 1 and history[0]["tool"] == "revise"
            edit(True)
            ui.act("select-all")
            ui.act("type", "未批准的草稿")
            until(lambda: drafts() == ["未批准的草稿".encode()], "independent draft")
            ui.act("press", "预览修改")
            ui.visible("查看请求")
            ui.act("press", "查看请求")
            ui.visible("拒绝")
            ui.act("press", "拒绝")
            until(lambda: verify()["phase"] == "stopped", "denial")
            until(lambda: ui.note() == chat, "decision returned focus to the independent draft")
            assert target.read_bytes() == final and drafts() == ["未批准的草稿".encode()]
        target.write_bytes(b"external\n")
        with ui.open("--session", sid, isolated=True):
            edit(False)
            ui.visible("文件或分支已变化。请复制草稿后重新核对。")
            assert ui.note() == "未批准的草稿"
            ui.act("press", "放弃修改")
            ui.visible("确认放弃")
            ui.act("press", "确认放弃")
            until(lambda: not drafts(), "discard only the selected file draft")
            assert target.read_bytes() == b"external\n" and verify()["phase"] == "stopped"
            assert lab.agent("changes", sid)["changes"] == history
        print("ok • narrow and dark editors, CRLF, draft recovery, local approval, denial and stale disk")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(strict=True))
