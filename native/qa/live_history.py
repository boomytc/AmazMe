#!/usr/bin/python3
"""Paid end-to-end scenario: committed edit, restart, guarded undo and redo."""
from pathlib import Path
import hashlib
import json
import subprocess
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
    head = str(redo["id"])
    assert lab.request("artifacts", sid)["changes"] == [redo]
    assert lab.request("artifacts", sid, "--change", head)["changes"] == [redo, undo, edit]
    assert lab.request("artifact", sid, str(undo["id"]))["content"] == before
    assert lab.request("verify_artifact", sid, head)["verification"] == "current"
    path.write_text("# user edit\n" + after)
    lab.request("undo", sid, str(redo["id"]), "--id", "changed")
    lab.phase(sid, "failed")
    assert path.read_text() == "# user edit\n" + after
    assert lab.request("verify_artifact", sid, head)["verification"] == "changed"
    assert lab.request("artifact", sid, head)["content"] == after
    console = subprocess.run([lab.bin / "console", "--session", sid], input=f"/versions {head}\n/verify {head}\n",
                             env=lab.env, cwd=lab.project, text=True, capture_output=True, timeout=10)
    assert "磁盘已改动" in console.stdout and edit["version"] in console.stdout
    assert lab.raw("agent", "unregister", sid, str(edit["id"]))["status"] == "conflict"
    if "--window" in sys.argv:
        from desktop_test import Workbench
        from service_test import until
        ui = Workbench(lab)
        with ui.open("--session", sid):
            ui.visible("工作区")
            ui.act("press", "工作区")
            ui.visible("成果")
            ui.act("press", "成果")
            label = f"查看成果  counter.py  #{head}"
            ui.visible(label)
            ui.act("press", label)
            ui.visible("核对磁盘", "解除登记")
            ui.act("press", "核对磁盘")
            until(lambda: any(t.startswith("磁盘已改动") for t in ui.labels()), "version mismatch")
            ui.evidence("artifact")
            ui.act("press", "解除登记")
            ui.visible("确认解除")
            assert lab.request("artifacts", sid)["changes"] == [redo]
            ui.act("press", "确认解除")
            until(lambda: not lab.request("artifacts", sid)["changes"], "registration removed")
    else:
        lab.request("unregister", sid, head)
    lab.close()
    lab.open()
    assert not lab.request("artifacts", sid)["changes"]
    assert len(lab.request("changes", sid)["changes"]) == 3 and path.read_text() == "# user edit\n" + after
    print("ok • edit, undo, redo, registered snapshots, external edit retained after unregister", flush=True)


if __name__ == "__main__":
    if sys.argv[2:] not in (["--live"], ["--live", "--window"]):
        sys.exit("Explicit --live required. Uses billable tokens.")
    with tempfile.TemporaryDirectory(prefix="amazme-history-", dir="/tmp") as folder:
        instance = RealSession(sys.argv[1], Path(folder).resolve())
        try:
            exercise(instance)
        finally:
            instance.close()
