#!/usr/bin/python3
"""Exercise search, jump and local bookmarks across real transcript pages."""
import json
import os
from pathlib import Path
import shutil
import sys


def worker():
    assert int(sys.argv[1]) == os.getppid() > 1
    request = json.loads(sys.stdin.buffer.read(8_388_609))
    body = json.loads(request["body"])
    assert not request["key"] and body["model"] == "studio:turns"
    prompt = body["messages"][-1]["content"]
    answer = "用消息编号和行内偏移恢复位置。" if prompt == "切换分支后怎样接着读？" else "已核对" + prompt
    print(json.dumps(dict(kind="done", finish="stop", text=answer, usage=True, prompt=8, completion=4)))


def prepare(lab):
    from service_test import until

    model = lab.bin / "model"
    assert not model.exists()
    shutil.copyfile(__file__, model)
    model.chmod(0o700)
    spec = dict(provider="ollama", protocol="local", id="studio:turns", name="Studio Local")
    prefs = dict(providers=[dict(id="ollama", enabled=True, enabled_models=[spec["id"]], custom_models=[spec])],
                 global_default="ollama:studio:turns")
    assert lab.ask("agent", flow=dict(op="set_prefs", id="prefs", text=json.dumps(prefs)))["flow"]["status"] == "ok"
    start = dict(op="create", id="new-reading", session="reading", folder=str(lab.folder), title="阅读位置",
                 initial_model=dict(provider="ollama", model="studio:turns", thinking="off"))
    assert lab.ask("agent", flow=start)["flow"]["status"] == "ok"
    prompts = ["切换分支后怎样接着读？"] + [f"检查第 {i} 节" for i in range(2, 15)]
    prompts += ["夜间模式的对比度", "长文件名的截断位置", "中英文标点", "窗口缩放后的行距", "历史消息的分页"]

    def done():
        view = lab.agent("show", "reading")["view"]
        assert view["phase"] != "failed", view["detail"]
        return view["phase"] == "done"

    for i, prompt in enumerate(prompts):
        flow = dict(op="send", session="reading", id=f"entry-{i}", text=prompt)
        reply = lab.ask("agent", flow=flow)["flow"]
        assert reply["status"] == "ok", reply["message"]
        until(done, "offline answer")
    current = lab.agent("show", "reading")
    assert current["more"] and all(m["text"] != prompts[0] for m in current["messages"])
    return current["view"]["seq"]


def window(fixture, clients):
    from desktop_test import Lab, Workbench, until

    assert (fixture / ".offline-pause").is_file() and not (fixture / "model").exists()
    with Lab(fixture) as lab:
        shutil.copy2(clients / "desktop", lab.bin / "desktop")
        sequence = prepare(lab)
        ui = Workbench(lab)
        draft = "保留这份草稿"
        with ui.open("--session", "reading", "--width", "600", "--height", "520", isolated=True):
            ui.act("type", draft)
            until(lambda: ui.drafts() == [draft], "saved unsent draft")
            ui.act("cmd-shift-o")
            ui.visible("只看书签", "更早的提问")
            ui.evidence("questions-list")
            ui.act("press", "更早的提问")
            ui.visible("更新的提问")
            until(lambda: any("切换分支后" in x for x in ui.labels()), "first prompt on older page")
            ui.act("type", "行内偏移")
            until(lambda: ui.note() == "行内偏移" and any("切换分支后" in x for x in ui.labels()), "answer search")
            ui.act("cmd-d")
            ui.visible("移除书签")
            ui.evidence("questions-match")
            ui.act("return")
            ui.visible("回到最新", "切换分支后怎样接着读？")
            until(lambda: ui.note() == draft, "focus on draft after locating")
            ui.evidence("questions-located")
            ui.act("press", "回到最新")
            ui.visible("已核对历史消息的分页")
            assert ui.drafts() == [draft]
        book = json.loads(ui.book.read_text())
        assert len(book["bookmarks"]) == 1 and "行内偏移" not in ui.book.read_text()
        with ui.open("--session", "reading", "--width", "1120", "--height", "660", "--dark", isolated=True):
            ui.act("cmd-shift-o")
            ui.visible("只看书签", "更早的提问")
            ui.act("press", "只看书签")
            ui.visible("显示全部问答", "移除书签")
            ui.evidence("questions-saved")
            ui.act("return")
            ui.visible("回到最新", "切换分支后怎样接着读？")
            ui.act("type", "行内偏移")
            until(lambda: ui.note() == "行内偏移" and any("切换分支后" in x for x in ui.labels()), "saved search")
            ui.act("press", "插件")
            ui.visible("刷新扩展列表", "管理")
            ui.act("escape")
            ui.visible("回到最新", "显示全部问答", "移除书签", "切换分支后怎样接着读？")
            until(lambda: ui.note() == draft, "draft after returning from extensions")
            ui.act("cmd-shift-o")
            until(lambda: ui.note() == "行内偏移", "restored sidebar query")
            ui.evidence("questions-returned")
            ui.act("escape")
            ui.visible("显示全部问答", "移除书签")
            ui.act("cmd-d")
            ui.visible("此分支还没有书签")
            ui.act("escape")
            until(lambda: ui.note() == draft, "draft restored from right tab")
        assert not json.loads(ui.book.read_text())["bookmarks"]
        assert lab.agent("show", "reading")["view"]["seq"] == sequence
    print("ok • answer search across pages, local bookmarks, restart, latest, unchanged draft and transcript sequence")


if __name__ == "__main__" and Path(__file__).name == "model":
    worker()
