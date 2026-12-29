#!/usr/bin/python3
"""Real service recovery, handoff and event pagination without model calls."""
import json
from pathlib import Path
import subprocess
import sys

from service_test import Lab


def check(bindir):
    with Lab(bindir) as lab:
        def ask(*args):
            process = subprocess.run([lab.bin / "ctl", "agent", *args], cwd=lab.root,
                                     env=lab.env, capture_output=True, check=True, timeout=9)
            return json.loads(process.stdout)

        sid = "project"
        ask("create", str(lab.folder), "--session", sid)
        for n in range(37):
            ask("rename", sid, f"Project {n}", "--id", f"step{n}")
        original = ask("show", sid)
        handoff = ("handoff", sid, "release", "继续核对程序。不要自动发布。", "--id", "h1")
        ack = ask(*handoff)
        page = ask("timeline", sid)
        assert page["more"] and len(page["timeline"]) == 32
        lab.crash()
        lab.start()
        assert ack == ask(*handoff)
        current = ask("show", sid)
        assert current["view"]["branch"] == "release"
        assert len(current["messages"]) == 1 and current["messages"][0]["text"] == handoff[3]
        assert not current["run"] and current["view"]["phase"] == "idle"
        assert ask("show", sid, "--branch", "main")["messages"] == original["messages"]
        rest = ask("timeline", sid, "--after", str(page["seq"]))
        timeline = page["timeline"] + rest["timeline"]
        assert len(timeline) == len({t["seq"] for t in timeline})
        assert all(a["seq"] < b["seq"] for a, b in zip(timeline, timeline[1:]))
        assert all(t["used"] == 0 and not t["work"] for t in timeline)
        assert timeline[-1]["kind"] == "handoff" and timeline[-1]["source"] == "main"
        assert handoff[3] not in json.dumps(timeline, ensure_ascii=False)
        assert not ask("timeline", sid, "--after", str(rest["seq"]))["timeline"]
        # The old client composed these while viewing main. An intervening
        # switch in another client must not silently redirect its commands.
        for args in [("compact", sid, "Only on main", "--branch", "main"),
                     ("fork", sid, "stale", "--from", "main"),
                     ("switch", sid, "main", "--from", "main"),
                     ("handoff", sid, "wrong", "Old request", "--from", "main")]:
            assert lab.agent(*args, ok=False)["status"] == "conflict"
        assert ask("show", sid) == current
        created = ask("fork", sid, "copy", "--from", "release", "--id", "copy-once")
        assert ask("fork", sid, "copy", "--from", "release", "--id", "copy-once") == created
        assert ask("show", sid)["messages"] == current["messages"]
        print("ok • timeline pagination, clean handoff, stale branch refusal and deduplicated restart")


if __name__ == "__main__":
    check(Path(sys.argv[1]))
