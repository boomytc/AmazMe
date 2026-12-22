import sqlite3
from pathlib import Path

from amazme_backend.contracts.execution import ProcessLease
from amazme_backend.host.persistence.owner import PersistenceOwner
from amazme_backend.platform.sqlite_schema import Migration, quick_validate_schema
from amazme_backend.shared.errors import BackendError

SCHEMA_VERSION = 3
_TERMINAL_REQUEST_STATUSES = ("succeeded", "failed", "cancelled", "unknown")


def _count_session_pending(session_db: Path) -> int:
    conn = sqlite3.connect(session_db.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        terminal_slots = ",".join("?" for _ in _TERMINAL_REQUEST_STATUSES)
        pending = {
            str(row[0])
            for row in conn.execute(
                f"SELECT id FROM requests WHERE status NOT IN ({terminal_slots})",
                _TERMINAL_REQUEST_STATUSES,
            )
        }
        pending.update(
            str(row[0])
            for row in conn.execute(
                "SELECT json_extract(payload,'$.request_id') FROM effects "
                "WHERE NOT json_extract(payload,'$.reconciled') OR NOT json_extract(payload,'$.resource_clean')"
            )
        )
        pending.update(
            str(row[0]) for row in conn.execute("SELECT request_id FROM resolutions WHERE result=''")
        )
        return len(pending)
    finally:
        conn.close()


def _migrate_v2_to_v3(db: sqlite3.Connection) -> None:
    """新增 pending_tasks 并按磁盘上未归档会话的真实待处理任务数精准回填。"""
    db.execute("ALTER TABLE sessions ADD COLUMN pending_tasks INTEGER NOT NULL DEFAULT 0")
    main_file = ""
    for row in db.execute("PRAGMA database_list"):
        if str(row[1]) == "main":
            main_file = str(row[2] or "")
            break
    if not main_file:
        return
    profile_dir = Path(main_file).parent
    for (session_id,) in db.execute("SELECT id FROM sessions WHERE archived=0").fetchall():
        session_db = profile_dir / "sessions" / str(session_id) / "session.sqlite"
        if not session_db.is_file() or session_db.stat().st_size == 0:
            continue
        try:
            pending = _count_session_pending(session_db)
        except (sqlite3.Error, OSError):
            # 会话库异常时保守标为 1，交由启动后 task_activity 兜底核验。
            pending = 1
        if pending > 0:
            db.execute("UPDATE sessions SET pending_tasks=? WHERE id=?", (pending, str(session_id)))


MIGRATIONS: tuple[Migration, ...] = (
    Migration(
        from_version=2,
        to_version=3,
        description="为 sessions 表新增 pending_tasks 列并回填未归档会话的活跃任务数",
        apply=_migrate_v2_to_v3,
    ),
)

_CORE_TABLES = ("control", "hosts", "services", "sessions", "deliveries")

SCHEMA = """
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS control(
    id INTEGER PRIMARY KEY,
    epoch INTEGER NOT NULL,
    port INTEGER NOT NULL DEFAULT 0,
    blocked TEXT NOT NULL DEFAULT '',
    execution_initialized INTEGER NOT NULL DEFAULT 0,
    quitting INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS hosts(
    epoch INTEGER PRIMARY KEY,
    instance TEXT UNIQUE NOT NULL,
    lease TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS services(
    ordinal INTEGER PRIMARY KEY AUTOINCREMENT,
    instance TEXT UNIQUE NOT NULL,
    payload TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions(
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    wanted INTEGER NOT NULL DEFAULT 0,
    next_check INTEGER NOT NULL DEFAULT 0,
    parent_id TEXT NOT NULL DEFAULT '',
    fork_request_id TEXT NOT NULL DEFAULT '',
    archived INTEGER NOT NULL DEFAULT 0,
    updated_ms INTEGER NOT NULL DEFAULT 0,
    workspace TEXT NOT NULL DEFAULT 'primary',
    create_digest TEXT NOT NULL DEFAULT '',
    branch_ready INTEGER NOT NULL DEFAULT 1,
    empty_draft INTEGER NOT NULL DEFAULT 0,
    pending_tasks INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS session_removals(
    session TEXT PRIMARY KEY,
    completed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS deliveries(
    ordinal INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT UNIQUE NOT NULL,
    session TEXT NOT NULL,
    kind TEXT NOT NULL,
    digest TEXT NOT NULL,
    payload TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    receipt TEXT NOT NULL DEFAULT '',
    error_code TEXT NOT NULL DEFAULT '',
    error_status INTEGER NOT NULL DEFAULT 0,
    provider TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS restarts(
    at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS workspace_grants(
    name TEXT PRIMARY KEY,
    host_path TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS memories(
    id TEXT PRIMARY KEY,
    workspace TEXT NOT NULL,
    text TEXT NOT NULL,
    digest TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS file_checkpoints(
    id TEXT PRIMARY KEY,
    workspace TEXT NOT NULL,
    path TEXT NOT NULL,
    digest TEXT NOT NULL,
    content TEXT NOT NULL,
    used INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS file_write_preparations(
    session TEXT NOT NULL,
    call TEXT NOT NULL,
    request_digest TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(session,call)
);
CREATE TABLE IF NOT EXISTS schedules(
    id TEXT PRIMARY KEY,
    session TEXT NOT NULL,
    digest TEXT NOT NULL,
    payload TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS schedule_runs(
    schedule TEXT NOT NULL,
    request TEXT NOT NULL,
    outcome TEXT NOT NULL DEFAULT '',
    PRIMARY KEY(schedule,request)
);
CREATE TABLE IF NOT EXISTS plugin_packages(
    id TEXT PRIMARY KEY,
    entry TEXT NOT NULL,
    intent TEXT NOT NULL,
    phase TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS plugin_package_revision(
    id INTEGER PRIMARY KEY,
    revision INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS mcp_configuration(
    workspace TEXT NOT NULL,
    name TEXT NOT NULL,
    id TEXT NOT NULL,
    launch TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(workspace,name)
);
CREATE TABLE IF NOT EXISTS mcp_config_revision(
    id INTEGER PRIMARY KEY,
    revision INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS mcp_config_changes(
    id TEXT PRIMARY KEY,
    digest TEXT NOT NULL,
    result TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mcp_logins(
    id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    view TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mcp_reconnects(
    operation TEXT PRIMARY KEY,
    session TEXT NOT NULL,
    name TEXT NOT NULL,
    launch TEXT NOT NULL,
    server TEXT NOT NULL,
    payload TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS projects(
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    digest TEXT NOT NULL,
    workspaces TEXT NOT NULL DEFAULT '["primary"]',
    revision INTEGER NOT NULL DEFAULT 0,
    removed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS project_sessions(
    session TEXT PRIMARY KEY,
    project TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS product_settings(
    id INTEGER PRIMARY KEY,
    display_name TEXT NOT NULL,
    revision INTEGER NOT NULL,
    preferences TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS feedback(
    id TEXT PRIMARY KEY,
    session TEXT NOT NULL,
    text TEXT NOT NULL,
    digest TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS answer_feedback(
    id TEXT PRIMARY KEY,
    session TEXT NOT NULL,
    request TEXT NOT NULL,
    revision INTEGER NOT NULL,
    digest TEXT NOT NULL,
    payload TEXT NOT NULL,
    UNIQUE(session,request,revision)
);
CREATE TABLE IF NOT EXISTS provider_checks(
    id TEXT PRIMARY KEY,
    digest TEXT NOT NULL,
    payload TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS shares(
    id TEXT PRIMARY KEY,
    session TEXT NOT NULL,
    digest TEXT NOT NULL,
    payload TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS session_models(
    session TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    model TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS session_create_aliases(
    id TEXT PRIMARY KEY,
    digest TEXT NOT NULL,
    session TEXT NOT NULL
);
PRAGMA user_version=3;
INSERT OR IGNORE INTO control(id,epoch) VALUES(1,0);
INSERT OR IGNORE INTO plugin_package_revision(id,revision) VALUES(1,0);
INSERT OR IGNORE INTO mcp_config_revision(id,revision) VALUES(1,0);
COMMIT;
"""


def preflight(db: sqlite3.Connection) -> None:
    """轻量 O(1) 开库校验：检查版本号、核心表与 DDL 哈希，不跑全库扫描。"""
    quick_validate_schema(
        db,
        expected_version=SCHEMA_VERSION,
        schema=SCHEMA,
        required_tables=_CORE_TABLES,
    )
    if db.execute("SELECT 1 FROM control WHERE id=1").fetchone() is None:
        raise BackendError("storage_incomplete", status=503)


def verify_integrity(db: sqlite3.Connection) -> None:
    """按需完整诊断校验。"""
    preflight(db)
    if db.execute("PRAGMA integrity_check").fetchone()[0] != "ok":
        raise BackendError("storage_corrupt", status=503)
    if db.execute("PRAGMA foreign_key_check").fetchone():
        raise BackendError("storage_corrupt", status=503)


async def initialize(self: PersistenceOwner, instance: str, lease: ProcessLease) -> int:

    def create(db: sqlite3.Connection) -> None:
        db.executescript(SCHEMA)

    await self.call(create)

    def begin(db: sqlite3.Connection) -> int:
        if db.execute("SELECT quitting FROM control WHERE id=1").fetchone()[0]:
            db.execute(
                "UPDATE deliveries SET state='rejected',error_code='host_stopping',error_status=503 WHERE state='pending'"
            )
        db.execute("UPDATE control SET epoch=epoch+1,quitting=0 WHERE id=1")
        epoch = int(db.execute("SELECT epoch FROM control WHERE id=1").fetchone()[0])
        db.execute("INSERT INTO hosts VALUES(?,?,?)", (epoch, instance, lease.model_dump_json()))
        return epoch

    return await self.transaction(begin)
