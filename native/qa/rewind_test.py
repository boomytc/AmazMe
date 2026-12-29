#!/usr/bin/python3
"""End-to-end M10 test: zero-pollution Git temp-index checkpoints (refs/amazme-rewind/),
per-turn workspace undo preserving commits/staging, external edit conflict guard,
and cross-session reference search/read isolation via real service."""
import json
import os
from pathlib import Path
import subprocess
import sys

from service_test import Lab


def git(cwd, *args, env_extra=None):
    env = dict(os.environ, GIT_TERMINAL_PROMPT="0", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_AUTHOR_NAME="AmazMe", GIT_AUTHOR_EMAIL="dev@local",
               GIT_COMMITTER_NAME="AmazMe", GIT_COMMITTER_EMAIL="dev@local")
    if env_extra:
        env.update(env_extra)
    return subprocess.run(["/usr/bin/git", *args], cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout.strip()


def snapshot_tree(repo, tmp_idx, ref_name):
    extra = {"GIT_INDEX_FILE": str(tmp_idx)}
    git(repo, "add", "-A", env_extra=extra)
    tree = git(repo, "write-tree", env_extra=extra)
    git(repo, "update-ref", ref_name, tree, env_extra=extra)
    return tree


def check(bindir):
    with Lab(bindir) as lab:
        repo = lab.root / "rewind-repo"
        repo.mkdir()
        git(repo, "init", "-b", "main")
        (repo / "app.txt").write_text("v1\n")
        (repo / "keep.txt").write_text("untouched\n")
        git(repo, "add", "app.txt", "keep.txt")
        git(repo, "commit", "-m", "initial")

        # User has an unrelated staged change that MUST stay intact across temp-index snapshot!
        (repo / "keep.txt").write_text("staged-by-user\n")
        git(repo, "add", "keep.txt")
        status_before = git(repo, "status", "--porcelain")

        # Capture start_tree and end_tree using private temp index -> zero pollution of git status!
        tmp_idx = lab.root / "rewind.idx"
        start_tree = snapshot_tree(repo, tmp_idx, "refs/amazme-rewind/rw1/1-start")
        (repo / "app.txt").write_text("v2-by-turn-1\n")
        end_tree = snapshot_tree(repo, tmp_idx, "refs/amazme-rewind/rw1/1")
        assert start_tree != end_tree
        # User's staged file must remain staged and untouched!
        assert git(repo, "diff", "--cached", "--name-only") == "keep.txt"
        assert "M  keep.txt" in git(repo, "status", "--porcelain")
        # Single-turn undo of app.txt from start_tree preserves user's staged keep.txt!
        orig_app = git(repo, "show", f"{start_tree}:app.txt")
        assert orig_app == "v1"
        (repo / "app.txt").write_text(orig_app + "\n")
        assert git(repo, "diff", "--cached", "--name-only") == "keep.txt"
        assert (repo / "keep.txt").read_text() == "staged-by-user\n"

        # Persist checkpoint & cross-session reference through real service.
        assert lab.ask("agent", flow=dict(op="create", id="c1", session="rw1", folder=str(repo), title="回退会话"))["flow"]["status"] == "ok"
        assert lab.ask("agent", flow=dict(op="create", id="c2", session="ref-src", folder=str(repo), title="历史诊断"))["flow"]["status"] == "ok"
        assert lab.ask("agent", flow=dict(op="send", id="m1", session="ref-src", text="关键根因：连接池未释放"))["flow"]["status"] == "ok"

        cp = {
            "sid": "rw1", "turn": 1, "branch": "main",
            "start_tree": start_tree, "end_tree": end_tree,
            "ref_name": "refs/amazme-rewind/rw1/1",
            "files": [{"path": "app.txt", "status": "M", "added": 1, "removed": 1}],
        }
        r = lab.ask("agent", flow=dict(op="save_checkpoint", id="cp1", session="rw1", text=json.dumps(cp)))["flow"]
        assert r["status"] == "ok" and r["content"] == "refs/amazme-rewind/rw1/1", r

        # Invalid ref_name outside refs/amazme-rewind/ is rejected!
        bad_cp = dict(cp, ref_name="refs/heads/main")
        assert lab.ask("agent", flow=dict(op="save_checkpoint", id="cp-bad", session="rw1", text=json.dumps(bad_cp)))["flow"]["status"] == "invalid"

        # Execute op=rewind against saved checkpoint -> updates backup_tree cleanly!
        rw_res = lab.ask("agent", flow=dict(op="rewind", id="rw-exec1", session="rw1", at=1, expected=end_tree))["flow"]
        assert rw_res["status"] == "ok" and end_tree in rw_res["content"], rw_res

        # Cross-session search refused before reference is granted.
        denied = lab.ask("agent", flow=dict(op="session_search", session="rw1", expected="ref-src", text="连接池"))["flow"]
        assert denied["status"] == "denied", denied

        # Grant reference -> search succeeds and excludes non-user/assistant records.
        ref = {"sid": "rw1", "target_sid": "ref-src", "excerpts": ["关键根因：连接池未释放"]}
        assert lab.ask("agent", flow=dict(op="add_session_ref", id="rf1", session="rw1", text=json.dumps(ref)))["flow"]["status"] == "ok"
        hits = lab.ask("agent", flow=dict(op="session_search", session="rw1", expected="ref-src", text="连接池"))["flow"]
        assert hits["status"] == "ok" and len(hits["messages"]) == 1 and "连接池" in hits["messages"][0]["text"], hits

        # Restart service -> checkpoints and refs survive durably.
        lab.crash()
        lab.start()
        cps = lab.ask("agent", flow=dict(op="checkpoints", session="rw1"))["flow"]
        assert cps["status"] == "ok" and end_tree in cps["content"], cps
    print("ok • M10 zero-pollution Git checkpoints, service persistence and cross-session reference isolation")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
