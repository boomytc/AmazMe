#!/usr/bin/python3
"""Start the signed app directly without the repository, compiler, Node or a running service."""
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import time

from service_test import until, terminate


def check(source, tmp):
    bundle = tmp / "AmazMe.app"
    if source.suffix == ".zip":
        subprocess.run(["/usr/bin/shasum", "-a", "256", "-c", source.name + ".sha256"],
                       cwd=source.parent, check=True)
        subprocess.run(["/usr/bin/ditto", "-x", "-k", source, tmp], check=True)
    else:
        shutil.copytree(source, bundle, symlinks=True)
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "--deep", bundle], check=True)
    assert (stat.S_IMODE(bundle.stat().st_mode) & 0o755) == 0o755
    assert (stat.S_IMODE((bundle / "Contents/Info.plist").stat().st_mode) & 0o644) == 0o644
    code = bundle / "Contents" / "MacOS"
    app = code / "AmazMe"
    expected = {"AmazMe", "console", "ctl", "service", "model", "scan", "executor", "runner", "gateway", "maintenance", "terminal", "amazme-voice", "amazme-ax"}
    assert {entry.name for entry in code.iterdir()} == expected
    assert {entry.name for entry in (bundle / "Contents/Resources").iterdir()} == {"LICENSE", "AmazMe.icns"}
    for program in code.iterdir():
        assert not program.is_symlink() and os.access(program, os.X_OK)
        assert subprocess.check_output(["/usr/bin/lipo", "-archs", program], text=True).strip() == "arm64"
        linked = subprocess.check_output(["/usr/bin/otool", "-L", program], text=True)
        assert all(row.strip().startswith(("/usr/lib/", "/System/Library/")) for row in linked.splitlines()[1:])
        assert not any(token in linked for token in ("libnode", "/Electron.framework/", "/WebKit.framework/"))
    print("ok • verified arm64 app and twelve helpers with only system libraries", flush=True)
    helper = tmp / "window"
    subprocess.run(["/usr/bin/swiftc", Path(__file__).with_name("window.swift"), "-o", helper], check=True)
    home = tmp / "private profile"
    home.mkdir(mode=0o700)
    env = {"HOME": str(tmp), "AMAZME_NATIVE_HOME": str(home), "PATH": "/usr/bin:/bin",
           "TMPDIR": str(tmp), "LANG": "en_US.UTF-8"}
    for k in ("__CF_USER_TEXT_ENCODING", "USER", "LOGNAME"):
        if k in os.environ:
            env[k] = os.environ[k]

    def ctl(*args):
        p = subprocess.run([code / "ctl", *args], env=env, cwd=tmp,
                           stdout=subprocess.PIPE, timeout=15)
        return json.loads(p.stdout)

    endpoint = home / "endpoint.json"
    pid = None
    try:
        for launch in range(2):
            argv = [app] if launch == 0 else [app, "-psn_0_12345"]
            app_process = subprocess.Popen(argv, stdin=subprocess.DEVNULL,
                                           env=env, cwd=tmp, stdout=subprocess.DEVNULL)
            try:
                prefix = [helper, str(app_process.pid), app]
                subprocess.run([*prefix, "wait"], check=True, stdout=subprocess.DEVNULL)
                until(lambda: endpoint.is_file() and ctl("status")["status"] == "ok", "bundle service")
                current = json.loads(endpoint.read_text())["pid"]
                assert ctl("agent", "list")["sessions"] == []
                if launch:
                    assert pid == current
                pid = current
                time.sleep(0.6)
                subprocess.run([*prefix, "activate"], check=True, stdout=subprocess.DEVNULL)
                subprocess.run([*prefix, "close"], check=True)
                assert app_process.wait(timeout=6) == 0
                assert ctl("status")["status"] == "ok"
            finally:
                terminate(app_process)
    finally:
        if endpoint.exists():
            assert ctl("shutdown")["status"] == "ok"
            assert not endpoint.exists()
    backup = tmp / "offline backup"
    restored = tmp / "recovered profile"

    def offline(*args):
        p = subprocess.run([code / "maintenance", *args], env=env, cwd=tmp,
                           check=True, capture_output=True, timeout=25)
        assert json.loads(p.stdout)["status"] == "ok"

    offline("doctor")
    offline("backup", backup)
    offline("verify", backup)
    offline("restore", backup, restored)
    env["AMAZME_NATIVE_HOME"] = str(restored)
    assert not (restored / "endpoint.json").exists()
    offline("doctor")
    assert not endpoint.exists()
    print("ok • copied bundle launched its own service, reconnected twice and restored an offline copy")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="am-bundle-", dir="/tmp") as folder:
        check(Path(sys.argv[1]).resolve(strict=True), Path(folder).resolve())
