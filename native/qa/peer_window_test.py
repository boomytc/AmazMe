"""Compare conversations and send into an isolated secondary editor."""
import json
import shutil


def window(fixture, clients):
    from desktop_test import Lab, Workbench, until
    from turn_window_test import prepare

    assert (fixture / ".offline-pause").is_file() and not (fixture / "model").exists()
    with Lab(fixture) as lab:
        shutil.copy2(clients / "desktop", lab.bin / "desktop")
        reading = prepare(lab)
        sibling = lab.root / "Sibling"
        sibling.mkdir()
        for sid, title, folder in [("other", "另一项目", sibling), ("main", "检查导出设置", lab.folder)]:
            start = dict(op="create", session=sid, title=title, id="create-" + sid, folder=str(folder),
                         initial_model=dict(provider="ollama", model="studio:turns", thinking="off"))
            assert lab.ask("agent", flow=start)["flow"]["status"] == "ok"
        main = lab.agent("show", "main")["seq"]
        ui = Workbench(lab)

        def press(label):
            ui.visible(label)
            ui.act("press", label)

        with ui.open("--session", "main", "--width", "1080", "--height", "520", isolated=True):
            ui.act("type", "主区草稿")
            until(lambda: ui.note() == "主区草稿", "main draft")
            press("展开右侧边栏")
            press("侧边聊天")
            ui.visible("在侧边打开，阅读位置")
            assert "在侧边打开，另一项目" not in ui.labels()
            ui.evidence("peer-project")
            press("在侧边打开，阅读位置")
            ui.visible("切换侧边会话，阅读位置", "较早的侧边对话")
            ui.evidence("peer-read")
            press("较早的侧边对话")
            ui.visible("正在查看历史", "最新")
            press("最新")
            ui.visible("较早的侧边对话")
            press("收起右侧边栏")
            until(lambda: ui.note() == "主区草稿", "original composer")
            press("展开右侧边栏")
            ui.visible("切换侧边会话，阅读位置")
            assert ui.drafts() == ["主区草稿"] and "用消息编号" not in ui.book.read_text()
        with ui.open("--width", "1240", "--height", "720", "--dark", isolated=True):
            ui.visible("切换侧边会话，阅读位置")
            ui.evidence("peer-restored")
            press("在主区打开侧边会话")
            until(lambda: json.loads(ui.book.read_text())["session"] == "reading", "peer in main")
        assert main == lab.agent("show", "main")["seq"] and reading == lab.agent("show", "reading")["seq"]

        # Reopen the original host and use an explicit local worker. The
        # initial read, paging and promotion above did not change either chat.
        def focused():
            return ui.info().get("focused", {}).get("description") == "侧边输入"

        def focus_side():
            for _ in range(48):
                if focused():
                    return
                ui.act("tab")
            raise AssertionError("side field not reachable with Tab")

        def session_ids():
            return {item["id"] for item in lab.agent("list")["sessions"]}

        def replied(sid, question):
            response = lab.agent("show", sid)
            assert response["view"]["phase"] != "failed"
            return (response["view"]["phase"] == "done" and response["messages"] and
                    response["messages"][-1]["text"] == "已核对" + question)

        with ui.open("--session", "main", "--width", "1152", "--height", "660", isolated=True):
            if "展开右侧边栏" in ui.labels():
                press("展开右侧边栏")
            ui.visible("切换侧边会话，阅读位置")
            ui.visible("已核对历史消息的分页")
            focus_side()
            ui.act("page-up")
            ui.visible("最新")
            ui.evidence("peer-before-update")
            update = dict(op="send", session="reading", id="elsewhere", text="并行核对进度")
            assert lab.ask("agent", flow=update)["flow"]["status"] == "ok"
            until(lambda: replied("reading", update["text"]), "offline reply from another client")
            ui.visible("新消息")
            assert "已核对并行核对进度" not in ui.labels()
            ui.evidence("peer-held")
            press("新消息")
            ui.visible("已核对并行核对进度")
            until(lambda: "新消息" not in ui.labels(), "resumed the latest peer page")
            reading = lab.agent("show", "reading")["seq"]
            ui.evidence("peer-resumed")
            focus_side()
            ui.act("type", "核对列名")
            ui.act("shift-return")
            ui.act("type", "保留原文")
            question = "核对列名\n保留原文"
            until(lambda: ui.note() == question, "multiline draft")
            ui.act("cmd-z")
            until(lambda: ui.note() != question, "undo")
            ui.act("cmd-shift-z")
            until(lambda: ui.note() == question, "redo")
            ui.act("repeat-return")
            assert lab.agent("show", "reading")["seq"] == reading
            ui.act("cmd-return")
            until(lambda: replied("reading", question), "answer in the selected peer")
            ui.visible("已核对核对列名")
            until(lambda: ui.drafts() == ["主区草稿"], "unchanged main draft")
            assert focused() and not ui.note()
            ui.evidence("peer-answer")
            press("新建侧边对话")
            focus_side()
            ui.act("type", "/clear")
            ui.act("return")
            assert ui.note() == "/clear" and session_ids() == {"main", "reading", "other"}
            ui.act("select-all")
            ui.act("type", "检查标点")
            press("创建并发送侧边对话")
            until(lambda: len(session_ids()) == 4, "one new session")
            sid, = session_ids() - {"main", "reading", "other"}
            until(lambda: replied(sid, "检查标点"), "answer in the new peer")
            ui.visible("已核对检查标点")
            assert focused() and not ui.note()
            ui.act("type", "侧边草稿")
            ui.act("escape")
            until(lambda: ui.note() == "主区草稿", "escape to main field")
            until(lambda: sorted(ui.drafts()) == ["主区草稿", "侧边草稿"], "independent drafts")
        with ui.open("--width", "1240", "--height", "680", "--dark", isolated=True):
            ui.visible("已核对检查标点")
            focus_side()
            until(lambda: ui.note() == "侧边草稿", "side draft restored")
            ui.evidence("peer-two-drafts")

            def switch_chat(enable):
                ui.act("cmd-comma")
                press("扩展与技能")
                ui.act("cmd-f")
                until(lambda: ui.info().get("focused", {}).get("description") == "搜索扩展与技能",
                      "extension search focus")
                ui.act("select-all")
                ui.act("type", "amazme.side-chat")
                press("侧边聊天：已关闭" if enable else "侧边聊天：已开启")
                ui.visible("侧边聊天：已开启" if enable else "侧边聊天：已关闭")

                def persisted():
                    prefs = lab.ask("agent", flow=dict(op="prefs", text="extensions"))["flow"]
                    return ("amazme.side-chat" in json.loads(prefs["content"])["disabled_ids"]) != enable

                until(persisted, "side chat extension preference")
                ui.evidence("peer-enabled" if enable else "peer-disabled")
                ui.act("cmd-comma")

            switch_chat(False)
            ui.visible("展开右侧边栏")
            press("展开右侧边栏")
            ui.visible("新标签页")
            assert "侧边聊天" not in ui.labels() and "已核对检查标点" not in ui.labels()
            assert sorted(ui.drafts()) == ["主区草稿", "侧边草稿"]
            ui.evidence("peer-hidden")
            switch_chat(True)
            ui.visible("侧边聊天", "切换到标签页，侧边聊天")
            press("切换到标签页，侧边聊天")
            ui.visible("已核对检查标点")
            focus_side()
            until(lambda: ui.note() == "侧边草稿", "side draft survived disable and re-enable")
            ui.act("cmd-shift-backslash")
            ui.visible("展开右侧边栏")
            until(lambda: ui.note() == "主区草稿", "main draft restored")
        assert main == lab.agent("show", "main")["seq"] and len(session_ids()) == 4
    print("ok: peer history, two scoped offline sends, focus, restart, main transcript and drafts")
