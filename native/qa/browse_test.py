#!/usr/bin/python3
"""Exercise the real read-only workspace client, executor and Git policy."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import subprocess
import sys

from service_test import Lab


def main(bindir):
    with Lab(bindir) as lab:
        sid = "workspace"

        def assistant(op, **fields):
            query = json.dumps(dict(op=op, session=sid, **fields), ensure_ascii=False)
            process = subprocess.run([lab.bin / "ctl", "agent", "request", "-"],
                                     cwd=lab.root, env=lab.env, input=query, capture_output=True,
                                     text=True, timeout=10)
            return json.loads(process.stdout)

        def inspect(tool, **kwargs):
            return assistant("inspect", call=tool, text=json.dumps(kwargs, ensure_ascii=False))

        def git(*args):
            subprocess.run(["/usr/bin/git", *args], cwd=lab.folder, env=lab.env,
                           stdin=subprocess.DEVNULL, check=True, capture_output=True)

        assert assistant("create", folder=str(lab.folder), id="open")["status"] == "ok"
        before = assistant("show")
        path = "程序/清单:a.txt"
        (lab.folder / "程序").mkdir()
        (lab.folder / path).write_text("第 1 行\n查询结果\n结尾")
        (lab.folder / ".env").write_text("not for reading")
        entries = inspect("list", path=".")["entries"]
        assert any(row["path"] == "程序" and row["kind"] == "dir" for row in entries)
        assert not any(row["path"] in (".env", "third-link") for row in entries)
        assert inspect("find", pattern="**/*:a.txt")["entries"][0]["path"] == path
        match = inspect("grep", pattern="查询结果")["entries"][0]
        assert (match["kind"], match["path"], match["line"], match["text"]) == ("match", path, 2, "查询结果")
        first = inspect("read", path=path, offset=1, limit=2)
        assert first["message"] == "第 1 行\n查询结果\n" and first["more"] and first["seq"] == 3
        assert first["run"] == hashlib.sha256((lab.folder / path).read_bytes()).hexdigest()
        last = inspect("read", path=path, offset=3)
        assert last["message"] == "结尾" and not last["more"] and first["run"] == last["run"]
        for item in [".env", "third-link", "unreadable", "../outside"]:
            assert inspect("read", path=item)["status"] == "error", item
        for name in ["write", "edit", "undo", "bash", "mcp_call", "mcp_list"]:
            assert inspect(name, path=path)["status"] == "error", name

        git("init", "-q")
        git("add", "--", path)
        unborn = inspect("git_diff", staged=True)
        assert unborn["status"] == "ok" and "+查询结果" in unborn["message"]
        (lab.folder / "removed.txt").write_text("previous content\n")
        git("add", "-f", "--", "removed.txt", ".env")
        git("-c", "user.name=AmazMe Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "sample")
        git("rm", "-q", "--", "removed.txt", ".env")
        (lab.folder / path).write_text("第 1 行\n暂存版本\n结尾")
        (lab.folder / "added.txt").write_text("new content\n")
        git("add", "--", path, "added.txt")
        (lab.folder / path).write_text("第 1 行\n核验通过\n结尾")
        index = (lab.folder / ".git/index").read_bytes()
        status = inspect("git_status")
        assert status["status"] == "ok", status["message"]
        rows = {row["path"]: row["status"] for row in status["entries"]}
        assert rows[path] == "MM" and rows["removed.txt"] == "D " and rows["added.txt"] == "A ", rows
        patch = inspect("git_diff", path=path)
        assert "+核验通过" in patch["message"] and "-暂存版本" in patch["message"]
        assert inspect("git_diff", path=path, staged=False) == patch
        staged = inspect("git_diff", path=path, staged=True)["message"]
        assert "+暂存版本" in staged and "-查询结果" in staged and "核验通过" not in staged
        assert "removed.txt" not in staged and "added.txt" not in staged
        changes = inspect("git_diff", staged=True)["message"]
        assert "-previous content" in changes and "+new content" in changes
        assert ".env" not in changes and "not for reading" not in changes
        assert "not for reading" not in inspect("git_diff", staged=True, path=".env")["message"]
        assert inspect("git_diff", staged="true")["status"] == "error"
        assert inspect("git_status", staged=True)["status"] == "error"
        assert (lab.folder / ".git/index").read_bytes() == index
        assert not any(row["path"] == ".env" for row in status["entries"])
        assert inspect("read", path=path)["run"] != first["run"]
        with ThreadPoolExecutor(max_workers=6) as workers:
            results = list(workers.map(lambda _: inspect("list", path="程序"), range(12)))
            assert all(r["entries"][0]["path"] == path for r in results)
        # Ordinary hidden files still participate. A nested custom instance
        # has no recognizable folder name, only its private marker.
        protected = (".kube/config", ".Docker/config.json", ".config/PI/preferences",
                     ".config/gh/hosts.yml", ".git-credentials", "sub/instance/deeper/endpoint.json")
        for target in protected:
            shadow = lab.folder / target
            shadow.parent.mkdir(exist_ok=True, parents=True)
            shadow.write_text("private-test-value")
        (lab.folder / "sub/instance/.amazme-native-v1").touch(mode=0o600)
        (lab.folder / ".ordinary").write_text("public-test-value")
        for target in protected:
            denied = inspect("read", path=target)
            assert denied["status"] == "error" and "private-test-value" not in json.dumps(denied)
        assert inspect("read", path="./.ordinary")["message"] == "public-test-value"
        assert not inspect("grep", pattern="private-test-value")["entries"]
        assert not inspect("find", pattern="endpoint.json")["entries"]
        assert not inspect("list", path="sub")["entries"]
        assert assistant("show") == before
        print("ok • project tree, search, versioned file pages, Git diff and concurrent inspection")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
