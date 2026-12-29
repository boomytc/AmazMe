#!/usr/bin/python3
"""Paid, isolated acceptance of parallel delegation and deterministic result order."""
from pathlib import Path
import secrets
import sys
import tempfile
import time

from live_test import RealSession


def exercise(lab):
    lab.open()
    sid = "team"
    values = [secrets.token_hex(4), secrets.token_hex(4)]
    for index, value in enumerate(values):
        (lab.project / f"{index}.txt").write_text(value + "\n")
    lab.request("create", str(lab.project), "--session", sid)
    task = ("这是一个验证并行委派的任务。请在第一轮同一条响应内同时发出两个 delegate 工具调用，"
            "第一名子助手只用 read 读取 0.txt 并回复原文，第二名子助手只用 read 读取 1.txt 并回复原文。"
            "不要自行读取。每名子助手 budget 5500、rounds 3。"
            "收到且仅收到两个结果后直接按文件名顺序输出两串文本，一行一个。")
    lab.request("send", sid, task, "--budget", "19000", "--rounds", "4")
    joined = None
    deadline = time.monotonic() + 95
    while time.monotonic() < deadline:
        reply = lab.request("show", sid)
        v = reply["view"]
        if v["phase"] == "waiting" and len(v["children"]) == 2 and joined is None:
            joined = v["children"]
            print("ok • two concurrent tasks issued, waiting for their receipts", flush=True)
        if v["phase"] not in {"queued", "generating", "executing", "waiting"}:
            print("team phase", v["phase"], "tokens", v["used"], "tasks", len(v["children"]), flush=True)
            assert v["phase"] == "done" and v["usage_known"] and v["reserved"] == 0
            assert joined == v["children"]
            answer = reply["messages"][-1]["text"]
            assert answer.index(values[0]) < answer.index(values[1])
            assert [call["name"] for m in reply["messages"] for call in m["calls"]] == ["delegate", "delegate"]
            for child, expected in zip(joined, values):
                report = lab.request("show", child)
                member = report["view"]
                assert member["readonly"] and member["parent"] == sid and member["phase"] == "done"
                assert any(expected in m["text"] for m in report["messages"] if m["role"] == "tool")
                assert [call["name"] for m in report["messages"] for call in m["calls"]] == ["read"]
            print("ok • two read-only histories, verified inputs and ordered parent answer")
            return
        time.sleep(0.12)
    raise AssertionError("Team did not finish before the acceptance deadline")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] != "--live":
        sys.exit("Explicit --live required. Uses billable tokens.")
    with tempfile.TemporaryDirectory(prefix="amazme-team-", dir="/tmp") as folder:
        instance = RealSession(sys.argv[1], Path(folder).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
