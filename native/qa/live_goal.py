#!/usr/bin/python3
"""Opt-in paid goal check. Approve only the exact isolated edit and test."""
import json
from pathlib import Path
import sys
import tempfile
import time

from live_test import RealSession


BEFORE = '#!/bin/bash\nprintf "%s\\n" "$(( $1 - $2 ))"\n'
AFTER = BEFORE.replace(" - ", " + ")
TEST = 'set -eu\ntest "$(bash sum.sh 7 5)" = 12\ntest "$(bash sum.sh 0 9)" = 9\necho "2 checks passed"\n'


def exercise(lab):
    target = lab.project / "sum.sh"
    target.write_text(BEFORE)
    (lab.project / "test.sh").write_text(TEST)
    sid = "arithmetic"
    lab.open()
    lab.request("create", str(lab.project), "--session", sid, "--title", "修复计算并独立核验")
    lab.request("goal", sid, "修复 sum.sh 的减号，使它输出两个整数的和。只改 sum.sh，运行 bash test.sh 验证两个算例。")
    template = lab.project / ".amazme/prompts/repair.md"
    template.parent.mkdir(parents=True)
    template.write_text("请先读取 $1 和 test.sh。只用 edit 把 $1 的减号换成加号。"
                        "随后用 bash 工具执行完全相同的命令 bash test.sh。"
                        "通过后用 finish_goal 提交简要结论，以 edit 和 bash 的工具结果作为证据。不要做其他改动。")
    task = "/prompt:repair sum.sh"
    expected = lab.request("expand", sid, task)["message"]
    assert expected == template.read_text().replace("$1", "sum.sh")
    command = ("send", sid, task, "--id", "fix1", "--budget", "28000", "--rounds", "8")
    receipt = lab.request(*command)
    template.unlink()
    assert lab.request(*command) == receipt
    assert lab.request("show", sid)["messages"][0]["text"] == expected
    start = time.monotonic()
    seen = set()
    prior = None
    while time.monotonic() - start < 200:
        result = lab.request("show", sid)
        v = result["view"]
        state = v["phase"], v["turn"]
        if state != prior:
            print(f"  {state[0]}, turn {state[1]}, tokens {v['used']}, children {len(v['children'])}", flush=True)
            prior = state
        if v["phase"] == "done":
            assert v["verified"] and v["children"] and v["usage_known"]
            assert target.read_text() == AFTER and (lab.project / "test.sh").read_text() == TEST
            assert {"bash", "edit"} == seen
            assert any("2 checks passed" in m["text"] for m in result["messages"] if m["role"] == "tool")
            reviewers = [lab.request("show", child)["view"] for child in v["children"]]
            assert any(child["review"] and child["readonly"] and child["phase"] == "done" for child in reviewers)
            print("ok • edit, isolated Bash tests, independent review and verified completion", flush=True)
            return
        if v["phase"] in {"stopped", "unknown", "interrupted", "failed", "limited"}:
            raise AssertionError((v["phase"], v["detail"]))
        if v["phase"] == "approval":
            call = v["pending"]
            name = call["name"]
            args = json.loads(call["arguments"])
            assert name not in seen
            if name == "edit":
                assert target.read_text() == BEFORE and args["path"] in {"sum.sh", "./sum.sh"}
                assert args["old_text"] and BEFORE.count(args["old_text"]) == 1
                assert BEFORE.replace(args["old_text"], args["new_text"]) == AFTER
            else:
                assert name == "bash" and args["command"] == "bash test.sh"
                assert target.read_text() == AFTER and (lab.project / "test.sh").read_text() == TEST
            seen.add(name)
            lab.request("approve", sid, v["run"], call["id"], "--seal", call["seal"])
        time.sleep(0.15)
    raise AssertionError("Timed out waiting for the reviewer")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] != "--live":
        sys.exit("Explicit --live required. This test uses billable tokens.")
    with tempfile.TemporaryDirectory(prefix="amazme-goal-", dir="/tmp") as name:
        instance = RealSession(sys.argv[1], Path(name).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
