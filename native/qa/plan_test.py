"""Observe step changes across tool boundaries and restart without a provider."""
from pathlib import Path
import shutil

from desktop_test import Workbench
from pause_test import PauseLab
from service_test import until


class PlanLab(PauseLab):
    fixture = "plan"


def window(dest, clients):
    with PlanLab(dest) as lab:
        lab.wait("first")
        shutil.copy2(Path(clients) / "desktop", lab.bin / "desktop")
        ui = Workbench(lab)

        def steps(view):
            active = "等待确认" if view["phase"] == "approval" else "进行中"
            status = {"completed": "已完成", "in_progress": active, "pending": "待处理"}
            expected = [(step["title"], "助手报告 · " + status[step["status"]]) for step in view["steps"]]

            def present():
                # macOS exposes the step name and its changing state separately.
                rows = ui.info()["ax"]
                current = [(r.get("description"), r.get("value")) for r in rows
                           if r["role"] == "AXStaticText" and r.get("value", "").startswith("助手报告 · ")]
                headers = [r.get("value", "") for r in rows
                           if r["role"] == "AXButton" and r.get("title") == "任务进度"]
                done = sum(step["status"] == "completed" for step in view["steps"])
                return (current == expected and len(headers) == 1 and
                        headers[0].startswith(f"{done}/{len(expected)} · 本轮活跃时间 ") and "h " not in headers[0])

            until(present, "a single current checklist " + repr(expected))
            assert "更新步骤" not in ui.labels()

        first = lab.view()
        assert first["steps_run"] == "r" and first["phase"] == "executing"
        assert [row["status"] for row in first["steps"]] == ["completed", "in_progress", "pending", "pending"]
        with ui.open("--session", "s", "--width", "824", "--height", "600", "--dark"):
            steps(first)
            assert not any("proposal.txt" in name for name in ui.labels())
            ui.evidence("steps-active")
            lab.release("first")
            lab.wait("second")
            next_view = lab.view()
            assert next_view["evidence"] == ["first"]
            assert [row["status"] for row in next_view["steps"]] == ["completed", "completed", "in_progress", "pending"]
            assert all("检查文件内容" not in step["title"] for step in next_view["steps"])
            steps(next_view)
        lab.release("second")
        pending = lab.agent("watch", "s")["view"]
        assert pending["phase"] == "approval" and pending["evidence"] == ["first", "second"]
        lab.crash()
        lab.start()
        with ui.open("--session", "s", "--width", "600", "--height", "560"):
            ui.visible("查看请求")
            steps(pending)
            assert lab.view() == pending and not (lab.folder / "proposal.txt").exists()
            ui.act("press", "停止")
            until(lambda: lab.view()["phase"] == "stopped", "unapproved task stopped")
        with ui.open("--session", "p"):
            ui.visible("查看任务 汇总核对结果", "两项任务均已核对")
            assert "输入文件 first.txt" not in ui.labels()
            ui.act("press", "查看任务 汇总核对结果")
            ui.visible("收起", "依据上一步汇总", "打开子会话")
            ui.act("press", "打开子会话")
            ui.visible("返回父会话", "两项任务均已核对")
            ui.act("press", "返回父会话")
            ui.visible("查看任务 列出输入文件")
        assert not (lab.folder / "proposal.txt").exists()
        print("ok • one live checklist, gated reads, closed window, restored approval and graph detail")
