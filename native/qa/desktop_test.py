#!/usr/bin/python3
"""Foreground macOS acceptance. Only the test window receives events.

The helper refuses a PID or executable mismatch and stops when focus leaves
the window. It never selects an input source or accesses the system clipboard.
"""
from contextlib import closing, contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import sqlite3
import subprocess
import sys
import time
import urllib.error
import urllib.request

from service_test import Lab, files, terminate, until, verify_report
from resources_test import setup as prepare_catalog


class Workbench:
    def __init__(self, lab):
        self.lab = lab
        self.exe = lab.bin / "desktop"
        self.helper = lab.root / "window"
        self.book = lab.home / "desktop" / "drafts.json"
        subprocess.run(["/usr/bin/swiftc", "-warnings-as-errors", Path(__file__).with_name("window.swift"),
                        "-o", self.helper], check=True)

    def act(self, *args):
        assert self.proc.poll() is None
        return subprocess.check_output([self.helper, str(self.proc.pid), self.exe, *args],
                                       text=True, timeout=14).strip()

    def info(self):
        row = json.loads(self.act("info"))
        assert row["pid"] == self.proc.pid
        return row

    def check_titlebar(self, *buttons):
        rows = json.loads(self.act("geometry"))["ax"]
        lights = [float(r["midY"]) for r in rows if r.get("subrole") in
                  ("AXCloseButton", "AXMinimizeButton", "AXZoomButton", "AXFullScreenButton")]
        assert len(lights) == 3, lights
        for name in buttons:
            centers = [float(r["midY"]) for r in rows if r["role"] == "AXButton" and
                       (r.get("title") or r.get("value")) == name]
            assert centers and all(abs(y - light) <= 0.5 for y in centers for light in lights), (name, centers, lights)
        positions = [next(float(r["midX"]) for r in rows if r["role"] == "AXButton" and
                          (r.get("title") or r.get("value")) == name) for name in buttons]
        assert positions == sorted(positions), (buttons, positions)
        return positions

    def labels(self):
        # Highlighted lines expose one AXGroup description for the whole
        # line. Keep control descriptions (hints) out of visible text checks.
        return [row.get("title") or row.get("value") or
                (row.get("description", "") if row["role"] == "AXGroup" else "")
                for row in self.info().get("ax", [])]

    def visible(self, *texts):
        def found():
            labels = self.labels()
            return all(t in labels for t in texts)

        until(found, "visible AX text " + repr(texts))

    def evidence(self, name):
        # Optional, explicit export. Capture just this application's window.
        dest = os.environ.get("AMAZME_QA_SCREENSHOTS")
        if dest:
            target = Path(dest).resolve(strict=True) / (name + ".png")
            assert not target.exists()
            window = self.info()["window"]
            subprocess.run(["/usr/sbin/screencapture", "-x", "-o", "-l", str(window), target], check=True)

    @contextmanager
    def open(self, *args, isolated=False, close_action=None):
        env = dict(self.lab.env) if isolated else dict(os.environ, AMAZME_NATIVE_HOME=str(self.lab.home))
        with (self.lab.root / "desktop.log").open("ab") as log:
            self.proc = subprocess.Popen([self.exe, *args], cwd=self.lab.root, env=env,
                                         stdin=subprocess.DEVNULL, stdout=log, stderr=log)
            try:
                self.act("wait")
                time.sleep(0.65)  # Wait for the first native focus request.
                self.act("activate")
                until(lambda: json.loads(self.act("info"))["active"], "AmazMe frontmost", 3)
                compact = "--width" in args and int(args[args.index("--width") + 1]) < 824
                self.visible("会话" if compact else "收起侧栏")
                assert json.loads(subprocess.check_output([self.lab.bin / "ctl", "status"], env=self.lab.env,
                                                         timeout=12))["status"] == "ok"
                yield
                until(lambda: self.info()["active"], "active test window", 3)
                if close_action:
                    self.act("press", close_action)
                else:
                    self.act("close")  # Press the red window button via Accessibility.
                assert self.proc.wait(timeout=8) == 0
            finally:
                terminate(self.proc)

    def drafts(self):
        if not self.book.exists():
            return []
        return [row["note"] for row in json.loads(self.book.read_text())["drafts"] if row["note"]]

    def note(self):
        return self.info().get("focused", {}).get("value", "")

    def marked(self, raw):
        self.act("keys", raw)
        until(lambda: self.note().replace(" ", "").endswith(raw), "system IME preedit")

    def compose(self):
        state = self.info()
        assert state["focused"]["description"] == "检查备注"
        if state.get("inputSource") == "com.apple.inputmethod.SCIM.ITABC":
            self.marked("ceshi")
            assert not self.drafts()
            self.act("escape")
            until(lambda: not self.note(), "cancelled preedit")
            assert not self.drafts() and not self.lab.ask("list")["sessions"]
            self.marked("nihao")
            assert not self.drafts()
            self.act("return")
            until(lambda: self.drafts() == ["nihao"], "Return confirmed only the preedit")
            assert not self.lab.ask("list")["sessions"]
            self.act("shift-return")
            self.marked("ceshi")
            assert self.drafts() == ["nihao\n"]
            self.act("space")
            until(lambda: any("\u4e00" <= c <= "\u9fff" for c in self.note()), "Chinese candidate")
            print("ok • macOS Pinyin preedit, Escape, Return and candidate selection", flush=True)
        else:
            self.act("type", "检查")
            self.act("shift-return")
            self.act("type", "文件版本")
            print("skip • system Pinyin is not selected, verified Unicode input instead", flush=True)
        note = self.note()
        assert len(note.splitlines()) == 2 and all(note.splitlines())
        until(lambda: self.drafts() == [note], "saved multiline note")
        assert not self.lab.ask("list")["sessions"]
        return note


def titlebar(bindir):
    def hidden_navigation(ui, collapsed):
        draft = "暂存的项目草稿"
        until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "draft has focus")
        if not ui.note():
            ui.act("type", draft)
        until(lambda: ui.note() == draft and ui.drafts() == [draft], "saved draft before search")
        ui.act("cmd-f")
        ui.visible("查找正文", "结束")
        until(lambda: ui.info().get("focused", {}).get("description") == "会话或目录", "visible search has focus")
        ui.act("type", "搜索词")
        until(lambda: ui.note() == "搜索词", "search query isolated from draft")
        ui.act("escape")
        ui.visible(collapsed)
        until(lambda: ui.note() == draft, "back to draft after search")
        ui.act("cmd-shift-a")
        ui.visible("暂无待处理会话", "待处理")
        ui.act("escape")
        ui.visible(collapsed)
        until(lambda: ui.note() == draft, "back to draft after pending filter")
        assert ui.drafts() == [draft] and not lab.agent("list")["sessions"]
        assert "查找正文" not in ui.labels() and "待处理" not in ui.labels()
        assert json.loads(ui.book.read_text())["sidebar_collapsed"] is True

    with Lab(bindir) as lab:
        ui = Workbench(lab)
        with ui.open("--folder", lab.folder, "--width", "1120", isolated=True):
            closed = ui.check_titlebar("收起侧栏", "搜索", "工作区", "展开右侧边栏")
            ui.visible("切换工作区，当前 project")
            assert "打开项目" not in ui.labels()
            ui.act("cmd-comma")
            ui.visible("外观", "快捷键")
            ui.act("cmd-comma")
            ui.visible("收起侧栏")
            ui.act("cmd-backslash")
            ui.visible("展开侧栏")
            ui.act("cmd-backslash")
            ui.visible("收起侧栏")
            ui.act("cmd-shift-backslash")
            ui.visible("收起右侧边栏")
            ui.act("cmd-shift-backslash")
            ui.visible("展开右侧边栏")
            ui.act("press", "展开右侧边栏")
            ui.visible("概览", "变更")
            opened = ui.check_titlebar("收起侧栏", "工作区", "新标签页", "新建标签页", "收起右侧边栏")
            assert abs(closed[-1] - opened[-1]) <= 0.5
            ui.evidence("launcher")
            ui.act("press", "概览")
            ui.visible("工作区位置")
            assert ui.labels().count("收起右侧边栏") == 1
            assert "快捷工具" not in ui.labels()
            ui.act("press", "收起右侧边栏")
            until(lambda: "概览" not in ui.labels(), "one right sidebar toggle")
            ui.act("press", "展开右侧边栏")
            ui.visible("概览", "工作区位置")
            ui.act("press", "收起侧栏")
            ui.visible("展开侧栏")
            ui.check_titlebar("展开侧栏", "工作区", "概览")
            hidden_navigation(ui, "展开侧栏")
        with ui.open("--folder", lab.folder, "--width", "600", "--dark", isolated=True):
            ui.check_titlebar("会话", "工作区")
            hidden_navigation(ui, "会话")
    print("ok • titlebar alignment, temporary sidebar shortcuts, saved width and draft focus in both sizes")


def sidebar_actions(bindir):
    """Keyboard menus must not change sessions or consume the active draft."""
    with Lab(bindir) as lab:
        for sid, title in (("home", "项目首页"), ("build", "构建检查"), ("assets", "资源排查")):
            created = lab.ask("agent", flow=dict(op="create", id="init-" + sid, session=sid,
                                                folder=str(lab.folder), title=title))["flow"]
            assert created["status"] == "ok"
        ui = Workbench(lab)
        with ui.open("--session", "home", "--width", "1120", isolated=True):
            project = "项目操作，" + lab.folder.name
            more = "更多操作，构建检查"
            ui.visible(project, more)
            ui.act("type", "保留输入")
            until(lambda: ui.drafts() == ["保留输入"], "retained draft")

            def focus(title):
                until(lambda: ui.info().get("focused", {}).get("title") == title, "menu focus " + title)

            ui.act("press", project)
            ui.visible("在访达中显示", "复制路径")
            focus("新建会话")
            ui.act("escape")
            focus(project)
            ui.act("press", more)
            ui.visible("置顶", "重命名", "删除…")
            focus("置顶")
            ui.act("down")
            focus("重命名")
            ui.act("tab")
            focus("新建分支")
            ui.evidence("session-actions")
            ui.act("down")
            focus("归档")
            ui.act("return")
            ui.visible("归档会话", "取消")
            ui.act("escape")
            focus(more)
            ui.act("return")
            ui.visible("置顶", "删除…")
            ui.act("escape")
            focus(more)
            assert json.loads(ui.book.read_text())["session"] == "home" and ui.drafts() == ["保留输入"]
            assert {row["id"] for row in lab.agent("list")["sessions"]} == {"home", "build", "assets"}
        with ui.open("--session", "home", "--width", "600", "--height", "520", "--dark", isolated=True):
            field = "搜索最近会话、项目或分支"
            until(lambda: ui.note() == "保留输入", "current draft before switching")
            ui.act("opt-tab")
            until(lambda: ui.info().get("focused", {}).get("description") == field, "switcher has keyboard focus")
            if ui.info().get("inputSource") == "com.apple.inputmethod.SCIM.ITABC":
                ui.act("keys", "ceshi")
                ui.evidence("switch-preedit")
                ui.act("escape")
                until(lambda: ui.info().get("focused", {}).get("description") == field and not ui.note(),
                      "Escape cancelled just the IME")
                ui.act("keys", "ceshi")
                ui.act("space")
                until(lambda: any("\u4e00" <= c <= "\u9fff" for c in ui.note()), "switcher Chinese candidate")
                assert ui.drafts() == ["保留输入"] and json.loads(ui.book.read_text())["session"] == "home"
                ui.act("select-all")
                ui.act("type", "project")
                ui.visible("1 / 2")
            ui.act("down")
            ui.visible("2 / 2")
            ui.act("select-all")
            ui.act("type", "project 构建")
            ui.visible("构建检查", "1 / 1")
            assert "资源排查" not in ui.labels() and ui.drafts() == ["保留输入"]
            ui.evidence("quick-switch")
            ui.act("escape")
            until(lambda: ui.note() == "保留输入", "draft after dismissing switcher")
            ui.act("opt-tab")
            until(lambda: ui.info().get("focused", {}).get("description") == field, "switcher reopened")
            ui.act("type", "构建")
            ui.act("return")
            until(lambda: json.loads(ui.book.read_text())["session"] == "build", "other session")
            until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "new session focus")
            ui.act("type", "另一份草稿")
            until(lambda: ui.note() == "另一份草稿", "independent draft")
            ui.act("opt-tab")
            until(lambda: ui.info().get("focused", {}).get("description") == field, "previous session first")
            ui.evidence("quick-previous")
            ui.act("return")
            until(lambda: ui.note() == "保留输入", "returned draft")
            assert json.loads(ui.book.read_text())["session"] == "home"
            assert set(ui.drafts()) == {"保留输入", "另一份草稿"}
    print("ok • native sidebar menus, cancellation, keyboard switcher, independent drafts and recent session")


