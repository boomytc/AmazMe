"""纯工作区文件与本地只读检查工具的进程内联快速路径（Inline Fast Path）。

直接在 worker 进程内的受控线程池中执行已具备路径与并发安全原语的工具，
跳过冷启动 Python 子进程、Supervisor 全局 control 锁争用与双 fsync 进程预约。
"""

from __future__ import annotations

import asyncio
import atexit
import concurrent.futures
import contextlib
import json
import os
import signal
import sqlite3
import subprocess
import tempfile
import threading
import time
from collections.abc import Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import cast

from amazme_backend.contracts.execution import (
    EditFile,
    ExecutedFileChange,
    FileAbsent,
    FileGlob,
    FileGrep,
    FilePresent,
    GitDiff,
    OutputRead,
    PreparedPatch,
    ReadFile,
    ToolResult,
    WriteFile,
)
from amazme_backend.contracts.workspaces import FileWrite
from amazme_backend.execution.native import tool_environment
from amazme_backend.execution.output import read_output
from amazme_backend.shared.errors import BackendError
from amazme_backend.workspaces.files import applied_change, edit_file, read_file, write_file
from amazme_backend.workspaces.patches import execute_patch
from amazme_backend.workspaces.paths import PRIMARY, client_path, tool_path
from amazme_backend.workspaces.repositories import DIFF_BYTES, repository_diff
from amazme_backend.workspaces.search import search_files

INLINE_TOOLS: frozenset[str] = frozenset({
    "read_file",
    "glob",
    "grep",
    "write_file",
    "edit_file",
    "apply_patch",
    "git_diff",
    "tool_output",
})

_INLINE_MAX_WORKERS = min(8, max(2, os.cpu_count() or 2))
_DEFAULT_CLEANUP_WAIT_SECONDS = 3.0


class _InlineCancelledError(Exception):
    """内部取消信号，由事件循环取消同步传播至线程池工作线程。"""


class InlineCleanupPendingError(BackendError):
    """内联工具在取消等待窗口内尚未完成线程或子进程清理，不能宣称 resource_clean=True。"""

    def __init__(
        self,
        message: str = "内联工具取消后后台清理尚未完成",
        *,
        finished: asyncio.Event | None = None,
    ) -> None:
        super().__init__("execution_cleanup_pending", message, status=503)
        self.finished = finished


class _InlineCancellation:
    """跨事件循环与工作线程共享的取消协调器，确保取消时立即终结已派生 git 进程组。"""

    def __init__(self) -> None:
        self.event = threading.Event()
        self._lock = threading.Lock()
        self._processes: list[subprocess.Popen[bytes]] = []

    def is_set(self) -> bool:
        return self.event.is_set()

    def register_process(self, process: subprocess.Popen[bytes]) -> None:
        should_kill = False
        with self._lock:
            if self.event.is_set():
                should_kill = True
            else:
                self._processes.append(process)
        if should_kill:
            _terminate_process_group(process)
            raise _InlineCancelledError()

    def unregister_process(self, process: subprocess.Popen[bytes]) -> None:
        with self._lock:
            with contextlib.suppress(ValueError):
                self._processes.remove(process)

    def cancel(self) -> None:
        self.event.set()
        with self._lock:
            active = list(self._processes)
        for process in active:
            _terminate_process_group(process)


class _InlinePool:
    """延迟初始化且在进程退出时干净回收的受控线程池。"""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._executor: concurrent.futures.ThreadPoolExecutor | None = None

    def get(self) -> concurrent.futures.ThreadPoolExecutor:
        with self._lock:
            if self._executor is None:
                self._executor = concurrent.futures.ThreadPoolExecutor(
                    max_workers=_INLINE_MAX_WORKERS,
                    thread_name_prefix="amazme-inline",
                )
            return self._executor

    def shutdown(self) -> None:
        with self._lock:
            executor = self._executor
            self._executor = None
        if executor is not None:
            executor.shutdown(wait=False, cancel_futures=True)


_POOL = _InlinePool()
atexit.register(_POOL.shutdown)


