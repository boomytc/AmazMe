"""The session transaction owner; all operations share one database executor."""
import sqlite3
from collections.abc import Callable
from pathlib import Path

from amazme_backend.contracts.events import CommitBatch
from amazme_backend.sessions.persistence.database import Database
from amazme_backend.sessions.persistence.records import Changes, metadata_value, set_metadata_value
from amazme_backend.sessions.persistence.schema import (
    MIGRATIONS,
    SCHEMA,
    SCHEMA_VERSION,
    preflight,
    verify_integrity,
)
from amazme_backend.sessions.policy.limits import RETAIN_BATCHES, RETAIN_BYTES


class SessionTransactions:
    def __init__(
        self,
        path: Path,
        *,
        require_existing: bool,
        read_only: bool,
        verify: bool = False,
        on_commit: Callable[[int], None] | None = None,
    ):
        self.database = Database(
            path,
            require_existing=require_existing,
            read_only=read_only,
            preflight=preflight,
            deep_verify=verify_integrity,
            schema_version=SCHEMA_VERSION,
            migrations=MIGRATIONS,
            schema=SCHEMA,
            verify_integrity=verify,
        )
        self._on_commit = on_commit

    async def transact[T](
        self,
        operation: Callable[[sqlite3.Connection, Changes], T],
        *,
        durable: bool = True,
    ) -> T:
        committed_seq: int | None = None

        def transact(db: sqlite3.Connection) -> T:
            nonlocal committed_seq
            self.database.set_sync_mode(db, "FULL" if durable else "NORMAL")
            db.execute("BEGIN IMMEDIATE")
            changes = Changes(int(metadata_value(db, "revision")) + 1)
            try:
                result = operation(db, changes)
                if changes.events:
                    batch = CommitBatch(
                        stream_id=metadata_value(db, "stream_id"),
                        seq=str(changes.seq),
                        base_revision=str(changes.seq - 1),
                        revision=str(changes.seq),
                        events=changes.events,
                    )
                    payload = batch.model_dump_json()
                    db.execute("INSERT INTO batches VALUES(?,?,?)", (changes.seq, payload, len(payload.encode())))
                    set_metadata_value(db, "revision", str(changes.seq))
                    db.execute("DELETE FROM batches WHERE seq<=?", (changes.seq - RETAIN_BATCHES,))
                    while db.execute("SELECT coalesce(sum(bytes),0) FROM batches").fetchone()[0] > RETAIN_BYTES:
                        first = db.execute("SELECT min(seq) FROM batches").fetchone()[0]
                        if first == changes.seq:
                            break
                        db.execute("DELETE FROM batches WHERE seq=?", (first,))
                    committed_seq = changes.seq
                db.execute("COMMIT")
                return result
            except BaseException:
                if db.in_transaction:
                    db.execute("ROLLBACK")
                raise

        result = await self.database.call(transact)
        if committed_seq is not None and self._on_commit is not None:
            self._on_commit(committed_seq)
        return result
