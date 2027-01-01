"""Local @-completion protocol and optional isolated window acceptance."""
import json
import os
from pathlib import Path
import sys

from gateway_test import raw_rpc
from service_test import Lab, until


def identity(path):
    st = path.stat()
    return f"{st.st_dev}:{st.st_ino}"


def arguments(pattern, **extra):
    return json.dumps(dict({"path": ".", "pattern": pattern, "offset": 0, "limit": 0}, **extra),
                      ensure_ascii=False, separators=(",", ":"))


def check(bindir):
    with Lab(bindir) as lab:
        root = lab.folder
        folder = str(root)
        for item in ("代码/入口 范例.TXT", ".env", ".git/info", ".config/pi/session",
                     "nested/instance/endpoint.json", "linked", "locked/sample"):
            path = root / item
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("DO-NOT-COPY")
        (root / "nested/instance/.amazme-native-v1").touch(mode=0o600)
        os.link(root / "linked", root / "alias")
        (root / "secret-link").symlink_to(lab.secret)
        (root / "locked").chmod(0)

        def ask(**flow):
            return lab.ask("agent", flow=flow)["flow"]

        def lookup(**changes):
            return ask(**dict(query, **changes))

        query = dict(op="inspect", folder=folder, expected=identity(root),
                     call="find", text=arguments("*"), after=1)
        sidebar = dict(query, expected="side", seal=identity(root))
        read = dict(sidebar, call="read", text=arguments("", path="代码/入口 范例.TXT", offset=1, limit=160))
        try:
            assert not ask(op="list")["sessions"]
            reply = lookup()
            assert reply["status"] == "ok" and not reply["more"], reply
            names = {row["path"] for row in reply["entries"]}
            assert names == {"first.txt", "second-中文.bin", "代码/入口 范例.TXT"}, names
            assert not reply["message"] and "DO-NOT-COPY" not in str(reply)
            assert all(row["kind"] == "file" and not row["text"] for row in reply["entries"])
            assert lookup(text=arguments("入口 范例.txt"))["entries"][0]["path"] == "代码/入口 范例.TXT"
            for call in ("list", "read", "grep", "expand", "git_status", "git_diff",
                         "write", "edit", "undo", "bash", "mcp_call", "mcp_list"):
                assert lookup(call=call)["status"] == "error", call
            for invalid in (dict(after=0), dict(expected=""), dict(expected="invalid"), dict(expected="1:1"),
                            dict(branch="other"), dict(session="missing"), dict(id="unsafe"),
                            dict(op="expand"), dict(op="resources"), dict(text="{}"), dict(text=arguments("")),
                            dict(text=arguments("*", content="x")), dict(text=arguments("*", path="..")),
                            dict(text=arguments("*", path="代码")), dict(text=arguments("测" * 86))):
                reject = lookup(**invalid)
                assert reject["status"] == "error" and not reject["entries"], invalid
            for outside in (lab.home, lab.root, root / "nested/instance", root / ".git"):
                assert lookup(folder=str(outside), expected=identity(outside))["status"] == "error"
            link = lab.root / "directory-link"
            link.symlink_to(root)
            assert lookup(folder=str(link))["status"] == "error"
            # The first-draft sidebar uses a separate, local-only request shape.
            files = ask(**dict(sidebar, text=arguments("代码")))
            assert [(r["kind"], r["path"]) for r in files["entries"]] == [("dir", "代码"), ("file", "代码/入口 范例.TXT")]
            assert "DO-NOT-COPY" not in str(files)
            listing = ask(**dict(sidebar, call="list", text=arguments("")))
            paths = {r["path"] for r in listing["entries"]}
            assert "代码" in paths and not paths.intersection({".env", ".git", "alias", "linked", "secret-link", "locked", "unreadable"})
            sub = ask(**dict(sidebar, call="list", text=arguments("", path="代码")))
            assert [r["path"] for r in sub["entries"]] == ["代码/入口 范例.TXT"]
            page = ask(**read)
            assert page["status"] == "ok" and page["message"] == "DO-NOT-COPY"
            assert not page["run"] and not page["content"] and not page["entries"]
            for scope in ("readonly", "approve", "approve_and_send"):
                remote = raw_rpc(lab, dict(op="agent", flow=read), principal="web:viewer", scope=scope)
                assert remote["status"] == "denied" and "DO-NOT-COPY" not in str(remote)
            for invalid in (dict(seal="1:1"), dict(seal=""), dict(folder=str(link)), dict(after=0), dict(id="create"),
                            dict(call="write"), dict(call="grep"), dict(call="git_status"), dict(call="bash"),
                            dict(text=arguments("", path="first.txt", offset=2, limit=160)),
                            dict(text=arguments("", path="first.txt", offset=1, limit=160, content="forged"))):
                rejected = ask(**dict(read, **invalid))
                assert rejected["status"] == "error" and "DO-NOT-COPY" not in str(rejected), invalid
            for path in ("secret-link", "linked", "alias", "locked/sample", ".env", ".git/info", "unreadable",
                         "second-中文.bin", "nested/instance/endpoint.json", "../outside", str(lab.secret)):
                reject = ask(**dict(read, text=arguments("", path=path, offset=1, limit=160)))
                assert reject["status"] == "error" and "DO-NOT-COPY" not in str(reject), path
            for outside in (lab.home, lab.root, root / "nested/instance", root / ".git"):
                assert ask(**dict(sidebar, folder=str(outside), seal=identity(outside)))["status"] == "error"
            # First-draft commands expose project metadata only. A deliberate
            # preview receives the source with placeholders still untouched.
            skill = root / ".agents/skills/review/SKILL.md"
            template = root / ".amazme/prompts/release.md"
            personal = lab.home / "prompts/private.md"
            for path in (skill, template, personal):
                path.parent.mkdir(parents=True, exist_ok=True)
            skill.write_text("---\ndescription: 复核改动\n---\nSKILL-BODY")
            template.write_text("---\ndescription: 发布说明\n---\nPROMPT-BODY $ARGUMENTS")
            personal.write_text("LOCAL-ONLY")
            (template.parent / "escape.md").symlink_to(personal)
            catalog = dict(op="resources", folder=folder, expected="draft-resources", seal=identity(root), after=9)
            preview = dict(catalog, op="expand", text="/prompt:release", after=0)
            items = ask(**catalog)
            assert items["status"] == "ok" and "BODY" not in str(items) and "LOCAL-ONLY" not in str(items)
            assert [(row["path"], row["status"]) for row in items["entries"]] == [
                ("/prompt:release", ".amazme/prompts"), ("/skill:review", ".agents/skills")]
            assert ask(**dict(catalog, after=0))["entries"] == items["entries"]
            source = ask(**preview)
            assert source["message"] == "PROMPT-BODY $ARGUMENTS" and not source["run"] and not source["content"]
            assert ask(**dict(preview, text="/skill:review"))["message"] == "SKILL-BODY"
            for change in (dict(after=1), dict(seal="1:1"), dict(id="other"), dict(call="read"),
                           dict(text="/prompt:private"), dict(text="/prompt:escape"), dict(text="/skill:../review"),
                           dict(text="/prompt:release arguments"), dict(op="resources"), dict(expected="side")):
                rejected = ask(**dict(preview, **change))
                assert rejected["status"] == "error" and "BODY" not in str(rejected) and "LOCAL-ONLY" not in str(rejected)
            for scope in ("readonly", "approve", "approve_and_send"):
                for draft_query in (catalog, preview):
                    remote = raw_rpc(lab, dict(op="agent", flow=draft_query), principal="web:viewer", scope=scope)
                    assert remote["status"] == "denied" and "BODY" not in str(remote)
            assert not ask(op="list")["sessions"]
            root.chmod(0)
            try:
                assert lookup()["status"] == "error"
            finally:
                root.chmod(0o700)
            assert not ask(op="list")["sessions"]
        finally:
            (root / "locked").chmod(0o700)

        # Only this explicit fixture command creates a session.
        sid = "mention-session"
        create = dict(op="create", folder=folder, id="create", session=sid, expected=identity(root))
        assert ask(**create)["status"] == "ok"
        before = ask(op="show", session=sid)
        bound = dict(op="inspect", session=sid, call="find", after=8, text=arguments("范例.txt"))
        assert ask(**bound)["entries"][0]["path"] == "代码/入口 范例.TXT"
        side = dict(bound, expected="side", text=arguments("代码"))
        results = ask(**side)["entries"]
        assert [(r["kind"], r["path"]) for r in results] == [("dir", "代码"), ("file", "代码/入口 范例.TXT")]
        assert all(not r["text"] for r in results) and "DO-NOT-COPY" not in str(results)
        assert ask(**dict(side, text=arguments("范例.txt")))["entries"][0]["path"] == "代码/入口 范例.TXT"
        assert all(r["kind"] == "file" for r in ask(**dict(bound, text=arguments("代码")))["entries"])
        assert lookup(session=sid)["status"] == "error"
        assert not ask(**dict(bound, after=0))["entries"]  # Ordinary find still matches case.
        assert ask(op="show", session=sid) == before
        for i in range(310):
            (root / f"many-{i}").touch()
        partial = lookup(text=arguments("many-"))
        assert partial["more"] and len(partial["entries"]) == 300
        root.rename(lab.root / "old")
        root.mkdir()
        (root / "replacement").touch()
        assert lookup()["status"] == ask(**bound)["status"] == ask(**side)["status"] == "error"
        assert ask(**read)["status"] == ask(**sidebar)["status"] == "error"
        assert ask(**catalog)["status"] == ask(**preview)["status"] == "error"
        assert not lookup()["entries"] and ask(op="show", session=sid) == before
        # A replay still acknowledges the original creation. A fresh request
        # may never bind a stale suggestion to a replacement directory.
        assert ask(**create)["status"] == "ok"
        assert ask(**dict(create, id="new", session="stale"))["status"] == "conflict"
        assert [s["id"] for s in ask(op="list")["sessions"]] == [sid]
        print("ok • first-draft and session name lookup, project binding, privacy, limits and unchanged transcript")


