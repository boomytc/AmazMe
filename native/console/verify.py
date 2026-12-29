"""Exercise the built console against an isolated Unix socket and a private PTY."""
import atexit
import json
import os
from pathlib import Path
import pty
import re
import select
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

binary = Path(sys.argv[1]).resolve()
scratch = tempfile.TemporaryDirectory(prefix="am-console-", dir="/tmp")
atexit.register(scratch.cleanup)
base = Path(scratch.name).resolve()
home = base / "isolated"
repo = base / "示例 project"
home.mkdir(mode=0o700)
repo.mkdir()
env = {"HOME": str(home), "AMAZME_NATIVE_HOME": str(home)}
endpoint = dict(v=1, pid=os.getpid(), socket=str(home / "am.sock"), token="x" * 64)
(home / ".amazme-native-v1").touch(mode=0o600)
(home / "endpoint.json").write_text(json.dumps(endpoint))
(home / "endpoint.json").chmod(0o600)
requests = []
sessions = {}
events = {}
failures = []
listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
listener.bind(endpoint["socket"])
Path(endpoint["socket"]).chmod(0o600)
listener.listen(8)


def session(sid, phase="idle"):
    row = dict(id=sid, title="测试会话", folder=str(repo), branch="main",
               run="one", phase=phase, seq=1, preview="", messages=[])
    sessions[sid] = row
    return row


def pending(sid, call):
    state = sessions[sid]
    state["seq"] += 1
    state.update(phase="approval", pending=dict(id=call, name="edit",
                 seal="PRIVATE_" + call, preview="before\n+ after\x1b]52;c;unsafe\x07"))


def handle(req):
    op, sid = req["op"], req["session"]
    requests.append(req)
    if op == "list":
        return dict(status="ok", sessions=[sessions["waiting"]])
    if op == "create":
        assert req["id"] and req["folder"] == str(repo)
        session(sid)
        return dict(status="ok")
    row = sessions[sid]
    if op == "show":
        if events.get(sid):
            row.update(events[sid].pop(0))
            row["seq"] += 1
        if req["after"] == row["seq"]:
            return dict(status="unchanged", seq=row["seq"], run=row["run"])
        view = row.copy()
        history = view.pop("messages")
        return dict(status="ok", view=view, messages=history, seq=row["seq"], branches=["main", "alt"])
    if op == "queue":
        assert sid == "sync" and req["expected"] == row["run"]
        return dict(status="ok", run=row["run"], branches=[row["branch"]],
                    entries=[dict(kind="followup", path="saved", text="队列里的消息")])
    if op == "timeline":
        assert req["after"] == 7
        return dict(status="ok", seq=10, more=True, timeline=[dict(seq=10, branch="main", kind="claim", tool="read")])
    if op == "inspect":
        assert req["call"] == "read" and not req["folder"] and not req["id"]
        assert json.loads(req["text"]) == {"path": "目录/file name.txt", "offset": 18, "limit": 40}
        return dict(status="ok", message="只读\n第二行\x1b[2J", run="a" * 64, seq=20, more=True)
    if op == "resources":
        return dict(status="ok", entries=[dict(kind="skill", path="/skill:review", status="project", text="Check files"),
                                          dict(kind="prompt", path="/prompt:sample", status="profile", text="Example")])
    if op == "expand":
        assert req["text"] == "/skill:review sample"
        return dict(status="ok", message="expanded\npreview")
    if op == "changes" or op == "preview":
        return dict(status="ok", changes=[dict(id=7, path="sample.txt", tool="edit", branch="main")],
                    patch="diff body" if op == "preview" else "")
    assert req["id"]
    row["seq"] += 1
    if op == "withdraw":
        assert sid == "sync" and req["call"] == "saved" and req["expected"] == row["run"]
        row.update(queued=0, drafts=["队列里的消息"])
        return dict(status="ok")
    if op == "send":
        if sid == "sync":
            assert req["branch"] == "side" and req["text"] in ("新分支", "不重放")
            row.update(phase="done", title=req["text"])
            return dict(status="offline" if req["text"] == "不重放" else "ok")
        if req["text"] in ("/skill:review sample", "/prompt:sample one"):
            row.update(phase="done")
            return dict(status="ok")
        if req["text"].startswith("核对快照"):
            assert req["text"].count("文件快照") == 1 and "a" * 64 in req["text"]
            assert "18 │ 只读" in req["text"] and "19 │ 第二行" in req["text"]
            row.update(phase="done")
            return dict(status="ok")
        if req["text"] == "没有附件":
            row.update(phase="done")
            return dict(status="ok")
        assert req["text"] == "stream-test"
        row.update(phase="generating", turn=1)
        answer = "流式🌱完成\n\x1b[2Junsafe\x1b]52;c;paste\x07\u202e"
        events[sid] = [dict(preview="流式🌱"), dict(preview="流式🌱完成"),
                       dict(phase="done", preview="", messages=[
                           dict(seq=5, run="one", role="assistant", text=answer, reasoning="PRIVATE_REASONING")])]
    elif op in ("approve", "deny", "resolve"):
        assert req["call"] == row["pending"]["id"] and req["seal"] == row["pending"]["seal"]
        assert req["expected"] == row["run"]
        row.update(phase="done", pending=None)
    elif op == "pause":
        assert req["expected"] == row["run"] and not req["call"] and not req["text"]
        row.update(phase="paused", pause_id=req["id"])
    elif op == "resume":
        assert row["phase"] == "paused" and req["call"] == row["pause_id"]
        assert req["expected"] == row["run"] and req["text"] == "只读"
        row.update(phase="done", pause_id="")
    elif op == "stop":
        assert req["expected"] == row["run"]
        row.update(phase="stopped")
    elif op == "goal":
        row.update(goal=req["text"])
    elif op == "handoff":
        assert req["expected"] == "main" and req["text"] == "交接说明"
        row.update(branch=req["branch"], phase="idle", context_note="已重置")
    elif op in ("fork", "switch"):
        row.update(branch=req["branch"])
    elif op == "undo":
        assert req["change"] == 7 and req["branch"] == row["branch"]
        pending(sid, "undo")
    elif op == "delegate":
        row.update(phase="done", children=["helper"])
    else:
        raise AssertionError(op)
    return dict(status="ok")


