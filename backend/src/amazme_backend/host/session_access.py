from __future__ import annotations

import asyncio
import contextlib
import time
from collections import OrderedDict
from collections.abc import AsyncGenerator, Awaitable, Callable
from contextlib import asynccontextmanager
from dataclasses import dataclass
from pathlib import Path

import httpx
from pydantic import BaseModel

from amazme_backend.contracts.execution import Cleanup, ProcessLease, SupervisorHealth, WorkerInfo
from amazme_backend.contracts.identity import Identity
from amazme_backend.contracts.ipc.supervisor import StopWorker, WorkerSpec
from amazme_backend.execution.processes import exited, wait_exited
from amazme_backend.host.integrations import IntegrationOperations
from amazme_backend.host.lifecycle import HostLifecycle
from amazme_backend.host.session_view import SessionView
from amazme_backend.platform.ipc import Peer
from amazme_backend.profiles.layout import session_database
from amazme_backend.profiles.profile import wait_peer
from amazme_backend.sessions.client import SessionRelay
from amazme_backend.sessions.service import SessionOps, SessionStore
from amazme_backend.shared.errors import BackendError

WORKER_CACHE_TTL_S = 15.0
READER_CACHE_TTL_S = 30.0
READER_CACHE_LIMIT = 16


@dataclass
class CachedWorker:
    worker_id: str
    peer: Peer
    process_lease: ProcessLease | None
    verified_at: float
    in_flight: int = 0
    retired: bool = False
    closed: bool = False

    async def _close_if_idle(self) -> None:
        if self.retired and self.in_flight == 0 and not self.closed:
            self.closed = True
            with contextlib.suppress(OSError, RuntimeError):
                await self.peer.close()

    async def retire(self) -> None:
        """标记缓存连接已失效；若仍有在途请求则延后至最后一个请求结束后关闭。"""
        self.retired = True
        await self._close_if_idle()

    async def call[T: BaseModel](
        self, method: str, path: str, response: type[T], body: BaseModel | None = None
    ) -> T:
        if self.closed:
            raise BackendError("worker_unavailable", status=503)
        self.in_flight += 1
        try:
            return await self.peer.call(method, path, response, body)
        finally:
            self.in_flight = max(0, self.in_flight - 1)
            await self._close_if_idle()


class _BorrowedPeer(Peer):
    """引用计数代理：保护并发请求不被缓存驱逐或失效中途关闭底层连接。"""

    def __init__(self, entry: CachedWorker):
        self.entry = entry

    async def call[T: BaseModel](
        self, method: str, path: str, response: type[T], body: BaseModel | None = None
    ) -> T:
        return await self.entry.call(method, path, response, body)

    async def close(self) -> None:
        pass


@dataclass
class _CachedReader:
    store: SessionStore
    identity: tuple[int, int]
    last_used: float
    in_use: int = 0
    evicted: bool = False


class ReadPeer(Peer):
    """A borrowed diagnostic capability cannot issue business mutations or close its owner."""

    def __init__(self, peer: Peer):
        self.peer = peer

    async def call[T: BaseModel](
        self, method: str, path: str, response: type[T], body: BaseModel | None = None
    ) -> T:
        if method != "GET" or body is not None:
            raise BackendError("read_only_peer")
        return await self.peer.call(method, path, response)

    async def close(self) -> None:
        pass


