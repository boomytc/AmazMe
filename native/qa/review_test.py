#!/usr/bin/python3
"""Check the permanent evidence trail using synthetic answers and real file operations."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from desktop_test import Workbench
from offline import build
from service_test import Lab, until

REPORT = "Synthetic result from sample 1\n"


class ReviewLab(Lab):
    def start(self):
        if self.proc is None:
            assert (self.source / ".offline-review").is_file()
            (self.home / ".amazme-native-v1").touch(mode=0o600)
            self.report = self.folder / "report.md"
            self.report.write_text(REPORT)
            subprocess.run([self.source / "reviewseed", self.home, self.folder],
                           env=self.env, cwd=self.root, check=True, timeout=15)
        super().start()


def window(lab, clients):
    def caption(prefix):
        return until(lambda: next((t for t in ui.labels() if t.startswith(prefix)), None),
                     "review link " + prefix)

    shutil.copy2(clients / "desktop", lab.bin / "desktop")
    ui = Workbench(lab)
    with ui.open("--session", "sample"):
        ui.visible("目标已复核", "会话管理")
        ui.visible("复制表格", "复制 TSV", "复制列表")
        ui.act("type", "保留新任务")
        until(lambda: ui.drafts() == ["保留新任务"], "new work in draft")
        ui.act("press", "目标已复核")
        ui.visible("目标验收记录", "返回对话")
        ui.act("press", "返回对话")
        ui.visible("目标已复核", "会话管理")
        assert ui.drafts() == ["保留新任务"]
        # A call and its receipt occupy one row. Inspecting each side does
        # not repeat a read, submit work, or use the system clipboard.
        group = "已读取 1 个文件 · 调用 1 次工具"
        ui.visible("展开工作过程")
        ui.act("press", "展开工作过程")
        ui.visible(group)
        ui.act("press", group)
        read = caption("读取    report.md")
        ui.act("press", read)
        ui.visible("参数", "回执", "复制全部")
        until(lambda: any(REPORT.strip() in label for label in ui.labels()), "report receipt")
        ui.act("press", "参数")
        ui.visible('{"path":"report.md"}')
        ui.act("press", "回执")
        until(lambda: any(REPORT.strip() in label for label in ui.labels()), "return to receipt")
        ui.act("press", read)
        until(lambda: "复制全部" not in ui.labels(), "close tool")
        assert ui.drafts() == ["保留新任务"]
        ui.act("press", "会话管理")
        ui.visible("验收记录")
        ui.act("press", "验收记录")
        ui.visible("目标验收记录")
        ui.act("press", caption("第 1 轮，分支 main，运行 turn，已通过"))
        ui.visible("检查项 1", "核对项目报告", "复核意见   ·   建议通过", "候选答复")
        ui.act("press", caption("read   ·   回执 #"))
        ui.visible("关联文件")
        ui.act("press", caption("report.md，验收时一致"))
        ui.visible("验收时一致", "核对磁盘")
        ui.act("press", "核对磁盘")
        ui.visible("本次核对一致")
        lab.report.write_text("External change\n")
        ui.act("press", "核对磁盘")
        ui.visible("磁盘文件已有变动", "验收时一致")
        assert ui.drafts() == ["保留新任务"]
        assert lab.report.read_text() == "External change\n"
        lab.report.write_text(REPORT)
    print("ok: native response table, review, proof, file recheck and independent draft", flush=True)


def check(fixture, clients=None):
    with ReviewLab(fixture) as lab:
        before = lab.agent("show", "sample")
        assert before["view"]["verified"]
        index = lab.agent("reviews", "sample", "--run", "turn", "--branch", "main")
        assert index["seq"] == before["seq"] and len(index["reviews"]) == 1
        item = index["reviews"][0]
        assert item["phase"] == "passed" and item["decision"] == "pass" and not item["proofs"]
        key = str(item["seq"])
        record = lab.agent("review", "sample", key)
        row = record["reviews"][0]
        proof = row["proofs"][0]
        assert row["checks"][0]["sources"] == [proof["id"]]
        assert proof["seq"] in [m["seq"] for m in before["messages"] if m["role"] == "tool"]
        assert REPORT.strip() in proof["excerpt"]
        file = row["files"][proof["files"][0]]
        assert file["status"] == "current" and file["version"] == file["observed"]
        usage = lab.agent("usage", "all")["usage"]
        assert usage["input"] == 385 and usage["output"] == 73 and usage["settled"] == 3

        def verify(expected):
            r = lab.agent("verify_review", "sample", key, "0")
            assert r["seq"] == int(key) and r["verification"] == expected
            assert not (r["changes"] or r["content"] or r["messages"] or r["reviews"])
            assert "External change" not in repr(r)

        verify("current")
        lab.report.write_text("External change\n")
        verify("changed")
        lab.report.unlink()
        verify("missing")
        lab.report.symlink_to(lab.secret)
        verify("denied")
        lab.report.unlink()
        lab.report.write_text(REPORT)
        verify("current")
        assert lab.agent("verify_review", "sample", key, "1", ok=False)["status"] == "missing"
        invalid = dict(op="verify_review", session="sample", at=int(key), text="other.md")
        assert lab.agent("request", json.dumps(invalid), ok=False)["status"] != "ok"
        assert lab.agent("show", "sample") == before and lab.agent("review", "sample", key) == record
        print("ok: current, changed, missing, denied and restored content, immutable review record", flush=True)

        lab.stop()
        archive = lab.root / "backup"
        copy = lab.root / "copy"
        for args in [("doctor",), ("backup", archive), ("verify", archive), ("restore", archive, copy)]:
            p = subprocess.run([lab.source / "maintenance", *args], cwd=lab.root, env=lab.env,
                               capture_output=True, check=True, timeout=20)
            assert json.loads(p.stdout)["status"] == "ok"
        lab.home = copy
        lab.env["AMAZME_NATIVE_HOME"] = str(copy)
        lab.start()
        assert lab.agent("review", "sample", key) == record
        if clients:
            window(lab, clients)
            assert lab.agent("review", "sample", key) == record
        assert lab.agent("show", "sample") == before
        print("ok: restored instance retained the same session, evidence and verdict")


if __name__ == "__main__":
    if len(sys.argv) != 1 and not (len(sys.argv) == 3 and sys.argv[1] == "--window"):
        raise SystemExit("usage: review_test.py [--window CLIENT_DIRECTORY]")
    with tempfile.TemporaryDirectory(prefix="am-review-", dir="/tmp") as tmp:
        dest = Path(tmp).resolve() / "fixture"
        build(dest, ("review",))
        check(dest, Path(sys.argv[2]).resolve(strict=True) if len(sys.argv) > 1 else None)