def receive(conn, size):
    data = bytearray()
    while len(data) < size:
        block = conn.recv(size - len(data))
        assert block
        data.extend(block)
    return data


def serve():
    while True:
        try:
            conn, _ = listener.accept()
        except OSError:
            return
        try:
            with conn:
                conn.settimeout(4)
                size = struct.unpack(">I", receive(conn, 4))[0]
                assert 0 < size <= 65536
                msg = json.loads(receive(conn, size))
                assert msg["token"] == endpoint["token"] and msg["request"]["op"] == "agent"
                body = json.dumps(dict(status="ok", flow=handle(msg["request"]["flow"])),
                                  ensure_ascii=False).encode()
                conn.sendall(struct.pack(">I", len(body)) + body)
        except Exception as e:
            failures.append(e)
            return


def run(text, *args, code=0):
    result = subprocess.run([binary, *args], input=text.encode(), cwd=repo, env=env,
                            capture_output=True, timeout=8)
    assert not failures, failures
    assert result.returncode == code, (args, result.returncode, result.stdout[-480:], result.stderr[-200:])
    assert b"\x1b" not in result.stdout and b"PRIVATE_" not in result.stdout
    return result.stdout.decode()


def send(command):
    os.write(master, (command + "\n").encode())


def read_to(marker="› "):
    until = time.monotonic() + 6
    data = bytearray()
    while marker.encode() not in data and time.monotonic() < until:
        if select.select([master], [], [], .1)[0]:
            data.extend(os.read(master, 65536))
    assert not failures, failures
    assert marker.encode() in data and b"\x1b" not in data and b"PRIVATE_" not in data, bytes(data[-500:])
    return data.decode()


def challenge(output):
    assert "+ after" in output
    return re.search(r"批准仅此一次  /approve ([0-9a-f]{8})", output).group(1)


session("waiting")
pending("waiting", "first")
raw_argument = json.dumps({"path": "目录/脚本.txt", "old_text": "before",
                           "new_text": "中" * 4096 + "MID-CHECK\u202e" + "a" * 4096 + "END-CHECK"},
                          ensure_ascii=False)
