#!/usr/bin/python3
"""Exercise the same local resources in the native service, ctl and console."""
import json
from pathlib import Path
import subprocess
import sys

from service_test import Lab


def setup(lab):
    skill = lab.folder / ".amazme/skills/review"
    shared = lab.folder / ".agents/skills/review"
    prompts = lab.folder / ".amazme/prompts"
    local = lab.home / "prompts"
    for path in (skill, shared, prompts, local):
        path.mkdir(parents=True)
    (skill / "SKILL.md").write_text("---\ndescription: 逐行检查\n---\n检查每个文件")
    (shared / "SKILL.md").write_text("shadowed")
    (prompts / "test.md").write_text("检查 $1 和 ${2:-输出}。参数 $@")
    (prompts / "escape.md").symlink_to(lab.secret)
    (prompts / "large.md").write_text("x" * 32769)
    (local / "解释.md").write_text("简短解释")
    (local / "test.md").write_text("shadowed")


def check(bindir):
    with Lab(bindir) as lab:
        setup(lab)
        sid = "resources"

        def ask(*args, success=True):
            proc = subprocess.run([lab.bin / "ctl", "agent", *args], cwd=lab.root,
                                  env=lab.env, capture_output=True, timeout=10)
            assert proc.returncode == (0 if success else 1), (args, proc.returncode)
            return json.loads(proc.stdout)

        ask("create", str(lab.folder), "--session", sid)
        before = ask("show", sid)
        items = ask("resources", sid)
        assert [(e["path"], e["status"]) for e in items["entries"]] == [
            ("/prompt:test", "项目"), ("/prompt:解释", "本机"), ("/skill:review", "项目")]
        assert not items["more"] and items["entries"][2]["text"] == "逐行检查"
        assert ask("expand", sid, "/skill:review 文档")["message"] == "检查每个文件\n\n文档"
        preview = ask("expand", sid, '/prompt:test "输入 样例"')
        assert preview["message"] == "检查 输入 样例 和 输出。参数 输入 样例"
        assert len(preview["run"]) == 64
        for bad in ("/skill:..", "/prompt:escape", "/prompt:large", "/prompt:../outside"):
            denied = ask("expand", sid, bad, success=False)
            assert denied["status"] == "invalid" and "outside the granted folder" not in denied["message"]
        assert ask("send", sid, "/skill:missing", "--id", "absent", success=False)["status"] == "invalid"
        assert ask("show", sid) == before

        proc = subprocess.run([lab.source / "console", "--session", sid], env=lab.env, cwd=lab.root,
                              input="/skills\n/expand /prompt:解释 字段\n/timeline\n/quit\n",
                              capture_output=True, text=True, check=True, timeout=10)
        output = proc.stdout + proc.stderr
        assert all(text in output for text in ("逐行检查", "简短解释", "字段", "create")), output[-900:]
        assert "shadowed" not in output
        assert ask("show", sid) == before
        lab.folder.rename(lab.root / "old")
        lab.folder.mkdir()
        assert ask("resources", sid, success=False)["status"] != "ok"
        assert ask("expand", sid, "/prompt:解释", success=False)["status"] != "ok"
        refused = ask("send", sid, "/skill:review 文件", "--id", "stale", success=False)
        assert refused["status"] == "error" and "移动" in refused["message"]
        assert lab.ask("status")["status"] == "ok"
        assert ask("show", sid) == before
        print("ok • service, console and ctl resolve one project catalog without dispatching model work")


if __name__ == "__main__":
    check(Path(sys.argv[1]))
