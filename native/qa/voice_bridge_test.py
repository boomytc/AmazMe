#!/usr/bin/env python3
"""Offline QA verification for amazme-voice (macOS native audio + Qwen3-ASR / Apple Speech bridge)."""
import json
import os
import stat
import struct
import subprocess
import sys
import tempfile
from pathlib import Path


def write_silence_wav(path: Path, seconds: float = 0.5, sample_rate: int = 16000) -> None:
    frames = int(seconds * sample_rate)
    data_size = frames * 2
    with path.open("wb") as f:
        f.write(b"RIFF")
        f.write(struct.pack("<I", 36 + data_size))
        f.write(b"WAVE")
        f.write(b"fmt ")
        f.write(struct.pack("<IHHIIHH", 16, 1, 1, sample_rate, sample_rate * 2, 2, 16))
        f.write(b"data")
        f.write(struct.pack("<I", data_size))
        f.write(b"\x00" * data_size)


def main() -> None:
    bindir = Path(sys.argv[1]).resolve()
    voice_bin = bindir / "amazme-voice"
    assert voice_bin.is_file(), f"missing {voice_bin}"

    # 1. Verify system-library-only arm64 linkage (zero AppKit/WebKit/external dylibs).
    otool = subprocess.check_output(["/usr/bin/otool", "-L", str(voice_bin)], text=True)
    for line in otool.splitlines()[1:]:
        dep = line.strip().split(" ", 1)[0]
        assert dep.startswith("/System/Library/") or dep.startswith("/usr/lib/"), f"unexpected dylib: {dep}"
        assert "AppKit" not in dep and "WebKit" not in dep and "SwiftUI" not in dep, f"forbidden UI lib: {dep}"

    # 2. Verify probe ignores PI_ROAM_* env vars and reports Apple Speech offline capability.
    env = {k: v for k, v in os.environ.items() if not k.startswith("AMAZME_VOICE_")}
    env["PI_ROAM_VOICE_BIN"] = "/nonexistent/pi-voice"
    probe = json.loads(subprocess.check_output([str(voice_bin), "probe"], env=env, text=True))
    assert probe["qwen_bin"] == "", f"must ignore PI_ROAM_VOICE_BIN: {probe}"
    assert "apple_speech_offline" in probe and "mic_status" in probe

    # 3. Verify priority Qwen3-ASR routing via AMAZME_VOICE_BIN + AMAZME_VOICE_MODEL on a real 16kHz WAV.
    with tempfile.TemporaryDirectory(prefix="amazme-voice-qa-") as td:
        tmp = Path(td)
        wav = tmp / "sample.wav"
        write_silence_wav(wav)
        model = tmp / "qwen3-stub.gguf"
        model.write_bytes(b"GGUF")
        stub = tmp / "qwen3_stub.sh"
        stub.write_text("#!/bin/sh\nprintf '{\"text\":\"完成 百分之二十五 /usr/bin/blood\"}\\n'\n", encoding="utf-8")
        stub.chmod(stub.stat().st_mode | stat.S_IXUSR)

        qenv = dict(env)
        qenv["AMAZME_VOICE_BIN"] = str(stub)
        qenv["AMAZME_VOICE_MODEL"] = str(model)
        p2 = json.loads(subprocess.check_output([str(voice_bin), "probe"], env=qenv, text=True))
        assert p2["qwen_ready"] is True and p2["preferred_engine"] == "qwen3-asr"

        res = json.loads(subprocess.check_output([str(voice_bin), "transcribe-file", str(wav)], env=qenv, text=True))
        assert res["ok"] is True and res["engine"] == "qwen3-asr"
        assert "百分之二十五" in res["text"]

        # 4. Missing file returns structured JSON error with non-zero exit.
        bad = subprocess.run([str(voice_bin), "transcribe-file", str(tmp / "missing.wav")], env=env, capture_output=True, text=True)
        assert bad.returncode != 0
        bad_json = json.loads(bad.stdout.strip())
        assert bad_json["ok"] is False

    print("ok • amazme-voice system-only arm64 linkage, Pi-isolation probe, Qwen3-ASR priority routing and WAV fixture")


if __name__ == "__main__":
    main()
