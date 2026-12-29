#!/usr/bin/python3
"""Opt-in, billable check of parallel work, dependency reports and client recovery."""
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

from live_test import RealSession


def exercise(lab):
    lab.open()
    sid = "plan"
    lab.request("create", str(lab.project), "--session", sid)
    a, b = secrets.token_hex(4), secrets.token_hex(4)
    (lab.project / "first.txt").write_text(a)
    (lab.project / "second.txt").write_text(b)
    declaration = (
        "a | 第一份 | | 只用 read 读取 first.txt 然后仅原样回复文件里的十六进制字符串。\n"
        "b | 第二份 | | 只用 read 读取 second.txt 然后仅原样回复文件里的十六进制字符串。\n"
        "join | 汇总 | a,b | 仅按 a、b 的顺序原样输出两份报告里的十六进制字符串，用空格隔开。"
    )
    args = ("plan", sid, declaration, "--parallel", "2", "--budget", "16500", "--rounds", "3", "--id", "reports")
    ack = lab.request(*args)
    assert lab.request(*args) == ack
    nodes = ack["graph"]["nodes"]
    assert nodes[0]["session"] and nodes[1]["session"] and not nodes[2]["session"]
    assert nodes[2]["depends"] == ["a", "b"] and nodes[2]["phase"] == "pending"
    final = lab.phase(sid, "done")
    v = final["view"]
    assert v["used"] > 0 and v["usage_known"] and v["turn"] == 0 and v["reserved"] == 0
    g = lab.request("graph", sid)["graph"]
    assert g["phase"] == "done" and g["used"] == v["used"] and g["reserved"] == 0
    assert len(g["nodes"]) == 3 and all(n["phase"] == "done" for n in g["nodes"])
    sessions = [lab.request("show", n["session"]) for n in g["nodes"]]
    assert all(x["view"]["readonly"] and x["view"]["parent"] == sid for x in sessions)
    assert sum(x["view"]["used"] for x in sessions) == v["used"]
    assert a in sessions[0]["messages"][-1]["text"] and b in sessions[1]["messages"][-1]["text"]
    downstream = sessions[2]["messages"][0]["text"]
    assert a in downstream and b in downstream and a not in declaration and b not in declaration
    reports = [m for m in final["messages"] if m["role"] == "tool"]
    assert [m["call_id"] for m in reports] == ["task-a", "task-b", "task-join"]
    assert reports[2]["text"].index(a) < reports[2]["text"].index(b)
    lab.close()
    lab.open()
    assert lab.request(*args) == ack and lab.request("graph", sid, "reports")["graph"] == g
    console = subprocess.run([lab.bin / "console", "--session", sid], cwd=lab.project,
                             env=lab.env, input="/graph\n", capture_output=True, text=True, timeout=10, check=True)
    assert "← a, b" in console.stdout and "汇总" in console.stdout
    if "--window" in sys.argv:
        from desktop_test import Workbench
        ui = Workbench(lab)
        with ui.open("--session", sid):
            ui.visible("任务图")
            ui.act("press", "任务图")
            ui.visible("a   ·   第一份", "b   ·   第二份", "join   ·   汇总")
            ui.evidence("plan")
    print("ok • two independent reads, dependent synthesis, three child ledgers, replay and console graph")


if __name__ == "__main__":
    if sys.argv[2:] not in (["--live"], ["--live", "--window"]):
        sys.exit("Explicit --live required. This test uses billable tokens.")
    with tempfile.TemporaryDirectory(prefix="amazme-plan-", dir="/tmp") as name:
        instance = RealSession(sys.argv[1], Path(name).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
