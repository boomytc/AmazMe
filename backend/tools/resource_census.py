"""Disk and process census for one build or verification round.

A passing test report is not this census. ``reclaimed`` is true only after the
categories in ``CHECKED`` have been read for the scope below. ``main`` never
deletes a directory.
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import time
from pathlib import Path, PurePosixPath
from typing import TypedDict

WARN_FREE_BYTES = 50 * 1024**3
CHECKED = ["processes", "temp_dirs", "free_bytes"]
SCOPE = (
    "processes classified by mode token and parentage (serve, supervisor, worker, execute, "
    "service-runner, pty-gate, mcp-gate, plugin-gate, owned headless browsers, descendants); "
    "am2- temp directories; free space on the artifact volume"
)
NOTE = (
    "reclaimed covers only this scope. A test pass is not reclaimed. "
    "A serve-only process match misses supervisor, worker, execute, service-runner, and session gates. "
    "The census command does not delete directories. Durable profiles stay observed and are not stopped."
)
REPO = Path(__file__).resolve().parents[2]


class ProcessRow(TypedDict):
    pid: int
    ppid: int
    argv: list[str]
    cwd: str


class Report(TypedDict):
    scope: str
    checked: list[str]
    free_bytes: int
    free_gib: float
    disk_level: str
    artifact_bytes: int
    leaks: list[dict[str, object]]
    observed: list[dict[str, object]]
    temp_dirs: list[dict[str, object]]
    reclaimed: bool
    build_allowed: bool
    deletion: str
    note: str


def stop_free_bytes() -> int:
    return int(_budget().DEFAULT_MIN_FREE_BYTES)


def disk_level(free: int) -> str:
    if free < stop_free_bytes():
        return "stop"
    if free < WARN_FREE_BYTES:
        return "warn"
    return "ok"


def _budget():
    name = "_amazme_resource_budget"
    if name in sys.modules:
        return sys.modules[name]
    import importlib.util

    path = Path(__file__).with_name("resource_budget.py")
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError("resource_budget could not be loaded")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def _gib(value: int) -> float:
    return round(value / 1024**3, 2)


def profile_arg(argv: list[str]) -> str | None:
    for index, token in enumerate(argv):
        if token == "--profile" and index + 1 < len(argv):
            return argv[index + 1]
        if token.startswith("--profile="):
            return token.split("=", 1)[1]
    return None


def _posix(path: str) -> str:
    return os.path.normpath(path).replace("\\", "/")


def _canonical_profile(profile: str) -> str:
    """Resolve symlinks through the longest existing ancestor. A missing temp profile still canonicalizes."""
    path = os.path.normpath(profile)
    if os.path.lexists(path):
        return os.path.realpath(path)
    missing: list[str] = []
    current = path
    while current and current != os.path.dirname(current) and not os.path.lexists(current):
        missing.append(os.path.basename(current))
        current = os.path.dirname(current)
    if not current or not os.path.lexists(current):
        return path
    resolved = os.path.realpath(current)
    for part in reversed(missing):
        resolved = os.path.join(resolved, part)
    return os.path.normpath(resolved)


def _ephemeral_text(path: str) -> bool:
    if path in {"/tmp", "/private/tmp"}:
        return True
    if any(marker in path for marker in ("/tmp/", "/private/tmp/", "/.artifacts/", "/am2-")):
        return True
    parts = PurePosixPath(path).parts
    if len(parts) >= 6 and parts[0] == "/" and parts[1:3] == ("var", "folders") and parts[5] == "T":
        return True
    return len(parts) >= 7 and parts[0] == "/" and parts[1:4] == ("private", "var", "folders") and parts[6] == "T"


def _profile_aliases(path: str) -> set[str]:
    aliases = {path}
    if path.startswith("/private/var/"):
        aliases.add("/var/" + path.removeprefix("/private/var/"))
    elif path.startswith("/var/"):
        aliases.add("/private" + path)
    return aliases


def _profile_ephemeral(profile: str) -> bool:
    candidates = {_posix(profile), _posix(_canonical_profile(profile))}
    expanded: set[str] = set()
    for item in candidates:
        expanded.update(_profile_aliases(item))
    return any(_ephemeral_text(item) for item in expanded)


def _mentions_owned_runtime(blob: str) -> bool:
    return any(marker in blob for marker in ("/.artifacts/", "/am2-"))


def _backend(argv: list[str]) -> bool:
    return any(name in {"amazme_backend", "amazme-backend"} for name in _names(argv))


def gate_role(argv: list[str]) -> str | None:
    for index, token in enumerate(argv):
        if token == "-mamazme_backend.execution.plugins.gate" or (
            token == "amazme_backend.execution.plugins.gate" and index > 0 and argv[index - 1] == "-m"
        ):
            return "plugin-gate"
    if not _backend(argv):
        return None
    for token in argv:
        if token in {"pty-gate", "mcp-gate", "plugin-gate"}:
            return token
    return None


def _names(argv: list[str]) -> list[str]:
    return [Path(token).name for token in argv]


def _browser_name(names: list[str]) -> bool:
    return any(
        name in {"Google Chrome", "Google Chrome Helper", "Chromium", "chrome", "Electron", "electron"}
        or name.startswith("AmazMe")
        for name in names
    )


def _headless(argv: list[str]) -> bool:
    return any(token == "--headless" or token.startswith("--headless=") for token in argv)


def classify_argv(argv: list[str], cwd: str = "") -> str | None:
    """Return the owned role. The mode is its own argv token, so a serve-only pattern misses supervisor."""
    if not argv:
        return None
    names = _names(argv)
    blob = "\n".join([*argv, cwd])
    if gate_role(argv) is None and _backend(argv):
        for token in argv:
            if token in {"service-runner", "serve", "supervisor", "worker", "execute"}:
                return token
    if _browser_name(names) and _headless(argv) and _mentions_owned_runtime(blob):
        return "browser"
    return None


def _disposition(role: str, argv: list[str], _cwd: str) -> str:
    if role == "browser":
        return "leak"
    profile = profile_arg(argv)
    if profile is None or _profile_ephemeral(profile):
        return "leak"
    return "observed"


def _public(proc: ProcessRow, role: str, disposition: str, via: str) -> dict[str, object]:
    return {
        "pid": proc["pid"],
        "ppid": proc["ppid"],
        "role": role,
        "disposition": disposition,
        "via": via,
        "profile": profile_arg(proc["argv"]),
        "cwd": proc["cwd"],
        "argv": [token[:180] for token in proc["argv"][:16]],
    }


def _nearest(pid: int, parent: dict[int, int], roles: dict[int, str]) -> int | None:
    seen: set[int] = set()
    cursor = parent.get(pid, 0)
    while cursor and cursor not in seen:
        seen.add(cursor)
        if cursor in roles:
            return cursor
        cursor = parent.get(cursor, 0)
    return None


def annotate(processes: list[ProcessRow]) -> list[dict[str, object]]:
    direct_role: dict[int, str] = {}
    direct_disposition: dict[int, str] = {}
    for proc in processes:
        if gate_role(proc["argv"]) is not None:
            continue
        role = classify_argv(proc["argv"], proc["cwd"])
        if role is None:
            continue
        direct_role[proc["pid"]] = role
        direct_disposition[proc["pid"]] = _disposition(role, proc["argv"], proc["cwd"])
    parent = {proc["pid"]: proc["ppid"] for proc in processes}
    gate_info: dict[int, tuple[str, str, str]] = {}
    for proc in processes:
        role = gate_role(proc["argv"])
        if role is None:
            continue
        found = _nearest(proc["pid"], parent, direct_disposition)
        if found is None:
            gate_info[proc["pid"]] = (role, "leak", "orphan")
            direct_disposition[proc["pid"]] = "leak"
        else:
            gate_info[proc["pid"]] = (role, direct_disposition[found], str(found))
            direct_disposition[proc["pid"]] = direct_disposition[found]
    rows: list[dict[str, object]] = []
    for proc in processes:
        if proc["pid"] in direct_role:
            rows.append(_public(proc, direct_role[proc["pid"]], direct_disposition[proc["pid"]], "argv"))
            continue
        if proc["pid"] in gate_info:
            role, disposition, via = gate_info[proc["pid"]]
            rows.append(_public(proc, role, disposition, via))
            continue
        found = _nearest(proc["pid"], parent, direct_disposition)
        if found is None:
            continue
        rows.append(_public(proc, "descendant", direct_disposition[found], str(found)))
    return rows


def _topmost(paths: list[Path]) -> list[Path]:
    chosen: list[Path] = []
    for path in sorted((path.resolve() for path in paths), key=lambda item: len(item.parts)):
        if any(path == earlier or path.is_relative_to(earlier) for earlier in chosen):
            continue
        chosen.append(path)
    return chosen


def temp_rows(root: Path) -> list[dict[str, object]]:
    if not root.exists():
        return []
    directory = root.resolve() if root.is_symlink() else root
    rows: list[dict[str, object]] = []
    for child in directory.iterdir():
        if child.is_symlink() or not child.is_dir() or not child.name.startswith("am2-"):
            continue
        rows.append({"path": str(child), "name": child.name})
    return rows


def assemble(
    processes: list[ProcessRow], *, free_bytes: int, artifact_roots: list[Path], temp_root: Path,
) -> Report:
    annotated = annotate(processes)
    leaks = [row for row in annotated if row["disposition"] == "leak"]
    observed = [row for row in annotated if row["disposition"] == "observed"]
    temps = temp_rows(temp_root)
    level = disk_level(free_bytes)
    reclaimed = not leaks and not temps
    return {
        "scope": SCOPE,
        "checked": list(CHECKED),
        "free_bytes": free_bytes,
        "free_gib": _gib(free_bytes),
        "disk_level": level,
        "artifact_bytes": int(_budget().allocated_bytes(_topmost(artifact_roots))),
        "leaks": leaks,
        "observed": observed,
        "temp_dirs": temps,
        "reclaimed": reclaimed,
        "build_allowed": reclaimed and level != "stop",
        "deletion": "not_performed",
        "note": NOTE,
    }


def live_processes() -> list[ProcessRow]:
    import psutil

    rows: list[ProcessRow] = []
    for proc in psutil.process_iter(["pid", "ppid", "cmdline"]):
        try:
            info = proc.info
            raw = info.get("cmdline") or []
            if not isinstance(raw, list):
                continue
            pid = info.get("pid")
            ppid = info.get("ppid")
            if not isinstance(pid, int) or not isinstance(ppid, int):
                continue
            try:
                cwd = proc.cwd()
            except (psutil.Error, OSError):
                cwd = ""
            rows.append({"pid": pid, "ppid": ppid, "argv": [str(token) for token in raw], "cwd": cwd})
        except (psutil.Error, OSError):
            continue
    return rows


def collect(
    *,
    processes: list[ProcessRow] | None = None,
    free_bytes: int | None = None,
    artifact_roots: list[Path] | None = None,
    extra_artifact_roots: list[Path] | None = None,
    temp_root: Path | None = None,
) -> Report:
    rows = live_processes() if processes is None else processes
    roots = list(artifact_roots) if artifact_roots is not None else [REPO / ".artifacts", *(extra_artifact_roots or [])]
    if artifact_roots is not None and extra_artifact_roots:
        roots.extend(extra_artifact_roots)
    available = _budget().free_bytes([REPO, Path.home()]) if free_bytes is None else free_bytes
    default_temp = Path(tempfile.gettempdir()) if os.name == "nt" else Path("/tmp")
    return assemble(
        rows,
        free_bytes=available,
        artifact_roots=roots,
        temp_root=temp_root if temp_root is not None else default_temp,
    )


def scan() -> tuple[Report, list[ProcessRow]]:
    rows = live_processes()
    return collect(processes=rows), rows


def ledger_path(root: Path | None = None) -> Path:
    base = root if root is not None else REPO / ".artifacts"
    return base / "resource-ledger.jsonl"


def record(
    report: dict[str, object], *, purpose: str, event: str, ledger: Path | None = None,
    before: dict[str, object] | None = None,
) -> None:
    path = ledger if ledger is not None else ledger_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    row: dict[str, object] = {
        "unix": time.time(),
        "purpose": purpose,
        "event": event,
        "free_bytes": report.get("free_bytes"),
        "disk_level": report.get("disk_level"),
        "artifact_bytes": report.get("artifact_bytes"),
        "reclaimed": report.get("reclaimed"),
        "build_allowed": report.get("build_allowed"),
        "leaks": report.get("leaks", []),
        "observed": report.get("observed", []),
        "temp_dirs": report.get("temp_dirs", []),
        "scope": report.get("scope"),
        "note": report.get("note"),
        "deletion": "not_performed",
    }
    if before is not None:
        row["free_before"] = before.get("free_bytes")
        row["artifact_before"] = before.get("artifact_bytes")
    with path.open("a", encoding="utf-8") as stream:
        stream.write(json.dumps(row, ensure_ascii=False) + "\n")


def refuse_message(report: dict[str, object]) -> str:
    payload = {
        "event": "resource_census",
        "build_allowed": report.get("build_allowed", False),
        "reclaimed": report.get("reclaimed", False),
        "disk_level": report.get("disk_level"),
        "free_bytes": report.get("free_bytes"),
        "scope": report.get("scope", SCOPE),
        "leaks": report.get("leaks", report.get("processes", [])),
        "temp_dirs": report.get("temp_dirs", report.get("new_temp_dirs", [])),
        "deletion": "not_performed",
        "note": report.get("note", NOTE),
    }
    return json.dumps(payload, ensure_ascii=False)


def warn_message(report: dict[str, object]) -> str:
    return json.dumps({
        "event": "disk_warn",
        "free_bytes": report.get("free_bytes"),
        "warn_free_bytes": WARN_FREE_BYTES,
        "stop_free_bytes": stop_free_bytes(),
        "scope": report.get("scope", SCOPE),
    }, ensure_ascii=False)


def admit(report: dict[str, object], *, purpose: str, ledger: Path | None = None) -> None:
    if not report["build_allowed"]:
        record(report, purpose=purpose, event="refused", ledger=ledger)
        raise SystemExit(refuse_message(report))
    record(report, purpose=purpose, event="before", ledger=ledger)
    if report["disk_level"] == "warn":
        print(warn_message(report), file=sys.stderr)


def _path_forms(root: Path) -> set[str]:
    text = str(root)
    forms = {text}
    try:
        forms.add(str(root.resolve()))
    except OSError:
        pass
    mirrored: set[str] = set()
    for form in forms:
        if form.startswith("/tmp/"):
            mirrored.add("/private" + form)
        elif form.startswith("/private/tmp/"):
            mirrored.add(form.removeprefix("/private"))
    forms.update(mirrored)
    return {form for form in forms if form and form != "/"}


def mentions_path(argv: list[str], cwd: str, root: Path) -> bool:
    forms = _path_forms(root)
    if not forms:
        return False
    for token in [*argv, cwd]:
        value = token.split("=", 1)[-1].strip("\"'")
        for form in forms:
            if value == form or value.startswith(form + "/"):
                return True
    return False


def owned_hits(roots: list[Path], processes: list[ProcessRow], self_pid: int) -> list[dict[str, object]]:
    annotated = {int(row["pid"]): row for row in annotate(processes)}
    children: dict[int, list[int]] = {}
    for proc in processes:
        children.setdefault(proc["ppid"], []).append(proc["pid"])
    owned: set[int] = set()
    stack = list(children.get(self_pid, []))
    while stack:
        pid = stack.pop()
        if pid in owned or pid == self_pid:
            continue
        owned.add(pid)
        stack.extend(children.get(pid, []))
    hits: list[dict[str, object]] = []
    seen: set[int] = set()
    for proc in processes:
        if proc["pid"] in seen:
            continue
        row = annotated.get(proc["pid"])
        in_root = any(mentions_path(proc["argv"], proc["cwd"], root) for root in roots)
        browser = _browser_name(_names(proc["argv"]))
        leak = row is not None and row["disposition"] == "leak"
        owned_browser = proc["pid"] in owned and browser
        rooted_headless = in_root and browser and _headless(proc["argv"])
        take = (row is not None and in_root) or (leak and proc["pid"] in owned) or owned_browser or rooted_headless
        if not take:
            continue
        seen.add(proc["pid"])
        hits.append(row or _public(proc, "browser", "leak", "owned"))
    return hits


def owned_after(
    roots: list[Path], report: Report, processes: list[ProcessRow], *,
    before: dict[str, object] | None, self_pid: int | None = None,
) -> dict[str, object]:
    pid = os.getpid() if self_pid is None else self_pid
    hits = owned_hits(roots, processes, pid)
    if before is None:
        new_temps: list[dict[str, object]] = []
    else:
        old_temps = {str(item["path"]) for item in before.get("temp_dirs", []) if isinstance(item, dict)}
        new_temps = [item for item in report["temp_dirs"] if str(item["path"]) not in old_temps]
    owned_reclaimed = not hits and not new_temps
    global_reclaimed = bool(report["reclaimed"])
    return {
        "scope": SCOPE,
        "roots": [str(root) for root in roots],
        "owned_reclaimed": owned_reclaimed,
        "global_reclaimed": global_reclaimed,
        "reclaimed": owned_reclaimed and global_reclaimed,
        "processes": hits,
        "new_temp_dirs": new_temps,
        "leaks": report["leaks"],
        "temp_dirs": report["temp_dirs"],
        "disk_level": report["disk_level"],
        "free_bytes": report["free_bytes"],
        "deletion": "not_performed",
        "note": NOTE,
    }


def exit_code(report: Report) -> int:
    if not report["build_allowed"]:
        return 1
    if report["disk_level"] == "warn":
        return 2
    return 0


def main() -> int:
    report = collect()
    record(report, purpose="census", event="manual")
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return exit_code(report)


if __name__ == "__main__":
    raise SystemExit(main())