def main(bindir):
    with Lab(bindir) as lab:
        workbench = Workbench(lab)
        baseline = files(lab)
        service = lab.proc.pid
        with workbench.open("--check", "--folder", lab.folder):
            workbench.visible("开始检查")
            workbench.evidence("ready")
            note = workbench.compose()
            gate = lab.arm(1)
            workbench.act("cmd-return")
            gate.wait(1)
            rows = lab.ask("list")["sessions"]
            assert len(rows) == 1 and rows[0]["note"] == note
            sid = rows[0]["id"]
            first = lab.wait_view(sid, lambda s: s["seq"] == 4 and s["valid"] == 1)
            assert first["view"]["phase"] == "running" and first["view"]["attempt"] == 1
            workbench.visible("检查中", "停止检查", first["items"][0]["path"])
            workbench.evidence("running")

        assert lab.proc.pid == service and lab.proc.poll() is None
        assert lab.ctl("show", session=sid)["seq"] == 4
        assert json.loads(workbench.book.read_text())["session"] == sid
        gate.release(1)
        lab.wait_view(sid, lambda s: s["phase"] == "partial")
        gate.wait_exit()
        final = lab.ctl("show", session=sid)
        verify_report(lab, final)
        assert final["run"] == first["run"] and final["view"]["attempt"] == 1
        changes = lab.ctl("events", session=sid, after=4)["events"]
        assert [event["seq"] for event in changes] == list(range(5, final["seq"] + 1))
        assert changes[-1]["kind"] == "finished"
        print("ok • closed last window at seq 4, original service completed run without a desktop", flush=True)

        with workbench.open("--check"):
            workbench.visible("有例外", "重新检查", "符号链接", "不可读")
            labels = workbench.labels()
            for row in final["items"]:
                assert labels.count(row["path"]) == 1, row["path"]
                if row["version"]:
                    assert row["version"].split(":")[1][:12] in labels
            assert lab.ctl("show", session=sid) == final
            workbench.evidence("reconnected")
            gate = lab.arm(1)
            workbench.act("press", "重新检查")
            gate.wait(1)
            active = lab.wait_view(sid, lambda s: s["run"] != final["run"] and s["valid"] == 1)
            workbench.visible("停止检查")
            assert lab.ask("stop", session=sid, expected=final["run"], id="late")["status"] == "conflict"
            workbench.act("press", "停止检查")
            stopped = lab.wait_view(sid, lambda s: s["phase"] == "stopped")
            assert stopped["run"] == active["run"]
            gate.wait_exit()
            workbench.visible("已停止", "重新检查")
            workbench.evidence("stopped")
            assert lab.ctl("show", session=sid, expected=final["run"]) == final
        assert files(lab) == baseline
        print("ok • reconnected window matched ctl, stale stop rejected, current worker reaped", flush=True)


def picker_panels(bindir):
    with Lab(bindir) as lab:
        parent = lab.root / ("Projects-" + lab.root.name)
        parent.mkdir()
        lab.folder.rename(parent / "Orchard")
        lab.folder = parent / "Orchard"
        marker = "Sibling-" + lab.root.name
        (parent / marker).mkdir()
        ui = Workbench(lab)
        first = "切换工作区，当前 Orchard"
        draft = "保留草稿"
        with ui.open("--folder", lab.folder, isolated=True):
            ui.visible(first)
            ui.act("type", draft)
            until(lambda: ui.drafts() == [draft], "initial workspace draft")
            ui.act("press", first)
            ui.visible("选择项目，Orchard", "不在项目中工作", "新建项目…")
            assert "打开项目" not in ui.labels()
            ui.act("type", "missing")
            ui.visible("未找到匹配的项目")
            ui.act("escape")
            until(lambda: ui.note() == draft, "dismissed the project menu without touching the draft")
            for trigger, title, extra in [("新建项目", "打开项目", "继续"), ("附带图片", "选择图片附件", "补充")]:
                ui.act("press", trigger)
                if trigger == "新建项目":
                    ui.visible("打开已有文件夹…")
                    ui.act("press", "打开已有文件夹…")
                ui.visible(title)
                ui.act("cancel-panel", title)
                ui.visible(first)
                until(lambda: ui.note() == draft, "composer focus after cancellation")
                ui.act("type", extra)
                draft += extra
                until(lambda: ui.drafts() == [draft], "typing resumed without clicking")
            ui.act("press", first)
            ui.visible("新建项目…")
            ui.act("press", "新建项目…")
            ui.visible("打开已有文件夹…")
            ui.act("press", "打开已有文件夹…")
            # Never confirm a chooser unless it shows the unique private fixture.
            ui.visible("打开项目", marker)
            ui.act("press", "选择目录")
            ui.visible("切换工作区，当前 " + parent.name)
            until(lambda: Path(json.loads(ui.book.read_text())["folder"]).resolve() == parent, "chosen workspace persisted")
            until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "new workspace focused")
            assert ui.drafts() == [draft] and not ui.note()
            ui.act("type", "第二个项目")
            until(lambda: sorted(ui.drafts()) == sorted([draft, "第二个项目"]), "independent workspace drafts")
        with ui.open("--folder", lab.folder, isolated=True):
            ui.visible(first)
            until(lambda: ui.note() == draft, "original workspace draft restored")
            ui.act("press", "新建项目")
            ui.visible("打开已有文件夹…")
            ui.act("type", "Orchard")
            ui.act("press", "选择位置并创建…")
            ui.visible("选择项目存放位置", marker)
            ui.act("press", "创建项目")
            ui.visible("无法创建文件夹，请检查是否重名或更换位置。")
            ui.act("select-all")
            ui.act("type", "Sapling")
            ui.act("press", "选择位置并创建…")
            ui.visible("选择项目存放位置", marker)
            ui.act("press", "创建项目")
            ui.visible("切换工作区，当前 Sapling", "项目，Sapling")
            assert (parent / "Sapling").is_dir() and not list((parent / "Sapling").iterdir())
        with ui.open("--folder", parent, isolated=True):
            ui.visible("切换工作区，当前 " + parent.name)
            until(lambda: ui.note() == "第二个项目", "picker and launch path share a draft")
            ui.act("press", "切换工作区，当前 " + parent.name)
            ui.visible("不在项目中工作")
            ui.act("press", "不在项目中工作")
            ui.visible("选择项目", "新建项目")
            ui.act("press", "选择项目")
            ui.visible("选择项目，" + parent.name, "选择项目，Sapling")
            ui.act("type", "Projects-")
            ui.act("return")
            until(lambda: ui.note() == "第二个项目", "selected existing project by keyboard")
            assert not lab.agent("list")["sessions"]
    print("ok • directory and image picker cancellation, workspace selection, keyboard focus and isolated drafts")


def workspace(bindir):
    with Lab(bindir) as lab:
        prepare_catalog(lab)
        def git(*args):
            subprocess.run(["/usr/bin/git", *args], env=lab.env, cwd=lab.folder,
                           check=True, capture_output=True)

        git("init", "-q")
        git("add", "first.txt")
        git("-c", "user.name=Workbench", "-c", "user.email=test@example.invalid", "commit", "-qm", "example")
        (lab.folder / "first.txt").write_text("hello-world\n")
        ui = Workbench(lab)
        with ui.open("--folder", lab.folder):
            ui.visible("工作区")
            ui.act("press", "工作区")
            ui.visible("Git 变更", "first.txt", "second-中文.bin")
            ui.evidence("tree")
            ui.act("press", "Git 变更")
            ui.visible("全部未暂存差异", "first.txt")
            ui.act("press", "全部未暂存差异")
            ui.visible("-alpha", "+hello-world")
            ui.evidence("diff")
            ui.act("press", "返回对话")
            assert not ui.drafts()
            ui.visible("工作区")
            ui.act("press", "工作区")
            ui.act("press", "展开完整工作区")
            ui.visible("技能")
            ui.act("press", "技能")
            ui.visible("/skill:review", "/prompt:解释")
            ui.evidence("skills")
            ui.act("press", "查看 项目 · 技能   /skill:review")
            ui.visible("插入草稿", "检查每个文件")
            ui.evidence("skill")
            ui.act("press", "插入草稿")
            until(lambda: ui.drafts() == ["/skill:review "], "skill draft saved")
        sessions = lab.ctl("agent", flow={"op": "list"})["flow"]["sessions"]
        assert len(sessions) == 1 and sessions[0]["phase"] == "idle" and sessions[0]["turn"] == 0
        print("ok • native tree, real Git diff, skill preview and draft, no model turn")


