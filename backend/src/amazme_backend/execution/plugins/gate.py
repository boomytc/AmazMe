"""Load a pinned Python extension in the registered native service process."""

from __future__ import annotations

import asyncio
import contextlib
import hashlib
import importlib.util
import inspect
import os
import sys
import tempfile
from pathlib import Path
from typing import Literal, TextIO

from pydantic import Field, JsonValue

from amazme_backend.contracts.plugins import PluginReply
from amazme_backend.execution.sandbox import SandboxMode, SandboxPolicy, wrap_command
from amazme_backend.plugin_api import ExtensionAPI, ExtensionContext
from amazme_backend.shared.errors import BackendError
from amazme_backend.shared.model import Model

LIMIT = 8 * 1024 * 1024
_PERMIT_FD_PLACEHOLDER = "__AMAZME_PLUGIN_PERMIT_FD__"


class Permit(Model):
    session_id: str
    workspace: str
    entry: str
    digest: str
    config: dict[str, str]
    profile_dir: str = ""
    writable_paths: list[str] = Field(default_factory=list)
    sandbox_mode: SandboxMode = "best_effort"


class Request(Model):
    op: Literal['call', 'cancel', 'close']
    kind: Literal['tool', 'command'] = 'tool'
    call_id: str = ''
    name: str = ''
    arguments: dict[str, JsonValue] = Field(default_factory=dict)
    workspace: str = ''
    session_id: str = ''


def _read_stdin_line() -> bytes:
    raw = sys.stdin.buffer.readline(LIMIT + 1)
    if len(raw) > LIMIT or (raw and not raw.endswith(b'\n')):
        raise ValueError('plugin_protocol_limit')
    return raw


def _read_unbuffered_stdin_line() -> bytes:
    """在可能执行 os.execve 之前按字节读取首行，避免 userspace 缓冲吞掉后续协议帧。"""
    buf = bytearray()
    while True:
        chunk = os.read(0, 1)
        if not chunk:
            if buf:
                raise ValueError('plugin_protocol_limit')
            return b''
        buf.extend(chunk)
        if len(buf) > LIMIT:
            raise ValueError('plugin_protocol_limit')
        if chunk == b'\n':
            return bytes(buf)


def _write_reply(stream: TextIO, reply: PluginReply) -> None:
    raw = reply.model_dump_json()
    if len(raw.encode()) > LIMIT:
        raise ValueError('plugin_output_limit')
    stream.write(raw + '\n')
    stream.flush()


async def run(preloaded_permit: Permit | None = None) -> int:
    output = sys.stdout
    # Plugin prints are diagnostics, not protocol responses.
    sys.stdout = sys.stderr

    def send(reply: PluginReply) -> None:
        raw = reply.model_dump_json()
        if len(raw.encode()) > LIMIT:
            raise ValueError('plugin_output_limit')
        output.write(raw + '\n')
        output.flush()

    try:
        permit = (
            preloaded_permit
            if preloaded_permit is not None
            else Permit.model_validate_json(await asyncio.to_thread(_read_stdin_line))
        )
        entry = Path(permit.entry)
        with entry.open("rb") as stream:
            source = stream.read(1024 * 1024 + 1)
        if len(source) > 1024 * 1024:
            raise ValueError("plugin_source_limit")
        if hashlib.sha256(source).hexdigest() != permit.digest:
            raise ValueError('plugin_source_changed')
        if not permit.session_id or not os.path.isabs(permit.workspace):
            raise ValueError("plugin_context_required")
        os.chdir(permit.workspace)
        spec = importlib.util.spec_from_file_location('amazme_user_plugin', entry)
        if spec is None or spec.loader is None:
            raise ValueError('plugin_entry_invalid')
        sys.path.insert(0, str(entry.parent))
        module = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = module
        # Execute the bytes that were hashed, even if the source path changes afterward.
        exec(compile(source, str(entry), 'exec'), module.__dict__)
        setup = getattr(module, 'setup', None)
        if not callable(setup):
            raise ValueError('Plugin must export setup(api)')
        api = ExtensionAPI(ExtensionContext(permit.session_id, Path(permit.workspace), permit.config))
        loaded = setup(api)
        if inspect.isawaitable(loaded):
            await loaded
        send(PluginReply(phase='ready', tools=[tool.info for tool in [*api.tools.values(), *api.commands.values()]]))
    except Exception as error:
        send(PluginReply(phase='failed', error=str(error)[:500]))
        return 1

    current: asyncio.Task[None] | None = None
    context: ExtensionContext | None = None
    current_id = ''

    async def invoke(request: Request, ctx: ExtensionContext) -> None:
        try:
            tool = (api.tools if request.kind == "tool" else api.commands)[request.name]
            # Validation happens in the registered API closure before user execution.
            result = await tool.execute(request.call_id, dict(request.arguments), ctx)
            send(PluginReply(phase='done', call_id=request.call_id, result=result))
        except Exception as error:
            send(PluginReply(phase='failed', call_id=request.call_id, error=str(error)[:500]))

    try:
        while raw := await asyncio.to_thread(_read_stdin_line):
            request = Request.model_validate_json(raw)
            if request.op == 'close':
                return 0
            if request.op == 'cancel':
                if context is not None and request.call_id == current_id:
                    context.signal.set()
                continue
            if current is not None and not current.done():
                raise ValueError('plugin_busy')
            if request.workspace != permit.workspace or request.session_id != permit.session_id or not request.call_id:
                raise ValueError('plugin_context_required')
            context = ExtensionContext(permit.session_id, Path(permit.workspace), permit.config)
            current_id = request.call_id
            current = asyncio.create_task(invoke(request, context))
    finally:
        if context is not None:
            context.signal.set()
        if current is not None:
            current.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await current
    return 0