sessions["waiting"]["pending"]["arguments"] = raw_argument
session("details")
pending("details", "prior")
sessions["details"]["pending"]["arguments"] = raw_argument
session("busy", "generating")
session("pipe_busy", "generating")
session("park", "generating").update(rounds=6)
session("sync", "paused").update(rounds=6, pause_id="p1")
thread = threading.Thread(target=serve, daemon=True)
thread.start()
assert not run("")
assert "/approve" in run("", "--help")
assert "没有待批准" in run("/request\n", code=1)
run(" \r\n/status\n/quit\n")
assert not requests
resources = run("/skills\n/expand /skill:review sample\n")
assert "/skill:review" in resources and "/prompt:sample" in resources and "expanded" in resources
assert not any(r["op"] == "send" for r in requests)
assert "已停止" in run("/stop", "--session", "pipe_busy")
assert "/continue" in run("/pause\n", "--session", "park", code=4)
assert "已完成" in run("/continue 只读\n", "--session", "park")
dump = run("/request\n", "--session", "waiting", code=4)
assert "END-CHECK" in dump and "U+202E" in dump and "批准仅此一次" not in dump
run("/approve 00000000\n", "--session", "waiting", code=4)
assert not any(r["op"] == "approve" for r in requests)
text = run("stream-test\n", "--folder", ".")
assert text.count("流式🌱完成") == 1 and "U+001B" in text and "U+202E" in text, text
assert len([r for r in requests if r["op"] == "send"]) == 1

run("/skill:review sample\n/prompt:sample one\n")
assert [r["text"] for r in requests if r["op"] == "send"][-2:] == ["/skill:review sample", "/prompt:sample one"]

# The first attachment binds the project without sending its path or contents as a title.
start = len(requests)
preview = run('/attach "目录/file name.txt" 18\n/attachments\n/detach\n/attachments\n')
assert "尚未附加文件片段" in preview and preview.count("18 │ 只读") == 2 and "U+001B" in preview
assert [r["op"] for r in requests[start:]] == ["create", "show", "inspect"]
assert not requests[start]["title"] and not requests[start]["text"]
start = len(requests)
run('/attach "目录/file name.txt" 18\n核对快照\n没有附件\n')
assert [r["op"] for r in requests[start:]].count("inspect") == 1
assert [r["text"] for r in requests[start:] if r["op"] == "send"][-1] == "没有附件"

master, slave = pty.openpty()
proc = subprocess.Popen([binary, "--session", "waiting"], stdin=slave, stdout=slave, stderr=slave,
                        env=env, cwd=repo)