def authors(bindir):
    with Lab(bindir) as lab:
        root = lab.root / "review"
        root.mkdir(mode=0o700)
        source = root / "answer.txt"
        source.write_text("base\n")
        env = dict(lab.env, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1", GIT_ATTR_NOSYSTEM="1")

        def git(*args):
            return subprocess.check_output(["/usr/bin/git", *args], cwd=root, env=env,
                                           stderr=subprocess.PIPE, text=True, timeout=10).strip()

        git("init", "-q", "-b", "main")
        git("add", "answer.txt")
        git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "base")
        head = git("rev-parse", "HEAD")
        ui = Workbench(lab)

        def get(op, sid=""):
            return lab.ctl("agent", flow={"op": op, "session": sid})["flow"]

        def review(sid, kind):
            def pending():
                v = get("show", sid)["view"]
                assert v["phase"] not in ("failed", "unknown"), v["detail"]
                return v["pending"] if v["phase"] == "approval" else None

            p = until(pending, "a pending " + kind, 20)
            assert p["name"] == kind and p["seal"] and head in p["preview"] and str(root) in p["preview"]
            ui.visible("查看请求")
            ui.act("press", "查看请求")
            ui.visible("允许一次", "拒绝")
            ui.evidence("review-" + kind)
            return p

        with ui.open("--folder", root):
            ui.visible("工作区")
            ui.act("press", "工作区")
            ui.visible("Git 变更")
            ui.act("press", "Git 变更")
            ui.visible("隔离开发")
            ui.act("press", "隔离开发")
            ui.visible("预览新工作树")
            sid = get("list")["sessions"][0]["id"]
            ui.act("press", "预览新工作树")
            item = review(sid, "isolate")
            actor = json.loads(item["arguments"])["author"]
            dest = root.parent / actor
            assert dest.parent == lab.root and actor.startswith("am-author-") and not dest.exists()
            ui.act("press", "允许一次")
            until(lambda: get("show", sid)["view"]["authors"] == [actor], "created worktree", 25)
            assert get("show", actor)["view"]["origin"] == sid
            assert (dest / source.name).read_text() == source.read_text()
            ui.visible("发送", "会话管理")
            ui.act("press", "会话管理")
            ui.visible("隔离开发")
            ui.act("press", "隔离开发")
            ui.visible("打开会话")
            ui.evidence("authors")
            ui.act("press", "打开会话")
            until(lambda: json.loads(ui.book.read_text())["session"] == actor, "author opened")
            (dest / source.name).write_text("updated in author copy\n")
            ui.visible("工作区", "会话管理")
            ui.act("press", "工作区")
            ui.act("press", "展开完整工作区")
            ui.visible("Git 变更")
            ui.act("press", "Git 变更")
            ui.visible("查看未暂存差异，answer.txt")
            ui.act("press", "查看未暂存差异，answer.txt")
            ui.visible("申请整合", "+updated in author copy")
            ui.evidence("author-diff")
            ui.act("press", "申请整合")
            pending = review(sid, "integrate")
            assert "updated in author copy" in pending["preview"] and source.read_text() == "base\n"
            ui.act("press", "允许一次")
            until(lambda: get("show", sid)["view"]["phase"] == "done", "integrated", 25)
            assert source.read_text() == "updated in author copy\n"
            assert get("artifacts", sid)["changes"][0]["tool"] == "integrate"
            assert git("rev-parse", "HEAD") == head and git("diff", "--cached") == ""
            assert all(not s["turn"] for s in get("list")["sessions"])
        print("ok • approved new Git tree, visited author, inspected diff, returned to source and integrated")


def attachments(bindir):
    with Lab(bindir) as lab:
        ws = Workbench(lab)
        source = lab.folder / "first.txt"
        source.write_text("初版\nsecond line\n")
        version = hashlib.sha256(source.read_bytes()).hexdigest()
        with ws.open("--folder", lab.folder):
            ws.act("type", "检查代码")
            until(lambda: ws.drafts() == ["检查代码"], "initial text")
            ws.act("press", "工作区")
            ws.visible("first.txt")
            names = [r.get("title") or r.get("value", "") for r in ws.info()["ax"] if r["role"] == "AXButton"]
            label, = [n for n in names if "first.txt" in n]
            ws.act("press", label)
            ws.visible("附至草稿")
            ws.evidence("preview-file")
            source.write_text("updated outside the app\n")
            ws.act("press", "附至草稿")
            ws.visible("撤回片段")
            until(lambda: any(version in d for d in ws.drafts()), "draft source version")
            text, = ws.drafts()
            assert "初版" in text and "updated outside" not in text and text.startswith("检查代码")
        with ws.open():
            ws.visible("撤回片段")
            ws.evidence("attachment")
            ws.act("press", "撤回片段")
            until(lambda: ws.drafts() == ["检查代码"], "only the attachment removed")
        rows = lab.ctl("agent", flow={"op": "list"})["flow"]["sessions"]
        assert len(rows) == 1 and rows[0]["phase"] == "idle" and not rows[0]["turn"]
        print("ok • originally previewed bytes, persisted excerpt and removal without a model turn")


def latency(bindir):
    with Lab(bindir) as lab:
        ui = Workbench(lab)
        with ui.open("--folder", lab.folder):
            ui.visible("工作区")
            assert not ui.drafts() and not ui.note()
            print("ok • " + ui.act("latency"), flush=True)
            expected = "测试输入" * 25
            assert ui.note() == expected
            until(lambda: ui.drafts() == [expected], "all 100 edits saved")
            # Scroll past the four visible lines. Only a hard line break
            # should be reflected in the accessible value or saved draft.
            ui.act("shift-return")
            ui.act("type", "继续输入" * 15)
            expected += "\n" + "继续输入" * 15
            until(lambda: ui.drafts() == [expected], "long draft with one hard break")
            assert ui.note() == expected
            assert not lab.ctl("agent", flow={"op": "list"})["flow"]["sessions"]


def rejected_directive(bindir):
    for legacy in (False, True):
        rejected_directive_case(bindir, legacy)


def rejected_directive_case(bindir, legacy):
    with Lab(bindir) as lab:
        first = "stale-project"
        lab.agent("create", str(lab.folder), "--session", first)
        before = lab.agent("show", first)
        ui = Workbench(lab)
        text = "/skill:review 检查内容"
        with ui.open("--session", first):
            ui.act("type", text)
            until(lambda: ui.drafts() == [text], "draft before directory move")
        # A current outbox reaches the directory check. An unbound legacy
        # request must stop at the recipient check, before skill expansion.
        lab.folder.rename(lab.root / "moved")
        lab.folder.mkdir()
        book = json.loads(ui.book.read_text())
        draft = next(d for d in book["drafts"] if d["note"] == text)
        request = dict(op="send", session=first, text=text, branch="main", id="unconfirmed")
        assert draft["recipient"] and draft["recipient"] == before["view"]["generation"]
        if not legacy:
            request["delivery_generation"] = draft["recipient"]
        book["outgoing"] = dict(generation=draft["generation"], key=draft["key"], request=request)
        ui.book.write_text(json.dumps(book))
        with ui.open():
            until(lambda: not json.loads(ui.book.read_text())["outgoing"], "definitive rejection")
            ui.visible("会话或分支已变化，草稿已保留。请核对后再发送。" if legacy else "项目已被移动或替换。")
            assert lab.ctl("status")["status"] == "ok"
            assert ui.drafts() == [text] and ui.note() == text
            ui.visible("会话，新会话", "新建对话")
            ui.act("press", "新建对话")
            until(lambda: json.loads(ui.book.read_text())["session"] == "", "navigation released")
            assert ui.drafts() == [text]
        assert lab.agent("show", first) == before and not list(lab.folder.iterdir())
        reason = "legacy recipient" if legacy else "replaced directory"
        print(f"ok • rejected skill ({reason}), released outbox and preserved unsent draft")


def title_settings(bindir):
    with Lab(bindir) as lab:
        ui = Workbench(lab)

        def prefs():
            return json.loads(lab.ask("agent", flow=dict(op="prefs"))["flow"]["content"])

        enabled = "自动生成会话标题：已开启"
        disabled = "自动生成会话标题：已关闭"
        with ui.open("--folder", lab.folder, "--width", "824", "--height", "760", isolated=True):
            ui.act("type", "保留标题外的设置")
            ui.act("cmd-comma")
            ui.visible(enabled)
            # A different client saves a provider choice while Settings is open.
            updated = dict(global_default="ollama:local", fast_default=True, providers=[dict(id="ollama", enabled=True)])
            save = lab.ask("agent", flow=dict(op="set_prefs", id="second-window", text=json.dumps(updated)))
            assert save["status"] == "ok" and prefs() == updated
            ui.act("press", enabled)
            ui.visible(disabled)
            until(lambda: prefs().get("title_model") == "off", "disabled local titles")
            assert prefs() == dict(updated, title_model="off")
            ui.evidence("title-setting")
            ui.act("escape")
            until(lambda: ui.note() == "保留标题外的设置", "draft after disabling titles")
        with ui.open("--folder", lab.folder, "--width", "824", "--height", "760", "--dark", isolated=True):
            ui.act("cmd-comma")
            ui.visible(disabled)
            ui.act("press", disabled)
            ui.visible(enabled)
            until(lambda: prefs().get("title_model") == "", "enabled local titles")
            assert prefs() == dict(updated, title_model="") and not lab.agent("list")["sessions"]
    print("ok • local titles change without replacing another client's provider choices, draft or session")


def check_setting_switch(ui):
    def focused():
        row = ui.info().get("focused", {})
        return row.get("title") or row.get("value", "")

    def checked(on):
        name = "任务进度卡片：" + ("已开启" if on else "已关闭")
        ui.visible(name)
        row, = [r for r in ui.info()["ax"] if r["role"] == "AXButton" and
                (r.get("title") or r.get("value")) == name]
        assert row["selected"] == ("yes" if on else "no") and focused() == name
        until(lambda: json.loads(ui.book.read_text())["task_tracker"] == on, "saved switch state")

    for _ in range(54):
        if focused().startswith("任务进度卡片："):
            break
        ui.act("tab")
    else:
        raise AssertionError("switch missing from tab order")
    ui.act("space")
    checked(False)
    for key in ("repeat-space", "repeat-return"):
        ui.act(key)
        checked(False)
    ui.act("return")
    checked(True)


