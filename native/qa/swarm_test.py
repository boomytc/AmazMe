#!/usr/bin/python3
"""End-to-end M12 test: dynamic Swarm with dual authors + readonly reviewer,
cursor-paginated shared board, auto-repair 3-cap, late stale rejection,
parent cancel cascade and durable persistence across service SIGKILL/restart."""
import json
from pathlib import Path
import sys

from service_test import Lab


def check(bindir):
    with Lab(bindir) as lab:
        assert lab.ask("agent", flow=dict(op="create", id="c1", session="sw-main", folder=str(lab.folder), title="Swarm 协作"))["flow"]["status"] == "ok"

        run = {
            "swarm_id": "sw-alpha", "sid": "sw-main", "goal_id": "goal-1", "status": "running",
            "members": [
                {"name": "author-a", "role": "writer", "writes": True, "model_ref": "anthropic:claude-sonnet-4-5",
                 "worktree": str(lab.root / "wt-a"), "reviewer": "rev-1", "status": "running"},
                {"name": "author-b", "role": "writer", "writes": True, "model_ref": "openai:gpt-5",
                 "worktree": str(lab.root / "wt-b"), "reviewer": "rev-1", "depends_on": ["author-a"], "status": "running"},
                {"name": "rev-1", "role": "reviewer", "writes": False, "model_ref": "deepseek:deepseek-flash", "status": "running"},
            ]
        }
        r = lab.ask("agent", flow=dict(op="swarm_create", id="sc1", session="sw-main", text=json.dumps(run)))["flow"]
        assert r["status"] == "ok", r
        # Idempotent replay returns identical receipt; cross-session overwrite with same swarm_id is blocked!
        assert lab.ask("agent", flow=dict(op="swarm_create", id="sc1", session="sw-main", text=json.dumps(run)))["flow"] == r
        assert lab.ask("agent", flow=dict(op="create", id="c2", session="sw-other", folder=str(lab.folder), title="另一会话"))["flow"]["status"] == "ok"
        hijack = lab.ask("agent", flow=dict(op="swarm_create", id="sc-hijack", session="sw-other", text=json.dumps(run)))["flow"]
        assert hijack["status"] == "conflict", hijack
        # Spoofed post from non-member is denied!
        spoof = lab.ask("agent", flow=dict(op="swarm_post", id="sp-bad", session="sw-main", text=json.dumps({
            "swarm_id": "sw-alpha", "sender": "impostor", "channel": "@all", "body": "forged"
        })))["flow"]
        assert spoof["status"] == "denied", spoof

        # Post 25 board entries to verify 20-item cursor pagination!
        for i in range(25):
            post = {"swarm_id": "sw-alpha", "sender": "author-a", "channel": "@all", "body": f"msg-{i}"}
            pr = lab.ask("agent", flow=dict(op="swarm_post", id=f"sp-{i}", session="sw-main", text=json.dumps(post)))["flow"]
            assert pr["status"] == "ok", pr
        p1 = lab.ask("agent", flow=dict(op="swarm_board", session="sw-main", call="sw-alpha", after=0))["flow"]
        assert p1["status"] == "ok" and p1["more"] is True and len(json.loads(p1["content"])) == 20, p1
        p2 = lab.ask("agent", flow=dict(op="swarm_board", session="sw-main", call="sw-alpha", after=p1["next"]))["flow"]
        assert p2["status"] == "ok" and p2["more"] is False and len(json.loads(p2["content"])) == 5, p2

        # 3 auto-repairs succeed + 4th hits paused_repair_cap; stale report rejected!
        for v in (1, 2, 3):
            rv = lab.ask("agent", flow=dict(op="swarm_review", id=f"rv-{v}", session="sw-main", text=json.dumps({
                "swarm_id": "sw-alpha", "reviewer": "rev-1", "target": "author-a", "version": v, "verdict": "changes", "note": f"fix-{v}"
            })))["flow"]
            assert rv["status"] == "ok" and rv["verification"] == "ok", rv
        stale = lab.ask("agent", flow=dict(op="swarm_review", id="rv-stale", session="sw-main", text=json.dumps({
            "swarm_id": "sw-alpha", "reviewer": "rev-1", "target": "author-a", "version": 1, "verdict": "approved", "note": "late"
        })))["flow"]
        assert stale["status"] == "stale", stale
        cap = lab.ask("agent", flow=dict(op="swarm_review", id="rv-4", session="sw-main", text=json.dumps({
            "swarm_id": "sw-alpha", "reviewer": "rev-1", "target": "author-a", "version": 4, "verdict": "changes", "note": "cap"
        })))["flow"]
        assert cap["status"] == "ok" and cap["verification"] == "paused_repair_cap", cap

        # Survives SIGKILL + restart, then parent cancel cascades to all members.
        lab.crash()
        lab.start()
        shown = lab.ask("agent", flow=dict(op="swarm_show", session="sw-main", call="sw-alpha"))["flow"]
        assert shown["status"] == "ok" and json.loads(shown["content"])["status"] == "paused", shown
        can = lab.ask("agent", flow=dict(op="swarm_cancel", id="can1", session="sw-main", call="sw-alpha"))["flow"]
        assert can["status"] == "ok"
        members = json.loads(can["content"])["members"]
        assert all(m["status"] == "cancelled" for m in members), members
    print("ok • M12 dynamic Swarm, 20-item cursor board, 3-repair cap, stale rejection, cancel cascade and durable restart")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
