"""SQLite Schema 校验、指纹对比与前向版本迁移框架。"""

from __future__ import annotations

import hashlib
import json
import os
import sqlite3
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from functools import cache
from pathlib import Path

from amazme_backend.shared.errors import BackendError

type Columns = frozenset[tuple[str, str, int, str | None, int, int]]
type Schema = tuple[dict[str, Columns], frozenset[tuple[str, str, str]]]


@dataclass(frozen=True)
class Migration:
    """单个前向 Schema 迁移步骤，从 from_version 原子推进至 to_version。"""

    from_version: int
    to_version: int
    description: str
    apply: Callable[[sqlite3.Connection], None]


def sql_migration(from_version: int, to_version: int, description: str, sql: str) -> Migration:
    """基于多语句 SQL 构造前向迁移步骤（调用方负责外层事务边界）。"""
    statements = [part.strip() for part in sql.split(";") if part.strip()]

    def _run(db: sqlite3.Connection) -> None:
        for statement in statements:
            db.execute(statement)

    return Migration(
        from_version=from_version,
        to_version=to_version,
        description=description,
        apply=_run,
    )


def _shape(db: sqlite3.Connection) -> Schema:
    tables = db.execute(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
    ).fetchall()
    columns = {
        str(table[0]): frozenset(
            (
                str(row[1]),
                str(row[2]),
                int(row[3]),
                str(row[4]) if row[4] is not None else None,
                int(row[5]),
                int(row[6]),
            )
            for row in db.execute('PRAGMA table_xinfo("' + str(table[0]).replace('"', '""') + '")')
        )
        for table in tables
    }
    indexes = frozenset(
        (str(row[0]), str(row[1]), " ".join(str(row[2]).split()))
        for row in db.execute(
            "SELECT name,tbl_name,sql FROM sqlite_master WHERE type='index' AND sql IS NOT NULL"
        )
    )
    return columns, indexes


