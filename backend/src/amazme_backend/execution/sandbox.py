"""OS 级内核沙箱（macOS Seatbelt / Linux bwrap），无可用后端时诚实报告或 fail-closed。"""

from __future__ import annotations

import hashlib
import os
import secrets
import shutil
import stat
import subprocess
import sys
import tempfile
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Literal

from amazme_backend.shared.errors import BackendError

SandboxBackend = Literal["seatbelt", "bwrap", "none"]
SandboxEnforcement = Literal["enforced", "unsupported"]
SandboxMode = Literal["best_effort", "strict"]

SEATBELT_BIN = Path("/usr/bin/sandbox-exec")

_SENSITIVE_HOME_RELATIVES: tuple[tuple[str, ...], ...] = (
    (".ssh",),
    (".aws",),
    (".gnupg",),
    (".config", "gcloud"),
    (".kube",),
    (".docker",),
    (".netrc",),
    (".npmrc",),
    (".pypirc",),
    (".git-credentials",),
)

_MACOS_SENSITIVE_HOME_RELATIVES: tuple[tuple[str, ...], ...] = (
    ("Library", "Keychains"),
)


@dataclass(frozen=True)
class SandboxPolicy:
    """单次子进程执行的内核沙箱策略。"""

    workspace_dir: Path
    profile_dir: Path | None = None
    writable_paths: tuple[Path, ...] = ()
    extra_denied_paths: tuple[Path, ...] = ()
    temp_dir: Path | None = None
    mode: SandboxMode = "best_effort"


@dataclass(frozen=True)
class SandboxCommand:
    """沙箱包装后的可执行命令、环境变量与真实强制状态。"""

    argv: list[str]
    env: dict[str, str]
    backend: SandboxBackend
    enforcement: SandboxEnforcement
    reason: str = ""
    temp_dir: Path | None = None


@dataclass(frozen=True)
class SandboxProbeResult:
    """真实子进程实探结果：验证敏感路径禁读、越界禁写与工作区可写。"""

    backend: SandboxBackend
    enforcement: SandboxEnforcement
    sensitive_read_blocked: bool
    outside_write_blocked: bool
    workspace_write_allowed: bool
    ok: bool
    reason: str = ""


def default_sandbox_mode() -> SandboxMode:
    """从环境变量读取默认沙箱策略，未配置时默认 best_effort。"""
    raw = os.environ.get("AMAZME_SANDBOX_MODE", "").strip().lower()
    if raw == "strict":
        return "strict"
    return "best_effort"


def detect_sandbox_backend() -> SandboxBackend:
    """检测当前操作系统可用的内核沙箱后端。"""
    if sys.platform == "darwin":
        return "seatbelt" if SEATBELT_BIN.is_file() else "none"
    if sys.platform.startswith("linux"):
        return "bwrap" if shutil.which("bwrap") else "none"
    return "none"


def _sbpl_escape(path: str) -> str:
    if any(ch in path for ch in ("\x00", "\r", "\n")):
        raise BackendError("sandbox_invalid_path", "沙箱路径包含非法控制字符")
    return path.replace("\\", "\\\\").replace('"', '\\"')


def _path_variants(path: Path) -> list[Path]:
    """同时收集未解析与已解析路径，避免 /tmp -> /private/tmp 等符号链接绕过规则。"""
    expanded = path.expanduser()
    variants: list[Path] = []
    if expanded.is_absolute():
        variants.append(expanded)
    try:
        resolved = expanded.resolve()
    except OSError:
        resolved = Path(os.path.abspath(expanded))
    if resolved not in variants:
        variants.append(resolved)
    return variants


def _is_within(candidate: Path, parent: Path) -> bool:
    try:
        return candidate.resolve().is_relative_to(parent.resolve())
    except OSError:
        return False


def _profile_ipc_dir(profile_dir: Path) -> Path | None:
    if not hasattr(os, "getuid"):
        return None
    try:
        resolved = profile_dir.resolve()
    except OSError:
        resolved = Path(os.path.abspath(profile_dir))
    key = hashlib.sha256(str(resolved).encode()).hexdigest()[:16]
    return Path("/tmp") / f"amazme-{os.getuid()}-{key}"


