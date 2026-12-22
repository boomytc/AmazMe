"""托管式原生服务（PTY / MCP / Plugin / Codemode）的进程所有权与事件驱动看守。"""

from __future__ import annotations

import asyncio
import contextlib
import json
import os
import select
import signal
import socket
import subprocess
import time
from pathlib import Path
from typing import Literal

import psutil

from amazme_backend.execution.native import LocalReport, ProcessIdentity, stop_tracked, tool_environment
from amazme_backend.execution.processes import ProcessReservation, retain_inherited
from amazme_backend.platform.ipc import child_command
from amazme_backend.platform.private_files import private_write

_IDLE_SWEEP_SECONDS = 5.0
_TRAFFIC_YIELD_SECONDS = 0.05
_MAX_TRACKED_PROCESSES = 256


def _scan_descendants(tracked: dict[int, ProcessIdentity]) -> None:
    """按需扫描已知进程树的后代，仅用于启动快照、低频巡检与退出清理。"""
    for identity in list(tracked.values()):
        process = identity.live()
        if process is None:
            continue
        with contextlib.suppress(psutil.NoSuchProcess, psutil.AccessDenied):
            for child in process.children(recursive=True):
                if len(tracked) >= _MAX_TRACKED_PROCESSES:
                    raise RuntimeError("process_tracking_limit")
                tracked.setdefault(child.pid, ProcessIdentity.capture(child))


def _persist_tracked(
    directory: Path,
    tracked: dict[int, ProcessIdentity],
    observed: tuple[int, ...],
) -> tuple[int, ...]:
    current = tuple(tracked)
    if current != observed:
        private_write(
            directory / "tracked.json",
            json.dumps([item.model_dump() for item in tracked.values()]),
        )
    return current


def _drain_pipe(fd: int) -> None:
    while True:
        try:
            if not os.read(fd, 256):
                return
        except BlockingIOError:
            return


def runner(
    profile: Path,
    instance: str,
    lifetime_fd: int,
    directory: Path,
    kind: Literal["pty", "mcp", "plugin", "codemode"],
) -> None:
    retain_inherited(lifetime_fd, profile, "execution", instance)
    control = socket.socket(fileno=0)
    if kind == "codemode":
        from amazme_backend.execution.codemode.runtime import HELPER, source_node

        command = [str(source_node()), str(HELPER)]
    else:
        command = child_command({"pty": "pty-gate", "mcp": "mcp-gate", "plugin": "plugin-gate"}[kind])

    # 用 SIGCHLD 唤醒管道 + socketpair 断连检测实现零空转事件等待，取代 30ms psutil 忙轮询。
    sig_read, sig_write = os.pipe()
    os.set_blocking(sig_read, False)
    os.set_blocking(sig_write, False)
    previous_wakeup = signal.set_wakeup_fd(sig_write, warn_on_full_buffer=False)
    previous_handler = signal.getsignal(signal.SIGCHLD)
    signal.signal(signal.SIGCHLD, lambda _signum, _frame: None)

    gate: subprocess.Popen[bytes] | None = None
    tracked: dict[int, ProcessIdentity] = {}
    observed: tuple[int, ...] = ()
    reason = ""
    try:
        gate = subprocess.Popen(
            command,
            stdin=0,
            stdout=1,
            stderr=subprocess.DEVNULL,
            env=tool_environment(),
            start_new_session=True,
        )
        tracked[gate.pid] = ProcessIdentity.capture(psutil.Process(gate.pid))
        observed = _persist_tracked(directory, tracked, observed)
        last_scan = time.monotonic()

        while gate.poll() is None:
            remaining = max(0.05, _IDLE_SWEEP_SECONDS - (time.monotonic() - last_scan))
            readable, _, _ = select.select([control, sig_read], [], [], remaining)
            if sig_read in readable:
                _drain_pipe(sig_read)
                if gate.poll() is not None:
                    break
            if control in readable:
                try:
                    peeked = control.recv(1, socket.MSG_PEEK | socket.MSG_DONTWAIT)
                except BlockingIOError:
                    peeked = b"x"
                except OSError:
                    peeked = b""
                if not peeked:
                    reason = "owner_disconnected"
                    break
                # 对端有发给 gate 的业务字节尚未被读取，短让出 CPU 避免在 POLLIN 上空转，同时继续监听 SIGCHLD。
                woke, _, _ = select.select([sig_read], [], [], _TRAFFIC_YIELD_SECONDS)
                if sig_read in woke:
                    _drain_pipe(sig_read)
            now = time.monotonic()
            if now - last_scan >= _IDLE_SWEEP_SECONDS:
                # 按单调时钟间隔定期补充记录后代进程，即便持续有流量也保证 tracked.json 不漏记。
                _scan_descendants(tracked)
                observed = _persist_tracked(directory, tracked, observed)
                last_scan = now
    except BaseException as error:
        reason = type(error).__name__
    finally:
        with contextlib.suppress(ValueError, OSError):
            signal.set_wakeup_fd(previous_wakeup)
        with contextlib.suppress(ValueError, OSError):
            signal.signal(signal.SIGCHLD, previous_handler)
        for fd in (sig_read, sig_write):
            with contextlib.suppress(OSError):
                os.close(fd)
        with contextlib.suppress(RuntimeError):
            _scan_descendants(tracked)
        if tracked:
            _persist_tracked(directory, tracked, observed)
        stopped = stop_tracked(list(tracked.values()))
        if gate is not None:
            with contextlib.suppress(subprocess.TimeoutExpired):
                gate.wait(timeout=2)
        private_write(
            directory / "result.json",
            LocalReport(
                call_id=instance,
                stopped=stopped,
                reason=reason,
                tracked=list(tracked.values()),
            ).model_dump_json(),
        )


class ServiceProcess:
    def __init__(self, process: asyncio.subprocess.Process, sock: socket.socket):
        self.process, self.sock = process, sock

    @classmethod
    async def start(
        cls,
        profile: Path,
        instance: str,
        directory: Path,
        reservation: ProcessReservation,
        kind: Literal["pty", "mcp", "plugin", "codemode"],
    ) -> ServiceProcess:
        parent, child = socket.socketpair()
        try:
            process = await asyncio.create_subprocess_exec(
                *child_command(
                    "service-runner",
                    "--kind",
                    kind,
                    "--profile",
                    str(profile),
                    "--instance",
                    instance,
                    "--lifetime-fd",
                    str(reservation.fd),
                    "--directory",
                    str(directory),
                ),
                stdin=child.fileno(),
                stdout=child.fileno(),
                stderr=asyncio.subprocess.DEVNULL,
                pass_fds=(reservation.fd,),
                env=tool_environment(),
                start_new_session=True,
            )
            return cls(process, parent)
        except BaseException:
            parent.close()
            raise
        finally:
            child.close()

    async def close(self) -> None:
        with contextlib.suppress(OSError):
            self.sock.shutdown(socket.SHUT_RDWR)
        self.sock.close()
        try:
            await asyncio.wait_for(self.process.wait(), 6)
        except TimeoutError:
            self.process.kill()
            await self.process.wait()
