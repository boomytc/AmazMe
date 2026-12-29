"""Run synthetic agentdb work in a disposable workspace. No UI, model or service.

From the checkout: python3 native/qa/durable_load.py
Use BLOOD to select the repository's pinned compiler. This optional benchmark
does not set pass/fail limits on hardware-dependent latency.
"""
import json
import math
import os
from contextlib import closing
from pathlib import Path
import re
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import threading

NATIVE = Path(__file__).resolve().parents[1]
MIB = 1024 ** 2


def build(temp):
    version = re.search(r'toolchain:\s*"([^"]+)"', (NATIVE / "workspace.blood").read_text())[1]
    pinned = NATIVE.parent / ".blood" / "toolchains" / version / "blood"
    blood = shutil.which(os.environ.get("BLOOD", str(pinned))) or shutil.which("blood")
    if not blood:
        raise SystemExit(f"Set BLOOD to the Blood {version} compiler")
    for name in ("home", "tmp", "cache", "source", "data"):
        (temp / name).mkdir()
    source = temp / "source"
    (source / "workload").mkdir()
    env = {
        "HOME": str(temp / "home"), "TMPDIR": str(temp / "tmp"), "PATH": os.environ["PATH"],
        "BLOOD_DB": str(temp / "db"), "XDG_CACHE_HOME": str(temp / "cache"),
        "BLOOD_THREADS": "3", "BLOOD_JOBS": "3", "GIT_TERMINAL_PROMPT": "0",
    }
    for name in ("agent", "agentcore", "agentdb"):
        shutil.copytree(NATIVE / name, source / name)
    (source / "workspace.blood").write_text(
        'Workspace { toolchain: "' + version + '", members: ["agent","agentcore","agentdb","workload"] }\n'
    )
    locked = re.search(r'LockedDep\s*\{\s*name:\s*"bsqlite".*?\n    \}', (NATIVE / "package.lock").read_text(), re.S)
    if not locked:
        raise RuntimeError("Missing locked bsqlite revision")
    (source / "package.lock").write_text("Lock {\n  deps: [\n    " + locked[0] + "\n  ]\n}\n")
    (source / "workload/package.blood").write_text('''Package {
    name: "workload"
    version: "0.1.0"
    entry: "workload.main"
    caps: [.Fs, .Clock, .Stdio, .Env]
    deps: [
        Dep { name: "agent" }
        Dep { name: "agentdb", caps: [.Clock, .Fs, .Stdio] }
        Dep { name: "bsqlite", source: .Blood, caps: [.Clock, .Fs, .Stdio] }
    ]
}
''')
    shutil.copyfile(Path(__file__).with_suffix(".blood"), source / "workload/main.blood")
    for args in (["pkg", "fetch"], ["load", "."], ["build", "workload.main", "--frozen", "-o", temp / "probe"]):
        subprocess.run([blood, *args], cwd=source, env=env, check=True, stdout=sys.stderr, timeout=300)
    return dict(env, AMAZME_LOAD="synthetic")


def sample(temp, env, stage):
    folder = temp / "data"
    proc = subprocess.Popen([temp / "probe", stage], cwd=folder, env=env, text=True,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    watchdog = threading.Timer(300, proc.kill)
    watchdog.start()
    rows, peak_rss, peak_files = {}, 0, 0
    try:
        for line in proc.stdout:
            label, *fields = line.split()
            rows.setdefault(label, []).append(tuple(map(int, fields)))
            if len(rows[label]) % 16 == 1:
                rss = subprocess.run(["/bin/ps", "-o", "rss=", "-p", str(proc.pid)],
                                     capture_output=True, text=True).stdout.strip()
                peak_rss = max(peak_rss, int(rss or 0))
            try:
                peak_files = max(peak_files, sum(f.stat().st_size for f in folder.iterdir()))
            except FileNotFoundError:
                pass  # A sidecar can disappear during the final checkpoint.
            if label == "barrier" and stage == "exercise":
                proc.kill()
                break
        expected = -signal.SIGKILL if "barrier" in rows else 0
        if proc.wait(5) != expected or (stage == "exercise") != ("barrier" in rows):
            raise RuntimeError(f"Failed {stage} or missed its barrier")
    finally:
        watchdog.cancel()
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        proc.stdin.close()
        proc.stdout.close()
    print(f"{stage}: open {rows['open'][0][1]/1e6:.2f} ms, sampled process RSS {peak_rss/1024:.1f} MiB,"
          f" database + sidecars peak {peak_files/MIB:.2f} MiB, main file {(folder / 'synthetic.sqlite').stat().st_size/MIB:.2f} MiB")
    return rows


def timings(label, rows, operations):
    stats = {}
    for i, key in enumerate(operations.split(), start=1):
        values = sorted(r[i] for r in rows)
        stats[key] = [round(values[math.ceil(p*len(rows))-1]/1e6, 3) for p in (0.5, 0.95)]
    print(label, len(rows), json.dumps(stats))


def main():
    print("Synthetic agentdb workload. Timings in ms [p50, p95]. No UI, service, worker or provider latency.")
    with tempfile.TemporaryDirectory(prefix="amazme-synthetic-") as folder:
        temp = Path(folder)
        env = build(temp)
        turns = sample(temp, env, "seed")["turn"]
        timings("first turns", turns[:100], "submit claim complete")
        timings("last turns", turns[-100:], "submit claim complete")
        print("1,000 turns, active database seconds", round(sum(sum(r[1:]) for r in turns)/1e9, 2))
        run = sample(temp, env, "exercise")
        timings("32 messages", run["read"], "latest oldest unchanged")
        print("all 2,000 messages / 3,001 events / fork (ms)", [round(n/1e6, 2) for n in run["scan"][0][1:]])
        timings("durable stop", run["stop"], "stop late_receipt")
        for fanout in (1, 8):
            rows = run[f"stream{fanout}"]
            for label, section in (("first 40 KiB", rows[:40]), ("last 40 KiB", rows[-40:])):
                timings(f"{fanout} streams, {label}", section, "all_writes show list")
        for _ in range(2):
            if sample(temp, env, "recover")["recovered"][0][0] != 8:
                raise RuntimeError("Missing interrupted members")
        path = temp / "data/synthetic.sqlite"
        # Both reopens have exited. Only treat the file as immutable after
        # checking that no committed data can still reside in a WAL.
        wal = path.with_name(path.name + "-wal")
        if wal.exists() and wal.stat().st_size:
            raise RuntimeError("Final checkpoint left a non-empty WAL")
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
            if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)] or db.execute("PRAGMA foreign_key_check").fetchall():
                raise RuntimeError("Database consistency check failed")
        print("8 interrupted 120 KiB previews recovered twice. No automatic retries. Integrity and foreign keys passed.")


if __name__ == "__main__":
    main()
