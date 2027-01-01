#!/usr/bin/python3
"""Reopen a local-only image turn and drive the real window without a provider."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import sys


def worker():
    assert int(sys.argv[1]) == os.getppid() > 1
    request = json.loads(sys.stdin.buffer.read(8_388_609))
    body = json.loads(request["body"])
    assert not request["key"] and body["model"] == "studio:vision"
    images = [p for p in body["messages"][-1]["content"] if p["type"] == "image_url"]
    assert len(images) == 12 and all(i["image_url"]["url"].startswith("data:image/png;base64,") for i in images)
    print(json.dumps(dict(kind="done", finish="stop", text="已收到全部图片", usage=True, prompt=8, completion=4)))


def prepare(lab):
    from local_model_test import png
    from service_test import until

    model = lab.bin / "model"
    assert not model.exists()
    shutil.copyfile(__file__, model)
    model.chmod(0o700)
    spec = dict(provider="ollama", protocol="local", id="studio:vision", name="Studio Vision", supports_vision=True)
    prefs = dict(providers=[dict(id="ollama", enabled=True, enabled_models=[spec["id"]], custom_models=[spec])],
                 global_default="ollama:studio:vision")
    assert lab.ask("agent", flow=dict(op="set_prefs", id="prefs", text=json.dumps(prefs)))["flow"]["status"] == "ok"
    cache = lab.home / "desktop" / "attachments"
    cache.mkdir(mode=0o700, parents=True)
    items = []
    for width in range(20, 32):
        raw = png(width, 16)
        digest = hashlib.sha256(raw).hexdigest()
        path = cache / digest
        path.write_bytes(raw)
        path.chmod(0o600)
        items.append(dict(hash=digest, name="图.png", mime="image/png", width=width, height=16, bytes=len(raw)))
    sid = "album"
    start = dict(op="create", id="new", session=sid, folder=str(lab.folder),
                 initial_model=dict(provider="ollama", model="studio:vision", thinking="off"))
    assert lab.ask("agent", flow=start)["flow"]["status"] == "ok"
    reply = lab.ask("agent_images", flow=dict(op="send", session=sid, id="pictures", text="核对相册", images=items))
    assert reply["flow"]["status"] == "ok", reply["flow"]["message"]
    def done():
        view = lab.agent("show", sid)["view"]
        assert view["phase"] != "failed", (view["provider"], view["model"], view["detail"])
        return view["phase"] == "done"
    until(done, "offline image worker")
    return sid


def window(fixture, clients):
    from desktop_test import Lab, Workbench, until

    assert (fixture / ".offline-pause").is_file() and not (fixture / "model").exists()
    with Lab(fixture) as lab:
        shutil.copy2(clients / "desktop", lab.bin / "desktop")
        sid = prepare(lab)
        lab.crash()
        lab.start()
        ui = Workbench(lab)
        with ui.open("--session", sid, "--width", "600", "--height", "520", isolated=True):
            ui.visible("已收到全部图片", "预览已发送的图片 1，共 12 张", "查看其余 9 张图片")
            ui.act("type", "下一条")
            until(lambda: ui.drafts() == ["下一条"], "independent draft")
            ui.evidence("sent-album")
            ui.act("press", "查看其余 9 张图片")
            ui.visible("图片 4 / 12", "关闭预览")
            assert "从草稿移除" not in ui.labels()
            ui.act("left")
            ui.visible("图片 3 / 12")
            ui.act("escape")
            until(lambda: ui.info().get("focused", {}).get("title") == "查看其余 9 张图片", "return to album")
            assert ui.drafts() == ["下一条"]
        assert lab.agent("show", sid)["view"]["turn"] == 1
    print("ok • offline image turn, overflow, read-only paging and draft after service restart")


if __name__ == "__main__" and Path(__file__).name == "model":
    worker()