class WorkerSessions:
    def __init__(self, integrations: IntegrationOperations, lifecycle: HostLifecycle):
        self.integrations = integrations
        self.lifecycle = lifecycle
        self.worker_peers: dict[str, CachedWorker] = {}
        self.worker_locks: dict[str, asyncio.Lock] = {}
        self._readers: OrderedDict[str, _CachedReader] = OrderedDict()
        self._reader_lock = asyncio.Lock()
        self._session_signals: dict[str, asyncio.Event] = {}

    def notify_session(self, session: str) -> None:
        """唤醒正在监听该会话事件的进程内订阅者（如 WebSocket 流）。"""
        signal = self._session_signals.get(session)
        if signal is not None:
            self._session_signals[session] = asyncio.Event()
            signal.set()

    def session_signal(self, session: str) -> asyncio.Event:
        """获取当前轮次的会话事件信号对象；调用方应在读取前捕获以防错过通知。"""
        signal = self._session_signals.get(session)
        if signal is None:
            signal = asyncio.Event()
            self._session_signals[session] = signal
        return signal

    def discard_session_signal(self, session: str) -> None:
        """在会话删除或归档时唤醒并移除进程内信号，避免字典无界增长。"""
        signal = self._session_signals.pop(session, None)
        if signal is not None:
            signal.set()

    async def invalidate_worker(self, session: str) -> None:
        """失效并延迟关闭指定会话的缓存 worker peer 连接。"""
        cached = self.worker_peers.pop(session, None)
        if cached is not None:
            await cached.retire()
        self.notify_session(session)

    async def invalidate_reader(self, session: str) -> None:
        """失效并关闭指定会话的只读缓存连接（删除或归档会话前必须调用以释放文件句柄）。"""
        to_close: SessionStore | None = None
        async with self._reader_lock:
            entry = self._readers.pop(session, None)
            if entry is not None:
                entry.evicted = True
                if entry.in_use == 0:
                    to_close = entry.store
        if to_close is not None:
            with contextlib.suppress(OSError, RuntimeError):
                await to_close.close()

    async def close_readers(self) -> None:
        """关闭所有缓存的只读会话连接。"""
        stores: list[SessionStore] = []
        async with self._reader_lock:
            for entry in list(self._readers.values()):
                entry.evicted = True
                if entry.in_use == 0:
                    stores.append(entry.store)
            self._readers.clear()
        for store in stores:
            with contextlib.suppress(OSError, RuntimeError):
                await store.close()

    async def close_all(self) -> None:
        """关闭所有缓存的只读连接与 worker peer 连接，并唤醒清理所有会话信号。"""
        await self.close_readers()
        for cached in list(self.worker_peers.values()):
            await cached.retire()
        self.worker_peers.clear()
        for signal in list(self._session_signals.values()):
            signal.set()
        self._session_signals.clear()

    async def _evict_stale_readers_locked(self, now: float) -> list[SessionStore]:
        evicted: list[SessionStore] = []
        for key in list(self._readers.keys()):
            entry = self._readers[key]
            if entry.in_use == 0 and (now - entry.last_used > READER_CACHE_TTL_S):
                self._readers.pop(key, None)
                entry.evicted = True
                evicted.append(entry.store)
        while len(self._readers) >= READER_CACHE_LIMIT:
            victim_key: str | None = None
            for key, entry in self._readers.items():
                if entry.in_use == 0:
                    victim_key = key
                    break
            if victim_key is None:
                break
            victim = self._readers.pop(victim_key)
            victim.evicted = True
            evicted.append(victim.store)
        return evicted

    async def _acquire_reader(self, session: str) -> _CachedReader:
        path = session_database(self.lifecycle.profile.path, session)
        try:
            stat = path.stat()
        except OSError as exc:
            raise BackendError("storage_missing", status=503) from exc
        if stat.st_size == 0:
            raise BackendError("storage_missing", status=503)
        identity = (stat.st_dev, stat.st_ino)
        now = time.monotonic()
        stale_stores: list[SessionStore] = []
        async with self._reader_lock:
            existing = self._readers.get(session)
            if existing is not None:
                if existing.identity == identity and not existing.store.failed:
                    existing.in_use += 1
                    existing.last_used = now
                    self._readers.move_to_end(session)
                    return existing
                self._readers.pop(session, None)
                existing.evicted = True
                if existing.in_use == 0:
                    stale_stores.append(existing.store)
            stale_stores.extend(await self._evict_stale_readers_locked(now))
        for store in stale_stores:
            with contextlib.suppress(OSError, RuntimeError):
                await store.close()
        store = SessionStore(path, session, require_existing=True, read_only=True)
        try:
            await store.initialize()
        except BaseException:
            await store.close()
            raise
        entry = _CachedReader(store=store, identity=identity, last_used=time.monotonic(), in_use=1)
        replaced: SessionStore | None = None
        selected = entry
        async with self._reader_lock:
            prev = self._readers.get(session)
            if prev is not None and prev.identity == identity and not prev.evicted:
                prev.in_use += 1
                prev.last_used = time.monotonic()
                self._readers.move_to_end(session)
                replaced = store
                selected = prev
            else:
                if prev is not None:
                    prev.evicted = True
                    if prev.in_use == 0:
                        replaced = prev.store
                self._readers[session] = entry
        if replaced is not None:
            with contextlib.suppress(OSError, RuntimeError):
                await replaced.close()
        return selected

    async def _release_reader(self, entry: _CachedReader) -> None:
        to_close: SessionStore | None = None
        async with self._reader_lock:
            entry.in_use = max(0, entry.in_use - 1)
            entry.last_used = time.monotonic()
            if (entry.evicted or entry.store.failed) and entry.in_use == 0:
                to_close = entry.store
                if entry.store.failed:
                    for key, value in list(self._readers.items()):
                        if value is entry:
                            self._readers.pop(key, None)
                            break
        if to_close is not None:
            with contextlib.suppress(OSError, RuntimeError):
                await to_close.close()

    async def read[T](self, session: str, operation: Callable[[SessionView], Awaitable[T]]) -> T:
        entry = await self._acquire_reader(session)
        try:
            return await operation(entry.store)
        finally:
            await self._release_reader(entry)

    async def operate[T](
        self,
        session: str,
        operation: Callable[[SessionOps], Awaitable[T]],
        *,
        require_active: bool = True,
        write: bool = True,
    ) -> T:
        self.lifecycle.admit()
        source = await self.lifecycle.store.session(session)
        if source is None:
            raise BackendError("session_not_found", status=404)
        if require_active and (not source.prepared):
            raise BackendError("branch_preparation_pending")
        if require_active and source.archived:
            raise BackendError("session_archived")
        if not write and session_database(self.lifecycle.profile.path, session).is_file():
            return await self.read(session, operation)
        if write and source.archived:
            async with self.maintenance(session, allow_business=True) as client:
                result = await operation(client)
                self.notify_session(session)
                return result
        result = await operation(SessionRelay(await self.worker(session)))
        if write:
            self.notify_session(session)
        return result

    async def _fast_cached_reader(self, session: str) -> ReadPeer | None:
        """缓存命中时直接复用已有 worker peer，不再每次读流都调 Supervisor GET /health。"""
        cached = self.worker_peers.get(session)
        if cached is None or not self.lifecycle.attached:
            return None
        if cached.process_lease is not None and exited(cached.process_lease):
            if self.worker_peers.get(session) is cached:
                self.worker_peers.pop(session, None)
            await cached.retire()
            return None
        now = time.monotonic()
        if now - cached.verified_at < WORKER_CACHE_TTL_S:
            return ReadPeer(_BorrowedPeer(cached))
        try:
            identity = await asyncio.wait_for(cached.call("GET", "/identity", Identity), 2.0)
            if (
                identity.instance_id != cached.worker_id
                or identity.profile_id != self.lifecycle.profile.config.profile_id
                or identity.role != "worker"
                or identity.host_epoch != self.lifecycle.fence.host_epoch
                or identity.state == "stopping"
                or (cached.process_lease is not None and exited(cached.process_lease))
            ):
                raise BackendError("worker_identity_mismatch", status=503)
            cached.verified_at = now
            return ReadPeer(_BorrowedPeer(cached))
        except (BackendError, httpx.TransportError, TimeoutError, OSError):
            if self.worker_peers.get(session) is cached:
                self.worker_peers.pop(session, None)
            await cached.retire()
            return None

    async def reader(self, session: str) -> ReadPeer:
        self.lifecycle.admit()
        fast = await self._fast_cached_reader(session)
        if fast is not None:
            return fast
        async with self.worker_locks.setdefault(session, asyncio.Lock()):
            fast = await self._fast_cached_reader(session)
            if fast is not None:
                return fast
            await self.lifecycle.require_session(session)
            service = await self.lifecycle.store.service()
            if service and (not exited(service.process_lease)):
                if service.state in {"stopping", "stopped"}:
                    raise BackendError("supervisor_retirement_pending", status=503)
                health = await self.lifecycle.supervisor.call("GET", "/health", SupervisorHealth)
                self.lifecycle.check_supervisor(health.identity, service, fenced=True)
                if health.identity.state == "stopping":
                    raise BackendError("supervisor_retirement_pending", status=503)
                owners = [w for w in health.workers if w.session_id == session and w.state != "stopped"]
                if len(owners) > 1:
                    raise BackendError("participant_identity_mismatch", status=503)
                if owners:
                    info = owners[0]
                    if (
                        (info.host_epoch != self.lifecycle.fence.host_epoch)
                        or (info.process_lease is None)
                        or (exited(info.process_lease))
                        or (info.state == "stopping")
                    ):
                        raise BackendError("worker_identity_mismatch", status=503)
                    cached = self.worker_peers.get(session)
                    if cached and cached.worker_id != info.worker_id:
                        self.worker_peers.pop(session, None)
                        await cached.retire()
                        cached = None
                    fresh_peer: Peer | None = None
                    probe_peer: Peer
                    if cached is not None:
                        probe_peer = _BorrowedPeer(cached)
                    else:
                        fresh_peer = Peer(Path(info.socket), self.lifecycle.profile.token)
                        probe_peer = fresh_peer
                    try:
                        identity = await wait_peer(
                            probe_peer,
                            timeout=3,
                            instance=info.worker_id,
                            profile=self.lifecycle.profile.config.profile_id,
                        )
                        if (
                            (identity.role != "worker")
                            or (identity.host_epoch != self.lifecycle.fence.host_epoch)
                            or (identity.state == "stopping")
                            or (exited(info.process_lease))
                        ):
                            raise BackendError("worker_identity_mismatch", status=503)
                    except BaseException:
                        if cached is not None:
                            if self.worker_peers.get(session) is cached:
                                self.worker_peers.pop(session, None)
                            await cached.retire()
                        elif fresh_peer is not None:
                            await fresh_peer.close()
                        raise
                    if cached is not None:
                        cached.process_lease = info.process_lease
                        cached.verified_at = time.monotonic()
                        entry = cached
                    else:
                        assert fresh_peer is not None
                        entry = CachedWorker(
                            worker_id=info.worker_id,
                            peer=fresh_peer,
                            process_lease=info.process_lease,
                            verified_at=time.monotonic(),
                        )
                        self.worker_peers[session] = entry
                    return ReadPeer(_BorrowedPeer(entry))
                failures = health.session_errors.get(session, [])
                if "worker_restart_budget_exhausted" in failures:
                    raise BackendError("worker_restart_budget_exhausted", status=503)
                if failures or health.blocked or health.identity.state == "blocked":
                    raise BackendError("diagnostic_worker_unavailable", status=503)
        return ReadPeer(await self.worker(session))

    async def worker(self, session: str, *, maintenance: bool = False) -> Peer:
        self.lifecycle.admit()
        if maintenance:
            return await self.reader(session)
        async with self.worker_locks.setdefault(session, asyncio.Lock()):
            await self.lifecycle.require_session(session)
            await self.lifecycle.ensure_supervisor()
            health = await self.lifecycle.supervisor.call("GET", "/health", SupervisorHealth)
            service = await self.lifecycle.store.service()
            if service is None:
                raise BackendError("supervisor_unavailable", status=503)
            self.lifecycle.check_supervisor(health.identity, service, fenced=True)
            if "worker_restart_budget_exhausted" in health.session_errors.get(session, []):
                raise BackendError("worker_restart_budget_exhausted", status=503)
            if health.blocked or health.session_errors.get(session) or health.identity.state != "ready":
                raise BackendError("execution_blocked", status=503)
            await self.integrations.sync_plugin_packages(session)
            await self.integrations.sync_mcp_configuration(session)
            info = await self.lifecycle.supervisor.call(
                "POST",
                "/workers/ensure",
                WorkerInfo,
                WorkerSpec(**self.lifecycle.fence.model_dump(), session_id=session),
            )
            if (
                info.session_id != session
                or info.purpose != "business"
                or info.process_lease is None
                or exited(info.process_lease)
                or info.state not in {"starting", "ready"}
            ):
                raise BackendError("worker_identity_mismatch", status=503)
            cached = self.worker_peers.get(session)
            if cached and cached.worker_id == info.worker_id:
                cached.process_lease = info.process_lease
                cached.verified_at = time.monotonic()
                return _BorrowedPeer(cached)
            if cached:
                self.worker_peers.pop(session, None)
                await cached.retire()
            peer = Peer(Path(info.socket), self.lifecycle.profile.token)
            try:
                identity = await wait_peer(
                    peer,
                    timeout=30,
                    instance=info.worker_id,
                    profile=self.lifecycle.profile.config.profile_id,
                )
                if identity.role != "worker" or identity.host_epoch != self.lifecycle.fence.host_epoch:
                    raise BackendError("worker_identity_mismatch", status=503)
            except BaseException:
                await peer.close()
                raise
            entry = CachedWorker(
                worker_id=info.worker_id,
                peer=peer,
                process_lease=info.process_lease,
                verified_at=time.monotonic(),
            )
            self.worker_peers[session] = entry
            return _BorrowedPeer(entry)

    @asynccontextmanager
    async def maintenance(
        self, session: str, *, closing: bool = False, allow_business: bool = False
    ) -> AsyncGenerator[SessionRelay]:
        async with self.worker_locks.setdefault(session, asyncio.Lock()):
            if not closing:
                self.lifecycle.admit()
                await self.lifecycle.ensure_supervisor()
            else:
                await self.lifecycle.ensure_supervisor(for_shutdown=True)
            service = await self.lifecycle.store.service()
            if service is None or service.state != "running" or exited(service.process_lease):
                raise BackendError("supervisor_unavailable", status=503)
            health = await self.lifecycle.supervisor.call("GET", "/health", SupervisorHealth)
            self.lifecycle.check_supervisor(health.identity, service, fenced=True)
            owners = [w for w in health.workers if w.session_id == session and w.state != "stopped"]
            if len(owners) > 1:
                raise BackendError("participant_identity_mismatch", status=503)
            info = (
                owners[0]
                if owners
                else await self.lifecycle.supervisor.call(
                    "POST",
                    "/workers/ensure",
                    WorkerInfo,
                    WorkerSpec(
                        **self.lifecycle.fence.model_dump(), session_id=session, purpose="validation",
                    ),
                )
            )
            if (
                info.process_lease is None
                or exited(info.process_lease)
                or info.state not in {"starting", "ready"}
            ):
                raise BackendError("worker_identity_mismatch", status=503)
            if not closing and not allow_business and info.purpose != "validation":
                raise BackendError("worker_identity_conflict", status=503)
            peer = Peer(Path(info.socket), self.lifecycle.profile.token)
            try:
                identity = await wait_peer(
                    peer,
                    timeout=30,
                    instance=info.worker_id,
                    profile=self.lifecycle.profile.config.profile_id,
                )
                if identity.role != "worker" or identity.host_epoch != self.lifecycle.fence.host_epoch:
                    raise BackendError("worker_identity_mismatch", status=503)
                yield SessionRelay(peer)
            finally:
                await peer.close()
                if info.purpose == "validation":
                    current = await self.lifecycle.supervisor.call("GET", "/health", SupervisorHealth)
                    self.lifecycle.check_supervisor(current.identity, service, fenced=True)
                    owner = next((w for w in current.workers if w.worker_id == info.worker_id), None)
                    if owner is None or owner.process_lease != info.process_lease:
                        raise BackendError("participant_identity_mismatch", status=503)
                    if owner.state != "stopped":
                        proof = await self.lifecycle.supervisor.call(
                            "POST",
                            "/workers/stop",
                            Cleanup,
                            StopWorker(
                                **self.lifecycle.fence.model_dump(),
                                session_id=session,
                                worker_id=owner.worker_id,
                                execution_epoch=owner.execution_epoch,
                                reason="maintenance",
                            ),
                        )
                        if (
                            proof.state != "clean"
                            or not proof.proof_id
                            or proof.session_id != session
                            or (proof.execution_epoch != owner.execution_epoch)
                        ):
                            raise BackendError("execution_cleanup_pending", status=503)
                    await wait_exited(info.process_lease)
                    cached = self.worker_peers.pop(session, None)
                    if cached:
                        await cached.retire()
