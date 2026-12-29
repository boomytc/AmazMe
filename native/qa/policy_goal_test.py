#!/usr/bin/python3
"""End-to-end M9 service test: 4-tier policy persistence, audit trail, revocation and restart recovery."""
import json
from pathlib import Path
import sys

from service_test import Lab


def check(bindir):
    with Lab(bindir) as lab:
        r = lab.ask("agent", flow=dict(op="create", id="c1", session="goal-s1", folder=str(lab.folder), title="隔离自治目标"))["flow"]
        assert r["status"] == "ok", r

        # Default policy is ask_each scoped to workspace folder.
        p0 = lab.ask("agent", flow=dict(op="policy", session="goal-s1"))["flow"]
        assert p0["status"] == "ok" and "ask_each" in p0["content"], p0

        # Switch to isolated_auto with budget & round limits.
        grant = {
            "mode": "isolated_auto",
            "allowed_roots": [str(lab.folder)],
            "network_allowed": False,
            "max_cost_micros": 50000,
            "max_rounds": 10,
            "isolated_worktree": True,
            "main_merge_approved": False,
        }
        p1 = lab.ask("agent", flow=dict(op="set_policy", id="pol1", session="goal-s1", text=json.dumps(grant)))["flow"]
        assert p1["status"] == "ok" and "isolated_auto" in p1["content"], p1

        # Out-of-workspace root is denied by service!
        bad_root = lab.ask("agent", flow=dict(op="set_policy", id="pol-bad", session="goal-s1", text=json.dumps({
            "mode": "workspace_auto", "allowed_roots": ["/"]
        })))["flow"]
        assert bad_root["status"] == "denied", bad_root

        # Idempotent replay of set_policy returns the identical receipt!
        p1_dup = lab.ask("agent", flow=dict(op="set_policy", id="pol1", session="goal-s1", text=json.dumps(grant)))["flow"]
        assert p1_dup == p1, (p1_dup, p1)

        # Restart service (SIGKILL) and confirm policy survives durably.
        lab.crash()
        lab.start()
        p2 = lab.ask("agent", flow=dict(op="policy", session="goal-s1"))["flow"]
        assert p2["status"] == "ok" and json.loads(p2["content"])["mode"] == "isolated_auto", p2

        # Instant revocation persists and is audited.
        rev = lab.ask("agent", flow=dict(op="revoke_policy", id="pol2", session="goal-s1"))["flow"]
        assert rev["status"] == "ok" and json.loads(rev["content"])["revoked"] is True, rev
        audit = lab.ask("agent", flow=dict(op="policy_audit", session="goal-s1"))["flow"]
        assert audit["status"] == "ok"
        entries = json.loads(audit["content"])
        assert len(entries) >= 2 and entries[0]["action"] == "revoke_policy", entries
    print("ok • M9 4-tier policy persistence, SIGKILL recovery, revocation and audit trail")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
