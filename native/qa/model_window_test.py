#!/usr/bin/python3
"""Run the real composer with a local-only provider and a disposable worker."""
import json
import os
from pathlib import Path
import shutil
import sys


def worker():
    # Only the credential-free test service may call this process. No network.
    assert int(sys.argv[1]) == os.getppid() > 1
    request = json.loads(sys.stdin.buffer.read(8_388_609))
    body = json.loads(request["body"])
    assert not request["key"] and body["model"] == "orchard:two"
    assert body["messages"][-1]["content"] == "检查所选模型"
    print(json.dumps(dict(kind="done", finish="stop", text="选择已核对", usage=True, prompt=8, completion=4)))


def window(fixture, clients):
    from desktop_test import Lab, Workbench, until

    assert (fixture / ".offline-pause").is_file() and not (fixture / "model").exists()
    with Lab(fixture) as lab:
        shutil.copy2(clients / "desktop", lab.bin / "desktop")
        model = lab.bin / "model"
        shutil.copyfile(__file__, model)
        model.chmod(0o700)
        models = [dict(provider="ollama", protocol="local", id="orchard:" + name.lower(),
                       name="Orchard " + name, supports_reasoning=True, thinking_levels=["off", "high"])
                  for name in ("One", "Two", *(f"Preview-{i:02}" for i in range(24)))]
        provider = dict(id="ollama", enabled=True, enabled_models=[m["id"] for m in models], custom_models=models)
        prefs = dict(providers=[provider], global_default="ollama:orchard:one")
        assert lab.ask("agent", flow=dict(op="set_prefs", id="prefs", text=json.dumps(prefs)))["flow"]["status"] == "ok"
        ui = Workbench(lab)
        with ui.open("--folder", lab.folder, isolated=True):
            ui.visible("Orchard One")
            ui.act("press", "Orchard One")
            ui.visible("选择模型，当前 Orchard One")
            ui.act("press", "选择模型，当前 Orchard One")
            field = "搜索全部模型、ID 或供应商"
            until(lambda: ui.info().get("focused", {}).get("description") == field, "model query focused")
            ui.act("type", "Preview")
            ui.visible("Orchard Preview-00")
            for _ in range(16):
                ui.act("down")
            until(lambda: any(r.get("title") == "Orchard Preview-16" and
                              r.get("value", "").startswith("当前候选 · ") for r in ui.info()["ax"]),
                  "keyboard candidate revealed after scrolling")
            assert ui.note() == "Preview" and not ui.drafts()
            ui.evidence("model-keyboard")
            ui.act("type", "-20")
            ui.visible("Orchard Preview-20")
            assert ui.note() == "Preview-20"
            ui.act("escape")
            until(lambda: not ui.note() and ui.info().get("focused", {}).get("description") == field,
                  "return to unfiltered catalog without losing focus")
            ui.act("type", "Preview-20")
            ui.visible("Orchard Preview-20")
            ui.act("press", "Orchard Preview-20")
            ui.visible("选择模型，当前 Orchard Preview-20")
            ui.act("press", "选择模型，当前 Orchard Preview-20")
            ui.visible("Orchard Preview-20")
            until(lambda: ui.info().get("focused", {}).get("description") == field,
                  "reopening reveals a previous selection and accepts a new query")
            ui.act("type", "Orchard Two")
            ui.visible("Orchard Two")
            assert ui.note() == "Orchard Two"
            ui.act("return")
            ui.visible("选择模型，当前 Orchard Two")
            ui.act("right")
            ui.act("escape")
            ui.visible("Orchard Two", "· 高")
            assert ui.info().get("focused", {}).get("description") == "对话输入"
            ui.act("type", "检查所选模型")
            until(lambda: ui.drafts() == ["检查所选模型"], "first draft")
            ui.act("press", "发送")
            ui.visible("选择已核对")
            sessions = lab.agent("list")["sessions"]
            assert len(sessions) == 1
            state = lab.agent("show", sessions[0]["id"])["view"]
            assert (state["provider"], state["model"], state["thinking"]) == ("ollama", "orchard:two", "high")
            assert state["phase"] == "done" and state["turn"] == 1
            ui.act("press", "新建对话")
            ui.visible("切换工作区，当前 project", "Orchard Two", "· 高")
        with ui.open("--folder", lab.folder, isolated=True):
            ui.visible("Orchard Two", "· 高")
            assert len(lab.agent("list")["sessions"]) == 1
    print("ok • first send used the picked local-only model and effort, restored on the next draft and restart")


if __name__ == "__main__" and Path(__file__).name == "model":
    worker()
