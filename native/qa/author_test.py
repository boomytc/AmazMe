#!/usr/bin/python3
"""Detached authors, explicit approvals and per-file integration. No model calls."""
import json
import os
from pathlib import Path
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

from service_test import Lab, until


def run(lab):
    repo = lab.root / "甲 仓库"
    repo.mkdir(mode=0o700)
    path = "文档/hello world.txt"
    file = repo / path
    file.parent.mkdir()
    file.write_text("base\n")
    (repo / ".gitattributes").write_text("* text=auto eol=lf\n")
    (repo / "second").write_text("base2\n")
    env = dict(lab.env, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_TERMINAL_PROMPT="0", GIT_ATTR_NOSYSTEM="1")

    def git(*args):
        return subprocess.check_output(["/usr/bin/git", *args], cwd=repo, env=env,
                                       stderr=subprocess.PIPE, text=True, timeout=12)

    def ctl(*args, ok=True):
        proc = subprocess.run([lab.bin / "ctl", "agent", *args], cwd=lab.root, env=lab.env,
                              capture_output=True, text=True, timeout=45)
        assert proc.returncode == (0 if ok else 1), (
            args, proc.stdout[-600:], (lab.root / "service.log").read_text()[-400:], proc.stderr[:500]
        )
        return json.loads(proc.stdout.strip().splitlines()[-1])

    def wait(phase):
        view = ctl("watch", "source")["view"]
        assert view["phase"] == phase, (phase, view["phase"], view["detail"], view["pending"])
        return view

    def approve(view, op="approve"):
        call = view["pending"]
        return ctl(op, "source", view["run"], call["id"], "--seal", call["seal"])

    git("init", "-q", "-b", "main")
    git("add", "--", ".")
    git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
        "-c", "commit.gpgSign=false", "commit", "-qm", "base")
    base = git("rev-parse", "HEAD").strip()
    hook = repo / ".git/hooks/post-checkout"
    hook.write_text("#!/bin/sh\ntouch EXECUTED\nexit 1\n")
    hook.chmod(0o700)
    ctl("create", str(repo), "--session", "source")
    assert ctl("isolate", "source", "--branch", "wrong", ok=False)["status"] == "conflict"
    ctl("create", str(repo), "--session", "am-author-forged", ok=False)
    ctl("isolate", "source")
    pending = wait("approval")
    approve(pending, "deny")
    wait("stopped")
    assert not list(repo.parent.glob("am-author-*")) and not (repo / ".git/worktrees").exists()
    print("author: denial and mismatched origin have no effects", flush=True)

    # A dirty file hidden by an index flag or a side-effecting filter must
    # prevent author creation. Neither hook nor filter may run.
    git("update-index", "--assume-unchanged", "--", path)
    file.write_text("hidden change\n")
    ctl("isolate", "source")
    wait("failed")
    git("update-index", "--no-assume-unchanged", "--", path)
    file.write_text("base\n")
    git("config", "filter.bad.smudge", "touch EXECUTED")
    ctl("isolate", "source")
    wait("failed")
    git("config", "--remove-section", "filter.bad")
    attrs = repo / ".git/info/attributes"
    attrs.write_text("* filter=bad\n")
    ctl("isolate", "source")
    wait("failed")
    attrs.write_text("* eol=crlf\n")
    ctl("isolate", "source")
    wait("failed")
    attrs.unlink()
    ctl("isolate", "source")
    pending = wait("approval")
    lab.crash()
    lab.start()
    file.write_text("dirty\n")
    approve(pending)
    wait("failed")
    assert not list(repo.parent.glob("am-author-*")) and not (repo / ".git/worktrees").exists()
    file.write_text("base\n")
    print("author: dirty, flagged index, filters and post-restart approval drift rejected", flush=True)

    merge = repo / ".git/MERGE_HEAD"
    merge.write_text(base + "\n")
    ctl("isolate", "source")
    wait("failed")
    merge.unlink()
    stray = repo / ".git/stray"
    stray.symlink_to(lab.secret)
    ctl("isolate", "source")
    wait("failed")
    stray.unlink()
    ctl("isolate", "source")
    pending = wait("approval")
    target = repo.parent / json.loads(pending["pending"]["arguments"])["author"]
    assert target.parent == lab.root and target.name.startswith("am-author-")
    target.mkdir(mode=0o700)
    (target / "sentinel").write_text("untouched")
    approve(pending)
    wait("failed")
    assert (target / "sentinel").read_text() == "untouched" and not (target / ".git").exists()
    print("author: merge marker, linked metadata and destination collision refused", flush=True)

    index = (repo / ".git/index").read_bytes()

    def create(tag):
        args = ["isolate", "source", "--title", "作者 " + tag, "--id", "create-" + tag]
        original = ctl(*args)
        pending = wait("approval")
        preview = pending["pending"]["preview"]
        assert base in preview and str(repo.parent) in preview and str(repo / ".git/worktrees") in preview
        assert ctl("approve", "source", pending["run"], "isolate", "--seal", "wrong", ok=False)
        approve(pending)
        done = wait("done")
        sid = done["authors"][-1]
        assert ctl(*args) == original
        author = ctl("show", sid)["view"]
        tree = Path(author["folder"])
        assert author["origin"] == "source" and author["base"] == base and author["root"]
        assert author["phase"] == "idle" and author["title"] == "作者 " + tag
        assert not author["parent"] and not author["readonly"]
        assert tree == repo.parent / sid and (tree / path).read_text() == "base\n"
        assert (repo / ".git/worktrees" / sid / "HEAD").read_text().strip() == base
        assert not (tree / "EXECUTED").exists() and not (repo / "EXECUTED").exists()
        assert not (tree.stat().st_mode & 0o077)
        return tree

    a, b = create("A"), create("B")
    assert wait("done")["authors"] == [a.name, b.name]
    assert (repo / ".git/index").read_bytes() == index
    assert git("rev-parse", "HEAD").strip() == base and git("branch", "--show-current").strip() == "main"
    assert ctl("isolate", a.name, ok=False)["status"] == "conflict"
    assert ctl("integrate", a.name, b.name, path, ok=False)["status"] == "conflict"
    print("author: two distinct writable sessions, detached HEAD, no hooks, original index intact", flush=True)

    def identity(name):
        st = name.lstat()
        return f"{st.st_dev}:{st.st_ino}"

    def edit(tree):
        # Use the real worker with one independent, explicitly reviewed
        # proposal per session. No prompts, provider requests or user secrets.
        common = repo / ".git"
        link = dict(origin="source", source=str(repo), source_root=identity(repo), author=tree.name,
                    folder=str(tree), root=identity(tree), parent_id=identity(tree.parent), base=base,
                    common_id=identity(common), metadata_id=identity(common / "worktrees" / tree.name),
                    pointer_id=identity(tree / ".git"))
        text = "actor A\n" if tree == a else "actor B\n"
        call = dict(id="write-one", name="write", arguments=json.dumps(dict(path=path, content=text)))
        work = dict(session=tree.name, branch="main", run="edit", root=identity(tree),
                    folder=str(tree), call=call, checkout=link)

        def do(kind):
            raw = subprocess.check_output([lab.bin / "executor", str(os.getpid()), lab.home], env={},
                                          cwd=lab.home, timeout=15, input=json.dumps(dict(work, kind=kind)), text=True)
            return json.loads(raw)
        preview = do("prepare")
        assert not preview["failed"] and text.strip() in preview["preview"], preview
        call.update(preview=preview["preview"], seal="wrong")
        assert do("tool")["failed"] and (tree / path).read_text() == "base\n"
        call.update(seal=preview["seal"])
        assert not do("tool")["failed"] and (tree / path).read_text() == text

    with ThreadPoolExecutor(2) as threads:
        list(threads.map(edit, [a, b]))
    assert file.read_text() == "base\n"
    for tree in [a, b]:
        inspect = dict(op="inspect", session=tree.name, call="git_status")
        got = ctl("request", json.dumps(inspect))
        assert got["entries"][0]["path"] == path
        inspect.update(call="git_diff", text=json.dumps(dict(path=path)))
        assert "+actor " in ctl("request", json.dumps(inspect))["message"]
    # Stage a distinct version only in the linked checkout, then restore
    # that checkout's original index before exercising integration below.
    disk = (a / path).read_bytes()
    (a / path).write_text("index-only\n")
    git("-C", str(a), "add", "--", path)
    (a / path).write_bytes(disk)
    for staged in [True, False]:
        inspect = dict(op="inspect", session=a.name, call="git_diff", text=json.dumps(dict(path=path, staged=staged)))
        patch = ctl("request", json.dumps(inspect))["message"]
        if staged:
            assert "-base" in patch and "+index-only" in patch and "actor A" not in patch
        else:
            assert "-index-only" in patch and "+actor A" in patch
    assert file.read_text() == "base\n" and (repo / ".git/index").read_bytes() == index
    assert not (a / "EXECUTED").exists()
    # Git restore itself can run post-checkout. Only fixture cleanup
    # bypasses the sentinel. The production queries above see the hook.
    git("-C", str(a), "-c", "core.hooksPath=/dev/null", "restore", "--staged", "--", path)
    assert git("-C", str(a), "diff", "--cached", "--", path) == ""
    assert (a / path).read_bytes() == disk and not (a / "EXECUTED").exists()
    assert (a / path).read_bytes() == disk
    print("author: concurrent native worker edits, stale seals refused, per-author git status/diff", flush=True)

    def propose(tree, name=path):
        ctl("integrate", "source", tree.name, name)
        return wait("approval")

    ctl("integrate", "source", a.name, "../outside")
    wait("failed")
    ctl("integrate", "source", a.name, ".git/config")
    wait("failed")
    (a / "extra").write_text("new file")
    ctl("integrate", "source", a.name, "extra")
    wait("failed")
    assert not (repo / "extra").exists()
    (a / "extra").unlink()
    saved = a / "saved"
    (a / path).rename(saved)
    (a / path).symlink_to(lab.secret)
    ctl("integrate", "source", a.name, path)
    wait("failed")
    (a / path).unlink()
    os.link(lab.secret, a / path)
    ctl("integrate", "source", a.name, path)
    wait("failed")
    (a / path).unlink()
    saved.rename(a / path)
    assert lab.secret.read_bytes() == b"outside the granted folder" and file.read_text() == "base\n"
    print("author: path traversal, private, untracked, symlink and hardlink rejected", flush=True)
    approve(propose(a), "deny")
    wait("stopped")
    assert file.read_text() == "base\n"
    pending = propose(a)
    lab.crash()
    lab.start()
    (a / path).write_text("not reviewed\n")
    approve(pending)
    wait("failed")
    assert file.read_text() == "base\n"
    (a / path).write_text("actor A\n")
    pending = propose(a)
    file.write_text("human edit\n")
    approve(pending)
    wait("failed")
    assert file.read_text() == "human edit\n"
    file.write_text("base\n")
    pending = propose(a)
    old = repo / "preserved"
    file.rename(old)
    file.write_text("base\n")
    approve(pending)
    wait("failed")
    old.replace(file)
    pending = propose(a)
    held = lab.root / "held-author"
    a.rename(held)
    a.mkdir(mode=0o700)
    approve(pending)
    wait("failed")
    a.rmdir()
    held.rename(a)
    pending = propose(a)
    pointer = a / ".git"
    saved = a / "original-pointer"
    pointer.rename(saved)
    pointer.write_text(saved.read_text())
    approve(pending)
    wait("failed")
    pointer.unlink()
    saved.rename(pointer)
    pending = propose(a)
    head = repo / ".git/worktrees" / a.name / "HEAD"
    head.write_text("ref: refs/heads/main\n")
    approve(pending)
    wait("failed")
    head.write_text(base + "\n")
    assert not ctl("changes", "source")["changes"] and file.read_text() == "base\n"
    print("author: denial, stale bytes, switched inode, actor root, pointer and HEAD rejected", flush=True)

    pending = propose(a)
    text = pending["pending"]["preview"]
    assert base in text and "actor A" in text and str(a / path) in text and str(file) in text
    lab.crash()
    lab.start()
    approve(pending)
    wait("done")
    assert file.read_text() == "actor A\n"
    first = ctl("changes", "source")["changes"][0]
    assert first["tool"] == "integrate" and first["path"] == path
    assert ctl("artifacts", "source")["changes"] == [first]
    version = str(first["id"])
    assert ctl("verify_artifact", "source", version)["verification"] == "current"
    ctl("integrate", "source", b.name, path)
    wait("failed")
    assert file.read_text() == "actor A\n"
    ctl("undo", "source", version)
    approve(wait("approval"))
    wait("done")
    assert file.read_text() == "base\n"
    second = ctl("changes", "source")["changes"][0]
    assert second["tool"] == "undo" and second["reverses"] == first["id"]
    assert ctl("verify_artifact", "source", version)["verification"] == "changed"
    print("author: persisted single-file integration, v5 artifact, stale sibling refused, undo and verification", flush=True)

    # Stop at the narrow gap after the real executor publishes the file,
    # before the service can receive the receipt. A test-only shim waits for
    # parent death. The actual service and production worker are unchanged.
    pending = propose(b)
    exe = lab.bin / "executor"
    exe.rename(lab.bin / "executor-real")
    exe.write_text("""#!/usr/bin/python3
import json, os, subprocess, sys, time
from pathlib import Path
owner = int(sys.argv[1])
here = Path(__file__).resolve().parent
p = subprocess.run([here / 'executor-real',str(os.getpid()),sys.argv[2]], input=sys.stdin.buffer.read(),
                   stdout=subprocess.PIPE, check=True, env={}, timeout=10)
assert not json.loads(p.stdout)['failed']
(here / 'wrote').touch()
until = time.monotonic() + 20
while os.getppid() == owner and time.monotonic() < until:
    time.sleep(0.01)
(here / 'gone').touch()
""")
    exe.chmod(0o700)
    approve(pending)
    until((lab.bin / "wrote").exists, "executor published")
    lab.crash()
    until((lab.bin / "gone").exists, "test shim exits")
    (lab.bin / "executor-real").replace(exe)
    lab.start()
    unknown = wait("unknown")
    assert file.read_text() == "actor B\n" and unknown["pending"] == pending["pending"]
    assert len(ctl("changes", "source")["changes"]) == 2
    ctl("integrate", "source", a.name, path, ok=False)
    ctl("resolve", "source", unknown["run"], "integrate",
        "--seal", unknown["pending"]["seal"], "--reason", "已核实磁盘内容")
    wait("stopped")
    assert file.read_text() == "actor B\n"
    print("author: real service SIGKILL after publish, no replay or fabricated change, manual resolution", flush=True)


if __name__ == "__main__":
    with Lab(sys.argv[1]) as lab:
        run(lab)