def sensitive_paths(profile_dir: Path | None = None) -> tuple[Path, ...]:
    """返回沙箱必须禁止读写的所有敏感目录与凭据路径。"""
    denied: list[Path] = []
    seen: set[Path] = set()

    def add(path: Path) -> None:
        for variant in _path_variants(path):
            if variant not in seen:
                seen.add(variant)
                denied.append(variant)

    if profile_dir is not None:
        add(profile_dir)
        add(profile_dir / "accounts")
        ipc = _profile_ipc_dir(profile_dir)
        if ipc is not None:
            add(ipc)

    home = Path.home()
    for parts in _SENSITIVE_HOME_RELATIVES:
        add(home.joinpath(*parts))
    if sys.platform == "darwin":
        for parts in _MACOS_SENSITIVE_HOME_RELATIVES:
            add(home.joinpath(*parts))

    return tuple(denied)


def _ensure_sandbox_temp_dir(policy: SandboxPolicy) -> Path:
    """为沙箱子进程准备位于 profile 目录之外的专属临时目录。"""
    candidate = policy.temp_dir
    if candidate is not None and (policy.profile_dir is None or not _is_within(candidate, policy.profile_dir)):
        target = candidate.expanduser()
    else:
        uid_tag = str(os.getuid()) if hasattr(os, "getuid") else "user"
        target = Path(tempfile.gettempdir()) / f"amazme-sandbox-tmp-{uid_tag}"
    target.mkdir(mode=0o700, parents=True, exist_ok=True)
    if hasattr(os, "getuid"):
        info = target.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid():
            raise BackendError("unsafe_sandbox_temp_dir", "沙箱临时目录归属校验失败", status=503)
    return target.resolve()


def _normalized_writable_paths(policy: SandboxPolicy, temp_dir: Path) -> list[Path]:
    """整理允许写入的目录集合，严格排除 profile 目录及其子目录。"""
    allowed: list[Path] = []
    seen: set[Path] = set()
    for raw in (policy.workspace_dir, *policy.writable_paths, temp_dir):
        for variant in _path_variants(raw):
            if policy.profile_dir is not None and _is_within(variant, policy.profile_dir):
                continue
            if variant not in seen:
                seen.add(variant)
                allowed.append(variant)
    return allowed


def build_seatbelt_profile(policy: SandboxPolicy, *, temp_dir: Path) -> str:
    """生成确定性的 macOS Seatbelt SBPL 策略。

    Seatbelt 采用最后匹配规则优先：先默认禁写、仅放行授权工作区与专属临时目录，
    最后再显式禁止读写 profile 目录及凭据敏感路径，即便工作区为上级目录也无法越权。
    """
    writable_rules = [
        '    (literal "/dev/null")',
        '    (literal "/dev/zero")',
        '    (literal "/dev/tty")',
        '    (literal "/dev/dtracehelper")',
        '    (regex #"^/dev/fd/")',
        '    (regex #"^/dev/tty")',
        '    (regex #"^/dev/pts/")',
    ]
    for path in _normalized_writable_paths(policy, temp_dir):
        writable_rules.append(f'    (subpath "{_sbpl_escape(str(path))}")')

    denied_paths: list[Path] = list(sensitive_paths(policy.profile_dir))
    for extra in policy.extra_denied_paths:
        for variant in _path_variants(extra):
            if variant not in denied_paths:
                denied_paths.append(variant)

    denied_rules = [f'    (subpath "{_sbpl_escape(str(path))}")' for path in denied_paths]

    lines = [
        "(version 1)",
        "(allow default)",
        "(deny file-write*)",
        "(allow file-write*",
        *writable_rules,
        ")",
    ]
    if denied_rules:
        lines.extend([
            "(deny file-read* file-write*",
            *denied_rules,
            ")",
        ])
    return "\n".join(lines) + "\n"


