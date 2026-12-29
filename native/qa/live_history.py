#!/usr/bin/python3
"""Paid end-to-end scenario: committed edit, restart, guarded undo and redo."""
from pathlib import Path
import hashlib
import json
import sys
import tempfile

from live_test import RealSession


def exercise(lab):
    path = lab.project / "counter.py"
    before = "def increment(n):\n    return n - 1\n"
    after = before.replace("n - 1", "n + 1")
    path.write_text(before)
    lab.open()
    sid = "history"
    lab.request("create", str(lab.project), "--session", sid)
    lab.request("send", sid,
                "请只调用一次 edit，把 counter.py 的 n - 1 替换成 n + 1。只改这一处，不运行命令，随后回复完成。",
                "--id", "first", "--budget", "12500", "--rounds", "4")

    def approve(tool, original, intended):
        v = lab.phase(sid, "approval")["view"]
        proposal = v["pending"]
        assert proposal["name"] == tool and path.read_text() == original
        args = json.loads(proposal["arguments"])
        assert args["path"] == path.name
        assert hashlib.sha256(intended.encode()).hexdigest() in proposal["preview"]
        assert hashlib.sha256(original.encode()).hexdigest() in proposal["preview"]
        if tool == "edit":
            assert args["old_text"] and original.replace(args["old_text"], args["new_text"]) == intended
        # A fresh process must not infer approval from a prepared snapshot.
        lab.close()
        lab.open()
        assert lab.request("show", sid)["view"]["pending"] == proposal
        assert path.read_text() == original
        grant = ("approve", sid, v["run"], proposal["id"], "--seal", proposal["seal"], "--id", "ok-" + v["run"])
        assert lab.request(*grant) == lab.request(*grant)
        final = lab.phase(sid, "done")
        assert path.read_text() == intended
        current = lab.request("changes", sid)["changes"][0]
        assert current["version"] == hashlib.sha256(intended.encode()).hexdigest()
        assert current["previous"] == hashlib.sha256(original.encode()).hexdigest()
        assert current["path"] == path.name and not current["created"]
        preview = lab.request("preview", sid, str(current["id"]))["patch"]
        assert "return n + 1" in preview and "return n - 1" in preview
        assert "snapshot" not in json.dumps(final["messages"])
        return current, final["view"]

    edit, original = approve("edit", before, after)
    assert original["usage_known"]
    lab.request("undo", sid, str(edit["id"]), "--id", "undo")
    undo, restored = approve("undo", after, before)
    assert undo["reverses"] == edit["id"] and restored["turn"] == 0
    assert lab.raw("agent", "undo", sid, str(edit["id"]), "--id", "old")["status"] == "conflict"
    lab.request("undo", sid, str(undo["id"]), "--id", "redo")
    redo, outcome = approve("undo", before, after)
    assert redo["reverses"] == undo["id"] and outcome["turn"] == 0
    assert original["input"] + original["output"] == outcome["input"] + outcome["output"]
    assert len(lab.request("changes", sid)["changes"]) == 3
    path.write_text("# user edit\n" + after)
    lab.request("undo", sid, str(redo["id"]), "--id", "changed")
    lab.phase(sid, "failed")
    assert path.read_text() == "# user edit\n" + after
    print("ok • approved edit, persisted snapshots, undo, redo, external edit preserved", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[2] != "--live":
        sys.exit("Explicit --live required. Uses billable tokens.")
    with tempfile.TemporaryDirectory(prefix="amazme-history-", dir="/tmp") as folder:
        instance = RealSession(sys.argv[1], Path(folder).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
