"""Bounded, stop-and-wait, event-driven delivery of complete session transactions."""

from __future__ import annotations

import asyncio
import contextlib
import re
from dataclasses import dataclass, field
from typing import TYPE_CHECKING
from urllib.parse import urlencode
from weakref import WeakKeyDictionary

import httpx
from fastapi import WebSocket, WebSocketDisconnect
from pydantic import ValidationError

from amazme_backend.contracts.events import Replay, Snapshot, Stream, StreamAck, StreamHello
from amazme_backend.shared.errors import BackendError

if TYPE_CHECKING:
    from amazme_backend.host.service import Host

HELLO_TIMEOUT = 5.0
ACK_TIMEOUT = 10.0
SEND_TIMEOUT = 5.0
PEER_TIMEOUT = 30.0
# 事件驱动长轮询窗口（毫秒）：有新事件 <1ms 即时返回，空载仅每 4s 保活一次，彻底消除 250ms 盲轮询风暴。
LONG_POLL_MS = 4000
SNAPSHOT_INTERVAL = 30.0
MAX_INPUT_BYTES = 4096
# Includes the complete pending snapshot, not just the 512 KiB replay window.
# Session admission must also bound cumulative history/effects to this wire budget.
MAX_FRAME_BYTES = 33 * 1024 * 1024
MAX_CONNECTIONS = 128
MAX_BATCHES = 16
_SEQUENCE = re.compile(r"(?:0|[1-9][0-9]{0,17})\Z")


@dataclass
class Connections:
    sockets: set[WebSocket] = field(default_factory=lambda: set[WebSocket]())
    bindings: dict[str, WebSocket] = field(default_factory=lambda: dict[str, WebSocket]())


_connections: WeakKeyDictionary[Host, Connections] = WeakKeyDictionary()


def sequence(value: str) -> int:
    if not _SEQUENCE.fullmatch(value):
        raise BackendError("invalid_stream_sequence")
    return int(value)


def valid_replay(value: Replay, stream_id: str, cursor: int) -> bool:
    """A replay watermark covers exactly the complete transactions delivered."""
    if value.resync or value.stream_id != stream_id or len(value.batches) > MAX_BATCHES:
        return False
    try:
        for batch in value.batches:
            if (batch.stream_id != stream_id or sequence(batch.seq) != cursor + 1
                    or sequence(batch.base_revision) != cursor or sequence(batch.revision) != cursor + 1
                    or not batch.events or any(event.seq != batch.seq for event in batch.events)):
                return False
            cursor += 1
        return sequence(value.seq) == cursor
    except BackendError:
        return False


async def receive(socket: WebSocket) -> str:
    raw = await socket.receive_text()
    if len(raw.encode("utf-8")) > MAX_INPUT_BYTES:
        raise BackendError("stream_input_too_large")
    return raw


async def close(socket: WebSocket, code: int, reason: str) -> None:
    with contextlib.suppress(RuntimeError, WebSocketDisconnect, TimeoutError, OSError):
        await asyncio.wait_for(socket.close(code=code, reason=reason[:100]), SEND_TIMEOUT)