@dataclass(frozen=True)
class InlineToolContext:
    """内联工具执行所需的工作区与会话上下文。"""

    session_id: str
    workspace: str
    primary_workspace: Path
    grants: Mapping[str, str | Path] = field(default_factory=lambda: cast(Mapping[str, str | Path], {}))
    profile_path: Path | None = None


def can_run_inline(tool_name: str, *, run_in_background: bool = False) -> bool:
    """判断工具是否允许在 worker 进程内联执行；后台任务仍由 Supervisor 托管。"""
    return not run_in_background and tool_name in INLINE_TOOLS


def _resolve_workspace_root(context: InlineToolContext, name: str) -> Path:
    if name == PRIMARY:
        return Path(context.primary_workspace)
    granted = context.grants.get(name)
    if granted is None:
        raise BackendError("workspace_not_found")
    return Path(granted)


def _lookup_output_directory(context: InlineToolContext, locator: str, workspace_root: Path) -> Path:
    if context.profile_path is None:
        raise BackendError("output_not_found", status=404)
    db_path = context.profile_path / "execution.sqlite"
    if not db_path.is_file():
        raise BackendError("output_not_found", status=404)
    connection = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=5.0)
    try:
        connection.row_factory = sqlite3.Row
        row = connection.execute(
            "SELECT session, directory, log_workspace, log_expires FROM scopes WHERE id=?",
            (locator,),
        ).fetchone()
    except sqlite3.Error as error:
        raise BackendError("output_unavailable", status=503) from error
    finally:
        connection.close()
    if row is None:
        raise BackendError("output_not_found", status=404)
    if str(row["session"]) != context.session_id:
        raise BackendError("output_scope_mismatch", status=403)
    if str(row["log_workspace"]) != str(workspace_root.resolve()):
        raise BackendError("output_workspace_mismatch", status=403)
    if int(row["log_expires"]) <= int(time.time()):
        raise BackendError("output_expired", status=410)
    return Path(str(row["directory"]))


