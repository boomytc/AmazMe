#!/usr/bin/python3
"""Billable macOS check for a real question resumed in a different client."""
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

from desktop_test import Workbench
from live_test import RealSession
from service_test import until


def exercise(lab):
    sid = "choice"
    lab.open()
    lab.request("create", str(lab.project), "--session", sid)
    lab.request("send", sid, "请单独调用 ask_user 工具询问我给这个空项目起什么名字。不要运行其他工具。"
                "收到回答后，只原样回复我给出的项目名称。", "--id", "name", "--budget", "7400", "--rounds", "2")
    paused = lab.phase(sid, "question")
    v = paused["view"]
    assert v["question"]["text"] and not v["pending"] and not v["reserved"]
    console = subprocess.run([lab.bin / "console", "--session", sid], cwd=lab.project,
                             env=lab.env, input="/status\n", capture_output=True, text=True, timeout=9)
    assert console.returncode == 4 and "/answer" in console.stdout
    lab.close()
    lab.open()
    assert paused == lab.request("show", sid)
    assert lab.raw("agent", "answer", sid, "stale", v["question"]["call"], "old")["status"] == "conflict"
    ui = Workbench(lab)
    name = "Blue" + secrets.token_hex(3)
    with ui.open("--session", sid):
        ui.visible("回答问题")
        ui.act("press", "回答问题")
        ui.visible("发送回答")
        ui.evidence("question")
        ui.act("type", name)
        until(lambda: ui.note() == name and ui.drafts() == [name], "local answer draft")
        assert lab.request("show", sid) == paused

    with ui.open("--session", sid):
        ui.visible("发送回答")
        assert ui.drafts() == [name]
        ui.act("press", "发送回答")
        until(lambda: lab.request("show", sid)["view"]["phase"] != "question", "accepted answer")
        final = lab.phase(sid, "done")
        assert name in final["messages"][-1]["text"]
        assert [m["role"] for m in final["messages"]] == ["user", "assistant", "tool", "user", "assistant"]
        assert final["view"]["turn"] == 2 and final["view"]["usage_known"]
        assert not any(lab.project.iterdir())
        ui.visible("会话管理", "发送")
        assert not ui.drafts()
    print("ok • one question, console pause, service restart, surviving desktop draft and targeted answer")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] != "--live":
        sys.exit("Explicit --live required. Uses billable tokens and foreground permissions.")
    with tempfile.TemporaryDirectory(prefix="amazme-question-", dir="/tmp") as name:
        instance = RealSession(sys.argv[1], Path(name).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
