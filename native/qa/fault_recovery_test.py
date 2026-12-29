#!/usr/bin/python3
"""Cross-instance conflict, APFS alias and combined fault-recovery QA checks."""

from hashlib import sha256
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import unicodedata

from service_test import Lab


def digest(data):
    return sha256(data).hexdigest()


def ctl_agent(lab, *args, code=0, body=b""):
    proc = subprocess.run([lab.bin / "ctl", "agent", *args], cwd=lab.root, env=lab.env,
                          capture_output=True, input=body, timeout=14)
    assert proc.returncode == code, (args, proc.returncode, proc.stdout[-600:], proc.stderr[:400])
    if proc.stdout:
        return json.loads(proc.stdout.splitlines()[-1])
    return None


def main(bindir):
    if not __debug__:
        raise RuntimeError("QA requires Python assertions")
    with Lab(bindir) as lab_a, Lab(bindir) as lab_b:
        assert lab_a.ep["pid"] != lab_b.ep["pid"]
        assert lab_a.home != lab_b.home

        # 1. Cross-instance private directory isolation.
        assert ctl_agent(lab_a, "create", str(lab_b.home), "--session", "steal", code=1)["status"] == "invalid"
        assert ctl_agent(lab_b, "create", str(lab_a.home), "--session", "steal", code=1)["status"] == "invalid"

        # 2. Shared workspace via APFS NFC vs NFD + case-alias spellings.
        nfc_dir = lab_a.root / unicodedata.normalize("NFC", "café") / "Demo"
        nfc_dir.mkdir(parents=True)
        target = nfc_dir / "notes.md"
        initial = b"initial version\n"
        target.write_bytes(initial)
        nfd_alias = lab_a.root / unicodedata.normalize("NFD", "café") / "demo"
        folder_b = nfd_alias if (sys.platform == "darwin" and nfd_alias.exists() and nfd_alias.samefile(nfc_dir)) else nfc_dir

        created_a = ctl_agent(lab_a, "create", str(nfc_dir), "--session", "sa")
        created_b = ctl_agent(lab_b, "create", str(folder_b), "--session", "sb")
        assert created_a["status"] == "ok" and created_b["status"] == "ok"
        assert created_a["view"]["root"] == created_b["view"]["root"]

        # Both instances prepare concurrent edits against the same base version.
        edit_a = b"written by instance A\n"
        edit_b = b"conflicting write from instance B\n"
        ctl_agent(lab_a, "revise", "sa", "notes.md", digest(initial), "-", "--branch", "main", "--id", "ra", body=edit_a)
        ctl_agent(lab_b, "revise", "sb", "notes.md", digest(initial), "-", "--branch", "main", "--id", "rb", body=edit_b)
        pend_a = ctl_agent(lab_a, "watch", "sa")["view"]
        pend_b = ctl_agent(lab_b, "watch", "sb")["view"]
        assert pend_a["phase"] == "approval" and pend_b["phase"] == "approval"

        # Instance A approves first and publishes cleanly.
        ctl_agent(lab_a, "approve", "sa", pend_a["run"], pend_a["pending"]["id"], "--seal", pend_a["pending"]["seal"])
        done_a = ctl_agent(lab_a, "watch", "sa")["view"]
        assert done_a["phase"] == "done" and target.read_bytes() == edit_a

        # Instance B approves its stale concurrent edit: must fail without overwriting A.
        ctl_agent(lab_b, "approve", "sb", pend_b["run"], pend_b["pending"]["id"], "--seal", pend_b["pending"]["seal"])
        done_b = ctl_agent(lab_b, "watch", "sb")["view"]
        assert done_b["phase"] == "failed" and target.read_bytes() == edit_a
        print("fault-recovery: cross-instance isolation and APFS alias conflict rejection passed", flush=True)

        # 3. Renamed directory before approval dispatch refuses mutation cleanly.
        rename_dir = lab_a.root / "rename-before"
        rename_dir.mkdir()
        rfile = rename_dir / "item.txt"
        rfile.write_bytes(b"v1\n")
        ctl_agent(lab_a, "create", str(rename_dir), "--session", "ren")
        ctl_agent(lab_a, "revise", "ren", "item.txt", digest(b"v1\n"), "-", "--branch", "main", "--id", "rr", body=b"v2\n")
        pend_r = ctl_agent(lab_a, "watch", "ren")["view"]
        assert pend_r["phase"] == "approval"
        moved = lab_a.root / "rename-after"
        rename_dir.rename(moved)
        ctl_agent(lab_a, "approve", "ren", pend_r["run"], pend_r["pending"]["id"], "--seal", pend_r["pending"]["seal"])
        failed_r = ctl_agent(lab_a, "watch", "ren")["view"]
        assert failed_r["phase"] == "failed" and (moved / "item.txt").read_bytes() == b"v1\n"

        # 4. Combined SIGKILL + backup + corrupt DB detection (doctor & service both refuse).
        lab_a.crash()
        maintenance = Path(bindir) / "maintenance"
        backup_dir = lab_a.root / "safe-backup"
        doc = subprocess.run([maintenance, "doctor"], cwd=lab_a.root, env=lab_a.env, capture_output=True, timeout=20)
        assert doc.returncode == 0, (doc.returncode, doc.stdout, doc.stderr)
        bak = subprocess.run([maintenance, "backup", backup_dir], cwd=lab_a.root, env=lab_a.env, capture_output=True, timeout=20)
        assert bak.returncode == 0, (bak.returncode, bak.stdout, bak.stderr)

        # Corrupt session_index in conversations.sqlite while stopped.
        db_file = lab_a.home / "conversations.sqlite"
        conn = sqlite3.connect(str(db_file))
        try:
            conn.execute("DELETE FROM session_index")
            conn.commit()
        finally:
            conn.close()

        bad_doc = subprocess.run([maintenance, "doctor"], cwd=lab_a.root, env=lab_a.env, capture_output=True, timeout=20)
        assert bad_doc.returncode == 5, (bad_doc.returncode, bad_doc.stdout, bad_doc.stderr)
        bad_svc = lab_a.launch()
        try:
            assert bad_svc.wait(timeout=8) != 0
        finally:
            if bad_svc.poll() is None:
                bad_svc.kill()
                bad_svc.wait(timeout=3)

        # Restore into a fresh instance directory and verify clean restart.
        restored = lab_a.root / "restored-home"
        res = subprocess.run([maintenance, "restore", backup_dir, restored], cwd=lab_a.root, env=lab_a.env, capture_output=True, timeout=20)
        assert res.returncode == 0, (res.returncode, res.stdout, res.stderr)
        lab_a.home = restored
        lab_a.env["AMAZME_NATIVE_HOME"] = str(restored)
        lab_a.start()
        shown = ctl_agent(lab_a, "show", "sa")
        assert shown["status"] == "ok" and shown["view"]["phase"] == "done"
        print("fault-recovery: renamed workspace, SIGKILL, corrupt DB refusal and backup restore passed", flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 2 or not Path(sys.argv[1]).is_absolute():
        sys.exit("Usage: python3 native/qa/fault_recovery_test.py /absolute/bin")
    main(sys.argv[1])