async def serve_stream(owner: Host, socket: WebSocket, session: str) -> None:
    """Host authenticates/accepts the socket; hello binds it before any worker access."""
    connections = _connections.setdefault(owner, Connections())
    if len(connections.sockets) >= MAX_CONNECTIONS:
        await close(socket, 1013, "stream_capacity")
        return
    connections.sockets.add(socket)
    hello: StreamHello | None = None
    incoming: asyncio.Task[str] | None = None
    try:
        hello = StreamHello.model_validate_json(await asyncio.wait_for(receive(socket), HELLO_TIMEOUT))
        owner.sessions.check_attachment(hello.binding_id, session)
        if hello.binding_id in connections.bindings:
            raise BackendError("binding_in_use")
        connections.bindings[hello.binding_id] = socket
        binding = hello.binding_id

        def check() -> None:
            owner.sessions.check_attachment(binding, session)
            if connections.bindings.get(binding) is not socket or owner.lifecycle.closing:
                raise BackendError("stale_stream_binding")

        async def snapshot(reason: str) -> Stream:
            check()
            try:
                async with asyncio.timeout(PEER_TIMEOUT):
                    peer = await owner.access.reader(session)
                    value = await peer.call("GET", "/snapshot", Snapshot)
            except (httpx.TransportError, OSError):
                await owner.access.invalidate_worker(session)
                raise
            check()
            if value.session_id != session or not value.stream_id:
                raise BackendError("snapshot_identity_mismatch")
            sequence(value.seq)
            return Stream(snapshot=value, stream_id=value.stream_id, binding_id=binding, resync=reason)

        async def replay(stream_id: str, cursor: int, *, wait_ms: int = 0) -> Replay:
            check()
            query: dict[str, str | int] = {"after": cursor, "stream_id": stream_id}
            if wait_ms > 0:
                query["wait_ms"] = wait_ms
            try:
                async with asyncio.timeout(PEER_TIMEOUT):
                    peer = await owner.access.reader(session)
                    value = await peer.call("GET", "/events?" + urlencode(query), Replay)
            except (httpx.TransportError, OSError):
                await owner.access.invalidate_worker(session)
                raise
            check()
            return value

        stream_id, cursor = hello.stream_id, sequence(hello.after)
        frame: Stream | None = None
        if stream_id:
            value = await replay(stream_id, cursor, wait_ms=0)
            if valid_replay(value, stream_id, cursor) and value.batches:
                frame = Stream(batches=value.batches, stream_id=stream_id, binding_id=binding)
            elif not valid_replay(value, stream_id, cursor):
                frame = await snapshot("cursor_unavailable")
        if frame is None:
            frame = await snapshot("initial" if not stream_id else "current")
        incoming = asyncio.create_task(receive(socket))
        snapshot_at = asyncio.get_running_loop().time()
        while True:
            check()
            if frame is not None:
                # One bounded frame in flight. No producer, fan-out queue or history pin.
                payload = frame.model_dump_json()
                if len(payload.encode("utf-8")) > MAX_FRAME_BYTES:
                    await close(socket, 1009, "stream_frame_too_large")
                    return
                check()
                if incoming.done():
                    incoming.result()
                    raise BackendError("unsolicited_ack")
                await asyncio.wait_for(socket.send_text(payload), SEND_TIMEOUT)
                expected = frame.snapshot.seq if frame.snapshot else frame.batches[-1].seq
                ack = StreamAck.model_validate_json(await asyncio.wait_for(incoming, ACK_TIMEOUT))
                check()
                if (ack.binding_id, ack.stream_id, ack.seq) != (binding, frame.stream_id, expected):
                    raise BackendError("invalid_ack")
                stream_id, cursor = frame.stream_id, sequence(expected)
                if frame.snapshot:
                    snapshot_at = asyncio.get_running_loop().time()
                incoming = asyncio.create_task(receive(socket))
                frame = None
            now = asyncio.get_running_loop().time()
            remaining_snapshot = SNAPSHOT_INTERVAL - (now - snapshot_at)
            if remaining_snapshot <= 0:
                frame = await snapshot("refresh")
                continue
            wait_ms = min(LONG_POLL_MS, max(200, int(remaining_snapshot * 1000)))
            host_signal = owner.access.session_signal(session)
            replay_task = asyncio.create_task(replay(stream_id, cursor, wait_ms=wait_ms))
            signal_task = asyncio.create_task(host_signal.wait())
            try:
                done, pending = await asyncio.wait(
                    {incoming, replay_task, signal_task},
                    return_when=asyncio.FIRST_COMPLETED,
                )
                if incoming in done:
                    for task in pending:
                        task.cancel()
                    for task in pending:
                        with contextlib.suppress(
                            asyncio.CancelledError,
                            httpx.TransportError,
                            OSError,
                            BackendError,
                            TimeoutError,
                        ):
                            await task
                    incoming.result()
                    raise BackendError("unsolicited_ack")
                if replay_task in done:
                    signal_task.cancel()
                    with contextlib.suppress(asyncio.CancelledError):
                        await signal_task
                    value = replay_task.result()
                else:
                    # Host 侧收到该会话变更信号：立即打断当前长轮询并发起一次即时重放。
                    replay_task.cancel()
                    with contextlib.suppress(asyncio.CancelledError, httpx.TransportError, OSError, BackendError, TimeoutError):
                        await replay_task
                    value = await replay(stream_id, cursor, wait_ms=0)
            except BaseException:
                for task in (replay_task, signal_task):
                    if not task.done():
                        task.cancel()
                await asyncio.gather(replay_task, signal_task, return_exceptions=True)
                raise
            if not valid_replay(value, stream_id, cursor):
                frame = await snapshot("cursor_unavailable")
            elif value.batches:
                frame = Stream(batches=value.batches, stream_id=stream_id, binding_id=binding)
    except WebSocketDisconnect:
        pass
    except TimeoutError:
        await close(socket, 1013, "stream_timeout")
    except (ValidationError, ValueError, KeyError):
        await close(socket, 1008, "invalid_stream_message")
    except BackendError as error:
        await close(socket, 1008, error.code)
    except (httpx.TransportError, OSError):
        await close(socket, 1012, "runtime_recovering")
    finally:
        if incoming is not None:
            incoming.cancel()
            with contextlib.suppress(asyncio.CancelledError, WebSocketDisconnect, BackendError, ValueError, KeyError):
                await incoming
        if hello and connections.bindings.get(hello.binding_id) is socket:
            connections.bindings.pop(hello.binding_id)
        connections.sockets.discard(socket)
        if not connections.sockets:
            _connections.pop(owner, None)