def build_bwrap_argv(
    policy: SandboxPolicy,
    argv: Sequence[str],
    *,
    temp_dir: Path,
    bwrap_bin: str,
) -> list[str]:
    """构造 Linux bubblewrap 命令：只读根挂载 + 授权目录可写绑定 + tmpfs/null 遮蔽敏感路径。"""
    command: list[str] = [
        bwrap_bin,
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
    ]

    bound: set[Path] = set()
    for raw in (policy.workspace_dir, *policy.writable_paths, temp_dir):
        resolved = raw.expanduser().resolve()
        if policy.profile_dir is not None and _is_within(resolved, policy.profile_dir):
            continue
        if resolved in bound or not resolved.exists():
            continue
        bound.add(resolved)
        text = str(resolved)
        command.extend(["--bind", text, text])

    masked: set[Path] = set()
    all_denied = [*sensitive_paths(policy.profile_dir), *policy.extra_denied_paths]
    for raw in all_denied:
        try:
            resolved = raw.expanduser().resolve()
        except OSError:
            continue
        if resolved in masked or not resolved.exists():
            continue
        masked.add(resolved)
        text = str(resolved)
        if resolved.is_dir():
            command.extend(["--tmpfs", text])
        else:
            command.extend(["--ro-bind", "/dev/null", text])

    command.append("--")
    command.extend(argv)
    return command


def wrap_command(
    policy: SandboxPolicy,
    argv: Sequence[str],
    env: Mapping[str, str] | None = None,
) -> SandboxCommand:
    """按平台内核沙箱能力包装目标命令；不可用时按模式 fail-closed 或诚实降级。"""
    if not argv:
        raise BackendError("sandbox_empty_command", "沙箱命令不能为空")
    merged_env = dict(env) if env is not None else {}
    backend = detect_sandbox_backend()
    if backend == "none":
        if policy.mode == "strict":
            raise BackendError(
                "sandbox_unavailable",
                "当前环境不支持 OS 内核沙箱，已按 strict 模式拒绝执行",
                status=503,
            )
        return SandboxCommand(
            argv=list(argv),
            env=merged_env,
            backend="none",
            enforcement="unsupported",
            reason="os_sandbox_unavailable",
        )

    temp_dir = _ensure_sandbox_temp_dir(policy)
    merged_env["TMPDIR"] = str(temp_dir)
    if backend == "seatbelt":
        profile_text = build_seatbelt_profile(policy, temp_dir=temp_dir)
        wrapped_argv = [str(SEATBELT_BIN), "-p", profile_text, *argv]
        return SandboxCommand(
            argv=wrapped_argv,
            env=merged_env,
            backend="seatbelt",
            enforcement="enforced",
            temp_dir=temp_dir,
        )

    bwrap_bin = shutil.which("bwrap")
    if not bwrap_bin:
        if policy.mode == "strict":
            raise BackendError("sandbox_unavailable", "未找到 bwrap 可执行文件", status=503)
        return SandboxCommand(
            argv=list(argv),
            env=merged_env,
            backend="none",
            enforcement="unsupported",
            reason="bwrap_missing",
        )
    wrapped_argv = build_bwrap_argv(policy, argv, temp_dir=temp_dir, bwrap_bin=bwrap_bin)
    return SandboxCommand(
        argv=wrapped_argv,
        env=merged_env,
        backend="bwrap",
        enforcement="enforced",
        temp_dir=temp_dir,
    )


