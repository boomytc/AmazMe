#!/usr/bin/python3
"""Drive a real cross-session quote in a private offline workbench."""
import json
import os
from pathlib import Path
import shutil
import sys


def worker():
    assert int(sys.argv[1]) == os.getppid() > 1
    request = json.loads(sys.stdin.buffer.read(8_388_609))
    body = json.loads(request["body"])
    assert not request["key"] and body["model"] == "studio:local"
    prompt = body["messages"][-1]["content"]
    if prompt == "切换分支时保留阅读位置。":
        answer = "已记住首条可见消息和相对偏移。"
    else:
        assert prompt.startswith("@滚动问题复盘 对照这次修改。") and "[Selected session references]" in prompt
        answer = "已收到引用。"
    print(json.dumps(dict(kind="done", finish="stop", text=answer, usage=True,
                          prompt=8, completion=4)))


def prepare(lab):
    from service_test import until

    model = lab.bin / "model"
    assert not model.exists()
    shutil.copyfile(__file__, model)
    model.chmod(0o700)
    spec = dict(provider="ollama", protocol="local", id="studio:local", name="Studio Local")
    prefs = dict(providers=[dict(id="ollama", enabled=True, enabled_models=[spec["id"]], custom_models=[spec])],
                 global_default="ollama:studio:local")
    assert lab.ask("agent", flow=dict(op="set_prefs", id="prefs", text=json.dumps(prefs)))["flow"]["status"] == "ok"
    for sid, title in (("source", "滚动问题复盘"), ("target", "检查回归")):
        start = dict(op="create", id="new-" + sid, session=sid, folder=str(lab.folder), title=title,
                     initial_model=dict(provider="ollama", model="studio:local", thinking="off"))
        assert lab.ask("agent", flow=start)["flow"]["status"] == "ok"
    reply = lab.ask("agent", flow=dict(op="send", session="source", id="first", text="切换分支时保留阅读位置。"))
    assert reply["flow"]["status"] == "ok", reply["flow"]["message"]

    def done():
        view = lab.agent("show", "source")["view"]
        assert view["phase"] != "failed", view["detail"]
        return view["phase"] == "done"

    until(done, "local source reply")


def window(fixture, clients):
    from desktop_test import Lab, Workbench, until

    assert (fixture / ".offline-pause").is_file() and not (fixture / "model").exists()
    with Lab(fixture) as lab:
        shutil.copy2(clients / "desktop", lab.bin / "desktop")
        prepare(lab)
        ui = Workbench(lab)
        with ui.open("--session", "target", "--width", "600", "--height", "520", isolated=True):
            ui.act("type", "对照 @滚动")
            ui.visible("滚动问题复盘")
            ui.act("tab")
            ui.visible("查看会话引用与摘录")
            ui.act("type", "检查这一处")
            draft = "对照 @滚动问题复盘 检查这一处"
            until(lambda: ui.drafts() == [draft], "bound reference persisted")
            ui.evidence("reference-label")
            ui.act("press", "查看会话引用与摘录")
            ui.visible("关闭会话预览", "用摘录替换", "切换分支时保留阅读位置。")
            ui.act("type", "偏移")
            until(lambda: ui.note() == "偏移" and "已记住首条可见消息和相对偏移。" in ui.labels(), "source result")
            ui.act("return")
            until(lambda: any(label.startswith("已选 1 段") for label in ui.labels()), "Return selects only")
            assert ui.drafts() == [draft]
            ui.evidence("reference-select")
            ui.act("cmd-return")
            ui.visible("返回消息列表", "取消选择")
            ui.act("escape")
            until(lambda: ui.note() == "偏移", "back to the same query")
            ui.act("press", next(x for x in ui.labels() if x.startswith("已选 1 段") and "预览摘录" in x))
            ui.visible("以下文字将替换草稿中的会话引用", "继续选择")
            assert ui.drafts() == [draft]
            ui.evidence("reference-preview")
            ui.act("press", "用摘录替换")
            until(lambda: ui.info().get("focused", {}).get("description") == "对话输入", "editor restored")
            until(lambda: any("> 已记住首条可见消息和相对偏移。" in text and text.endswith("检查这一处")
                              for text in ui.drafts()), "quoted draft saved")
            assert "查看会话引用与摘录" not in ui.labels()
            ui.evidence("reference-draft")
        assert lab.agent("show", "source")["view"]["turn"] == 1
        assert lab.agent("show", "target")["view"]["turn"] == 0
        with ui.open("--session", "target", "--width", "600", "--height", "520", isolated=True):
            ui.act("select-all")
            ui.act("type", "@滚动")
            ui.visible("滚动问题复盘", "填入")
            ui.act("tab")
            ui.visible("查看会话引用与摘录")
            ui.act("type", "对照这次修改。")
            ui.act("cmd-return")
            ui.visible("已收到引用。", "打开来源会话 滚动问题复盘")
            ui.act("type", "下一份草稿")
            until(lambda: ui.drafts() == ["下一份草稿"], "new draft persisted")
            ui.evidence("sent-reference")
            ui.act("press", "打开来源会话 滚动问题复盘")
            ui.visible("已记住首条可见消息和相对偏移。")
            until(lambda: not ui.note(), "independent source editor")
            ui.act("opt-tab")
            ui.visible("检查回归")
            ui.act("return")
            until(lambda: ui.note() == "下一份草稿", "return to the destination's saved draft")
        assert lab.agent("show", "source")["view"]["turn"] == 1
        assert lab.agent("show", "target")["view"]["turn"] == 1
    print("ok • private session preview, unsent excerpt and explicit send with a navigable source link")


if __name__ == "__main__" and Path(__file__).name == "model":
    worker()
