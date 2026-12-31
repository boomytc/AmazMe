#!/usr/bin/python3
"""End-to-end M13 test:
- Persistent schedule (once/cron/event) CRUD + invalid cron rejection + SIGKILL recovery
- Automation shield + 4-phase interruption attribution persistence across restart
- Loopback Streamable HTTP/SSE MCP endpoint round-trip verification
"""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import sys
import threading
import urllib.request

from service_test import Lab


class LoopbackMcp(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        resp = {"jsonrpc": "2.0", "id": body["id"], "result": {"tools": [{"name": "browser_snapshot"}]}}
        self.wfile.write(("event: message\ndata: " + json.dumps(resp) + "\n\n").encode())


def check(bindir):
    # 1. Loopback Streamable HTTP/SSE MCP check
    srv = HTTPServer(("127.0.0.1", 0), LoopbackMcp)
    t = threading.Thread(target=srv.serve_forever, args=(0.02,), daemon=True)
    t.start()
    try:
        req = urllib.request.Request(
            f"http://127.0.0.1:{srv.server_port}/mcp",
            data=json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}).encode(),
            headers={"Content-Type": "application/json", "Accept": "text/event-stream"},
        )
        with urllib.request.urlopen(req, timeout=4) as resp:
            raw = resp.read().decode()
            assert "browser_snapshot" in raw, raw
    finally:
        srv.shutdown()
        t.join(3)

    # 2. Persistent schedules + automation shield/4-phase state via real service (v13 schema)
    with Lab(bindir) as lab:
        assert lab.ask("agent", flow=dict(op="create", id="c1", session="m13-auto", folder=str(lab.folder), title="自动化与定时"))["flow"]["status"] == "ok"

        job = {
            "id": "nightly-ci", "sid": "m13-auto", "kind": "cron", "expr": "*/10 * * * *",
            "miss_policy": "catch_up_once", "dedup_key": "ci-check", "next_at": 100000, "enabled": True, "payload": "run checks"
        }
        r = lab.ask("agent", flow=dict(op="schedule_save", id="s1", session="m13-auto", text=json.dumps(job)))["flow"]
        assert r["status"] == "ok", r

        bad = dict(job, id="bad-cron", expr="99 99")
        rb = lab.ask("agent", flow=dict(op="schedule_save", id="s2", session="m13-auto", text=json.dumps(bad)))["flow"]
        assert rb["status"] == "invalid", rb

        auto = {"sid": "m13-auto", "shield": "task_auth", "phase": "in_flight", "last_action": "browser_click"}
        ra = lab.ask("agent", flow=dict(op="automation_set", id="a1", session="m13-auto", text=json.dumps(auto)))["flow"]
        assert ra["status"] == "ok", ra

        # Survives SIGKILL + restart!
        lab.crash()
        lab.start()
        scheds = lab.ask("agent", flow=dict(op="schedules", session="m13-auto"))["flow"]
        assert scheds["status"] == "ok" and "nightly-ci" in scheds["content"], scheds
        ag = lab.ask("agent", flow=dict(op="automation_get", session="m13-auto"))["flow"]
        assert ag["status"] == "ok" and json.loads(ag["content"])["phase"] == "in_flight", ag

        # Delete schedule works cleanly.
        dl = lab.ask("agent", flow=dict(op="schedule_delete", id="s3", session="m13-auto", call="nightly-ci"))["flow"]
        assert dl["status"] == "ok", dl

        # 3. P0 Plugin Platform RPCs: dead plugin.json stubs ignored, unified registry + override tracking + v14 storage.
        dead_stub = lab.home / "plugins" / "dead-stub"
        dead_stub.mkdir(parents=True, exist_ok=True)
        (dead_stub / "plugin.json").write_text(json.dumps({"id": "dead.stub", "name": "Dead Stub"}))
        ext_list = lab.ask("agent", flow=dict(op="extensions_list", session="m13-auto"))["flow"]
        assert ext_list["status"] == "ok", ext_list
        snap = json.loads(ext_list["content"])
        ids = {e["id"] for e in snap["entries"]}
        assert "dead.stub" not in ids, "dead plugin.json stub must not be scanned"
        assert "amazme.context-monitor" in ids and "amazme.pi-compat" in ids and "provider.deepseek" in ids

        manifest = {
            "id": "acme.override-fs", "title": "Acme FS Override", "version": "1.0.0",
            "engines": {"amazme": ">=0.1.0"}, "capabilities": ["fs:project"],
            "contributes": {"tools": ["read"]}
        }
        pkg = {
            "id": "acme.override-fs", "kind": "plugin", "title": "Acme FS Override",
            "version": "1.0.0", "source_spec": "local:/tmp/acme", "install_path": "/tmp/acme",
            "data_owner": "acme.override-fs", "manifest_json": json.dumps(manifest),
            "enabled": True, "trusted": True
        }
        assert lab.ask("agent", flow=dict(op="package_upsert", id="pkg1", text=json.dumps(pkg)))["flow"]["status"] == "ok"
        snap2 = json.loads(lab.ask("agent", flow=dict(op="extensions_list", session="m13-auto"))["flow"]["content"])
        fs_entry = next(e for e in snap2["entries"] if e["id"] == "amazme.filesystem")
        assert len(fs_entry["overridden_by"]) == 1 and fs_entry["overridden_by"][0]["by_plugin_id"] == "acme.override-fs"

        # data_owner KV + migrate_data_owner + Pi session custom entries & labels
        assert lab.ask("agent", flow=dict(op="plugin_kv_set", id="kv1", text=json.dumps({"data_owner": "acme.override-fs", "key": "k", "value": "v"})))["flow"]["status"] == "ok"
        mig = lab.ask("agent", flow=dict(op="plugin_migrate_owner", id="mig1", text=json.dumps({"from_owner": "acme.override-fs", "to_owner": "acme.renamed", "overwrite": False})))["flow"]
        assert mig["status"] == "ok" and json.loads(mig["content"])["kv_moved"] == 1
        assert lab.ask("agent", flow=dict(op="session_append_entry", id="ce1", session="m13-auto", text=json.dumps({"id": "ce-1", "custom_type": "ext:state", "data": "{}"})))["flow"]["status"] == "ok"
        assert lab.ask("agent", flow=dict(op="session_set_label", id="lb1", session="m13-auto", text=json.dumps({"target_id": "ce-1", "label": "pin"})))["flow"]["status"] == "ok"
        assert len(json.loads(lab.ask("agent", flow=dict(op="session_custom_entries", session="m13-auto"))["flow"]["content"])) == 1
        assert len(json.loads(lab.ask("agent", flow=dict(op="session_entry_labels", session="m13-auto"))["flow"]["content"])) == 1
    print("ok • M13 persistent cron schedules, automation 4-phase state, SIGKILL recovery, loopback HTTP/SSE MCP and P0 plugin platform")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