def navigation(bindir):
    with Lab(bindir) as lab:
        ui = Workbench(lab)
        with ui.open("--folder", lab.folder):
            ui.visible("工作区")
            assert not {"规划多步任务", "梳理项目架构", "定位并修复问题"}.intersection(ui.labels())
            ui.act("press", "工作区")
            ui.visible("目录", "返回对话")
            ui.act("press", "返回对话")
            ui.visible("会话管理")
            ui.act("press", "待处理")
            ui.visible("暂无待处理会话")
            ui.act("press", "待处理")
            ui.act("press", f"对话分支 main，项目 {lab.folder}")
            ui.visible("对话分支")
            ui.evidence("branches")
            ui.act("press", "返回对话")
            ui.act("press", "设置")
            ui.visible("发送快捷键")
            check_setting_switch(ui)
            ui.act("press", "供应商与模型")
            ui.visible("添加供应商", "收起 DeepSeek")
            ui.act("press", "收起 DeepSeek")
            ui.visible("展开 DeepSeek")
            ui.act("press", "展开 DeepSeek")
            ui.act("press", "添加供应商")
            ui.visible("保存供应商", "取消")
            assert "添加供应商" not in ui.labels()
            ui.act("escape")
            ui.visible("添加供应商")
            ui.act("press", "添加供应商")
            ui.visible("保存供应商", "取消")
            ui.act("press", "取消")
            ui.visible("添加供应商")
            drafts = ui.drafts()
            begin = until(lambda: next((t for t in ui.labels() if t in
                          ("设置密钥", "更换密钥")), None), "key setup entry")
            ui.act("press", begin)
            ui.visible("取消")
            # Only cancellation is exercised on a live Mac. Saving is tested
            # with an inert channel, without reading a real pasteboard.
            assert "发送" not in ui.labels()
            ui.act("press", "取消")
            ui.visible(begin)
            assert ui.drafts() == drafts
            ui.act("press", "用量与归档")
            ui.visible("本机用量统计", "0 tokens", "30 天", "刷新用量")
            ui.act("press", "30 天")
            ui.visible("0 tokens")
            ui.act("press", "刷新用量")
            ui.visible("0 tokens")
            assert ui.drafts() == drafts
            ui.act("press", "常规")
            ui.visible("⌘ 回车")
            def motion_selected(choice):
                return any(row.get("title") == "减少动态效果，" + choice and row.get("value") == "已选"
                           for row in ui.info()["ax"])

            until(lambda: motion_selected("跟随系统"), "system motion selected by default")
            ui.act("press", "减少动态效果，始终开启")
            until(lambda: motion_selected("始终开启") and json.loads(ui.book.read_text())["reduced_motion"],
                  "motion preference saved without changing the system")
            ui.act("press", "⌘ 回车")
            until(lambda: json.loads(ui.book.read_text())["command_enter"], "saved return preference")
        with ui.open():
            ui.visible("工作区")
            ui.act("press", "设置")
            ui.visible("发送快捷键")
            until(lambda: motion_selected("始终开启"), "reopened reduced motion preference")
            ui.act("press", "减少动态效果，跟随系统")
            until(lambda: motion_selected("跟随系统") and not json.loads(ui.book.read_text())["reduced_motion"],
                  "resumed system motion")
            ui.act("escape")
            until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "draft after settings")
            ui.act("type", "普通正文")
            ui.act("return")
            until(lambda: ui.note() == "普通正文\n", "explicit submit only")
        items = lab.ctl("agent", flow={"op": "list"})["flow"]["sessions"]
        assert len(items) == 1 and items[0]["turn"] == 0 and items[0]["phase"] == "idle"
        print("ok • minimal welcome, pending filter, branches, key setup cancellation and send preference")


def composer_menu(bindir):
    with Lab(bindir) as lab:
        prepare_catalog(lab)
        sid = "slash-demo"
        lab.agent("create", str(lab.folder), "--session", sid)
        before = lab.agent("show", sid)
        ui = Workbench(lab)
        with ui.open("--session", sid, isolated=True):
            ui.act("type", "/")
            ui.visible("命令、技能与模板")
            ui.act("return")
            assert ui.note() == "/" and ui.drafts() == ["/"]
            if ui.info().get("inputSource") == "com.apple.inputmethod.SCIM.ITABC":
                ui.marked("ceshi")
                assert ui.drafts() == ["/"]
                ui.act("escape")
                until(lambda: ui.note() == "/", "cancelled preedit preserved slash")
            ui.act("type", "r")
            ui.visible("命令、技能与模板")
            ui.act("escape")
            until(lambda: ui.note() == "/r" and "命令、技能与模板" not in ui.labels(), "Esc keeps input")
            ui.act("type", "vw")
            ui.visible("填入")
            ui.act("press", "填入")
            until(lambda: ui.drafts() == ["/skill:review "], "selected skill remains unsent")
            ui.act("select-all")
            ui.act("type", "/prompt:test")
            ui.visible("填入")
            ui.act("tab")
            until(lambda: ui.drafts() == ["/prompt:test "], "Tab fills the template only")
            assert ui.note() == "/prompt:test "
        with ui.open("--session", sid, isolated=True):
            assert ui.drafts() == ["/prompt:test "] and "命令、技能与模板" not in ui.labels()
        assert lab.agent("show", sid) == before
        print("ok • slash menu, Escape, skill click, template Tab and persisted draft without dispatch")


def draft_failure(bindir):
    """Exercise real atomic-write errors in this lab only. No model dispatch."""
    with Lab(bindir) as lab:
        ui = Workbench(lab)
        before = "初始内容"
        after = "保存失败也要保留这段文字"
        with ui.open("--folder", str(lab.folder), "--width", "600", "--height", "520",
                     isolated=True, close_action="重试并关闭"):
            until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "composer focused")
            ui.act("type", before)
            until(lambda: ui.drafts() == [before], "first draft saved")
            owner = ui.book.parent
            assert owner.resolve() == lab.home / "desktop"
            owner.chmod(0o500)
            try:
                # Browsing would create a session. Reject it before mutating
                # navigation or posting to the service when staging fails.
                ui.act("press", "工作区")
                ui.visible("请求未提交，请检查磁盘空间和目录权限。")
                assert not lab.ask("agent", flow={"op": "list"})["flow"]["sessions"]
                assert not json.loads(ui.book.read_text()).get("outgoing")
                ui.act("select-all")
                ui.act("type", after)
                ui.visible("草稿暂未保存，请检查磁盘空间和目录权限。")
                assert ui.note() == after and ui.drafts() == [before]
                for action in ["close", "cmd-w", "cmd-q"]:
                    ui.act(action)
                    ui.visible("尚未保存，已保留窗口", "继续编辑", "另存并关闭…", "重试并关闭")
                    assert ui.proc.poll() is None and ui.drafts() == [before]
                    if action == "cmd-q":
                        ui.act("press", "重试并关闭")
                        ui.visible("尚未保存，已保留窗口")
                        continue
                    if action == "close":
                        ui.act("press", "另存并关闭…")
                        ui.visible("另存全部草稿")
                        ui.act("cancel-panel", "另存全部草稿")
                        ui.visible("尚未保存，已保留窗口", "继续编辑")
                        ui.act("escape")
                    else:
                        ui.act("press", "继续编辑")
                    until(lambda: "重试并关闭" not in ui.labels() and ui.note() == after, "editing resumed")
            finally:
                owner.chmod(0o700)
        assert ui.drafts() == [after]
        with ui.open(isolated=True):
            until(lambda: ui.note() == after, "restored draft after explicit successful retry")
        assert not lab.ask("agent", flow={"op": "list"})["flow"]["sessions"]
        print("ok • failed staging, red button, Cmd+W and Cmd+Q blocked on disk failure, retry and reopen")


def restart(bindir):
    with Lab(bindir) as lab:
        (lab.home / ".amazme-native-v1").touch()
        endpoint = lab.home / "endpoint.json"
        service = lab.proc.pid

        def pid():
            try:
                return json.loads(endpoint.read_text())["pid"]
            except FileNotFoundError:
                return None

        def session(op, **fields):
            result = lab.ctl("agent", flow={"op": op, "session": "resume", **fields})["flow"]
            assert result["status"] == "ok"
            return result

        session("create", id="open", folder=str(lab.folder))
        ui = Workbench(lab)
        try:
            with ui.open("--session", "resume"):
                ui.visible("会话管理")
                ui.act("press", "会话管理")
                ui.visible("交接")
                ui.evidence("session-management")
                ui.act("press", "交接")
                ui.visible("交接到新分支")
                ui.act("type", "next")
                ui.act("return")
                ui.act("type", "交接说明")
                ui.act("cmd-return")
                until(lambda: session("show")["view"]["branch"] == "next", "branch selected")
                lab.crash()
                ui.visible("本机服务已断开", "重启服务", "重新连接", "稍后处理")
                ui.evidence("service-interruption")
                ui.act("press", "重新连接")
                ui.visible("本机服务已断开")
                ui.act("press", "稍后处理")
                ui.visible("服务连接异常")
                assert "重启服务" not in ui.labels()
                ui.act("press", "服务连接异常")
                ui.visible("重新连接", "重启服务")
                assert pid() == service
                ui.act("press", "重启服务")
                until(lambda: pid() not in (None, service), "new service generation")
                until(lambda: "重启服务" not in ui.labels(), "connection dialog closed after recovery")
                assert lab.ctl("status")["status"] == "ok"
                current = session("show")
                assert current["view"]["phase"] == "idle" and not current["run"]
                assert [m["text"] for m in current["messages"]] == ["交接说明"]
                # Stopping a helper while its original parent is still open
                # must leave no zombie. Live helpers may outlive the GUI.
                started = pid()
                assert started and started != service
                assert lab.ctl("shutdown")["status"] == "ok"
                until(lambda: pid() is None, "endpoint removed")
                until(lambda: not subprocess.run(["/bin/ps", "-p", str(started), "-o", "pid="],
                                                capture_output=True).stdout.strip(), "service reaped by desktop")
                ui.visible("重启服务")
                duplicate = subprocess.run([ui.exe], cwd=lab.root, env=lab.env, stdin=subprocess.DEVNULL,
                                           capture_output=True, timeout=15, text=True)
                assert duplicate.returncode == 2 and "工作台已打开" in duplicate.stderr
                assert pid() is None, "a rejected second window must not restart an intentionally stopped service"
                # Simulate a failed launch using only the disposable binary.
                program = lab.bin / "service"
                parked = lab.bin / "service-unavailable"
                program.rename(parked)
                try:
                    ui.act("press", "重启服务")
                    until(lambda: "本机服务启动失败" in ui.labels(), "failed launch shown", seconds=18)
                    assert any(t.startswith(("无法启动本地服务", "本地服务尚未就绪")) for t in ui.labels())
                    assert pid() is None
                finally:
                    parked.rename(program)
                ui.act("press", "重启服务")
                until(lambda: "重启服务" not in ui.labels(), "connection dialog closed after recovery")
                assert lab.ctl("status")["status"] == "ok"
                assert pid() not in (None, service, started)
                assert session("show")["view"]["branch"] == "next"
            print("ok • native handoff, desktop reaped restarted service, reconnected to persisted branch")
        finally:
            if pid() not in (None, service):
                lab.ctl("shutdown")
                until(lambda: pid() is None, "restarted service stopped")


