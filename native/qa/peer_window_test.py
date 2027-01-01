"""Compare two local conversations without changing either transcript."""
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
    print("ok: project-scoped peer, history pages, main draft, restart and promotion without a send")
