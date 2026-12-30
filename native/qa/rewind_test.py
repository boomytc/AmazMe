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

        # Capture start_tree and end_tree using private temp index -> zero pollution of git status!
        tmp_idx = lab.root / "rewind.idx"
        start_tree = snapshot_tree(repo, tmp_idx, "refs/amazme-rewind/rw1/1-start")
        (repo / "app.txt").write_text("v2-by-turn-1\n")
        end_tree = snapshot_tree(repo, tmp_idx, "refs/amazme-rewind/rw1/1")
        assert start_tree != end_tree
        # User's staged file must remain staged and untouched!
        assert git(repo, "diff", "--cached", "--name-only") == "keep.txt"
        assert "M  keep.txt" in git(repo, "status", "--porcelain")
        assert git(repo, "show", f"{start_tree}:app.txt") == "v1"
        assert (repo / "app.txt").read_text() == "v2-by-turn-1\n"
        original_index = git(repo, "write-tree")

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

        def request_for_review():
            preview = json.loads(lab.ask("agent", flow=dict(op="checkpoints", session="rw1"))["flow"]["content"])[0]
            return dict(op="rewind", id="rw-exec1", session="rw1", branch=preview["branch"], text="code_only",
                        at=preview["turn"], after=preview["previewed_at"], change=preview["created"],
                        seal=preview["start_tree"], expected=preview["end_tree"])

        def run(request):
            return lab.ask("agent", flow=request)["flow"]

        def denied_without_write(request):
            before = (repo / "app.txt").read_bytes()
            assert run(request)["status"] in {"conflict", "invalid"}
            assert (repo / "app.txt").read_bytes() == before
            assert git(repo, "write-tree") == original_index

        reviewed = request_for_review()
        for invalid in (dict(after=1), dict(id="bad/id"), dict(branch="other"),
                        dict(seal=end_tree), dict(expected=start_tree), dict(text="conversation_only")):
            denied_without_write(dict(reviewed, **invalid))

        # Replacing the same turn invalidates an old review. New reviews can still
        # operate on historical checkpoints without accepting an expired preview.
        updated = dict(cp, created=1, previewed_at=1)
        assert run(dict(op="save_checkpoint", id="replace", session="rw1", text=json.dumps(updated)))["status"] == "ok"
        denied_without_write(reviewed)
        denied_without_write(dict(op="rewind", id="expired", session="rw1", at=1, text="code_only"))
        reviewed = request_for_review()
        assert reviewed["after"] > 1

        (repo / "app.txt").write_text("external edit\n")
        denied_without_write(reviewed)
        (repo / "app.txt").write_text("v2-by-turn-1\n")
        os.link(repo / "app.txt", lab.root / "hard-link")
        denied_without_write(reviewed)
        (lab.root / "hard-link").unlink()
        # Unrelated edits must survive. Backup is the actual pre-restore tree.
        (repo / "other.txt").write_text("unrelated\n")
        saved = run(reviewed)
        assert saved["status"] == "ok", saved
        backup = json.loads(saved["content"])["backup_tree"]
        assert git(repo, "show", f"{backup}:app.txt") == "v2-by-turn-1"
        assert git(repo, "show", f"{backup}:other.txt") == "unrelated"
        assert (repo / "app.txt").read_text() == "v1\n"
        assert (repo / "keep.txt").read_text() == "staged-by-user\n"
        assert (repo / "other.txt").read_text() == "unrelated\n"
        assert git(repo, "write-tree") == original_index

        # Even if the file later matches the end tree again, a replay cannot reapply the restore.
        (repo / "app.txt").write_text("v2-by-turn-1\n")
        assert run(reviewed) == saved
        assert (repo / "app.txt").read_text() == "v2-by-turn-1\n"
        denied_without_write(dict(reviewed, expected=start_tree))

        # Literal path, addition and deletion handling in a single worktree-only operation.
        (repo / "a[1].txt").write_text("old\n")
        (repo / "a1.txt").write_text("sibling\n")
        (repo / "消失.txt").write_text("deleted\n")
        before = snapshot_tree(repo, tmp_idx, "refs/amazme-rewind/rw1/2-start")
        (repo / "a[1].txt").write_text("new\n")
        (repo / "added.txt").write_text("added\n")
        (repo / "消失.txt").unlink()
        after = snapshot_tree(repo, tmp_idx, "refs/amazme-rewind/rw1/2")
        (repo / "a1.txt").write_text("leave alone\n")
        files = [dict(path="a[1].txt", status="M"), dict(path="added.txt", status="A"), dict(path="消失.txt", status="D")]
        checkpoint = dict(turn=2, start_tree=before, end_tree=after, files=files)
        def replace_and_check(tag, items):
            record = dict(checkpoint, files=items)
            assert run(dict(op="save_checkpoint", id=tag, session="rw1", text=json.dumps(record)))["status"] == "ok"
            req = dict(request_for_review(), id=f"restore-{tag}")
            denied_without_write(req)
            assert (repo / "a[1].txt").read_text() == "new\n"
            assert (repo / "added.txt").exists() and not (repo / "消失.txt").exists()

        replace_and_check("flagged", [dict(files[0], external_modified=True), *files[1:]])
        replace_and_check("wrong-path", [dict(path="keep.txt", status="A"), *files[1:]])
        assert run(dict(op="save_checkpoint", id="cp2", session="rw1", text=json.dumps(checkpoint)))["status"] == "ok"
        restored = run(dict(request_for_review(), id="restore-2"))
        assert restored["status"] == "ok", restored
        assert (repo / "a[1].txt").read_text() == "old\n"
        assert (repo / "a1.txt").read_text() == "leave alone\n"
        assert (repo / "消失.txt").read_text() == "deleted\n"
        assert not (repo / "added.txt").exists()
        assert git(repo, "write-tree") == original_index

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
        assert run(reviewed) == saved and (repo / "app.txt").read_text() == "v2-by-turn-1\n"
    print("ok • M10 zero-pollution Git checkpoints, service persistence and cross-session reference isolation")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