def side_panels(bindir):
    """Use the local reference plugin to verify actual AX focus and key delivery."""
    with Lab(bindir) as lab:
        def flow(op, **fields):
            reply = lab.ask("agent", flow=dict(op=op, **fields))["flow"]
            assert reply["status"] == "ok", (op, reply["message"])
            return reply

        source = Path(__file__).resolve().parents[1] / "plugins" / "reference_plugin"
        (lab.folder / "Sources").mkdir()
        (lab.folder / "Sources" / "Entry.swift").write_text("let count = 1\n")
        flow("packages_install", id="setup", text=json.dumps({"source": str(source), "confirm": True}))
        sid = "panels"
        flow("create", id="new", folder=str(lab.folder), session=sid, title="查看面板")
        flow("plugin_command_run", id="widget", session=sid, text=json.dumps({"name": "ref-status", "args": ""}))

        def key_arrived():
            data = json.loads(flow("plugin_views_list", session=sid)["content"])
            return any("Key=k" in line for item in data["views"] if item["slot"] == "panel.right_tab"
                       for line in item["node"].get("lines", []))

        ui = Workbench(lab)
        with ui.open("--session", sid, "--width", "1120", "--height", "620", isolated=True):
            ui.visible("Clicks: 0")
            assert "交互式 ANSI 面板" not in ui.labels()
            ui.act("type", "保留")
            ui.act("press", "展开右侧边栏")
            ui.visible("Reference TUI")
            ui.evidence("side-views")
            ui.act("type", "sources")
            ui.visible("打开目录，Sources", "Sources/Entry.swift")
            ui.act("return")
            ui.visible("上级目录", "预览文件，Entry.swift")
            ui.act("press", "新建标签页")
            ui.act("type", "ref")
            ui.visible("Reference TUI")
            ui.act("return")
            ui.visible("交互式 ANSI 面板")
            ui.act("press", "交互式 ANSI 面板")
            until(lambda: ui.info().get("focused", {}).get("title") == "交互式 ANSI 面板", "ANSI keyboard focus")
            ui.act("type", "k")
            until(key_arrived, "ANSI key reached the external plugin")
            ui.visible("KEY OK", "Key=k")
            ui.evidence("ansi-key")
            ui.act("press", "关闭当前标签页")
            ui.visible("文件")
            assert "Reference TUI" not in ui.labels()
            ui.act("press", "收起右侧边栏")
            until(lambda: ui.note() == "保留", "composer focus restored")
            assert ui.drafts() == ["保留"] and "交互式 ANSI 面板" not in ui.labels()
        with ui.open("--session", sid, "--width", "600", "--height", "520", "--dark", isolated=True):
            ui.visible("扩展面板")
            ui.act("press", "扩展面板")
            ui.visible("Reference TUI")
            ui.act("press", "Reference TUI")
            ui.visible("交互式 ANSI 面板", "关闭扩展面板")
            ui.evidence("side-compact")
            ui.act("escape")
            until(lambda: ui.note() == "保留", "compact panel dismissed without touching the draft")
            assert "交互式 ANSI 面板" not in ui.labels()
        assert flow("show", session=sid)["view"]["phase"] == "idle"
    print("ok • side views, folder results, external ANSI key delivery and compact panel dismissal")


def plugin_controls(bindir):
    """Exercise a real external session facet and the field values macOS exposes."""
    with Lab(bindir) as lab:
        source = Path(__file__).resolve().parents[1] / "plugins" / "reference_plugin"
        sid = "control-values"
        for req in [
            dict(op="packages_install", id="setup", text=json.dumps({"source": str(source), "confirm": True})),
            dict(op="create", id="new", session=sid, folder=str(lab.folder), title="检查工作区"),
            dict(op="plugin_command_run", id="controls", session=sid,
                 text=json.dumps({"name": "ref-status", "args": "controls"})),
        ]:
            assert lab.ask("agent", flow=req)["flow"]["status"] == "ok"
        ui = Workbench(lab)
        with ui.open("--session", sid, "--width", "1152", "--height", "680", isolated=True):
            ui.act("type", "保留草稿")
            ui.act("press", "展开右侧边栏")
            ui.visible("检查选项")
            ui.act("press", "检查选项")
            ui.visible("文件检查")
            for _ in range(32):
                if ui.info().get("focused", {}).get("description") == "目录":
                    break
                ui.act("tab")
            assert ui.note() == "Sources"
            ui.act("return")
            ui.visible("检查目录 · Sources")
            ui.act("select-all")
            ui.act("backspace")
            ui.act("return")
            ui.visible("检查目录 · 未指定")
            ui.act("type", "Sources/UI")
            ui.act("return")
            ui.visible("检查目录 · Sources/UI")
            ui.act("tab")
            until(lambda: ui.info().get("focused", {}).get("title") == "匹配程度", "skip the disabled field")
            assert ui.note() == "0.25"
            ui.act("right")
            ui.visible("匹配程度 · 0.3")
            assert ui.note() == "0.3" and ui.drafts() == ["保留草稿"]
            ui.evidence("plugin-controls")
            ui.act("tab")
            assert ui.info().get("focused", {}).get("title") != "锁定值"
        assert lab.agent("show", sid)["view"]["phase"] == "idle"
    print("ok • plugin prefill, explicit clearing, disabled fields and a decimal slider without sending a draft")


def plugin_terminal(bindir):
    """A real compatibility-host overlay must return to the existing editor."""
    from plugins_e2e_test import find_node_bin, stage_picompat

    node, _ = find_node_bin()
    assert node
    with Lab(bindir) as lab:
        stage_picompat(lab.root / "picompat")

        def flow(op, **fields):
            reply = lab.ask("agent", flow=dict(op=op, **fields))["flow"]
            assert reply["status"] == "ok", (op, reply["message"])
            return reply

        flow("picompat_config", text=json.dumps(dict(action="set", node_path=node)))
        package = lab.root / "fixture"
        package.mkdir()
        (package / "package.json").write_text(json.dumps(
            dict(name="overlay-test", version="1.0.0", pi=dict(extensions=["./entry.mjs"]))))
        (package / "entry.mjs").write_text(r"""
export default function(pi) {
    pi.registerCommand("review-notes", {
        description: "编辑预览说明",
        async handler(_args, ctx) {
            if (!await ctx.ui.confirm("继续编辑说明？", "保存前可以复核。")) {
                ctx.ui.setStatus("review", "已取消说明");
                return;
            }
            const options = Array.from({ length: 18 }, (_, i) => "方案 " + (i + 1));
            const selected = await ctx.ui.select("选择方案", options);
            const title = await ctx.ui.input("说明标题", "简短标题");
            const text = await ctx.ui.editor("编辑预览说明", "检查组件\n保留换行");
            ctx.ui.setStatus("review", JSON.stringify({ selected, title, text }));
        }
    });
    pi.registerCommand("inspect-view", {
        description: "预览项目目录",
        async handler(_args, ctx) {
            const result = await ctx.ui.custom((tui, theme, kb, done) => {
                let input = "";
                return {
                    render(width) {
                        return [theme.fg("accent", "目录预览") + "   ·   " + width,
                                "  01  Sources   源码", "  02  Tests     测试", "  03  Docs      文档",
                                "", "筛选  " + input];
                    },
                    handleInput(data) {
                        if (data === "\r") { done(input); return; }
                        input += data;
                        tui.requestRender();
                    },
                    invalidate() {}
                };
            }, { overlay: true, overlayOptions: { nonCapturing: _args === "peek" }, blocked: { message: "项目目录" } });
            ctx.ui.setStatus("picked", result === undefined ? "已取消预览" : "已选 " + result);
        }
    });
}
""")
        installed = flow("packages_install", id="install", text=json.dumps(dict(source=str(package), confirm=True)))
        package_id = json.loads(installed["content"])["package"]["id"]
        flow("create", id="create", session="work", folder=str(lab.folder), title="项目检查")
        ui = Workbench(lab)

        def preview(counter):
            flow("plugin_command_run", id=f"preview-{counter}", session="work",
                 text=json.dumps(dict(name="inspect-view", args="")))
            ui.visible("关闭扩展交互", "目录预览")
            until(lambda: ui.info().get("focused", {}).get("title") == "项目目录", "custom input focus")

        def finished(result):
            payload = json.loads(flow("plugin_views_list", session="work")["content"])
            return not payload["views"] and any(
                item["key"] == "picked" and item["text"] == result for item in payload["statuses"])

        with ui.open("--session", "work", "--width", "600", "--height", "520", isolated=True):
            ui.act("type", "/inspect-view")
            ui.visible("载入扩展命令")
            assert not json.loads(flow("plugin_views_list", session="work")["content"])["commands"]
            ui.evidence("extension-discovery")
            ui.act("press", "载入扩展命令")
            ui.visible("填入", "预览项目目录", "扩展")
            ui.evidence("extension-command")
            ui.act("tab")
            ui.visible("运行扩展命令 /inspect-view")
            until(lambda: ui.note() == "/inspect-view ", "command filled without execution")
            assert not json.loads(flow("plugin_views_list", session="work")["content"])["views"]
            ui.evidence("extension-input")
            ui.act("cmd-z")
            until(lambda: ui.note() == "/inspect-view" and "运行扩展命令 /inspect-view" not in ui.labels(),
                  "undo command binding")
            ui.act("cmd-shift-z")
            ui.visible("运行扩展命令 /inspect-view")
            until(lambda: ui.note() == "/inspect-view ", "redo restores command binding")
            ui.act("return")
            ui.visible("关闭扩展交互")
            ui.act("type", "ui")
            ui.act("return")
            until(lambda: finished("已选 ui") and not ui.drafts(), "only command consumed")
            ui.act("type", "保留输入")
            until(lambda: ui.note() == "保留输入", "first draft")
            preview(1)
            ui.act("type", "ab")
            until(lambda: any("筛选" in line and "ab" in line for line in ui.labels()), "terminal redraw")
            ui.evidence("plugin-terminal")
            ui.act("return")
            until(lambda: finished("已选 ab") and ui.note() == "保留输入", "completed and focused")
            preview(2)
            ui.act("escape")
            until(lambda: finished("已取消预览") and ui.note() == "保留输入", "cancelled and focused")
            ui.act("type", "继续")
            until(lambda: ui.drafts() == ["保留输入继续"], "resumed editing")
            def review(counter):
                flow("plugin_command_run", id=f"notes-{counter}", session="work",
                     text=json.dumps(dict(name="review-notes", args="")))
                ui.visible("继续编辑说明？")
                until(lambda: ui.info().get("focused", {}).get("title") == "取消", "cancel receives focus")

            def reviewed():
                snapshot = json.loads(flow("plugin_views_list", session="work")["content"])
                return next((entry["text"] for entry in snapshot["statuses"] if entry["key"] == "review"), "")

            review(1)
            ui.act("return")
            until(lambda: reviewed() == "已取消说明" and ui.note() == "保留输入继续", "default cancellation")
            review(2)
            ui.act("tab")
            until(lambda: ui.info().get("focused", {}).get("title") == "确认", "explicit confirmation")
            ui.act("return")
            ui.visible("选择方案")
            for _ in range(10):
                ui.act("down")
            ui.visible("11 / 18", "方案 11")
            ui.evidence("plugin-select")
            ui.act("press", "选择")
            ui.visible("说明标题")
            ui.act("type", "复核")
            until(lambda: ui.note() == "复核", "single line input")
            ui.act("press", "提交")
            ui.visible("编辑预览说明")
            until(lambda: ui.note() == "检查组件\n保留换行", "multi-line prefill")
            ui.act("return")
            ui.act("type", "继续测试")
            ui.evidence("plugin-editor")
            ui.act("press", "保存")
            until(lambda: ui.note() == "保留输入继续" and reviewed().startswith("{"), "return to prior draft")
            assert json.loads(reviewed()) == dict(selected="方案 11", title="复核", text="检查组件\n保留换行\n继续测试")
            flow("plugin_command_run", id="no-capture", session="work",
                 text=json.dumps(dict(name="inspect-view", args="peek")))
            ui.visible("扩展面板")
            assert "关闭扩展交互" not in ui.labels()
            ui.act("type", "编辑")
            until(lambda: ui.drafts() == ["保留输入继续编辑"], "passive overlay leaves editor active")
            ui.act("press", "扩展面板")
            ui.visible("项目目录")
            ui.act("press", "项目目录")
            ui.visible("交互式 ANSI 面板")
            ui.act("press", "交互式 ANSI 面板")
            until(lambda: ui.info().get("focused", {}).get("title") == "交互式 ANSI 面板", "explicit keyboard focus")
            ui.act("type", "xy")
            ui.act("return")
            until(lambda: finished("已选 xy"), "manual interaction completes the passive view")
            until(lambda: ui.note() == "保留输入继续编辑", "focus after the manual panel closes")
            assert ui.drafts() == ["保留输入继续编辑"]
            ui.act("select-all")
            ui.act("type", "/inspect")
            ui.visible("填入", "扩展")
            ui.act("return")
            ui.visible("运行扩展命令 /inspect-view")
            ui.act("type", "筛选内容")
            removed = flow("packages_remove", id="remove", text=json.dumps(dict(id=package_id)))
            assert json.loads(removed["content"])["removed"]
            ui.act("return")
            until(lambda: any("未找到插件命令" in t for t in ui.labels()), "stale command refused")
            assert ui.drafts() == ["/inspect-view 筛选内容"]
            assert flow("show", session="work")["view"]["phase"] == "idle"
    print("ok • Pi overlay input, submit, cancel, reopen and preserved composer focus")


