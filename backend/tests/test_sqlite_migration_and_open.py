"""SQLite 前向迁移、快速开库、VACUUM 缩容与按需完整性检测核心不变量回归测试。"""

from __future__ import annotations

import os
import sqlite3
import stat
import tempfile
import unittest
from pathlib import Path

from amazme_backend.contracts.identity import HostFence
from amazme_backend.contracts.sessions import Submit
from amazme_backend.host.persistence import schema as host_schema
from amazme_backend.host.persistence.database import HostDatabase
from amazme_backend.sessions.persistence import schema as session_schema
from amazme_backend.sessions.persistence.database import Database
from amazme_backend.sessions.service import SessionStore
from amazme_backend.shared.errors import BackendError


def _create_v2_host_db(path: Path) -> None:
    """构造真实的 v2 宿主库（sessions 表无 pending_tasks 列，user_version=2）并写入测试数据。"""
    v2_schema = host_schema.SCHEMA.replace(
        "    empty_draft INTEGER NOT NULL DEFAULT 0,\n    pending_tasks INTEGER NOT NULL DEFAULT 0\n);",
        "    empty_draft INTEGER NOT NULL DEFAULT 0\n);",
    ).replace("PRAGMA user_version=3;", "PRAGMA user_version=2;")
    assert "pending_tasks" not in v2_schema
    assert "PRAGMA user_version=2;" in v2_schema

    conn = sqlite3.connect(path)
    try:
        conn.executescript(v2_schema)
        conn.execute(
            "INSERT INTO sessions(id,title,wanted,next_check,parent_id,fork_request_id,"
            "archived,updated_ms,workspace,create_digest,branch_ready,empty_draft) "
            "VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            ("s-active", "Active Session", 1, 0, "", "", 0, 1000, "primary", "d1", 1, 0),
        )
        conn.execute(
            "INSERT INTO sessions(id,title,wanted,next_check,parent_id,fork_request_id,"
            "archived,updated_ms,workspace,create_digest,branch_ready,empty_draft) "
            "VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            ("s-idle", "Idle Session", 0, 0, "", "", 0, 2000, "primary", "d2", 1, 0),
        )
        conn.commit()
    finally:
        conn.close()


class SqliteMigrationAndOpenTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="amazme-test-sqlite-")
        self.root = Path(self._tmp.name).resolve()

    def tearDown(self) -> None:
        self._tmp.cleanup()

    async def test_host_v2_to_v3_migration_backup_zero_loss_and_idempotent_reopen(self) -> None:
        db_path = self.root / "host.sqlite"
        _create_v2_host_db(db_path)

        # 第一次打开：自动执行 v2 -> v3 迁移并生成 .bak 备份
        host_db = HostDatabase(
            db_path,
            preflight=host_schema.preflight,
            deep_verify=host_schema.verify_integrity,
            schema_version=host_schema.SCHEMA_VERSION,
            migrations=host_schema.MIGRATIONS,
            schema=host_schema.SCHEMA,
        )
        try:
            rows = await host_db.call(
                lambda conn: [
                    (str(r["id"]), str(r["title"]), int(r["pending_tasks"]))
                    for r in conn.execute("SELECT id, title, pending_tasks FROM sessions ORDER BY id")
                ]
            )
            version = await host_db.call(lambda conn: int(conn.execute("PRAGMA user_version").fetchone()[0]))
            await host_db.verify()
        finally:
            await host_db.close()

        self.assertEqual(version, 3)
        self.assertEqual(
            rows,
            [
                ("s-active", "Active Session", 0),
                ("s-idle", "Idle Session", 0),
            ],
        )

        backups = sorted(self.root.glob("host.sqlite.v2-to-v3.*.bak"))
        self.assertEqual(len(backups), 1)
        if os.name == "posix":
            self.assertEqual(stat.S_IMODE(backups[0].stat().st_mode), 0o600)
        backup_conn = sqlite3.connect(backups[0])
        try:
            self.assertEqual(int(backup_conn.execute("PRAGMA user_version").fetchone()[0]), 2)
            backup_ids = [
                str(r[0]) for r in backup_conn.execute("SELECT id FROM sessions ORDER BY id")
            ]
            self.assertEqual(backup_ids, ["s-active", "s-idle"])
        finally:
            backup_conn.close()

        # 第二次幂等重开：不再生成新的备份，数据完好
        reopened = HostDatabase(
            db_path,
            preflight=host_schema.preflight,
            deep_verify=host_schema.verify_integrity,
            schema_version=host_schema.SCHEMA_VERSION,
            migrations=host_schema.MIGRATIONS,
            schema=host_schema.SCHEMA,
        )
        try:
            count = await reopened.call(lambda conn: int(conn.execute("SELECT count(*) FROM sessions").fetchone()[0]))
            self.assertEqual(count, 2)
        finally:
            await reopened.close()

        self.assertEqual(len(list(self.root.glob("host.sqlite.v2-to-v3.*.bak"))), 1)

    async def test_session_database_fast_open_vacuum_shrink_and_verify_integrity(self) -> None:
        session_path = self.root / "session.sqlite"
        store = SessionStore(session_path, "sess-vacuum")
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            await store.accept(
                Submit(request_id="req-1", text="hello world"),
                HostFence(host_epoch=1),
            )
        finally:
            await store.close()

        # 只读打开不创建专用线程池，走快速 preflight
        ro_db = Database(
            session_path,
            require_existing=True,
            read_only=True,
            preflight=session_schema.preflight,
            deep_verify=session_schema.verify_integrity,
            schema_version=session_schema.SCHEMA_VERSION,
            schema=session_schema.SCHEMA,
        )
        self.assertIsNone(ro_db.pool)
        try:
            req_count = await ro_db.call(lambda conn: int(conn.execute("SELECT count(*) FROM requests").fetchone()[0]))
            self.assertEqual(req_count, 1)
        finally:
            await ro_db.close()

        # 写入大块数据后删除并执行 VACUUM 强制缩容：绝不触发 503 storage_blocked
        rw_db = Database(
            session_path,
            require_existing=True,
            preflight=session_schema.preflight,
            deep_verify=session_schema.verify_integrity,
            schema_version=session_schema.SCHEMA_VERSION,
            schema=session_schema.SCHEMA,
        )
        try:
            def bloat(conn: sqlite3.Connection) -> int:
                payload = "X" * 200_000
                conn.execute("BEGIN IMMEDIATE")
                conn.execute("INSERT INTO metadata VALUES('temp_bloat', ?)", (payload,))
                conn.execute("COMMIT")
                conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
                return session_path.stat().st_size

            size_before = await rw_db.call(bloat)

            def shrink(conn: sqlite3.Connection) -> int:
                conn.execute("BEGIN IMMEDIATE")
                conn.execute("DELETE FROM metadata WHERE key='temp_bloat'")
                conn.execute("COMMIT")
                conn.execute("VACUUM")
                conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
                return session_path.stat().st_size

            size_after = await rw_db.call(shrink)
            self.assertLess(size_after, size_before)

            # 缩容后继续读写与深度校验均正常，绝不出现 storage_blocked
            still_alive = await rw_db.call(lambda conn: int(conn.execute("SELECT count(*) FROM requests").fetchone()[0]))
            self.assertEqual(still_alive, 1)
            self.assertEqual(rw_db.failure, "")
            await rw_db.verify()
        finally:
            await rw_db.close()

        # 制造业务表 JSON 损坏：快速 preflight 开库不扫行，按需 verify_integrity() 必须检出 storage_corrupt
        raw = sqlite3.connect(session_path)
        try:
            raw.execute("UPDATE requests SET payload='{\"broken\": true}' WHERE id='req-1'")
            raw.commit()
        finally:
            raw.close()

        corrupt_store = SessionStore(session_path, "sess-vacuum", require_existing=True)
        try:
            # 快速开库只做 O(1) preflight，能够打开连接
            await corrupt_store.initialize()
            # 按需深度校验精确捕获业务行损坏
            with self.assertRaises(BackendError) as ctx:
                await corrupt_store.verify_integrity()
            self.assertEqual(ctx.exception.code, "storage_corrupt")
        finally:
            await corrupt_store.close()

    async def test_host_v2_to_v3_migration_backfills_waiting_approval_pending_tasks(self) -> None:
        db_path = self.root / "host.sqlite"
        _create_v2_host_db(db_path)

        # 为 s-idle 构造含待审批请求的真实会话库，验证 v2->v3 迁移会精准回填 pending_tasks=1
        idle_session_dir = self.root / "sessions" / "s-idle"
        idle_session_dir.mkdir(parents=True)
        idle_store = SessionStore(idle_session_dir / "session.sqlite", "s-idle")
        try:
            await idle_store.initialize()
            await idle_store.fence(HostFence(host_epoch=1))
            await idle_store.accept(Submit(request_id="req-wait", text="needs approval"), HostFence(host_epoch=1))
            await idle_store._store.database.call(
                lambda db: db.execute(
                    "UPDATE requests SET payload=json_set(payload,'$.status','waiting_approval') WHERE id='req-wait'"
                )
            )
        finally:
            await idle_store.close()

        host_db = HostDatabase(
            db_path,
            preflight=host_schema.preflight,
            deep_verify=host_schema.verify_integrity,
            schema_version=host_schema.SCHEMA_VERSION,
            migrations=host_schema.MIGRATIONS,
            schema=host_schema.SCHEMA,
        )
        try:
            rows = await host_db.call(
                lambda conn: dict(
                    (str(r["id"]), int(r["pending_tasks"]))
                    for r in conn.execute("SELECT id, pending_tasks FROM sessions")
                )
            )
        finally:
            await host_db.close()

        self.assertEqual(rows["s-idle"], 1)
        self.assertEqual(rows["s-active"], 0)


if __name__ == "__main__":
    unittest.main()
