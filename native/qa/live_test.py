#!/usr/bin/python3
"""Explicit, billable DeepSeek acceptance using only a throwaway project."""
import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time

from service_test import until, terminate


class RealSession:
    def __init__(self, bindir, folder):
        self.bin = Path(bindir).resolve(strict=True)
        self.root = folder
        self.home = folder / "private"
        self.project = folder / "sample"
        self.home.mkdir(mode=0o700)
        self.project.mkdir(mode=0o700)
        self.env = {"AMAZME_NATIVE_HOME": str(self.home), "PATH": "/usr/bin:/bin"}
        self.proc = None

    def raw(self, *args):
        p = subprocess.run([self.bin / "ctl", *args], env=self.env, check=False,
                           stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, timeout=12)
        return json.loads(p.stdout)

    def request(self, *args):
        r = self.raw("agent", *args)
        assert r["status"] == "ok", (args[0], r["status"], r["message"])
        return r

    def open(self):
        self.proc = subprocess.Popen([self.bin / "service", self.bin / "scan"], env=self.env,
                                     cwd=self.home, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        until(lambda: (self.home / "endpoint.json").exists() and self.raw("status")["status"] == "ok",
              "service start")
        assert self.request("status")["configured"], "Use ./start.sh auth before the live test"

    def close(self):
        if self.proc and self.proc.poll() is None:
            try:
                self.raw("shutdown")
                assert self.proc.wait(timeout=8) == 0
            finally:
                terminate(self.proc)

    def phase(self, sid, expected, seconds=140):
        start = time.monotonic()
        known = None
        while time.monotonic() - start < seconds:
            response = self.request("show", sid)
            view = response["view"]
            key = view["phase"], view["turn"]
            if key != known:
                print("  %s, turn %d, committed tokens %d" % (*key, view["used"]), flush=True)
                known = key
            assert view["model"] == "deepseek-flash"
            assert not any(m["reasoning"] for m in response["messages"])
            if view["phase"] in {"approval", "question", "failed", "done", "interrupted", "unknown", "stopped", "limited"}:
                assert view["phase"] == expected, (view["phase"], view["detail"])
                return response
            time.sleep(0.12)
        raise AssertionError("No terminal response or approval within budget")


def accept(lab):
    code = secrets.token_hex(6)
    target = lab.project / "result.txt"
    (lab.project / "source.txt").write_text(code + "\n")
    sid = "acceptance"
    lab.open()
    lab.request("create", str(lab.project), "--session", sid, "--id", "open", "--title", "真实文件任务")
    task = ("只在当前项目工作。先调用 read 读取 source.txt。然后调用 write 新建 result.txt，"
            "唯一内容是 source.txt 中的十六进制字符串，保持小写。不要使用 bash。"
            "写入成功后使用 read 核对 result.txt，最终只回复那串十六进制字符。若被拒绝就停止。")
    command = ("send", sid, task, "--id", "filecheck", "--budget", "24000", "--rounds", "5")
    ack = lab.request(*command)
    assert ack == lab.request(*command)
    progress = lab.phase(sid, "approval")
    v = progress["view"]
    proposal = v["pending"]
    args = json.loads(proposal["arguments"])
    assert proposal["name"] == "write" and args["path"] in ("result.txt", "./result.txt")
    assert args["content"].strip() == code and code in proposal["preview"]
    assert not target.exists()
    assert any(m["role"] == "tool" and code in m["text"] for m in progress["messages"])
    lab.close()
    lab.open()
    recovered = lab.request("show", sid)
    assert recovered["view"]["pending"] == proposal and not target.exists()
    base = ("approve", sid, v["run"], proposal["id"], "--seal")
    assert lab.raw("agent", *base, "stale", "--id", "old")["status"] != "ok"
    assert not target.exists()
    grant = (*base, proposal["seal"], "--id", "approve")
    assert lab.request(*grant) == lab.request(*grant)
    final = lab.phase(sid, "done")
    assert target.read_text().strip() == code and code in final["messages"][-1]["text"]
    calls = [c["name"] for m in final["messages"] for c in m["calls"]]
    assert calls.count("write") == 1 and calls[-1] == "read", calls
    v = final["view"]
    assert v["usage_known"] and v["input"] > 0 and v["output"] > 0 and v["reserved"] == 0
    assert v["used"] == v["input"] + v["output"]
    assert lab.request("fork", sid, "review")["status"] == "ok"
    assert lab.request("show", sid, "--branch", "review")["messages"] == final["messages"]
    print("ok • real model, read, approval restart, one write, readback, usage and fork", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] != "--live":
        sys.exit("Explicit --live required. Uses billable model tokens in an isolated project.")
    with tempfile.TemporaryDirectory(prefix="amazme-live-", dir="/tmp") as path:
        instance = RealSession(sys.argv[1], Path(path).resolve())
        try:
            accept(instance)
        finally:
            instance.close()
