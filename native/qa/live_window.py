#!/usr/bin/python3
"""Billable, foreground acceptance of the native assistant and a denied write."""
from pathlib import Path
import sys
import tempfile

from desktop_test import Workbench
from live_test import RealSession
from service_test import until


def exercise(lab):
    lab.open()
    ui = Workbench(lab)
    prompt = "调用写入工具在项目内新建名为确认的文件，内容为已核对。如果被拒绝就立即结束。"
    with ui.open("--folder", lab.project):
        ui.act("type", prompt)
        until(lambda: ui.note() == prompt, "exact task text before sending")
        ui.act("cmd-return")
        sid = until(lambda: lab.request("list")["sessions"], "created chat")[0]["id"]
        until(lambda: not ui.note(), "requested draft released")
        ui.act("type", "下一条")
        until(lambda: ui.drafts() == ["下一条"], "new draft saved separately")
        print("ok • native composer submitted to the service and preserved the following draft", flush=True)

    reply = lab.phase(sid, "approval")
    assert reply["view"]["pending"]["name"] == "write"
    assert reply["messages"][0]["text"] == prompt
    assert not list(lab.project.iterdir())
    with ui.open():
        ui.visible("查看请求")
        ui.act("press", "查看请求")
        ui.visible("允许一次", "拒绝")
        ui.evidence("approval")
        before = reply["seq"]
        ui.act("return")
        assert lab.request("show", sid)["seq"] == before
        ui.act("press", "拒绝")
        until(lambda: lab.request("show", sid)["seq"] > before, "service committed the UI decision")
        final = lab.phase(sid, "done")
        assert final["view"]["usage_known"]
        assert not list(lab.project.iterdir())
        ui.visible("会话管理", "发送")
        assert ui.drafts() == ["下一条"]
        ui.evidence("denied")
    print("ok • native reconnect, no approval on Return, explicit denial, project unchanged", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] != "--live":
        sys.exit("Explicit --live required. Uses billable tokens and foreground permissions.")
    with tempfile.TemporaryDirectory(prefix="amazme-front-", dir="/tmp") as name:
        instance = RealSession(sys.argv[1], Path(name).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
