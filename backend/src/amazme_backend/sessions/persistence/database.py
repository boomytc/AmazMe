"""Session SQLite 连接生命周期管理：轻量快速开库、前向迁移、按需深度诊断与 inode 身份保护。"""

from __future__ import annotations

import asyncio
import sqlite3
import threading
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import IO, Literal

from amazme_backend.platform.private_files import lock
from amazme_backend.platform.sqlite_schema import Migration, migrate_schema
from amazme_backend.shared.errors import BackendError


class Database:
    def __init__(
        self,
        path: Path,
        *,
        require_existing: bool = False,
        read_only: bool = False,
        preflight: Callable[[sqlite3.Connection], None] | None = None,
        deep_verify: Callable[[sqlite3.Connection], None] | None = None,
        schema_version: int = 2,
        migrations: Sequence[Migration] = (),
        schema: str | None = None,
        verify_integrity: bool = False,
    ):
        self.path = path
        self.require_existing = require_existing
        self.read_only = read_only
        self.preflight = preflight
        self.deep_verify = deep_verify
        self.schema_version = schema_version
        self.migrations = tuple(migrations)
        self.schema = schema
        self.verify_on_open = verify_integrity
        # 仅写连接持有独占单线程执行器；只读连接使用锁 + 默认线程池，避免每次只读新建/销毁线程。
        self.pool: ThreadPoolExecutor | None = (
            None if read_only else ThreadPoolExecutor(max_workers=1, thread_name_prefix="sqlite-owner")
        )
        self._io_lock = threading.Lock()
        self.connection: sqlite3.Connection | None = None
        self.lock_file: IO[str] | None = None
        self.closed = False
        self.failure: str = ""
        self.identity: tuple[int, int] | None = None
        self._sync_mode: Literal["FULL", "NORMAL"] = "FULL"

    def _acquire_session_lock(self) -> None:
        """One writer owns session.sqlite. The lock is a sibling file, not the database inode."""
        if self.read_only or self.lock_file is not None or self.path.name != "session.sqlite":
            return
        try:
            self.lock_file = lock(self.path.with_name("session.lock"))
        except BlockingIOError as exc:
            raise BackendError("session_locked", status=409) from exc
        except OSError as exc:
            raise BackendError("session_lock_refused", status=409) from exc

    def _release_session_lock(self) -> None:
        if self.lock_file is not None:
            self.lock_file.close()
            self.lock_file = None

    def _validate_file(self, *, initialized: bool = True) -> None:
        """校验真实磁盘文件身份（st_dev/st_ino）；允许 WAL checkpoint/vacuum 后合法缩容。"""
        info = self.path.stat()
        if self.identity != (info.st_dev, info.st_ino):
            raise OSError("数据库文件身份发生变更")
        if initialized and info.st_size == 0:
            raise OSError("数据库文件被清空")

    def set_sync_mode(self, db: sqlite3.Connection, mode: Literal["FULL", "NORMAL"]) -> None:
        """在非事务边界按需切换同步级别：关键状态保持 FULL，流式 preview 可使用 NORMAL 降低写放大。"""
        if self.read_only or self._sync_mode == mode:
            return
        db.execute(f"PRAGMA synchronous={mode}")
        self._sync_mode = mode

    def _check_opened(self, db: sqlite3.Connection, *, allow_migrate: bool) -> None:
        version = int(db.execute("PRAGMA user_version").fetchone()[0])
        tables = int(
            db.execute("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'").fetchone()[0]
        )
        fresh = not self.require_existing and version == 0 and tables == 0
        if fresh:
            return
        if self.require_existing and tables == 0:
            raise BackendError("storage_missing", status=503)
        if version != self.schema_version:
            if allow_migrate and version < self.schema_version:
                version = migrate_schema(
                    db,
                    target_version=self.schema_version,
                    migrations=self.migrations,
                    db_path=self.path,
                    schema=self.schema,
                )
            else:
                raise BackendError(
                    "unsupported_storage_format",
                    f"不支持的会话数据库版本 v{version}（期望 v{self.schema_version}）",
                    status=503,
                )
        if version == self.schema_version:
            if self.verify_on_open:
                self._run_deep_verify(db)
            elif self.preflight:
                self.preflight(db)

    def _run_deep_verify(self, db: sqlite3.Connection) -> None:
        if self.deep_verify is not None:
            self.deep_verify(db)
            return
        if db.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
            raise BackendError("storage_corrupt", status=503)
        if self.preflight:
            self.preflight(db)

    def _open_connection(self) -> None:
        exists = self.path.exists()
        if exists:
            info = self.path.stat()
            self.identity = (info.st_dev, info.st_ino)
        if self.require_existing and (not exists or self.path.stat().st_size == 0):
            raise BackendError("storage_missing", status=503)
        if self.read_only:
            if not exists or self.path.stat().st_size == 0:
                raise BackendError("storage_missing", status=503)
            opened = sqlite3.connect(
                self.path.resolve().as_uri() + "?mode=ro",
                uri=True,
                isolation_level=None,
                check_same_thread=False,
            )
            try:
                opened.row_factory = sqlite3.Row
                opened.execute("PRAGMA busy_timeout=5000")
                opened.execute("PRAGMA query_only=ON")
                opened.execute("PRAGMA foreign_keys=ON")
                info = self.path.stat()
                self.identity = (info.st_dev, info.st_ino)
                self._check_opened(opened, allow_migrate=False)
            except BaseException:
                opened.close()
                raise
            self.connection = opened
            return

        if exists:
            self._validate_file(initialized=False)
        self._acquire_session_lock()
        try:
            opened = sqlite3.connect(
                self.path.resolve().as_uri() + ("?mode=rw" if exists else "?mode=rwc"),
                uri=True,
                isolation_level=None,
            )
        except BaseException:
            self._release_session_lock()
            raise
        try:
            if self.identity is None:
                info = self.path.stat()
                self.identity = (info.st_dev, info.st_ino)
            self._validate_file(initialized=False)
            opened.row_factory = sqlite3.Row
            opened.execute("PRAGMA busy_timeout=5000")
            opened.execute("PRAGMA foreign_keys=ON")
            if exists and self.path.stat().st_size > 0:
                self._check_opened(opened, allow_migrate=True)
            opened.execute("PRAGMA journal_mode=WAL")
            opened.execute("PRAGMA synchronous=FULL")
            self._sync_mode = "FULL"
            if not exists or self.path.stat().st_size == 0:
                opened.execute(f"PRAGMA user_version={int(self.schema_version)}")
        except BaseException:
            opened.close()
            self._release_session_lock()
            raise
        self.connection = opened

    def _invoke[T](self, operation: Callable[[sqlite3.Connection], T]) -> T:
        with self._io_lock:
            if self.closed:
                raise BackendError("database_closed", status=503)
            if self.failure:
                raise BackendError("storage_blocked", self.failure, 503)
            try:
                if self.connection is None:
                    self._open_connection()
                assert self.connection is not None
                self._validate_file(initialized=self.read_only or self.path.stat().st_size > 0)
                result = operation(self.connection)
                self._validate_file(initialized=self.read_only or self.path.stat().st_size > 0)
                return result
            except sqlite3.DatabaseError as exc:
                self.failure = type(exc).__name__ + ":" + str(exc)
                raise BackendError("storage_corrupt", self.failure, 503) from exc
            except OSError as exc:
                self.failure = type(exc).__name__ + ":" + str(exc)
                raise BackendError("storage_failure", self.failure, 503) from exc

    async def verify(self) -> None:
        """显式按需执行完整数据库完整性校验（integrity_check + 全表反序列化 + 外键检查）。"""
        await self.call(self._run_deep_verify)

    async def call[T](self, operation: Callable[[sqlite3.Connection], T]) -> T:
        if self.closed:
            raise BackendError("database_closed", status=503)
        if self.pool is None:
            return await asyncio.shield(asyncio.to_thread(self._invoke, operation))
        return await asyncio.shield(asyncio.get_running_loop().run_in_executor(self.pool, self._invoke, operation))

    async def close(self) -> None:
        if self.closed:
            return
        self.closed = True

        def close_connection() -> None:
            with self._io_lock:
                if self.connection is not None:
                    self.connection.close()
                    self.connection = None
                self._release_session_lock()

        if self.pool is None:
            await asyncio.to_thread(close_connection)
            return
        try:
            await asyncio.get_running_loop().run_in_executor(self.pool, close_connection)
        finally:
            self.pool.shutdown(wait=True)
