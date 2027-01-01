"""Walk two same-name historical files without touching current edits."""
from contextlib import closing
import json
import shutil
import sqlite3

from desktop_test import Workbench
from rewind_test import git, snapshot_tree
from service_test import Lab, until


def window(fixture, clients):
    with Lab(fixture) as lab:
        assert not (lab.bin / "model").exists()
        shutil.copy2(clients / "desktop", lab.bin / "desktop")
        repo = lab.root / "TestApp"
        repo.mkdir()
        git(repo, "init", "-b", "main")
        a = repo / "Workspace/Navigation/ThreadAction.swift"
        b = repo / "Workspace/Storage/ThreadAction.swift"
        for path in (a, b):
            path.parent.mkdir(parents=True)
            path.write_text("let origin = 0\n")
        git(repo, "add", "Workspace")
        index = git(repo, "write-tree")
        pin = "refs/amazme-rewind/files/1"
        start = snapshot_tree(repo, lab.root / "review-index", pin + "-pre")
        a.write_text("let sidebar = 1\n")
        b.write_text("let saved = 2\n")
        end = snapshot_tree(repo, lab.root / "review-index", pin)
        a.write_text("let local = 3\n")
        request = dict(op="create", id="create-files", session="files", folder=str(repo), title="工作区导航")
        assert lab.ask("agent", flow=request)["flow"]["status"] == "ok"
        lab.stop()
        with closing(sqlite3.connect(lab.home / "conversations.sqlite")) as db, db:
            msg = dict(seq=1, role="assistant", run="files-run", text="已更新工作区导航和保存逻辑。")
            db.execute("INSERT INTO messages VALUES(?,?,?)", ("files", 1, json.dumps(msg)))
            db.execute("INSERT INTO history VALUES(?,?,?)", ("files", "main", 1))
        lab.start()
        files = [dict(path=str(p.relative_to(repo)), status="M", added=1, removed=1) for p in (a, b)]
        checkpoint = dict(run="files-run", sid="files", turn=1, branch="main", start_tree=start, end_tree=end,
                          ref_name=pin, files=files, diff_preview=git(repo, "diff-tree", "-p", start, end))
        save = dict(op="save_checkpoint", id="save", session="files", text=json.dumps(checkpoint))
        assert lab.ask("agent", flow=save)["flow"]["status"] == "ok"
        ui = Workbench(lab)
        with ui.open("--session", "files", "--width", "600", "--height", "520", isolated=True):
            ui.act("type", "继续检查")
            until(lambda: ui.note() == "继续检查", "independent draft")
            ui.act("press", "回退文件更改")
            ui.visible("恢复全部文件…")
            until(lambda: "Navigation" in str(ui.info().get("focused")), "first row focused", 4)
            ui.evidence("checkpoint-list")
            ui.act("return")
            ui.visible("返回文件列表", "+let sidebar = 1")
            assert "恢复全部文件…" not in ui.labels() and "+let local = 3" not in ui.labels()
            ui.evidence("checkpoint-first")
            ui.act("right")
            ui.visible("+let saved = 2")
            assert "+let sidebar = 1" not in ui.labels()
            ui.evidence("checkpoint-second")
            ui.act("escape")
            ui.visible("恢复全部文件…")
            until(lambda: "Storage" in str(ui.info().get("focused")), "restored selection")
            ui.act("press", "恢复全部文件…")
            ui.visible("回退本轮文件更改？", "确认恢复", "取消")
            until(lambda: "取消" in str(ui.info().get("focused")), "safe initial action")
            ui.evidence("checkpoint-confirm")
            ui.act("return")
            ui.visible("恢复全部文件…")
            assert "确认恢复" not in ui.labels()
            ui.act("escape")
            until(lambda: ui.note() == "继续检查", "composer restored")
            assert a.read_text() == "let local = 3\n" and b.read_text() == "let saved = 2\n"
            assert git(repo, "write-tree") == index
            recorded = lab.ask("agent", flow=dict(op="checkpoints", session="files"))["flow"]
            assert not json.loads(recorded["content"])[0]["backup_tree"]
    print("ok • per-file historical patches, keyboard navigation, cancel by default and no workspace writes")