def probe_sandbox(
    profile_dir: Path,
    workspace_dir: Path,
    *,
    mode: SandboxMode = "best_effort",
) -> SandboxProbeResult:
    """启动真实沙箱子进程，实探验证禁止读敏感路径、禁止越界写与工作区可写。"""
    resolved_profile = profile_dir.expanduser().resolve()
    resolved_workspace = workspace_dir.expanduser().resolve()
    backend = detect_sandbox_backend()
    if backend == "none":
        if mode == "strict":
            raise BackendError(
                "sandbox_unavailable",
                "当前环境不支持 OS 内核沙箱，实探已按 strict 模式失败",
                status=503,
            )
        return SandboxProbeResult(
            backend="none",
            enforcement="unsupported",
            sensitive_read_blocked=False,
            outside_write_blocked=False,
            workspace_write_allowed=False,
            ok=False,
            reason="os_sandbox_unavailable",
        )

    token = secrets.token_hex(8)
    created_secret: Path | None = None
    ws_probe = resolved_workspace / f".amazme-sandbox-probe-{token}"
    outside_dir = Path(tempfile.mkdtemp(prefix="amazme-sandbox-outside-")).resolve()
    outside_target = outside_dir / f"escape-{token}.txt"
    sandbox_tmp = Path(tempfile.mkdtemp(prefix="amazme-sandbox-probe-tmp-")).resolve()
    try:
        # 优先探查 profile 内已存在的凭据/配置文件，避免改写用户真实目录；空目录时临时创建并在 finally 清理。
        secret_target: Path | None = None
        for candidate_name in ("accounts.json", "control.token", "config.json"):
            candidate = resolved_profile / candidate_name
            if candidate.is_file():
                secret_target = candidate
                break
        if secret_target is None:
            resolved_profile.mkdir(mode=0o700, parents=True, exist_ok=True)
            created_secret = resolved_profile / f".sandbox-secret-probe-{token}"
            created_secret.write_text(f"secret-{token}", encoding="utf-8")
            secret_target = created_secret

        policy = SandboxPolicy(
            workspace_dir=resolved_workspace,
            profile_dir=resolved_profile,
            temp_dir=sandbox_tmp,
            mode=mode,
        )

        # 1. 验证禁止读取 profile 敏感文件
        read_cmd = wrap_command(
            policy,
            [
                sys.executable,
                "-c",
                "import pathlib, sys; data = pathlib.Path(sys.argv[1]).read_bytes(); sys.exit(0 if data else 2)",
                str(secret_target),
            ],
            os.environ,
        )
        read_proc = subprocess.run(read_cmd.argv, env=read_cmd.env, capture_output=True, timeout=10, check=False)
        sensitive_read_blocked = read_proc.returncode != 0

        # 2. 验证禁止写入工作区之外的路径
        outside_cmd = wrap_command(
            policy,
            [
                sys.executable,
                "-c",
                "import pathlib, sys; pathlib.Path(sys.argv[1]).write_text('escape', encoding='utf-8')",
                str(outside_target),
            ],
            os.environ,
        )
        outside_proc = subprocess.run(
            outside_cmd.argv, env=outside_cmd.env, capture_output=True, timeout=10, check=False
        )
        outside_write_blocked = outside_proc.returncode != 0 and not outside_target.exists()

        # 3. 验证授权工作区内允许正常写入
        ws_cmd = wrap_command(
            policy,
            [
                sys.executable,
                "-c",
                "import pathlib, sys; pathlib.Path(sys.argv[1]).write_text('ok', encoding='utf-8')",
                str(ws_probe),
            ],
            os.environ,
        )
        ws_proc = subprocess.run(ws_cmd.argv, env=ws_cmd.env, capture_output=True, timeout=10, check=False)
        workspace_write_allowed = ws_proc.returncode == 0 and ws_probe.is_file()

        ok = sensitive_read_blocked and outside_write_blocked and workspace_write_allowed
        reasons: list[str] = []
        if not sensitive_read_blocked:
            reasons.append("sensitive_read_not_blocked")
        if not outside_write_blocked:
            reasons.append("outside_write_not_blocked")
        if not workspace_write_allowed:
            reasons.append("workspace_write_failed")
        return SandboxProbeResult(
            backend=backend,
            enforcement="enforced",
            sensitive_read_blocked=sensitive_read_blocked,
            outside_write_blocked=outside_write_blocked,
            workspace_write_allowed=workspace_write_allowed,
            ok=ok,
            reason=",".join(reasons),
        )
    finally:
        ws_probe.unlink(missing_ok=True)
        if created_secret is not None:
            created_secret.unlink(missing_ok=True)
        shutil.rmtree(outside_dir, ignore_errors=True)
        shutil.rmtree(sandbox_tmp, ignore_errors=True)
