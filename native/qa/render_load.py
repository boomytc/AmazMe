"""Offline macOS desktop benchmark. Run python3 -B native/qa/render_load.py.

Requires the pinned Blood compiler and a populated lockfile cache. No live
window, clipboard, screen capture, client, service, or provider. Keep the
offscreen readback in the timings. It can synchronize CPU and GPU work, so
these stages are host wall times, not a GPU profile or display latency.
"""
from collections import defaultdict
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from offline import DISABLED, NATIVE


def build(temp):
    workspace = (NATIVE / "workspace.blood").read_text()
    version = re.search(r'toolchain:\s*"([^"]+)"', workspace)[1]
    pinned = NATIVE.parent / ".blood/toolchains" / version / "blood"
    blood = Path(os.environ.get("BLOOD", pinned)).resolve(strict=True)
    src = temp / "src"
    src.mkdir()
    for f in ("workspace.blood", "package.lock"):
        shutil.copyfile(NATIVE / f, src / f)
    members = re.search(r"members:\s*\[([^\]]+)\]", workspace)[1]
    for name in re.findall(r'"([a-z0-9_]+)"', members):
        (src / name).mkdir()
        for f in (NATIVE / name).glob("*.blood"):
            if name != "vault" or f.name == "package.blood":
                shutil.copyfile(f, src / name / f.name)
    (src / "vault/keychain.blood").write_text(DISABLED)
    # Keep shared type declarations from main.blood. Replace the entire entry
    # point so even a missing or malformed fixture cannot launch the app.
    main = src / "desktop/main.blood"
    prefix, marker, _ = main.read_text().partition("pub fn main()")
    if not marker:
        raise RuntimeError("Desktop entry changed")
    main.write_text(prefix)
    shutil.copyfile(Path(__file__).with_suffix(".blood"), src / "desktop/render_load.blood")

    default = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / "Library/Caches"))
    pkgs = Path(os.environ.get("BLOOD_CACHE_DIR", default / f"AmazMe/native/blood-{version}/deps")) / "v1/pkgs"
    local = temp / "cache/v1/pkgs"
    local.mkdir(parents=True)
    for digest in re.findall(r'hash: "blake3:([a-f0-9]{64})"', (src / "package.lock").read_text()):
        shutil.copytree(pkgs / digest, local / digest, symlinks=True)
    for f in pkgs.iterdir():
        if re.fullmatch(r"\.(git|tag|ws)-[a-f0-9]{64}", f.name):
            shutil.copyfile(f, local / f.name)
    if (pkgs / "ffi-symbols").exists():
        shutil.copytree(pkgs / "ffi-symbols", local / "ffi-symbols")
    env = dict(PATH="/usr/bin:/bin:/Library/Developer/CommandLineTools/usr/bin", HOME=str(temp), TMPDIR=str(temp),
               BLOOD_DB=str(temp / "db"), BLOOD_CACHE_DIR=str(temp / "cache"), BLOOD_THREADS="3", BLOOD_JOBS="3",
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null", GIT_TERMINAL_PROMPT="0")
    for args in (["pkg", "fetch", "--offline", "--frozen"], ["load", ".", "--frozen"],
                 ["build", "desktop.main", "--offline", "--frozen", "-o", temp / "probe"]):
        subprocess.run([blood, *args], cwd=src, env=env, stdout=sys.stderr, timeout=300, check=True)
    return env


def report(lines):
    rows = defaultdict(list)
    setups = {}
    for line in lines.splitlines():
        group, action, *values = line.split()
        if group == "setup":
            count, size, prepare = map(int, values)
            setups[action] = (count, size, prepare)
        else:
            nodes, event, scene, present, readback = map(int, values)
            total = event + scene + present + readback
            rows[group, action].append((total, event, scene, present, readback, nodes))
    expected = {(s, action) for s in ("short", "loaded") for action in ("zh", "en", "stop")}
    if set(rows) != expected or any(len(v) != 100 for v in rows.values()) or setups["loaded"][1] != 120 * 1024:
        raise RuntimeError("Incomplete benchmark")
    print("Headless 1120x760 @1x, 100 samples each after 8 warm-up commits.")
    print("Committed text / local Cmd+. only. Excludes OS input, persistence, IPC and display.")
    print("Times in ms, total includes synchronous readback. Host stages may wait for the GPU.")
    for group, (count, size, prepare) in setups.items():
        print(f"{group}: {count} rows, {size} preview bytes, one-time fixture setup {prepare / 1e6:.3f} ms")
    print("case    event  total_p50   p95     max    event/scene/present/readback p50   peak_nodes")
    for (group, action), samples in rows.items():
        total, *stages, nodes = [sorted(col) for col in zip(*samples)]
        median = " / ".join(f"{s[49] / 1e6:.3f}" for s in stages)
        print(f"{group:7} {action:5} {total[49] / 1e6:8.3f} {total[94] / 1e6:7.3f} {total[-1] / 1e6:7.3f}"
              f"     {median}            {nodes[-1]}")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="am-render-") as directory:
        root = Path(directory).resolve()
        environment = build(root)
        result = subprocess.run([root / "probe"], cwd=root, env=environment, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, text=True, timeout=120)
        if result.returncode:
            checks = {2: "feed size", 3: "headless GPU", 4: "initial frame", 5: "editor", 6: "focus",
                      7: "readback or node bound", 8: "virtual list", 9: "target control", 10: "pixel change",
                      11: "stop command", 12: "stop reset", 13: "draft", 14: "sample output"}
            raise RuntimeError(f"Render probe failed ({checks.get(result.returncode, result.returncode)})")
        report(result.stdout)
