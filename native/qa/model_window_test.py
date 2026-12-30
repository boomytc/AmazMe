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
                  for name in ("One", "Two")]
        provider = dict(id="ollama", enabled=True, enabled_models=[m["id"] for m in models], custom_models=models)
        prefs = dict(providers=[provider], global_default="ollama:orchard:one")
        assert lab.ask("agent", flow=dict(op="set_prefs", id="prefs", text=json.dumps(prefs)))["flow"]["status"] == "ok"
        ui = Workbench(lab)
        with ui.open("--folder", lab.folder, isolated=True):
            ui.visible("Orchard One")
            ui.act("press", "Orchard One")
            ui.visible("选择模型，当前 Orchard One")
            ui.act("press", "选择模型，当前 Orchard One")
            ui.visible("Orchard Two")
            ui.act("press", "Orchard Two")
            ui.visible("选择模型，当前 Orchard Two")
            ui.act("right")
            ui.act("escape")
            ui.visible("Orchard Two", "· high")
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
            ui.visible("切换工作区，当前 project", "Orchard Two", "· high")
        with ui.open("--folder", lab.folder, isolated=True):
            ui.visible("Orchard Two", "· high")
            assert len(lab.agent("list")["sessions"]) == 1
    print("ok • first send used the picked local-only model and effort, restored on the next draft and restart")


if __name__ == "__main__" and Path(__file__).name == "model":
    worker()
