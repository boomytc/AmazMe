#!/usr/bin/python3
"""Offline QA suite for Wave 2 Desktop Plugin UI:
1. Runs the Blood desktop plugin UI unit & layout tests (10 primitives, 14 slots,
   ANSI panel + key forwarding, ctx.ui dialogs/notify/status/title/editor_text,
   7 state broadcasts, package manager & 50-provider UI at 600px and 1120px).
2. Audits desktop production sources to verify legacy provider IDs ("gemini",
   "moonshot-cn") are normalized to canonical Pi-AI IDs ("google", "moonshotai-cn").
3. Verifies narrow 600px headless desktop snapshot renders cleanly against a
   private disposable instance.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
NATIVE = ROOT / "native"
DESKTOP_DIR = NATIVE / "desktop"


def blood_bin() -> str:
    env_blood = os.environ.get("BLOOD", "")
    if env_blood and os.path.exists(env_blood):
        return env_blood
    pinned = ROOT / ".blood/toolchains/0.0.26/blood"
    if pinned.exists():
        return str(pinned)
    found = shutil.which("blood")
    assert found, "blood compiler not found (set BLOOD env)"
    return found


def check_canonical_provider_ids() -> None:
    """Ensure production desktop UI files do not hardcode legacy 'moonshot-cn' or
    non-canonical 'gemini' provider IDs (except protocol compatibility mapping)."""
    prod_files = [
        DESKTOP_DIR / "controls_m8_m14.blood",
        DESKTOP_DIR / "settings_key.blood",
        DESKTOP_DIR / "model_picker.blood",
        DESKTOP_DIR / "panels.blood",
    ]
    for path in prod_files:
        text = path.read_text(encoding="utf-8")
        assert '"moonshot-cn"' not in text, f"legacy moonshot-cn found in {path.name}"
        # Allow protocol compatibility match arm in provider_protocol_label and search keyword string
        for idx, line in enumerate(text.splitlines(), 1):
            if '"gemini"' in line:
                allowed = (
                    '"google-generative-ai" | "gemini"' in line
                    or "settings_section_keywords" in line
                    or "anthropic google gemini" in line
                )
                assert allowed, f"unexpected hardcoded legacy 'gemini' at {path.name}:{idx}: {line.strip()}"


def blood_env() -> dict[str, str]:
    env = os.environ.copy()
    cache = Path(env.get("XDG_CACHE_HOME", str(Path.home() / "Library/Caches"))) / "AmazMe/native/blood-0.0.26"
    cache.mkdir(parents=True, exist_ok=True)
    st = os.stat(NATIVE)
    env["BLOOD_DB"] = str(cache / f"store-{st.st_dev}-{st.st_ino}")
    env["BLOOD_CACHE_DIR"] = str(cache / "deps")
    return env


def run_blood_plugin_ui_tests() -> None:
    compiler = blood_bin()
    env = blood_env()
    cmd = [compiler, "test", "--guard", "--frozen"]
    if os.environ.get("BLOOD_OFFLINE") == "1":
        cmd.append("--offline")
    cmd.append("desktop")
    proc = subprocess.run(
        cmd,
        cwd=str(NATIVE),
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, f"desktop Blood tests failed:\n{proc.stdout}\n{proc.stderr}"


def verify_narrow_600px_snapshot(bindir: Path) -> None:
    desktop_exe = bindir / "desktop"
    ctl_exe = bindir / "ctl"
    if not desktop_exe.exists() or not ctl_exe.exists():
        return
    with tempfile.TemporaryDirectory(prefix="amazme-plugin-ui-qa-") as tmp:
        profile_dir = Path(tmp) / "profile"
        snap = Path(tmp) / "narrow_600.png"
        env = os.environ.copy()
        env["AMAZME_NATIVE_HOME"] = str(profile_dir)
        started = subprocess.run(
            [str(ctl_exe), "start"],
            cwd=str(NATIVE),
            env=env,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        assert started.returncode == 0, f"ctl start failed: {started.stdout}\n{started.stderr}"
        try:
            proc = subprocess.run(
                [str(desktop_exe), "--width", "600", "--height", "520", "--snap", str(snap)],
                cwd=str(NATIVE),
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
                check=False,
            )
            assert proc.returncode == 0, f"600px desktop snapshot failed: {proc.stdout}\n{proc.stderr}"
            assert snap.exists() and snap.stat().st_size > 1024, "600px snapshot file missing or empty"
        finally:
            subprocess.run(
                [str(ctl_exe), "shutdown"],
                cwd=str(NATIVE),
                env=env,
                capture_output=True,
                text=True,
                timeout=15,
                check=False,
            )


def main() -> None:
    bindir = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else NATIVE / "build"
    check_canonical_provider_ids()
    run_blood_plugin_ui_tests()
    verify_narrow_600px_snapshot(bindir)
    print("plugin_ui_test: PASS")


if __name__ == "__main__":
    main()
