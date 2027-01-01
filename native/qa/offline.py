"""One disposable, offline Blood build shared by the cross-client scenarios."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

QA = Path(__file__).resolve().parent
NATIVE = QA.parent
MANIFEST = """Package {{
    name: "{name}"
    version: "0.1.0"
    entry: "{name}.main"
    caps: [.Env, .Fs, .Clock, .Stdio{random}]{ffi}
    deps: [
        Dep {{ name: "agent" }}
        Dep {{ name: "agentdb", caps: [.Fs, .Clock, .Stdio] }}
        Dep {{ name: "bsqlite", source: .Blood, caps: [.Fs, .Clock, .Stdio] }}{project}
    ]
}}
"""
DISABLED = """namespace vault
@derive(std.Json, Eq)
pub struct OAuthCredential {
    pub access_token: str = ""
    pub refresh_token: str = ""
    pub expires_at_ms: u64 = 0
    pub token_type: str = "Bearer"
    pub scope: str = ""
    pub account_id: str = ""
    pub api_key: str = ""
    pub extra_json: str = ""
}
pub fn read() -> Option<str> needs { std.sys.Process } { .None }
pub fn read_provider(_provider: str) -> Option<str> needs { std.sys.Process } { .None }
pub fn save(_key: str) -> bool needs { std.sys.Process } { false }
pub fn save_provider(_provider: str, _key: str) -> bool needs { std.sys.Process } { false }
pub fn delete_provider(_provider: str) -> bool needs { std.sys.Process } { false }
pub fn read_oauth(_provider: str) -> Option<OAuthCredential> needs { std.sys.Process } { Vec.new<OAuthCredential>().get_cloned(0) }
pub fn save_oauth(_provider: str, _cred: OAuthCredential) -> bool needs { std.sys.Process } { false }
pub fn delete_oauth(_provider: str) -> bool needs { std.sys.Process } { false }
pub fn valid(_key: str) -> bool { false }
pub fn valid_provider(_provider: str) -> bool { false }
pub fn valid_oauth(_cred: OAuthCredential) -> bool { false }
pub fn canonical_provider(provider: str) -> str { provider.clone() }
pub fn legacy_aliases(_provider: str) -> Vec<str> { [] }
pub fn lookup_candidates(provider: str) -> Vec<str> { [provider.clone()] }
"""


def build_env(stage, version, lock):
    """Give private builds only the locked dependency contents, with no network fallback."""
    default = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / "Library/Caches"))
    packages = Path(os.environ.get("BLOOD_CACHE_DIR", default / f"AmazMe/native/blood-{version}/deps")) / "v1/pkgs"
    cache = stage / "cache/v1/pkgs"
    cache.mkdir(parents=True)
    digests = set(re.findall(r'hash: "blake3:([0-9a-f]{64})"', lock))
    if not digests or any(not (packages / digest).is_dir() for digest in digests):
        raise RuntimeError("Locked packages not available. Run ./start.sh check to populate the cache.")
    for digest in digests:
        shutil.copytree(packages / digest, cache / digest, symlinks=True)
    for f in packages.iterdir():
        if re.fullmatch(r"\.(git|tag|ws)-[a-f0-9]{64}", f.name):
            shutil.copyfile(f, cache / f.name)
    if (packages / "ffi-symbols").exists():
        shutil.copytree(packages / "ffi-symbols", cache / "ffi-symbols")
    return dict(PATH="/usr/bin:/bin:/Library/Developer/CommandLineTools/usr/bin", HOME=str(stage),
                TMPDIR=str(stage), BLOOD_DB=str(stage / "db"), BLOOD_CACHE_DIR=str(stage / "cache"),
                BLOOD_JOBS="3", BLOOD_THREADS="3", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
                GIT_TERMINAL_PROMPT="0")


def build(dest, kinds=("pause",)):
    """Compile only a private fixture. No repository or normal build output writes."""
    if not kinds or not set(kinds).issubset({"pause", "review", "plan"}):
        raise ValueError("Unknown offline fixture")
    dest = Path(dest).resolve()
    if dest.exists():
        raise ValueError("Choose a new directory under a private temporary directory")
    source = (NATIVE / "workspace.blood").read_text()
    version = re.search(r'toolchain:\s*"([^"]+)"', source)[1]
    compiler = Path(os.environ.get("BLOOD", NATIVE.parent / ".blood/toolchains" / version / "blood")).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="offline-build-", dir=dest.parent) as stage:
        stage = Path(stage)
        work = stage / "src"
        work.mkdir()
        members = re.search(r"members:\s*\[([^\]]+)\]", source).group(1)
        for member in re.findall(r'"([a-z0-9_]+)"', members):
            (work / member).mkdir()
            for f in (NATIVE / member).iterdir():
                if not f.is_file() or f.suffix not in (".blood", ".c", ".h", ".m"):
                    continue
                if member != "vault" or f.name == "package.blood":
                    shutil.copyfile(f, work / member / f.name)
        (work / "vault/keychain.blood").write_text(DISABLED)
        targets = []
        for kind in kinds:
            target = kind + "seed"
            seed = work / target
            seed.mkdir()
            shutil.copyfile(QA / (kind + "_seed.blood"), seed / "main.blood")
            review = kind == "review"
            manifest = MANIFEST.format(
                name=target, random=", .Random" if review else "", ffi="\n    ffi: Ffi {}" if review else "",
                project='\n        Dep { name: "project", caps: [.Env, .Fs, .Random], allow_ffi: true }' if review else "")
            (seed / "package.blood").write_text(manifest)
            targets.append(target)
            source = source.replace("members: [", f'members: ["{target}", ', 1)
        (work / "workspace.blood").write_text(source)
        lock = (NATIVE / "package.lock").read_text()
        (work / "package.lock").write_text(lock)
        env = build_env(stage, version, lock)

        def blood(*args):
            subprocess.run([compiler, *args], cwd=work, env=env, check=True)

        blood("pkg", "fetch", "--offline", "--frozen")
        blood("load", ".", "--frozen")
        out = stage / "bin"
        out.mkdir(mode=0o700)
        for name in targets + ["ctl", "service", "executor", "runner", "scan"] + (["maintenance"] if "review" in kinds else []):
            blood("build", name + ".main", "--offline", "--frozen", "-o", out / name)
        for kind in kinds:
            (out / (".offline-" + kind)).touch()
        assert not (out / "model").exists()
        out.rename(dest)


def acceptance(clients):
    import history_search_test
    import excerpt_window_test
    import model_window_test
    import pause_test
    import peer_window_test
    import plan_test
    import queue_test
    import review_test
    import rewind_window_test
    import sent_images_test
    import turn_window_test

    with tempfile.TemporaryDirectory(prefix="am-accept-", dir="/tmp") as tmp:
        fixture = Path(tmp).resolve() / "fixtures"
        build(fixture, ("pause", "review", "plan"))
        pause_test.check(fixture)
        queue_test.check(fixture, clients)
        queue_test.window(fixture, clients)
        pause_test.window(fixture, clients)
        pause_test.question_window(fixture, clients)
        excerpt_window_test.window(fixture, clients)
        model_window_test.window(fixture, clients)
        sent_images_test.window(fixture, clients)
        turn_window_test.window(fixture, clients)
        rewind_window_test.window(fixture, clients)
        peer_window_test.window(fixture, clients)
        plan_test.window(fixture, clients)
        history_search_test.check(fixture, clients, True)
        review_test.check(fixture, clients)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: offline.py CLIENT_DIRECTORY")
    acceptance(Path(sys.argv[1]).resolve(strict=True))