def voice_controls(bindir):
    """Replace only the private lab's capture bridge. Never request microphone access."""
    with Lab(bindir) as lab:
        bridge = lab.bin / "amazme-voice"
        bridge.unlink(missing_ok=True)
        bridge.write_text("""#!/bin/sh
test "$4" = --capture-dir || exit 2
case "$5" in "$TMPDIR"/amazme-voice-*) ;; *) exit 2 ;; esac
echo placeholder > "$5/recording.wav" || exit 2
echo "$5" > "$HOME/voice-path"
echo '{"kind":"level","elapsed_s":4,"rms":0.2}'
read -r action || exit 0
test "$action" = stop || exit 1
while ! test -e "$HOME/finish-voice" ; do /bin/sleep 0.05 ; done
echo '{"kind":"final","ok":true,"engine":"test","text":"口述草稿"}'
""")
        bridge.chmod(0o700)

        def active_capture():
            slot = Path((lab.root / "voice-path").read_text().strip())
            assert slot.parent == lab.root and (slot / "recording.wav").is_file()
            return slot

        ui = Workbench(lab)
        with ui.open("--folder", lab.folder, "--width", "1120", isolated=True):
            ui.visible("离线语音输入")
            ui.act("press", "离线语音输入")
            ui.visible("0:04", "完成录音", "取消录音")
            first = active_capture()
            labels = ui.labels()
            assert "停止录音" not in labels and "离线语音输入" not in labels
            ui.act("escape")
            ui.visible("离线语音输入")
            until(lambda: not first.exists(), "cancelled capture cleaned")
            assert not ui.drafts()
            ui.act("press", "离线语音输入")
            ui.visible("0:04")
            second = active_capture()
            ui.act("press", "完成录音")
            ui.visible("正在离线识别…", "取消识别")
            assert "离线语音输入" not in ui.labels()
            (lab.root / "finish-voice").touch()
            until(lambda: ui.drafts() == ["口述草稿"], "voice result inserted once")
            ui.visible("离线语音输入")
            until(lambda: not second.exists(), "completed capture cleaned")
            ui.act("press", "离线语音输入")
            ui.visible("0:04")
            last = active_capture()
        assert not last.exists(), "closing the window left its recording behind"
    print("ok • synthetic voice, single finish, Escape, transcribed draft and private capture cleanup")


def seed_running_team(lab):
    """Only this disposable instance gets synthetic waiting children. Never enqueue model work."""
    members = []
    for name in ("review", "verify"):
        sid = f"swarm-review-team-{name}-v1"
        child = lab.ask("agent", flow=dict(op="create", id=f"seed-{name}", session=sid,
                                           folder=str(lab.folder), title=name))["flow"]
        assert child["status"] == "ok", child
        members.append(dict(name=name, role="reader", status="running", task_session=sid))
    lab.stop()
    with closing(sqlite3.connect(lab.home / "conversations.sqlite")) as db, db:
        for member in members:
            sid = member["task_session"]
            state = json.loads(db.execute("SELECT state FROM sessions WHERE sid=?", (sid,)).fetchone()[0])
            state["owner_run"] = "swarm:review-team"
            state["view"].update(parent="project", readonly=True, run=sid, phase="waiting")
            db.execute("UPDATE sessions SET state=? WHERE sid=?", (json.dumps(state), sid))
        db.execute("INSERT INTO swarm_runs(swarm_id,sid,goal_id,status,members,updated) VALUES(?,?,?,?,?,?)",
                   ("review-team", "project", "review-team", "running", json.dumps(members), 1))
    lab.start()
    return members


def task_controls(bindir):
    """Only the group can cascade-stop. Reading one job must not open a different log."""
    with Lab(bindir) as lab:
        def flow(op, **args):
            result = lab.ask("agent", flow=dict(op=op, session="project", **args))["flow"]
            assert result["status"] == "ok", result
            return result

        flow("create", id="create", folder=str(lab.folder), title="工作区检查")
        (lab.folder / "sample.txt").write_text("preview marker\n")
        members = seed_running_team(lab)
        for index in (1, 2):
            job = dict(job_id=f"bg-{index}", cmd=f"check-{index}", status="stopped", exit_code=0, log_tail=f"output-{index}")
            flow("bg_save", id=f"saved-{index}", text=json.dumps(job))

        ui = Workbench(lab)
        with ui.open("--session", "project", "--width", "1280", "--height", "760", isolated=True):
            ui.act("type", "草稿")
            until(lambda: ui.drafts() == ["草稿"], "main draft saved")
            project = "项目，" + lab.folder.name
            ui.visible(project, "会话，工作区检查")
            ui.act("press", project)
            until(lambda: "会话，工作区检查" not in ui.labels(), "fold active project")
            assert ui.drafts() == ["草稿"] and json.loads(ui.book.read_text())["session"] == "project"
            ui.act("press", project)
            ui.visible("会话，工作区检查")
            ui.act("press", "展开右侧边栏")
            ui.visible("新标签页")
            ui.act("type", "sample")
            ui.visible("sample.txt")
            ui.act("return")
            ui.visible("在工作区打开文件", "preview marker")
            assert ui.drafts() == ["草稿"] and flow("show")["view"]["phase"] == "idle"
            ui.act("press", "新建标签页")
            ui.act("press", "活动")
            group = "查看协作组 review-team，2 名成员，运行中"
            ui.visible(group, "查看日志 check-2")
            ui.check_titlebar("收起侧栏", "工作区", "sample.txt", "活动", "新建标签页", "收起右侧边栏")
            ui.evidence("three-columns")
            ui.act("cmd-j")
            ui.visible("关闭后台日志", "展开日志", "1 / 2")
            first = next(item for item in ("output-1", "output-2") if item in ui.labels())
            other = "output-2" if first == "output-1" else "output-1"
            ui.act("right")
            ui.visible("2 / 2", other)
            assert first not in ui.labels()
            ui.act("press", "展开日志")
            ui.visible("还原日志尺寸", other)
            ui.act("cmd-r")
            ui.visible("复制已读取的日志", other)
            ui.act("left")
            ui.visible("1 / 2", first)
            ui.act("press", "还原日志尺寸")
            ui.visible("展开日志", first)
            ui.evidence("quick-log")
            ui.act("escape")
            until(lambda: ui.note() == "草稿", "draft focus after background logs")
            ui.act("press", "浮窗查看日志")
            ui.visible("关闭后台日志")
            ui.act("cmd-j")
            until(lambda: ui.note() == "草稿", "shortcut closes the same log window")
            assert ui.drafts() == ["草稿"] and flow("show")["view"]["phase"] == "idle"
            assert "1 个协作任务运行中" not in ui.labels()
            ui.act("press", "查看日志 check-2")
            ui.visible("output-2", "复制日志", "收起右侧边栏")
            assert ui.drafts() == ["草稿"] and json.loads(ui.book.read_text())["session"] == "project"
            ui.evidence("side-log")
            assert "output-1" not in ui.labels() and "接管后台终端" not in ui.labels()
            ui.act("escape")
            ui.act("press", "收起右侧边栏")
            ui.visible("1 个协作任务运行中")
            ui.act("press", "1 个协作任务运行中")
            ui.visible(group)
            ui.act("press", group)
            ui.visible("停止整个协作组")
            assert not any(label.startswith(("停止成员", "停止子智能体", "全部停止")) for label in ui.labels())
            ui.act("press", "停止整个协作组")
            ui.visible("停止协作组")
            assert json.loads(flow("swarm_show", call="review-team")["content"])["status"] == "running"
            ui.act("press", "停止协作组")
            until(lambda: json.loads(flow("swarm_show", call="review-team")["content"])["status"] == "cancelled",
                  "group stop acknowledged by service")
            for member in members:
                child = lab.ask("agent", flow=dict(op="show", session=member["task_session"]))["flow"]
                assert child["status"] == "ok" and child["view"]["phase"] == "stopped", child
            until(lambda: "停止整个协作组" not in ui.labels(), "group action removed after cancellation")
            ui.act("escape")
            assert "1 个协作任务运行中" not in ui.labels()
    print("ok • grouped tasks, job-specific persisted logs and acknowledged swarm cancellation")


