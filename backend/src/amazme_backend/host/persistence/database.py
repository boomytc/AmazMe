"""Serialized Host database connection with fast open, forward migrations, and inode protection."""

from __future__ import annotations

import asyncio
import sqlite3
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import IO

from amazme_backend.platform.sqlite_schema import Migration, migrate_schema
from amazme_backend.shared.errors import BackendError


class HostDatabase:
    def __init__(
        self,
        path: Path,
        *,
        require_existing: bool = False,
        read_only: bool = False,
        preflight: Callable[[sqlite3.Connection], None] | None = None,
        deep_verify: Callable[[sqlite3.Connection], None] | None = None,
        schema_version: int = 3,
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
        self.pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix="sqlite-owner")
        self.connection: sqlite3.Connection | None = None
        self.lock_file: IO[str] | None = None
        self.closed = False
        self.failure: str = ""
        self.identity: tuple[int, int] | None = None

    def _validate_file(self, *, initialized: bool = True) -> None:
        """校验真实文件身份（st_dev/st_ino）；允许 checkpoint/vacuum 缩容。"""
        info = self.path.stat()
        if self.identity != (info.st_dev, info.st_ino):
            raise OSError("数据库文件身份发生变更")
        if initialized and info.st_size == 0:
            raise OSError("数据库文件被清空")

    def _run_deep_verify(self, db: sqlite3.Connection) -> None:
        if self.deep_verify is not None:
            self.deep_verify(db)
            return
        if db.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
            raise BackendError("storage_corrupt", status=503)
        if self.preflight:
            self.preflight(db)

    def validate_schema(self, probe: sqlite3.Connection, *, allow_migrate: bool = False) -> None:
        version = int(probe.execute("PRAGMA user_version").fetchone()[0])
        tables = int(
            probe.execute("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'").fetchone()[0]
        )
        fresh = not self.require_existing and version == 0 and tables == 0
        if fresh:
            return
        if self.require_existing and tables == 0:
            raise BackendError("storage_missing", status=503)
        if version != self.schema_version:
            if allow_migrate and version < self.schema_version:
                version = migrate_schema(
                    probe,
                    target_version=self.schema_version,
                    migrations=self.migrations,
                    db_path=self.path,
                    schema=self.schema,
                )
            else:
                raise BackendError(
                    "unsupported_storage_format",
                    f"不支持的宿主数据库版本 v{version}（期望 v{self.schema_version}）",
                    status=503,
                )
        if version == self.schema_version:
            if self.verify_on_open:
                self._run_deep_verify(probe)
            elif self.preflight:
                self.preflight(probe)

    def _invoke[T](self, operation: Callable[[sqlite3.Connection], T]) -> T:
        if self.failure:
            raise BackendError("storage_blocked", self.failure, 503)
        try:
            if self.connection is None:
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
                        self.path.resolve().as_uri() + "?mode=ro", uri=True, isolation_level=None
                    )
                    try:
                        opened.row_factory = sqlite3.Row
                        opened.execute("PRAGMA busy_timeout=5000")
                        opened.execute("PRAGMA query_only=ON")
                        opened.execute("PRAGMA foreign_keys=ON")
                        info = self.path.stat()
                        self.identity = (info.st_dev, info.st_ino)
                        self.validate_schema(opened, allow_migrate=False)
                    except BaseException:
                        opened.close()
                        raise
                    self.connection = opened
                else:
                    if exists:
                        self._validate_file(initialized=False)
                    opened = sqlite3.connect(
                        self.path.resolve().as_uri() + ("?mode=rw" if exists else "?mode=rwc"),
                        uri=True,
                        isolation_level=None,
                    )
                    try:
                        if self.identity is None:
                            info = self.path.stat()
                            self.identity = (info.st_dev, info.st_ino)
                        self._validate_file(initialized=False)
                        opened.row_factory = sqlite3.Row
                        opened.execute("PRAGMA busy_timeout=5000")
                        opened.execute("PRAGMA foreign_keys=ON")
                        if exists and self.path.stat().st_size > 0:
                            self.validate_schema(opened, allow_migrate=True)
                        opened.execute("PRAGMA journal_mode=WAL")
                        opened.execute("PRAGMA synchronous=FULL")
                        if not exists or self.path.stat().st_size == 0:
                            opened.execute(f"PRAGMA user_version={int(self.schema_version)}")
                    except BaseException:
                        opened.close()
                        raise
                    self.connection = opened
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
        """按需执行完整数据库完整性校验。"""
        await self.call(self._run_deep_verify)

    async def call[T](self, operation: Callable[[sqlite3.Connection], T]) -> T:
        if self.closed:
            raise BackendError("database_closed", status=503)
        return await asyncio.shield(
            asyncio.get_running_loop().run_in_executor(self.pool, self._invoke, operation)
        )

    async def close(self) -> None:
        if self.closed:
            return
        self.closed = True

        def close_connection() -> None:
            if self.connection is not None:
                self.connection.close()
                self.connection = None
            if self.lock_file is not None:
                self.lock_file.close()
                self.lock_file = None

        try:
            await asyncio.get_running_loop().run_in_executor(self.pool, close_connection)
        finally:
            self.pool.shutdown(wait=True)