def _canonical_hash(shape: Schema) -> str:
    columns, indexes = shape
    canonical = {
        "tables": {
            table: sorted(cols)
            for table, cols in sorted(columns.items())
        },
        "indexes": sorted(indexes),
    }
    encoded = json.dumps(canonical, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return hashlib.sha256(encoded).hexdigest()


@cache
def _expected(schema: str) -> Schema:
    reference = sqlite3.connect(":memory:")
    try:
        reference.executescript(schema)
        return _shape(reference)
    finally:
        reference.close()


@cache
def schema_fingerprint(schema: str) -> str:
    """返回标准 DDL 对应的稳定结构哈希，用于 O(1) 结构比对。"""
    return _canonical_hash(_expected(schema))


def connection_schema_fingerprint(db: sqlite3.Connection) -> str:
    """计算当前连接元数据表的稳定结构哈希（仅读 sqlite_master 与 table_xinfo，不扫行数据）。"""
    return _canonical_hash(_shape(db))


def require_schema(db: sqlite3.Connection, schema: str) -> None:
    if _shape(db) != _expected(schema):
        raise BackendError("unsupported_storage_schema", status=503)


def quick_validate_schema(
    db: sqlite3.Connection,
    *,
    expected_version: int,
    schema: str,
    required_tables: Sequence[str] = (),
) -> None:
    """轻量 O(1) 开库校验：仅核对 user_version、核心表与 DDL 结构哈希，不扫行。"""
    version = int(db.execute("PRAGMA user_version").fetchone()[0])
    if version != expected_version:
        raise BackendError("unsupported_storage_format", f"数据库版本不匹配：期望 {expected_version}，实际 {version}", status=503)
    if required_tables:
        present = {
            str(row[0])
            for row in db.execute("SELECT name FROM sqlite_master WHERE type='table'")
        }
        missing = [name for name in required_tables if name not in present]
        if missing:
            raise BackendError("storage_incomplete", f"缺少核心数据表：{', '.join(missing)}", status=503)
    if connection_schema_fingerprint(db) != schema_fingerprint(schema):
        raise BackendError("unsupported_storage_schema", "数据库表结构与当前版本不一致", status=503)


def backup_sqlite_file(
    path: Path,
    from_version: int,
    to_version: int,
    *,
    source_db: sqlite3.Connection | None = None,
) -> Path:
    """在执行前向迁移前通过 SQLite Online Backup API 生成 0600 权限的一致性备份快照。"""
    timestamp = time.strftime("%Y%m%d%H%M%S", time.gmtime())
    nonce = time.time_ns() % 1_000_000
    backup_path = path.with_name(f"{path.name}.v{from_version}-to-v{to_version}.{timestamp}-{nonce:06d}.bak")
    flags = os.O_CREAT | os.O_EXCL | os.O_RDWR
    if hasattr(os, "O_NOFOLLOW"):
        flags |= os.O_NOFOLLOW
    fd = os.open(backup_path, flags, 0o600)
    os.close(fd)
    if os.name == "posix":
        os.chmod(backup_path, 0o600)

    reuse_connection = source_db is not None and not source_db.in_transaction
    source = source_db if reuse_connection else sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    assert source is not None
    try:
        dest = sqlite3.connect(backup_path)
        try:
            source.backup(dest)
        finally:
            dest.close()
        if os.name == "posix":
            os.chmod(backup_path, 0o600)
    except BaseException:
        if backup_path.exists():
            backup_path.unlink(missing_ok=True)
        raise
    finally:
        if not reuse_connection:
            source.close()
    return backup_path


def _resolve_plan(current: int, target: int, migrations: Sequence[Migration]) -> list[Migration]:
    by_source: dict[int, Migration] = {}
    for step in migrations:
        if step.to_version <= step.from_version:
            raise BackendError("storage_migration_invalid", f"非法非前向迁移：{step.from_version}->{step.to_version}", status=503)
        if step.from_version in by_source:
            raise BackendError("storage_migration_invalid", f"重复的迁移起点版本：{step.from_version}", status=503)
        by_source[step.from_version] = step
    plan: list[Migration] = []
    cursor = current
    visited: set[int] = set()
    while cursor < target:
        if cursor in visited or cursor not in by_source:
            raise BackendError(
                "unsupported_storage_format",
                f"缺少从版本 {current} 迁移至 {target} 的迁移路径（中断于 v{cursor}）",
                status=503,
            )
        visited.add(cursor)
        step = by_source[cursor]
        if step.to_version > target:
            raise BackendError(
                "unsupported_storage_format",
                f"迁移步骤 v{step.from_version}->v{step.to_version} 超出目标版本 v{target}",
                status=503,
            )
        plan.append(step)
        cursor = step.to_version
    return plan


def migrate_schema(
    db: sqlite3.Connection,
    *,
    target_version: int,
    migrations: Sequence[Migration] = (),
    db_path: Path | None = None,
    schema: str | None = None,
) -> int:
    """按 PRAGMA user_version 执行有序前向 Schema 迁移；迁移前自动备份，每步原子提交。"""
    current = int(db.execute("PRAGMA user_version").fetchone()[0])
    if current == target_version:
        return current
    if current > target_version:
        raise BackendError(
            "unsupported_storage_format",
            f"数据库版本 v{current} 高于当前程序支持的版本 v{target_version}",
            status=503,
        )
    tables = int(
        db.execute("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'").fetchone()[0]
    )
    if current == 0 and tables == 0:
        return 0
    plan = _resolve_plan(current, target_version, migrations)
    if db_path is not None and db_path.is_file() and db_path.stat().st_size > 0:
        backup_sqlite_file(db_path, current, target_version, source_db=db)
    for step in plan:
        db.execute("BEGIN IMMEDIATE")
        try:
            step.apply(db)
            db.execute(f"PRAGMA user_version={int(step.to_version)}")
            db.execute("COMMIT")
        except BaseException as exc:
            if db.in_transaction:
                db.execute("ROLLBACK")
            if isinstance(exc, BackendError):
                raise
            raise BackendError(
                "storage_migration_failed",
                f"Schema 迁移失败（v{step.from_version}->v{step.to_version} {step.description}）：{exc}",
                status=503,
            ) from exc
    if schema is not None:
        require_schema(db, schema)
    return target_version
