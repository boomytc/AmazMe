"""workspaces/files.py 原子安全原语核心不变量回归测试。"""

from __future__ import annotations

import hashlib
import os
import stat
import tempfile
import unittest
from pathlib import Path

from amazme_backend.contracts.workspaces import EditFile, FileWrite
from amazme_backend.shared.errors import BackendError
from amazme_backend.workspaces import files


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


class WorkspaceFilesInvariantsTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="amazme-test-ws-")
        self.base = Path(self._tmp.name).resolve()
        self.root = self.base / "workspace"
        self.outside = self.base / "outside"
        self.root.mkdir()
        self.outside.mkdir()

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_symlink_escape_rejected_for_read_write_and_capture(self) -> None:
        secret = self.outside / "secret.txt"
        secret.write_text("top-secret", encoding="utf-8")

        link_file = self.root / "escape.txt"
        link_file.symlink_to(secret)

        with self.assertRaises(BackendError) as read_ctx:
            files.read_file(self.root, "escape.txt")
        self.assertEqual(read_ctx.exception.code, "workspace_path_escape")

        with self.assertRaises(BackendError) as write_ctx:
            files.write_file(
                self.root,
                FileWrite(path="escape.txt", content="overwritten", expected_digest=""),
            )
        self.assertEqual(write_ctx.exception.code, "workspace_symlink_write")

        with self.assertRaises(BackendError) as cap_ctx:
            files.capture_text(self.root, "escape.txt")
        self.assertEqual(cap_ctx.exception.code, "workspace_symlink_write")

        # 指向外部目录的符号链接父目录也必须拒写与拒读
        link_dir = self.root / "linked_dir"
        link_dir.symlink_to(self.outside)

        with self.assertRaises(BackendError) as dir_write_ctx:
            files.write_file(
                self.root,
                FileWrite(path="linked_dir/new.txt", content="data", expected_digest=""),
            )
        self.assertEqual(dir_write_ctx.exception.code, "workspace_symlink_write")

        with self.assertRaises(BackendError) as dir_read_ctx:
            files.read_file(self.root, "linked_dir/secret.txt")
        self.assertEqual(dir_read_ctx.exception.code, "workspace_not_directory")

        # 路径遍历与绝对路径同样被拒绝
        for bad_path in ("../outside/secret.txt", str(secret), "."):
            with self.assertRaises(BackendError) as path_ctx:
                files.read_file(self.root, bad_path)
            self.assertEqual(path_ctx.exception.code, "invalid_workspace_path")

        self.assertEqual(secret.read_text(encoding="utf-8"), "top-secret")

    def test_hardlink_write_edit_capture_and_delete_rejected(self) -> None:
        target = self.root / "shared.txt"
        target.write_text("original\n", encoding="utf-8")
        alias = self.outside / "hardlink.txt"
        os.link(target, alias)
        self.assertGreater(target.stat().st_nlink, 1)

        digest = _sha256("original\n")

        with self.assertRaises(BackendError) as write_ctx:
            files.write_file(
                self.root,
                FileWrite(path="shared.txt", content="mutated\n", expected_digest=digest),
            )
        self.assertEqual(write_ctx.exception.code, "workspace_hardlink_write")

        with self.assertRaises(BackendError) as edit_ctx:
            files.edit_file(
                self.root,
                EditFile(path="shared.txt", old_string="original", new_string="mutated"),
                digest,
            )
        self.assertEqual(edit_ctx.exception.code, "workspace_hardlink_write")

        with self.assertRaises(BackendError) as cap_ctx:
            files.capture_text(self.root, "shared.txt")
        self.assertEqual(cap_ctx.exception.code, "workspace_hardlink_write")

        with self.assertRaises(BackendError) as del_ctx:
            files.delete_file(self.root, "shared.txt", digest)
        self.assertEqual(del_ctx.exception.code, "workspace_not_file")

        self.assertEqual(alias.read_text(encoding="utf-8"), "original\n")

    def test_sha256_and_stamp_mismatch_rejected(self) -> None:
        target = self.root / "note.txt"
        target.write_text("v1\n", encoding="utf-8")
        real_digest = _sha256("v1\n")
        wrong_digest = _sha256("wrong\n")

        # 已存在文件传入空 expected_digest 必须冲突
        with self.assertRaises(BackendError) as create_ctx:
            files.write_file(
                self.root,
                FileWrite(path="note.txt", content="v2\n", expected_digest=""),
            )
        self.assertEqual(create_ctx.exception.code, "file_conflict")

        # SHA-256 不匹配拒写、拒改、拒删
        with self.assertRaises(BackendError) as write_ctx:
            files.write_file(
                self.root,
                FileWrite(path="note.txt", content="v2\n", expected_digest=wrong_digest),
            )
        self.assertEqual(write_ctx.exception.code, "file_conflict")

        with self.assertRaises(BackendError) as edit_ctx:
            files.edit_file(
                self.root,
                EditFile(path="note.txt", old_string="v1", new_string="v2"),
                wrong_digest,
            )
        self.assertEqual(edit_ctx.exception.code, "file_conflict")

        with self.assertRaises(BackendError) as obs_ctx:
            files.edit_file(
                self.root,
                EditFile(path="note.txt", old_string="v1", new_string="v2"),
                "",
            )
        self.assertEqual(obs_ctx.exception.code, "file_not_observed")

        with self.assertRaises(BackendError) as del_ctx:
            files.delete_file(self.root, "note.txt", wrong_digest)
        self.assertEqual(del_ctx.exception.code, "file_conflict")

        # 模拟并发替换导致发布前 stamp 不匹配：拒绝覆盖外部新写入内容
        def race_transform(previous: str) -> str:
            racer = self.root / ".external-racer"
            racer.write_text("external-v2\n", encoding="utf-8")
            os.replace(racer, target)
            return previous + "stale-write\n"

        with self.assertRaises(BackendError) as stamp_ctx:
            files._mutate_file(self.root, "note.txt", real_digest, race_transform)
        self.assertEqual(stamp_ctx.exception.code, "file_conflict")
        self.assertEqual(target.read_text(encoding="utf-8"), "external-v2\n")
        self.assertEqual(
            [p.name for p in self.root.iterdir() if p.name.startswith(".amazme-write-")],
            [],
        )

    def test_atomic_write_replace_edit_and_delete_integrity(self) -> None:
        # 1. 新建文件原子发布
        created = files.write_file(
            self.root,
            FileWrite(path="app.py", content="value = 1\n", expected_digest=""),
        )
        self.assertEqual(created.path, "app.py")
        self.assertEqual(created.digest, _sha256("value = 1\n"))
        self.assertIn("+value = 1", created.diff)

        target = self.root / "app.py"
        os.chmod(target, 0o640)
        before_ino = target.stat().st_ino

        # 2. 原子替换保留权限位并切换新 inode
        replaced = files.write_file(
            self.root,
            FileWrite(path="app.py", content="value = 2\n", expected_digest=created.digest),
        )
        self.assertEqual(replaced.digest, _sha256("value = 2\n"))
        after_stat = target.stat()
        self.assertNotEqual(after_stat.st_ino, before_ino)
        self.assertEqual(stat.S_IMODE(after_stat.st_mode), 0o640)
        self.assertEqual(target.read_text(encoding="utf-8"), "value = 2\n")

        # 3. edit_file 精确替换与错误无副作用
        with self.assertRaises(BackendError) as not_found_ctx:
            files.edit_file(
                self.root,
                EditFile(path="app.py", old_string="missing", new_string="x"),
                replaced.digest,
            )
        self.assertEqual(not_found_ctx.exception.code, "file_edit_not_found")
        self.assertEqual(target.read_text(encoding="utf-8"), "value = 2\n")

        edited = files.edit_file(
            self.root,
            EditFile(path="app.py", old_string="value = 2", new_string="value = 3"),
            replaced.digest,
        )
        self.assertEqual(edited.digest, _sha256("value = 3\n"))
        self.assertEqual(files.read_file(self.root, "app.py").content, "value = 3\n")

        # 4. 确认无残留暂存文件，并验证受控删除
        self.assertEqual(
            [p.name for p in self.root.iterdir() if p.name.startswith(".amazme-write-")],
            [],
        )
        files.delete_file(self.root, "app.py", edited.digest)
        self.assertFalse(target.exists())


if __name__ == "__main__":
    unittest.main()