def interactive_controls(bindir):
    """Real foreground macOS window clicks & message restore driving live async service RPCs (M8–M14)."""
    from rewind_test import git, snapshot_tree

    with Lab(bindir) as lab:
        repo = lab.root / "review"
        repo.mkdir()
        git(repo, "init", "-b", "main")
        source = repo / "first.txt"
        source.write_text("original\n")
        git(repo, "add", "first.txt")
        index_before = git(repo, "write-tree")
        first = snapshot_tree(repo, lab.root / "review.idx", "refs/amazme-rewind/m8m14/1-start")
        source.write_text("updated\n")
        last = snapshot_tree(repo, lab.root / "review.idx", "refs/amazme-rewind/m8m14/1")
        assert lab.ask("agent", flow=dict(op="create", id="c-ctl", session="m8m14", folder=str(repo), title="原生控件联调"))["flow"]["status"] == "ok"
        # Attach the synthetic file change to an offline reply in this disposable lab.
        msg = dict(seq=1, role="assistant", run="fixture", text="已更新文件")
        with closing(sqlite3.connect(lab.home / "conversations.sqlite")) as db, db:
            db.execute("INSERT INTO messages VALUES(?,?,?)", ("m8m14", 1, json.dumps(msg)))
            db.execute("INSERT INTO history VALUES(?,?,?)", ("m8m14", "main", 1))
        cp = {
            "run": "fixture", "sid": "m8m14", "turn": 1, "branch": "main", "start_tree": first, "end_tree": last,
            "ref_name": "refs/amazme-rewind/m8m14/1",
            "files": [{"path": "first.txt", "status": "M", "added": 1, "removed": 1}],
            "diff_preview": git(repo, "diff-tree", "-p", first, last)
        }
        assert lab.ask("agent", flow=dict(op="save_checkpoint", id="cp-ctl", session="m8m14", text=json.dumps(cp)))["flow"]["status"] == "ok"

        status_payload = json.loads(lab.ask("agent", flow=dict(op="providers_status"))["flow"]["content"])
        configured_keychain = {
            p["id"] for p in status_payload.get("providers", [])
            if p.get("configured") and p.get("auth_kind") != "none_local"
        }

        ui = Workbench(lab)
        with ui.open("--session", "m8m14", "--height", "900"):
            # 1. Click bottom-bar Model·Thinking selector pill -> verify configured-provider-only filtering & real set_model RPC!
            if "deepseek" in configured_keychain:
                ui.visible("DeepSeek V4.1 Flash")
                ui.act("press", "DeepSeek V4.1 Flash")
                ui.visible("思考强度", "选择模型，当前 DeepSeek V4.1 Flash")
                assert "全部模型" not in ui.labels() and "恢复自动" not in ui.labels()
                for key, level in (("right", "low"), ("left", "off")):
                    ui.act(key)
                    until(lambda: lab.ask("agent", flow=dict(op="show", session="m8m14"))["flow"]["view"]["thinking"] == level,
                          "effort slider saved " + level + " on key release")
                ui.act("press", "选择模型，当前 DeepSeek V4.1 Flash")
                ui.visible("DeepSeek V4 Pro")
                ui.act("type", "no-such-model-93")
                ui.visible("没有匹配的模型", "清空搜索")
                assert "重置筛选" not in ui.labels()
                ui.act("press", "清空搜索")
                ui.visible("DeepSeek V4 Pro")
                if "openai" not in configured_keychain:
                    l2_labels = ui.labels()
                    assert "GPT-5.4" not in l2_labels and "GPT-5" not in l2_labels, "unconfigured OpenAI leaked into Model Picker"
                ui.act("press", "DeepSeek V4 Pro")
                until(lambda: lab.ask("agent", flow=dict(op="show", session="m8m14"))["flow"]["view"]["model"] == "deepseek-v4-pro",
                      "service persisted selected model via desktop click")
                ui.act("escape")
            elif not configured_keychain:
                ui.visible("选择模型")
                ui.act("press", "选择模型")
                ui.visible("尚未配置可用供应商", "管理供应商…")
                l2_labels = ui.labels()
                assert "GPT-5.4" not in l2_labels and "GPT-5" not in l2_labels, "unconfigured models leaked when none configured"
                ui.act("escape")

            # 2. Click bottom-bar Context/Quota ring -> opens single full breakdown panel (NO compact toggle) & fetches usage_detail!
            ui.visible("上下文用量 0%")
            ui.act("press", "上下文用量 0%")
            until(lambda: any("缓存命中率" in t for t in ui.labels()) and any("会话累计" in t for t in ui.labels()),
                  "context breakdown panel opened")
            assert all("精简模式" not in t for t in ui.labels()), "compact mode toggle must not exist in context monitor"
            ui.act("press", "关闭")

            # Only the affected message offers a restore. Escape must never open a history page.
            ui.act("escape")
            ui.act("escape")
            ui.visible("回退文件更改")
            assert not {"时间线", "回退时间线", "文件检查点"}.intersection(ui.labels())
            ui.act("press", "回退文件更改")
            ui.visible("恢复文件…", "+updated")
            ui.act("press", "恢复文件…")
            ui.visible("确认恢复", "取消")
            ui.act("press", "取消")
            ui.visible("恢复文件…")
            assert source.read_text() == "updated\n"
            ui.act("press", "恢复文件…")
            ui.visible("确认恢复")
            ui.act("press", "确认恢复")
            until(lambda: source.read_text() == "original\n", "only the confirmed restore wrote files")
            assert git(repo, "write-tree") == index_before
            until(lambda: "回退文件更改" not in ui.labels(), "restored action retired")
            assert json.loads(lab.ask("agent", flow=dict(op="checkpoints", session="m8m14"))["flow"]["content"])[0]["backup_tree"]

            # 4. Open Composer Policy popover -> click 工作区自动 & 即时撤销 -> verify real service policy + audit!
            ui.visible("确认")
            ui.act("press", "确认")
            ui.visible("工作区自动", "即时撤销")
            ui.act("press", "工作区自动")
            until(lambda: json.loads(lab.ask("agent", flow=dict(op="policy", session="m8m14"))["flow"]["content"])["mode"] == "workspace_auto",
                  "service persisted workspace_auto policy via desktop click")
            ui.act("press", "即时撤销")
            until(lambda: json.loads(lab.ask("agent", flow=dict(op="policy", session="m8m14"))["flow"]["content"])["revoked"] is True,
                  "service persisted policy revocation via desktop click")
            ui.act("escape")

            # 5. Open Settings -> 远程与关于 -> launch REAL gateway child process, issue real pairing code,
            # redeem via HTTP /api/pair, refresh paired devices, revoke via UI click, and verify shutdown!
            ui.act("press", "设置")
            ui.visible("远程与关于")
            ui.act("press", "远程与关于")
            ui.visible("本地漫游网关 (127.0.0.1)：已关闭")
            ui.act("press", "本地漫游网关 (127.0.0.1)：已关闭")
            def gw_port():
                for lbl in ui.labels():
                    m = re.search(r"127\.0\.0\.1:(\d+)", lbl)
                    if m:
                        return int(m.group(1))
                return None
            port = until(gw_port, "desktop spawned real loopback gateway process")
            ui.act("press", "签发只读配对码")
            def gw_code():
                for lbl in ui.labels():
                    m = re.search(r"^(?:配对码：)?([0-9a-f]{8,})$", lbl.strip())
                    if m:
                        return m.group(1)
                return None
            code = until(gw_code, "desktop issued real gateway pairing code")
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/pair",
                data=json.dumps({"code": code}).encode(),
                method="POST",
                headers={"Content-Type": "application/json"},
            )
            with urllib.request.urlopen(req, timeout=5) as resp:
                assert resp.status == 200
                paired = json.loads(resp.read().decode())
            ui.act("press", "刷新设备")
            until(lambda: any(paired["device_id"] in t for t in ui.labels()), "paired device listed in desktop")
            ui.act("press", "即时吊销")
            def revoked_401():
                r = urllib.request.Request(
                    f"http://127.0.0.1:{port}/api/sessions",
                    headers={"Authorization": f"Bearer {paired['token']}"},
                )
                try:
                    urllib.request.urlopen(r, timeout=3).read()
                    return False
                except urllib.error.HTTPError as e:
                    return e.code == 401
            until(revoked_401, "desktop UI revoke immediately invalidated gateway bearer token")
            ui.act("press", "本地漫游网关 (127.0.0.1)：已开启")
            until(lambda: any("零监听" in t for t in ui.labels()), "desktop closed gateway cleanly")
            def port_closed():
                with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
                    return s.connect_ex(("127.0.0.1", port)) != 0
            until(port_closed, "gateway stopped listening on loopback port")
    print("ok • message-scoped file restore, foreground service controls and gateway lifecycle")


def package_selection(bindir):
    """All sources and settings belong to this Lab, including the service's HOME."""
    with Lab(bindir) as lab:
        assert lab.env["HOME"] == str(lab.root) and lab.root.name.startswith("am-qa-")
        parent = lab.root / ".pi"
        assert not parent.exists() and not parent.is_symlink()
        settings = parent / "agent" / "settings.json"
        settings.parent.mkdir(mode=0o700, parents=True)
        sources = []
        for name in ("ink", "grove", "paper", "book", "dash", "header", "table", "late"):
            src = lab.root / name
            src.mkdir(mode=0o700)
            (src / "package.json").write_text(json.dumps(dict(name=name, version="1.2.3")))
            (src / "README.md").write_text(name)
            sources.append(str(src))
        original = json.dumps(dict(packages=sources[:7] + [sources[1]]))
        settings.write_text(original)
        ui = Workbench(lab)

        def press(label):
            ui.visible(label)
            ui.act("press", label)

        def installed():
            reply = lab.ask("agent", flow=dict(op="packages_list"))["flow"]
            assert reply["status"] == "ok"
            return {row["source_spec"] for row in json.loads(reply["content"])}

        with ui.open("--folder", lab.folder, "--width", "600", "--height", "520", isolated=True):
            ui.act("type", "保留草稿")
            ui.act("cmd-comma")
            press("设置分类")
            press("扩展与技能")
            press("安装")
            press("扫描清单")
            press(sources[1])
            ui.act("escape")
            ui.visible("扫描清单")
            assert not installed() and settings.read_text() == original
            press("扫描清单")
            ui.visible("尚未选择扩展包", "1–5 / 7")
            press(sources[1])
            press("下一页包来源")
            press("全选本页")
            ui.visible("导入 3 项", "本页已选 2 项，其他页已选 1 项")
            ui.evidence("import-pages")
            changed = json.dumps(dict(packages=[sources[-1]]))
            settings.write_text(changed)
            press("导入 3 项")
            ui.visible("已导入 3 个扩展包", "已安装扩展包 (3)")
            assert settings.read_text() == changed and installed() == {sources[1], sources[5], sources[6]}
            for i, path in enumerate(sources):
                dest = lab.home / "pi-packages" / Path(path).name
                assert dest.exists() == (i in (1, 5, 6))
                if dest.exists():
                    assert (dest / "README.md").read_text() == dest.name
            settings.write_text(original)
            press("扫描清单")
            ui.visible("已安装")
            press("全选本页")
            ui.visible("导入 4 项")
            ui.evidence("import-skip-installed")
            press("返回安装")
            press("移除 grove")
            until(lambda: ui.info().get("focused", {}).get("title") == "取消", "removal defaults to cancel")
            ui.visible("移除「grove」？", "当前版本  1.2.3", "移除扩展包")
            ui.evidence("remove-review")
            ui.act("escape")
            until(lambda: ui.info().get("focused", {}).get("title") == "移除 grove", "return to the same package")
            ui.act("return")
            until(lambda: ui.info().get("focused", {}).get("title") == "取消", "reopened removal")
            ui.act("tab")
            until(lambda: ui.info().get("focused", {}).get("title") == "移除扩展包", "explicit removal intent")
            ui.act("repeat-space")
            ui.act("repeat-return")
            ui.visible("移除扩展包")
            assert installed() == {sources[1], sources[5], sources[6]}
            ui.act("return")
            ui.visible("已移除扩展包 grove", "已安装扩展包 (2)")
            assert installed() == {sources[5], sources[6]}
            assert not (lab.home / "pi-packages" / "grove").exists()
            assert (Path(sources[1]) / "README.md").read_text() == "grove"
            assert settings.read_text() == original
            ui.evidence("remove-approved")
            ui.act("cmd-comma")
            until(lambda: ui.note() == "保留草稿", "draft after reviewing packages")
        assert not lab.agent("list")["sessions"]
    print("ok • selected packages across pages, changed source list, held keys and confirmed local removal")