def _terminate_process_group(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is not None:
        return
    if os.name == "posix":
        with contextlib.suppress(ProcessLookupError, PermissionError, OSError):
            os.killpg(process.pid, signal.SIGKILL)
    else:
        with contextlib.suppress(OSError):
            process.kill()
    with contextlib.suppress(subprocess.TimeoutExpired):
        process.wait(timeout=2)


def _run_git_diff_sync(
    call_id: str,
    root: Path,
    request: GitDiff,
    timeout_seconds: int,
    cancellation: _InlineCancellation,
) -> ToolResult:
    deadline = time.monotonic() + timeout_seconds

    def check_repository() -> None:
        if cancellation.is_set():
            raise _InlineCancelledError()
        if time.monotonic() >= deadline:
            raise BackendError("repository_timeout")

    def git_query(cwd: Path, args: list[str], allowed: tuple[int, ...], prefix: bool) -> bytes:
        check_repository()
        env = {
            **tool_environment(),
            "GIT_TERMINAL_PROMPT": "0",
            "GIT_OPTIONAL_LOCKS": "0",
            "GIT_NO_LAZY_FETCH": "1",
            "GIT_NO_REPLACE_OBJECTS": "1",
            "LC_ALL": "C",
        }
        limit = DIFF_BYTES + 1 if prefix else 1024 * 1024
        with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
            try:
                process = subprocess.Popen(
                    [
                        "git",
                        "--no-optional-locks",
                        "-c",
                        "core.hooksPath=/dev/null",
                        "-c",
                        "core.fsmonitor=false",
                        "-c",
                        "core.quotePath=false",
                        *args,
                    ],
                    cwd=cwd,
                    env=env,
                    stdin=subprocess.DEVNULL,
                    stdout=out,
                    stderr=err,
                    start_new_session=os.name == "posix",
                )
            except FileNotFoundError:
                raise BackendError("git_not_installed") from None
            cancellation.register_process(process)
            limited = False
            try:
                while process.poll() is None:
                    check_repository()
                    if os.fstat(err.fileno()).st_size > 65536:
                        raise BackendError("repository_output_limit")
                    if os.fstat(out.fileno()).st_size > limit:
                        limited = True
                        break
                    time.sleep(0.01)
                if limited:
                    _terminate_process_group(process)
                code = process.wait(timeout=2)
                out.seek(0)
                payload = out.read(limit + 1)
                if len(payload) > limit:
                    limited = True
                if limited and not prefix:
                    raise BackendError("repository_output_limit")
                if not limited and code not in allowed:
                    raise BackendError("repository_git_failed")
                return payload[:limit] if prefix else payload
            finally:
                cancellation.unregister_process(process)
                _terminate_process_group(process)

    review = repository_diff(root, request, git_query, check_repository)
    return ToolResult(
        call_id=call_id,
        exit_code=0,
        stdout=f"{review.scope}: {review.total_files} files"
        + (f"; incomplete: {review.reason}" if review.truncated else ""),
        stderr="",
        truncated=review.truncated,
        repository_diff=review,
    )


def _execute_inline_sync(
    tool_name: str,
    *,
    call_id: str,
    context: InlineToolContext,
    file: ReadFile | WriteFile | EditFile | FileGlob | FileGrep | GitDiff | None,
    expected_digest: str | None,
    expected_root: str,
    patch: PreparedPatch | None,
    output_read: OutputRead | None,
    timeout_seconds: int,
    cancellation: _InlineCancellation,
) -> ToolResult:
    resolved_root: Path | None = None
    resolved_file = file
    file_key = ""
    output_directory: Path | None = None

    if cancellation.is_set():
        raise _InlineCancelledError()

    # 前置参数/路径校验与工具实际执行统一纳入 try/except BackendError（与 native.py 语义一致），
    # 避免落盘前的参数或陈旧路径错误被误判为未知副作用或整轮失败。
    try:
        default_root = _resolve_workspace_root(context, context.workspace)
        resolved_root = default_root

        if tool_name == "apply_patch":
            if patch is None or patch.call_id != call_id:
                raise BackendError("file_preparation_mismatch")
            for target in [*patch.baselines, *patch.mutations]:
                name, inner = tool_path(context.workspace, target.path)
                if name == "grant" or not inner:
                    raise BackendError("file_preparation_mismatch")
                location = (
                    context.primary_workspace if name == PRIMARY else context.grants.get(name)
                )
                if (
                    location is None
                    or target.relative != inner
                    or target.path != client_path(name, inner)
                    or target.root != str(Path(location).resolve())
                ):
                    raise BackendError("file_preparation_mismatch")
        elif tool_name == "tool_output":
            if output_read is None:
                raise BackendError("invalid_tool_arguments")
            output_directory = _lookup_output_directory(context, output_read.locator, default_root)
        else:
            if resolved_file is None:
                raise BackendError("invalid_tool_arguments")
            name, inner = tool_path(context.workspace, resolved_file.path)
            if name == "grant" or (
                not inner and not isinstance(resolved_file, (FileGlob, FileGrep, GitDiff))
            ):
                raise BackendError("invalid_workspace_path")
            resolved_root = _resolve_workspace_root(context, name)
            resolved_file = resolved_file.model_copy(update={"path": inner or "."})
            file_key = client_path(name, inner)
            if isinstance(resolved_file, (WriteFile, EditFile)) and expected_root != str(resolved_root.resolve()):
                raise BackendError("file_preparation_mismatch")

        if tool_name == "apply_patch":
            assert patch is not None
            return execute_patch(patch)
        if tool_name == "tool_output":
            assert output_read is not None and output_directory is not None
            page = read_output(output_directory, output_read)
            return ToolResult(call_id=call_id, exit_code=0, stdout=page.model_dump_json(), stderr="")
        if isinstance(resolved_file, GitDiff):
            return _run_git_diff_sync(call_id, resolved_root, resolved_file, timeout_seconds, cancellation)
        if isinstance(resolved_file, (FileGlob, FileGrep)):
            deadline = time.monotonic() + timeout_seconds

            def check_search() -> None:
                if cancellation.is_set():
                    raise _InlineCancelledError()
                if time.monotonic() >= deadline:
                    raise BackendError("search_timeout")

            found = search_files(resolved_root, resolved_file, check_search)
            return ToolResult(
                call_id=call_id,
                exit_code=0,
                stdout=found.model_dump_json(),
                stderr="",
                truncated=found.truncated,
            )
        assert resolved_file is not None
        observation_path = file_key or resolved_file.path
        file_changes: list[ExecutedFileChange] = []
        if isinstance(resolved_file, (WriteFile, EditFile)):
            if expected_digest is None:
                raise BackendError("file_write_unprepared")
            changed = (
                edit_file(resolved_root, resolved_file, expected_digest)
                if isinstance(resolved_file, EditFile)
                else write_file(
                    resolved_root,
                    FileWrite(
                        path=resolved_file.path,
                        content=resolved_file.content,
                        expected_digest=expected_digest,
                    ),
                )
            )
            output = json.dumps({"path": changed.path, "digest": changed.digest})
            observation = FilePresent(
                path=observation_path,
                root=str(resolved_root.resolve()),
                digest=changed.digest,
            )
            file_changes = [applied_change(observation_path, "write", changed.diff)]
        else:
            content = read_file(
                resolved_root,
                resolved_file.path,
                resolved_file.offset,
                resolved_file.limit,
                max_bytes=16 * 1024 * 1024,
            )
            output = content.model_dump_json()
            observation = FilePresent(
                path=observation_path,
                root=str(resolved_root.resolve()),
                digest=content.digest,
            )
        return ToolResult(
            call_id=call_id,
            exit_code=0,
            stdout=output,
            stderr="",
            file_observation=observation,
            file_changes=file_changes,
        )
    except BackendError as error:
        if error.code == "file_outcome_unknown":
            raise
        absent = (
            FileAbsent(path=file_key or resolved_file.path, root=str(resolved_root.resolve()))
            if isinstance(resolved_file, ReadFile)
            and error.code == "workspace_missing"
            and resolved_root is not None
            else None
        )
        return ToolResult(
            call_id=call_id,
            exit_code=1,
            stdout="",
            stderr=error.code,
            file_observation=absent,
        )


async def _wait_inline_cleanup(
    finished: asyncio.Event,
    timeout_seconds: float,
) -> bool:
    """取消内联工具后在有限窗口内等待工作线程真实退出，诚实回报资源是否已清理完毕。"""
    if finished.is_set():
        return True
    try:
        await asyncio.wait_for(finished.wait(), timeout=timeout_seconds)
        return True
    except (TimeoutError, asyncio.CancelledError):
        return finished.is_set()


async def run_inline_tool(
    tool_name: str,
    *,
    call_id: str,
    context: InlineToolContext,
    file: ReadFile | WriteFile | EditFile | FileGlob | FileGrep | GitDiff | None = None,
    expected_digest: str | None = None,
    expected_root: str = "",
    patch: PreparedPatch | None = None,
    output_read: OutputRead | None = None,
    timeout_seconds: int = 30,
    cleanup_timeout_seconds: float = _DEFAULT_CLEANUP_WAIT_SECONDS,
) -> ToolResult:
    """在受控线程池中异步执行纯工作区文件与本地只读检查工具。"""
    if not can_run_inline(tool_name):
        raise BackendError("tool_not_inline", f"工具 {tool_name} 不支持内联快速路径")
    cancellation = _InlineCancellation()
    loop = asyncio.get_running_loop()
    finished = asyncio.Event()

    def _run_in_worker() -> ToolResult:
        try:
            return _execute_inline_sync(
                tool_name,
                call_id=call_id,
                context=context,
                file=file,
                expected_digest=expected_digest,
                expected_root=expected_root,
                patch=patch,
                output_read=output_read,
                timeout_seconds=timeout_seconds,
                cancellation=cancellation,
            )
        finally:
            with contextlib.suppress(RuntimeError):
                loop.call_soon_threadsafe(finished.set)

    cf_future = _POOL.get().submit(_run_in_worker)
    future = asyncio.wrap_future(cf_future, loop=loop)
    try:
        return await future
    except asyncio.CancelledError:
        cancellation.cancel()
        if cf_future.cancelled() or cf_future.cancel() or cf_future.done():
            raise
        clean = await _wait_inline_cleanup(finished, cleanup_timeout_seconds)
        if not clean:
            raise InlineCleanupPendingError(finished=finished) from None
        raise
    except _InlineCancelledError as error:
        raise asyncio.CancelledError() from error