os.close(slave)
try:
    summary = read_to()
    assert "/request" in summary and "MID-CHECK" not in summary
    initial = challenge(summary)
    start = len(requests)
    send("/request")
    detail = read_to()
    assert raw_argument.replace("\u202e", "⟦U+202E⟧") in detail and "\u202e" not in detail
    stale = challenge(detail)
    send("/request")
    first = challenge(read_to())
    assert len({initial, stale, first}) == 3
    for old in (initial, stale):
        send("/approve " + old)
        assert "未执行" in read_to()
    assert len(requests) - start >= 2 and all(r["op"] == "show" and not r["id"] for r in requests[start:])
    send("")
    read_to()
    send("/approve")
    assert "未执行" in read_to()
    assert not any(r["op"] == "approve" for r in requests)
    pending("waiting", "replacement")
    send("/approve " + first)
    second = challenge(read_to())
    assert not any(r["op"] == "approve" for r in requests)
    send("/approve " + first)
    assert "未执行" in read_to()
    send("/approve " + second)
    approved = read_to()
    assert "已完成" in approved, approved
    grants = [r for r in requests if r["op"] == "approve"]
    assert len(grants) == 1 and grants[0]["call"] == "replacement"
    send("/request")
    assert "没有待批准" in read_to()
    send("/resume details")
    old = challenge(read_to())
    start = len(requests)
    pending("details", "now")
    sessions["details"]["pending"]["arguments"] = '{"path":"now.txt"}'
    send("/request")
    changed = read_to()
    assert "操作状态有变化" in changed and "END-CHECK" not in changed and "now.txt" not in changed
    send("/request")
    current = read_to()
    assert "now.txt" in current and "END-CHECK" not in current and challenge(current) != old
    send("/approve " + old)
    assert "未执行" in read_to()
    assert all(r["op"] == "show" for r in requests[start:])
    send("/resume waiting")
    assert "已完成" in read_to()
    for cmd, expected in [
        ("/sessions", "测试会话"), ("/goal 测试目标", "测试目标"),
        ("/fork alt 3", "alt"), ("/changes", "sample.txt"),
        ("/preview 7", "diff body"), ("/undo 7", "/approve"),
        ("/deny 不恢复", "已完成"), ("/switch main", "main"),
        ("/delegate 复核", "已完成"), ("/timeline 7", "/timeline 10"),
        ("/handoff summary 交接说明", "已重置")
    ]:
        send(cmd)
        assert expected in read_to(), cmd
    send("/resume busy")
    read_to("生成中")
    send("/stop")
    assert "已停止" in read_to()
    # Desktop resumes a paused run and then changes the question under an
    # unfinished canonical input line. The replacement must not take the answer.
    send("/resume sync")
    assert "已暂停" in read_to()
    events["sync"] = [dict(phase="done", pause_id="")]
    assert "已完成" in read_to()
    start = len(requests)
    assert not select.select([master], [], [], 1.7)[0]
    assert 1 <= len(requests) - start <= 2
    assert all(r["op"] == "show" and r["after"] for r in requests[start:])
    send("/status")
    read_to()
    events["sync"] = [dict(phase="question", question=dict(at=3, call="q", text="原问题"))]
    assert "原问题" in read_to()
    os.write(master, "/answer 旧".encode())
    events["sync"] = [dict(question=dict(at=4, call="q2", text="新问题"))]
    assert "新问题" in read_to()
    send("回答")
    assert "未执行" in read_to()
    assert not any(r["op"] == "answer" for r in requests[start:])

    # A displayed queue item survives streaming refreshes and remains tied
    # to its stable ID. Reconnecting invalidates the old approval short code.
    sessions["sync"].update(question=None, queued=1)
    pending("sync", "check")
    challenge(read_to())
    send("/queue")
    assert "队列里的消息" in read_to()
    send("/withdraw 1")
    prior = challenge(read_to())
    send("/drafts")
    assert "队列里的消息" in read_to()
    (home / "endpoint.json").rename(home / "offline.json")
    assert "[offline]" in read_to()
    send("离线正文")
    assert "未发送" in read_to()
    send("/drafts")
    assert "离线正文" in read_to()
    assert not select.select([master], [], [], 2.8)[0]
    (home / "offline.json").rename(home / "endpoint.json")
    online = read_to()
    assert "已重新连接" in online and challenge(online) != prior
    assert requests[-1]["op"] == "show" and requests[-1]["after"] == 0
    send("/approve " + prior)
    assert "未执行" in read_to()
    assert not any(r["op"] == "approve" for r in requests[start:])

    events["sync"] = [dict(phase="done", pending=None)]
    assert "已完成" in read_to()
    os.write(master, "未提交的".encode())
    events["sync"] = [dict(branch="side", title="桌面切换")]
    assert "会话或分支已变化" in read_to()
    send("草稿")
    assert "未发送" in read_to()
    send("/drafts")
    held = read_to()
    assert "未提交的草稿" in held and "离线正文" in held and "队列里的消息" in held
    assert not any(r["op"] == "send" for r in requests[start:])
    send("/status")
    assert "side" in read_to()
    send("新分支")
    read_to()
    send("不重放")
    assert "回执未知" in read_to()
    assert "已重新连接" in read_to()
    assert [r["text"] for r in requests[start:] if r["op"] == "send"] == ["新分支", "不重放"]
    send("/quit")
    assert proc.wait(timeout=3) == 0
    os.close(master)

    # An explicit session remains selected even when offline at launch. A
    # pipeline returns its existing error instead of becoming a background watcher.
    (home / "endpoint.json").rename(home / "offline.json")
    run("", "--session", "sync", code=3)
    master, slave = pty.openpty()
    proc = subprocess.Popen([binary, "--session", "sync"], stdin=slave, stdout=slave, stderr=slave,
                            env=env, cwd=repo)
    os.close(slave)
    assert "[offline]" in read_to()
    (home / "offline.json").rename(home / "endpoint.json")
    restored = read_to()
    assert "已重新连接" in restored and "side" in restored
    assert requests[-1]["op"] == "show" and requests[-1]["session"] == "sync" and not requests[-1]["after"]
    send("/quit")
    assert proc.wait(timeout=3) == 0
finally:
    if proc.poll() is None:
        proc.kill()
        proc.wait()
    os.close(master)
    listener.close()
assert not failures, failures
print("console socket + PTY passed (private fixture, no provider)")
