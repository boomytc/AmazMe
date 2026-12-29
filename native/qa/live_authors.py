#!/usr/bin/python3
"""Billable acceptance with two independent authors and a conflicting integration."""
from pathlib import Path
import json
import subprocess
import sys
import tempfile

from live_test import RealSession


def exercise(lab):
    sid = "source"
    path = "value.txt"
    base = "base\n"
    target = lab.project / path
    target.write_text(base)
    env = dict(lab.env, HOME=str(lab.root), GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_TERMINAL_PROMPT="0", GIT_ATTR_NOSYSTEM="1")

    def git(*args):
        return subprocess.check_output(["/usr/bin/git", *args], env=env, cwd=lab.project, text=True,
                                       timeout=12, stderr=subprocess.PIPE).strip()

    def accept(session, v):
        p = v["pending"]
        return lab.request("approve", session, v["run"], p["id"], "--seal", p["seal"])

    git("init", "-q", "-b", "main")
    git("add", "--", path)
    git("-c", "user.name=Fixture", "-c", "user.email=test@example.invalid", "commit", "-qm", "base")
    head = git("rev-parse", "--verify", "HEAD")
    lab.open()
    lab.request("create", str(lab.project), "--session", sid)
    items = {}
    for tag in ("alpha", "beta"):
        lab.request("isolate", sid, "--title", tag)
        ready = lab.phase(sid, "approval")["view"]
        call = ready["pending"]
        author = json.loads(call["arguments"])["author"]
        destination = lab.root / author
        assert call["name"] == "isolate" and author.startswith("am-author-") and destination.parent == lab.root
        assert not destination.exists() and str(destination) in call["preview"] and head in call["preview"]
        accept(sid, ready)
        assert lab.phase(sid, "done")["view"]["authors"][-1] == author
        created = lab.request("show", author)["view"]
        assert created["origin"] == sid and created["base"] == head and Path(created["folder"]) == destination
        assert (destination / path).read_text() == base
        items[tag] = author

    # Submit both before approving either. No third model evaluates the result.
    for tag, author in items.items():
        lab.request("send", author, f"当前目录的 {path} 只有一行 base。请立即调用一次 edit 工具，"
                    f"把 base 替换为 {tag}，保留末尾换行。不要调用任何其他工具。收到结果后只回复完成。",
                    "--budget", "4000", "--rounds", "2")
    approved = {}
    for tag, author in items.items():
        v = lab.phase(author, "approval")["view"]
        call = v["pending"]
        args = json.loads(call["arguments"])
        assert call["name"] == "edit" and args["path"] in (path, "./" + path)
        assert args["old_text"] and base.replace(args["old_text"], args["new_text"]) == tag + "\n"
        assert (lab.root / author / path).read_text() == base
        approved[author] = v
    assert target.read_text() == base
    for author, v in approved.items():
        accept(author, v)
    billed = 0
    for tag, author in items.items():
        v = lab.phase(author, "done")["view"]
        assert v["turn"] == 2 and v["usage_known"]
        billed += v["used"]
        assert (lab.root / author / path).read_text() == tag + "\n"
    assert target.read_text() == base and not git("status", "--porcelain")
    print(f"ok • two real author sessions, combined tokens {billed}, original unchanged", flush=True)

    lab.request("integrate", sid, items["alpha"], path)
    v = lab.phase(sid, "approval")["view"]
    assert v["pending"]["name"] == "integrate" and head in v["pending"]["preview"]
    assert "alpha" in v["pending"]["preview"] and target.read_text() == base
    accept(sid, v)
    lab.phase(sid, "done")
    assert target.read_text() == "alpha\n"
    lab.request("integrate", sid, items["beta"], path)
    lab.phase(sid, "failed")
    assert target.read_text() == "alpha\n" and git("rev-parse", "HEAD") == head
    assert git("diff", "--cached") == ""
    assert lab.request("artifacts", sid)["changes"][0]["tool"] == "integrate"
    print("ok • approved integration, conflict refused, repository history and index intact", flush=True)


if __name__ == "__main__":
    if sys.argv[2:] != ["--live"]:
        sys.exit("Explicit --live required. This test uses billable tokens.")
    with tempfile.TemporaryDirectory(prefix="amazme-authors-", dir="/tmp") as name:
        instance = RealSession(sys.argv[1], Path(name).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