def _exec_in_sandbox(permit: Permit) -> None:
    """用内核沙箱原位替换当前 plugin-gate 进程映像，通过已解链匿名 fd 隔离传递 permit 凭据。"""
    if not permit.session_id or not os.path.isabs(permit.workspace):
        raise ValueError("plugin_context_required")
    policy = SandboxPolicy(
        workspace_dir=Path(permit.workspace),
        profile_dir=Path(permit.profile_dir) if permit.profile_dir else None,
        writable_paths=tuple(Path(item) for item in permit.writable_paths),
        mode=permit.sandbox_mode,
    )
    sandboxed = wrap_command(
        policy,
        [sys.executable, "-m", "amazme_backend.execution.plugins.gate", "--sandboxed-fd", _PERMIT_FD_PLACEHOLDER],
        os.environ,
    )
    if sandboxed.enforcement != "enforced":
        return
    encoded = permit.model_dump_json().encode("utf-8")
    if len(encoded) > LIMIT:
        raise ValueError("plugin_protocol_limit")
    # 使用已从目录树解链的匿名临时文件传递 permit，不落入共享 amazme-sandbox-tmp-{uid} 目录，
    # 避免同 UID 其他沙箱进程按路径读取 permit.config 凭据，且大 payload 不会触发管道写阻塞。
    with tempfile.TemporaryFile(mode="w+b") as anonymous:
        anonymous.write(encoded)
        anonymous.flush()
        anonymous.seek(0)
        permit_fd = os.dup(anonymous.fileno())
    os.set_inheritable(permit_fd, True)
    argv = [str(permit_fd) if item == _PERMIT_FD_PLACEHOLDER else item for item in sandboxed.argv]
    try:
        os.execve(argv[0], argv, sandboxed.env)
    except OSError:
        with contextlib.suppress(OSError):
            os.close(permit_fd)
        raise


def main() -> int:
    if len(sys.argv) >= 3 and sys.argv[1] == "--sandboxed-fd":
        try:
            permit_fd = int(sys.argv[2])
            if permit_fd < 3:
                raise ValueError("plugin_permit_fd_invalid")
            with os.fdopen(permit_fd, "rb") as stream:
                raw = stream.read(LIMIT + 1)
            if len(raw) > LIMIT:
                raise ValueError("plugin_protocol_limit")
            permit = Permit.model_validate_json(raw)
        except (ValueError, OSError) as error:
            _write_reply(sys.stdout, PluginReply(phase='failed', error=str(error)[:500]))
            return 1
        return asyncio.run(run(preloaded_permit=permit))

    try:
        permit = Permit.model_validate_json(_read_unbuffered_stdin_line())
        if permit.profile_dir or permit.sandbox_mode == "strict":
            _exec_in_sandbox(permit)
    except (BackendError, ValueError, OSError) as error:
        message = error.code if isinstance(error, BackendError) else str(error)[:500]
        _write_reply(sys.stdout, PluginReply(phase='failed', error=message))
        return 1
    return asyncio.run(run(preloaded_permit=permit))


if __name__ == '__main__':
    raise SystemExit(main())