def extension_home(bindir):
    with Lab(bindir) as lab:
        sid, title, draft = "inspect", "校对笔记", "在这里继续编辑"
        created = lab.ask("agent", flow=dict(op="create", id="open", session=sid, title=title,
                                            folder=str(lab.folder)))["flow"]
        assert created["status"] == "ok"
        ui = Workbench(lab)

        def press(label):
            ui.visible(label)
            ui.act("press", label)

        def enter():
            press("插件")
            ui.visible("管理", "安装", "刷新扩展列表")
            until(lambda: ui.info().get("focused", {}).get("description") == "搜索扩展与技能",
                  "extension filter focus")

        def back():
            until(lambda: ui.note() == draft and ui.drafts() == [draft], "conversation draft and focus")
            assert json.loads(ui.book.read_text())["session"] == sid

        with ui.open("--session", sid, "--width", "1120", "--height", "700", isolated=True):
            ui.act("type", draft)
            back()
            ui.evidence("extension-sidebar")
            enter()
            ui.visible("会话，" + title)
            ui.evidence("extension-home")
            ui.act("type", "校对笔记")
            ui.visible("没有匹配的扩展或技能")
            ui.act("escape")
            ui.visible("管理")
            assert ui.note() == ""
            ui.act("escape")
            back()
            enter()
            press("插件")
            back()
            enter()
            press("会话，" + title)
            back()
            ui.act("cmd-comma")
            ui.visible("发送快捷键")
            ui.act("escape")
            back()
        with ui.open("--session", sid, "--width", "600", "--height", "520", "--dark", isolated=True):
            back()
            press("会话")
            enter()
            ui.evidence("extension-home-compact")
            press("管理")
            ui.visible("返回列表")
            ui.act("escape")
            ui.visible("管理")
            press("返回对话")
            back()
    print("ok • direct plugin entry, search, keyboard return, sidebar return and unchanged settings tab")


def skill_catalog(bindir):
    with Lab(bindir) as lab:
        prepare_catalog(lab)
        second = lab.root / "other"
        skill = second / ".amazme" / "skills" / "review"
        skill.mkdir(parents=True)
        (skill / "SKILL.md").write_text("另一个项目")
        ui = Workbench(lab)
        draft = "/skill:review 检查草稿"
        on, off = "/skill:review：已开启", "/skill:review：已关闭"

        def press(label):
            ui.visible(label)
            ui.act("press", label)

        def disabled():
            reply = lab.ask("agent", flow=dict(op="prefs", text="extensions"))["flow"]
            assert reply["status"] == "ok"
            return [v for v in json.loads(reply["content"]).get("disabled_ids", []) if v.startswith("skill.project.")]

        def open_skill():
            press("插件")
            ui.visible("管理", "刷新扩展列表")
            press("技能，1 项")

        with ui.open("--folder", lab.folder, "--width", "1120", "--height", "700", isolated=True):
            ui.act("type", draft)
            until(lambda: ui.drafts() == [draft], "draft with skill")
            open_skill()
            ui.visible(on)
            ui.evidence("skill-enabled")
            press(on)
            ui.visible(off)
            until(lambda: len(disabled()) == 1, "project skill off")
            press("返回对话")
            ui.visible("此技能已停用", "查看技能")
            assert ui.drafts() == [draft]
        with ui.open("--folder", second, "--width", "824", "--height", "600", isolated=True):
            open_skill()
            ui.visible(on)
            assert off not in ui.labels() and len(disabled()) == 1
        with ui.open("--folder", lab.folder, "--width", "600", "--height", "520", "--dark", isolated=True):
            ui.visible("此技能已停用", "查看技能")
            ui.evidence("skill-draft")
            press("查看技能")
            ui.visible(off)
            assert ui.note() == "/skill:review"
            ui.evidence("skill-manage")
            press(off)
            ui.visible(on)
            until(lambda: not disabled(), "project skill restored")
            press("返回对话")
            until(lambda: ui.note() == draft, "bound skill after restoration")
            assert "此技能已停用" not in ui.labels()
            assert ui.drafts() == [draft] and not lab.agent("list")["sessions"]
    print("ok • skill toggles in two folders, dark compact recovery, retained draft and no model turn")


def extension_management(bindir):
    with Lab(bindir) as lab:
        ui = Workbench(lab)
        first, second = (lab.root / name / "Editor" for name in ("Garden", "Orbit"))
        for project in (first, second):
            (project / ".amazme").mkdir(parents=True, mode=0o700)

        def press(label):
            ui.visible(label)
            ui.act("press", label)

        def trusted(project):
            reply = lab.ask("agent", flow=dict(op="project_trust_list", folder=str(project), call="discover"))["flow"]
            assert reply["status"] == "ok"
            scope = json.loads(reply["content"])
            assert Path(scope["project_dir"]) == project
            return scope["trusted"]

        off, on = "信任当前项目包：已关闭", "信任当前项目包：已开启"
        for step, project in enumerate((first, second, first)):
            width = "1120" if project == second else "824"
            with ui.open("--folder", project, "--width", width, "--height", "620", isolated=True):
                ui.act("cmd-comma")
                press("扩展与技能")
                press("管理")
                if project == second:
                    ui.visible(off)
                    assert not trusted(second) and trusted(first)
                    ui.evidence("project-other")
                elif step == 0:
                    assert not trusted(first)
                    ui.visible(off)
                    ui.evidence("project-isolated")
                    press(off)
                    ui.visible(on)
                    assert trusted(first) and not trusted(second)
                    ui.evidence("project-local")
                else:
                    ui.visible(on)
                    press(on)
                    ui.visible(off)
                    assert not trusted(first) and not trusted(second)
                ui.act("escape")
                ui.visible("刷新扩展列表", "管理")
                ui.act("cmd-f")
                assert ui.info()["focused"]["description"] == "搜索扩展与技能"
                assert "信任项目内的扩展包" not in ui.labels()
    print("ok • isolated project trust scope, two equal names, reopen and revoke")


def palette_persistence(bindir):
    with Lab(bindir) as lab:
        ui = Workbench(lab)

        def selected(*labels):
            active = {row.get("title") for row in ui.info()["ax"] if row.get("selected") == "yes"}
            return set(labels) <= active

        def stored(palette, shape, font):
            reply = lab.ask("agent", flow={"op": "prefs", "text": "ui_prefs"})["flow"]
            assert reply["status"] == "ok"
            prefs = json.loads(reply.get("content") or "{}")
            return (prefs.get("palette"), prefs.get("shape"), prefs.get("font")) == (palette, shape, font)

        for first in (True, False):
            with ui.open("--width", "824", "--height", "620", isolated=True):
                for label in ("设置", "外观"):
                    ui.visible(label)
                    ui.act("press", label)
                ui.visible("海蓝配色", "柔和", "等宽代码")
                if first:
                    for label in ("暖纸配色", "烟紫配色", "海蓝配色", "柔和", "等宽代码"):
                        ui.act("press", label)
                    until(lambda: stored("ocean", "relaxed", "mono"), "latest joined appearance preferences")
                until(lambda: selected("海蓝配色", "柔和", "等宽代码"), "selected palette, corners and font")
                if first:
                    ui.evidence("theme-customized")
                else:
                    ui.act("press", "恢复默认")
                    until(lambda: selected("原生配色", "标准", "系统默认"), "restored appearance")
                    until(lambda: stored("native", "standard", "system"), "stored native defaults")
                    ui.evidence("theme-restored")
    print("ok • palette, corners and font saved together, reopened and reset")


def icon_appearance(bindir):
    with Lab(bindir) as lab:
        ui = Workbench(lab)

        def selected(label):
            return any(row.get("title") == label and row.get("selected") == "yes"
                       for row in ui.info()["ax"])

        def saved(label):
            if not ui.book.exists() or not selected(label):
                return False
            book = json.loads(ui.book.read_text())
            if label == "跟随系统":
                return book["follow_system"]
            return not book["follow_system"] and book["dark"] == (label == "深色外观")

        for first in (True, False):
            with ui.open("--width", "824", "--height", "760", isolated=True):
                for label in ("设置", "外观"):
                    ui.visible(label)
                    ui.act("press", label)
                ui.visible("跟随系统", "浅色外观", "深色外观", "自定义图标")
                if first:
                    until(lambda: selected("跟随系统"), "new profile follows system appearance")
                    # End in light mode so the editor exercises the same linked
                    # color pair on a Mac with either system appearance.
                    for label in ("深色外观", "跟随系统", "浅色外观"):
                        ui.act("press", label)
                        until(lambda: saved(label), "saved appearance " + label)
                else:
                    until(lambda: saved("浅色外观"), "reopened explicit appearance")
                ui.act("press", "自定义图标")
                if first:
                    ui.visible("回环 · 暖橙", "菜单栏")
                    ui.act("press", "菜单栏")
                    ui.visible("导出图标")
                    ui.act("cancel-panel", "导出图标")
                    ui.visible("回环 · 暖橙")
                    ui.act("press", "回环 · 暖橙")
                    ui.visible("#E26422 / #FFF5ED", "#FF995C / #33231E")
                    ui.act("press", "自定义")
                    ui.visible("底色 · 瓷白")
                    ui.act("press", "底色 · 瓷白")
                    ui.visible("#E26422 / #FFFFFF", "#FF995C / #101114")
                    ui.act("press", "撤销配色")
                    ui.visible("#E26422 / #FFF5ED")
                    ui.act("press", "重做配色")
                    ui.act("press", "显示图标")
                    ui.act("press", "20")
                ui.visible("已显示", "#E26422 / #FFFFFF", "#FF995C / #101114")
                assert "系统未能更新图标" not in ui.labels()
                if not first:
                    ui.act("press", "已显示")
                    ui.visible("显示图标")
            prefs = json.loads(ui.book.read_text())["icon"]
            assert prefs["menu_size"] == 20 and prefs["menu_visible"] == first
    print("ok • appearance modes, native icon editor, linked backgrounds, undo/redo and restart")


if __name__ == "__main__":
    titlebar(Path(sys.argv[1]))
    sidebar_actions(Path(sys.argv[1]))
    side_panels(Path(sys.argv[1]))
    plugin_controls(Path(sys.argv[1]))
    plugin_terminal(Path(sys.argv[1]))
    extension_home(Path(sys.argv[1]))
    skill_catalog(Path(sys.argv[1]))
    extension_management(Path(sys.argv[1]))
    package_selection(Path(sys.argv[1]))
    palette_persistence(Path(sys.argv[1]))
    icon_appearance(Path(sys.argv[1]))
    main(Path(sys.argv[1]))
    picker_panels(Path(sys.argv[1]))
    workspace(Path(sys.argv[1]))
    title_settings(Path(sys.argv[1]))
    navigation(Path(sys.argv[1]))
    rejected_directive(Path(sys.argv[1]))
    composer_menu(Path(sys.argv[1]))
    latency(Path(sys.argv[1]))
    attachments(Path(sys.argv[1]))
    authors(Path(sys.argv[1]))
    restart(Path(sys.argv[1]))
    draft_failure(Path(sys.argv[1]))
    voice_controls(Path(sys.argv[1]))
    task_controls(Path(sys.argv[1]))
    interactive_controls(Path(sys.argv[1]))
