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


MACHO_MAGICS = (
    b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe", b"\xfe\xed\xfa\xce",
    b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca",
    b"\xca\xfe\xba\xbf", b"\xbf\xba\xfe\xca",
)


def verify_picompat_resources(picompat: Path):
    assert picompat.is_dir(), "missing Contents/Resources/picompat"
    manifest = json.loads((picompat / "amazme-plugin.json").read_text(encoding="utf-8"))
    assert manifest["id"] == "amazme.pi-compat"
    pkg = json.loads((picompat / "package.json").read_text(encoding="utf-8"))
    assert pkg["name"] == "@amazme/pi-compat"
    assert (picompat / "package-lock.json").is_file()
    assert (picompat / "src" / "cli.mjs").is_file()
    assert not (picompat / "test").exists()
    assert not (picompat / ".gitignore").exists()
    lock = json.loads((picompat / "package-lock.json").read_text(encoding="utf-8"))
    dev_only_paths = [
        k[len("node_modules/"):] for k, v in lock.get("packages", {}).items()
        if k.startswith("node_modules/") and v.get("dev", False)
    ]
    for entry in picompat.rglob("*"):
        assert not entry.is_symlink(), f"unexpected symlink in picompat: {entry}"
        assert entry.name not in {".DS_Store", ".bin", ".package-lock.json"} and not entry.name.endswith((".log", ".bak")), f"unexpected artifact: {entry}"
        assert not entry.name.endswith(".node"), f"unexpected native addon in picompat: {entry}"
        if entry.is_file():
            with entry.open("rb") as fh:
                head = fh.read(4)
            assert head not in MACHO_MAGICS, f"unexpected Mach-O binary in picompat: {entry}"
    for text_file in [picompat / "amazme-plugin.json", picompat / "package.json", picompat / "package-lock.json", *(picompat / "src").rglob("*")]:
        if text_file.is_file():
            content = text_file.read_text(encoding="utf-8", errors="ignore")
            assert "/Users/" not in content and "/home/" not in content, f"machine path in {text_file}"
    nm = picompat / "node_modules"
    if nm.is_dir():
        for dev_rel in dev_only_paths:
            assert not (nm / dev_rel).exists(), f"dev-only dependency leaked into bundle: {dev_rel}"


def check(source, tmp, static_only=False):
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
    assert {entry.name for entry in (bundle / "Contents/Resources").iterdir()} == {"LICENSE", "AmazMe.icns", "picompat"}
    license_text = (bundle / "Contents/Resources/LICENSE").read_text(encoding="utf-8")
    assert "Earendil Inc." in license_text and "AmazingBoom / AmazMe Contributors" in license_text
    verify_picompat_resources(bundle / "Contents/Resources/picompat")
    for program in code.iterdir():
        assert not program.is_symlink() and os.access(program, os.X_OK)
        assert subprocess.check_output(["/usr/bin/lipo", "-archs", program], text=True).strip() == "arm64"
        linked = subprocess.check_output(["/usr/bin/otool", "-L", program], text=True)
        assert all(row.strip().startswith(("/usr/lib/", "/System/Library/")) for row in linked.splitlines()[1:])
        assert not any(token in linked for token in ("libnode", "/Electron.framework/", "/WebKit.framework/"))
    print("ok • verified arm64 app, twelve helpers with only system libraries, LICENSE and picompat resources", flush=True)
    if static_only:
        return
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
    args = [a for a in sys.argv[1:] if a != "--static"]
    static_only = "--static" in sys.argv[1:]
    with tempfile.TemporaryDirectory(prefix="am-bundle-", dir="/tmp") as folder:
        check(Path(args[0]).resolve(strict=True), Path(folder).resolve(), static_only=static_only)