def window(bindir):
    """For the foreground acceptance runner only. Never open a window by default."""
    from desktop_test import Workbench
    with Lab(bindir) as lab:
        path = "目录/中文 说明.md"
        (lab.folder / "目录").mkdir()
        (lab.folder / path).write_text("DO-NOT-COPY")
        ui = Workbench(lab)

        def type_query(text):
            until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "focus on the composer")
            ui.act("type", text)
            until(lambda: ui.note() == text and text in ui.drafts(), "committed mention in focused editor and on disk")
            ui.visible("项目文件", "填入")

        with ui.open("--folder", str(lab.folder), "--width", "600", "--height", "520", isolated=True):
            type_query("检查 @中文 说")
            ui.act("escape")
            until(lambda: ui.note() == "检查 @中文 说" and "项目文件" not in ui.labels(), "Esc keeps text")
            ui.act("select-all")
            type_query("检查 @中文 说")
            ui.act("tab")
            until(lambda: ui.note() == f"检查 {path} " and ui.drafts() == [f"检查 {path} "], "Tab inserts only the path")
            # Opening the file browser creates a local session without posting
            # to a model. It must use the identity that produced the suggestion.
            original = lab.root / "original-project"
            lab.folder.rename(original)
            lab.folder.mkdir()
            ui.act("press", "工作区")
            ui.visible("项目目录已变化，请重新选择。")
            assert ui.note() == f"检查 {path} " and ui.drafts() == [f"检查 {path} "]
            lab.folder.rmdir()
            original.rename(lab.folder)
        assert not lab.ask("agent", flow={"op": "list"})["flow"]["sessions"]
        sid = "mention-window"
        lab.agent("create", str(lab.folder), "--session", sid)
        before = lab.agent("show", sid)
        with ui.open("--session", sid, isolated=True):
            type_query("@说明.md")
            ui.act("return")
            until(lambda: ui.note() == path + " ", "Enter fills without sending")
            ui.act("select-all")
            type_query("@说明.md")
            ui.act("press", "填入")
            until(lambda: path + " " in ui.drafts(), "AX selection saves a plain path")
        assert lab.agent("show", sid) == before
        print("ok • @ file references via Escape, Tab, Return and click without session creation or dispatch")


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3) or (len(sys.argv) == 3 and sys.argv[2] != "--window"):
        raise SystemExit("usage: mention_test.py BINDIR [--window]")
    binaries = Path(sys.argv[1]).resolve(strict=True)
    check(binaries)
    if len(sys.argv) == 3:
        window(binaries)
