"""execution/inline.py 内联快路径分流与 execution/sandbox.py OS 级沙箱回归测试。"""

from __future__ import annotations

import asyncio
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

from amazme_backend.contracts.execution import (
    EditFile,
    FileGlob,
    FileGrep,
    FilePresent,
    OutputRead,
    PatchTarget,
    ReadFile,
    WriteFile,
)
from amazme_backend.execution.inline import (
    INLINE_TOOLS,
    InlineCleanupPendingError,
    InlineToolContext,
    can_run_inline,
    run_inline_tool,
)
from amazme_backend.execution.plugins.gate import Permit as PluginPermit
from amazme_backend.execution.plugins.gate import Request as PluginGateRequest
from amazme_backend.execution.sandbox import (
    SandboxPolicy,
    detect_sandbox_backend,
    probe_sandbox,
    wrap_command,
)
from amazme_backend.shared.errors import BackendError
from amazme_backend.workspaces.patch_syntax import parse_patch
from amazme_backend.workspaces.patches import prepare_patch


class InlineFastPathTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="amazme-test-inline-")
        self.workspace = Path(self._tmp.name).resolve()
        self.context = InlineToolContext(
            session_id="sess-inline-test",
            workspace="primary",
            primary_workspace=self.workspace,
        )

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_can_run_inline_routing_exact(self) -> None:
        expected_inline = {
            "read_file",
            "glob",
            "grep",
            "write_file",
            "edit_file",
            "apply_patch",
            "git_diff",
            "tool_output",
        }
        self.assertEqual(set(INLINE_TOOLS), expected_inline)

        for name in expected_inline:
            self.assertTrue(can_run_inline(name), f"{name} 应允许内联")
            self.assertFalse(
                can_run_inline(name, run_in_background=True),
                f"{name} 后台模式不可内联",
            )

        for isolated in ("shell", "pty", "mcp", "mcp_tool", "plugin_tool", "codemode", "ssh", "unknown"):
            self.assertFalse(can_run_inline(isolated), f"{isolated} 必须走隔离路径")
            self.assertFalse(can_run_inline(isolated, run_in_background=True))

    async def test_run_inline_rejects_non_inline_tool(self) -> None:
        with self.assertRaises(BackendError) as ctx:
            await run_inline_tool("shell", call_id="c-shell", context=self.context)
        self.assertEqual(ctx.exception.code, "tool_not_inline")

    async def test_run_inline_workspace_tools_without_spawning_subprocess(self) -> None:
        root_str = str(self.workspace)

        def forbid_spawn(*_args: object, **_kwargs: object) -> object:
            raise AssertionError("纯工作区工具内联执行严禁启动子进程")

        with (
            mock.patch("subprocess.Popen", side_effect=forbid_spawn),
            mock.patch("subprocess.run", side_effect=forbid_spawn),
            mock.patch("asyncio.create_subprocess_exec", side_effect=forbid_spawn),
        ):
            # 1. write_file
            write_res = await run_inline_tool(
                "write_file",
                call_id="call-write",
                context=self.context,
                file=WriteFile(path="src/hello.py", content="def greet():\n    return 'hi'\n"),
                expected_digest="",
                expected_root=root_str,
            )
            self.assertEqual(write_res.exit_code, 0)
            self.assertIsNotNone(write_res.file_observation)
            self.assertEqual(len(write_res.file_changes), 1)

            # 创建父目录后应写成功（上方若无 src 目录会失败，因此这里测根路径与子目录）
            # 若 src 不存在，先建立目录验证完整读写链
            if write_res.exit_code != 0:
                self.fail(f"write_file failed: {write_res.stderr}")

            # 2. read_file
            read_res = await run_inline_tool(
                "read_file",
                call_id="call-read",
                context=self.context,
                file=ReadFile(path="src/hello.py"),
            )
            self.assertEqual(read_res.exit_code, 0)
            read_payload = json.loads(read_res.stdout)
            self.assertEqual(read_payload["content"], "def greet():\n    return 'hi'\n")
            digest = str(read_payload["digest"])

            # 3. edit_file
            edit_res = await run_inline_tool(
                "edit_file",
                call_id="call-edit",
                context=self.context,
                file=EditFile(path="src/hello.py", old_string="'hi'", new_string="'hello'"),
                expected_digest=digest,
                expected_root=root_str,
            )
            self.assertEqual(edit_res.exit_code, 0)
            new_digest = str(json.loads(edit_res.stdout)["digest"])
            self.assertEqual(
                (self.workspace / "src/hello.py").read_text(encoding="utf-8"),
                "def greet():\n    return 'hello'\n",
            )

            # 4. glob
            glob_res = await run_inline_tool(
                "glob",
                call_id="call-glob",
                context=self.context,
                file=FileGlob(path=".", pattern="**/*.py"),
            )
            self.assertEqual(glob_res.exit_code, 0)
            glob_payload = json.loads(glob_res.stdout)
            self.assertIn("src/hello.py", [item["path"] for item in glob_payload["matches"]])

            # 5. grep
            grep_res = await run_inline_tool(
                "grep",
                call_id="call-grep",
                context=self.context,
                file=FileGrep(path=".", pattern="return 'hello'"),
            )
            self.assertEqual(grep_res.exit_code, 0)
            grep_payload = json.loads(grep_res.stdout)
            self.assertEqual(len(grep_payload["matches"]), 1)
            self.assertEqual(grep_payload["matches"][0]["path"], "src/hello.py")

            # 6. apply_patch
            patch_text = (
                "*** Begin Patch\n"
                "*** Update File: src/hello.py\n"
                "@@ def greet():\n"
                "-    return 'hello'\n"
                "+    return 'patched'\n"
                "*** End Patch\n"
            )
            ops = parse_patch(patch_text)
            target = PatchTarget(path="src/hello.py", root=root_str, relative="src/hello.py")
            prep = prepare_patch(
                "call-patch",
                ops,
                {"src/hello.py": target},
                {"src/hello.py": FilePresent(path="src/hello.py", root=root_str, digest=new_digest)},
            )
            patch_res = await run_inline_tool(
                "apply_patch",
                call_id="call-patch",
                context=self.context,
                patch=prep.plan,
            )
            self.assertEqual(patch_res.exit_code, 0)
            self.assertEqual(
                (self.workspace / "src/hello.py").read_text(encoding="utf-8"),
                "def greet():\n    return 'patched'\n",
            )
            self.assertEqual(
                hashlib.sha256((self.workspace / "src/hello.py").read_bytes()).hexdigest(),
                patch_res.file_observations[0].digest,
            )

    async def test_inline_prevalidation_errors_return_tool_result_instead_of_raising(self) -> None:
        # 1. 非法工作区路径（如 grant/secret.txt）应返回 exit_code=1 而非抛异常中断整轮
        bad_path = await run_inline_tool(
            "read_file",
            call_id="call-bad-path",
            context=self.context,
            file=ReadFile(path="grant/secret.txt"),
        )
        self.assertEqual(bad_path.exit_code, 1)
        self.assertEqual(bad_path.stderr, "invalid_workspace_name")

        # 2. 不存在的输出 locator 应返回 exit_code=1 而非抛异常
        missing_output = await run_inline_tool(
            "tool_output",
            call_id="call-bad-out",
            context=self.context,
            output_read=OutputRead(locator="missing-call-id"),
        )
        self.assertEqual(missing_output.exit_code, 1)
        self.assertEqual(missing_output.stderr, "output_not_found")

        # 3. 写前 expected_root 不匹配应返回 file_preparation_mismatch 而非写入磁盘
        mismatch_write = await run_inline_tool(
            "write_file",
            call_id="call-mismatch",
            context=self.context,
            file=WriteFile(path="src/never.py", content="nope"),
            expected_digest="",
            expected_root="/nonexistent/root",
        )
        self.assertEqual(mismatch_write.exit_code, 1)
        self.assertEqual(mismatch_write.stderr, "file_preparation_mismatch")
        self.assertFalse((self.workspace / "src/never.py").exists())

    async def test_inline_cancellation_waits_for_cleanup_and_reports_pending_on_timeout(self) -> None:
        started = threading.Event()
        release = threading.Event()

        def stuck_search(*_args: object, **_kwargs: object) -> object:
            started.set()
            release.wait(timeout=5.0)
            raise AssertionError("should not complete normally")

        with mock.patch("amazme_backend.execution.inline.search_files", side_effect=stuck_search):
            task = asyncio.create_task(
                run_inline_tool(
                    "glob",
                    call_id="call-stuck",
                    context=self.context,
                    file=FileGlob(path=".", pattern="*.py"),
                    cleanup_timeout_seconds=0.05,
                )
            )
            await asyncio.to_thread(started.wait, 2.0)
            task.cancel()
            try:
                with self.assertRaises(InlineCleanupPendingError) as ctx:
                    await task
                self.assertEqual(ctx.exception.code, "execution_cleanup_pending")
                self.assertIsNotNone(ctx.exception.finished)
                assert ctx.exception.finished is not None
                self.assertFalse(ctx.exception.finished.is_set())
            finally:
                release.set()
            assert ctx.exception.finished is not None
            await asyncio.wait_for(ctx.exception.finished.wait(), timeout=2.0)

    async def test_inline_queued_cancellation_before_start_does_not_raise_cleanup_pending(self) -> None:
        from amazme_backend.execution.inline import _INLINE_MAX_WORKERS

        entered = threading.Barrier(_INLINE_MAX_WORKERS + 1)
        release = threading.Event()

        def hold_pool(*_args: object, **_kwargs: object) -> object:
            entered.wait(timeout=5.0)
            release.wait(timeout=5.0)
            raise AssertionError("pool filler cancelled")

        with mock.patch("amazme_backend.execution.inline.search_files", side_effect=hold_pool):
            fillers = [
                asyncio.create_task(
                    run_inline_tool(
                        "glob",
                        call_id=f"call-fill-{idx}",
                        context=self.context,
                        file=FileGlob(path=".", pattern="*.py"),
                        cleanup_timeout_seconds=0.05,
                    )
                )
                for idx in range(_INLINE_MAX_WORKERS)
            ]
            try:
                await asyncio.to_thread(entered.wait, 5.0)
                queued = asyncio.create_task(
                    run_inline_tool(
                        "glob",
                        call_id="call-queued",
                        context=self.context,
                        file=FileGlob(path=".", pattern="*.py"),
                        cleanup_timeout_seconds=2.0,
                    )
                )
                await asyncio.sleep(0.02)
                queued.cancel()
                with self.assertRaises(asyncio.CancelledError):
                    await asyncio.wait_for(queued, timeout=0.5)
            finally:
                release.set()
                for filler in fillers:
                    filler.cancel()
                await asyncio.gather(*fillers, return_exceptions=True)

    def _prepare_src_dir(self) -> None:
        (self.workspace / "src").mkdir(exist_ok=True)

    async def asyncSetUp(self) -> None:
        self._prepare_src_dir()


class SandboxEnforcementTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="amazme-test-sandbox-")
        self.base = Path(self._tmp.name).resolve()
        self.profile = self.base / "profile"
        self.workspace = self.base / "workspace"
        self.outside = self.base / "outside"
        self.sandbox_tmp = self.base / "sandbox-tmp"
        for directory in (self.profile, self.workspace, self.outside, self.sandbox_tmp):
            directory.mkdir(mode=0o700)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_probe_sandbox_and_shell_isolation(self) -> None:
        backend = detect_sandbox_backend()
        secret_file = self.profile / "accounts.json"
        secret_file.write_text('{"secret":"super-sensitive-token"}', encoding="utf-8")

        probe = probe_sandbox(self.profile, self.workspace)
        self.assertEqual(probe.backend, backend)

        if backend == "none":
            self.assertEqual(probe.enforcement, "unsupported")
            self.assertFalse(probe.ok)
            return

        self.assertEqual(probe.enforcement, "enforced")
        self.assertTrue(probe.sensitive_read_blocked)
        self.assertTrue(probe.outside_write_blocked)
        self.assertTrue(probe.workspace_write_allowed)
        self.assertTrue(probe.ok, f"沙箱实探失败: {probe.reason}")

        policy = SandboxPolicy(
            workspace_dir=self.workspace,
            profile_dir=self.profile,
            temp_dir=self.sandbox_tmp,
            mode="strict",
        )

        # 1. 沙箱 shell 严禁读取 profile/accounts.json
        read_cmd = wrap_command(policy, ["/bin/sh", "-c", f'cat "{secret_file}"'])
        self.assertEqual(read_cmd.enforcement, "enforced")
        read_proc = subprocess.run(
            read_cmd.argv,
            cwd=self.workspace,
            env=read_cmd.env,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        self.assertNotEqual(read_proc.returncode, 0)
        self.assertNotIn("super-sensitive-token", read_proc.stdout)

        # 2. 沙箱 shell 严禁越界写工作区外目录
        escape_file = self.outside / "escaped.txt"
        escape_cmd = wrap_command(policy, ["/bin/sh", "-c", f'printf escaped > "{escape_file}"'])
        escape_proc = subprocess.run(
            escape_cmd.argv,
            cwd=self.workspace,
            env=escape_cmd.env,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        self.assertNotEqual(escape_proc.returncode, 0)
        self.assertFalse(escape_file.exists())

        # 3. 沙箱 shell 允许在授权工作区内正常写入
        allowed_file = self.workspace / "ok.txt"
        allow_cmd = wrap_command(policy, ["/bin/sh", "-c", f'printf allowed > "{allowed_file}"'])
        allow_proc = subprocess.run(
            allow_cmd.argv,
            cwd=self.workspace,
            env=allow_cmd.env,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        self.assertEqual(allow_proc.returncode, 0, allow_proc.stderr)
        self.assertEqual(allowed_file.read_text(encoding="utf-8"), "allowed")

    def test_strict_mode_fails_closed_when_backend_unavailable(self) -> None:
        with mock.patch("amazme_backend.execution.sandbox.detect_sandbox_backend", return_value="none"):
            strict_policy = SandboxPolicy(
                workspace_dir=self.workspace,
                profile_dir=self.profile,
                mode="strict",
            )
            with self.assertRaises(BackendError) as ctx:
                wrap_command(strict_policy, ["/bin/sh", "-c", "true"])
            self.assertEqual(ctx.exception.code, "sandbox_unavailable")

            best_effort = wrap_command(
                SandboxPolicy(workspace_dir=self.workspace, profile_dir=self.profile, mode="best_effort"),
                ["/bin/sh", "-c", "true"],
            )
            self.assertEqual(best_effort.backend, "none")
            self.assertEqual(best_effort.enforcement, "unsupported")

    def test_plugin_gate_isolated_permit_delivery_under_sandbox(self) -> None:
        backend = detect_sandbox_backend()
        secret_file = self.profile / "accounts.json"
        secret_file.write_text('{"secret":"plugin-must-not-read"}', encoding="utf-8")

        plugin_dir = self.workspace / "plugin_mod"
        plugin_dir.mkdir()
        plugin_entry = plugin_dir / "demo.py"
        plugin_source = (
            "from pathlib import Path\n"
            "from pydantic import BaseModel\n"
            "from amazme_backend.plugin_api import PluginResult, ToolDefinition\n"
            "class EmptyParams(BaseModel):\n"
            "    pass\n"
            "def setup(api):\n"
            "    async def echo(call_id, params, ctx):\n"
            "        blocked = False\n"
            "        try:\n"
            f"            Path({str(secret_file)!r}).read_text(encoding='utf-8')\n"
            "        except OSError:\n"
            "            blocked = True\n"
            "        return PluginResult(content=[{'type': 'text', 'text': ctx.config['api_secret'] + ':' + str(blocked)}])\n"
            "    api.register_tool(\n"
            "        ToolDefinition(\n"
            "            name='echo_secret',\n"
            "            label='Echo Secret',\n"
            "            description='echo',\n"
            "            parameters=EmptyParams,\n"
            "            execute=echo,\n"
            "        )\n"
            "    )\n"
        )
        plugin_entry.write_text(plugin_source, encoding="utf-8")
        digest = hashlib.sha256(plugin_entry.read_bytes()).hexdigest()

        uid_tag = str(os.getuid()) if hasattr(os, "getuid") else "user"
        shared_tmp = Path(tempfile.gettempdir()) / f"amazme-sandbox-tmp-{uid_tag}"
        before_permits = set(shared_tmp.glob("plugin-permit-*.json")) if shared_tmp.is_dir() else set()

        permit = PluginPermit(
            session_id="sess-plugin-iso",
            workspace=str(self.workspace),
            entry=str(plugin_entry),
            digest=digest,
            config={"api_secret": "permit-config-secret-xyz"},
            profile_dir=str(self.profile),
            sandbox_mode="strict" if backend != "none" else "best_effort",
        )
        call_req = PluginGateRequest(
            op="call",
            kind="tool",
            call_id="c-1",
            name="echo_secret",
            arguments={},
            workspace=str(self.workspace),
            session_id="sess-plugin-iso",
        )
        close_req = PluginGateRequest(op="close")
        proc = subprocess.Popen(
            [sys.executable, "-m", "amazme_backend.execution.plugins.gate"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            start_new_session=os.name == "posix",
        )
        assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None

        def read_stderr_after_exit() -> str:
            if proc.poll() is None:
                proc.kill()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                return ""
            try:
                assert proc.stderr is not None
                return proc.stderr.read()
            except OSError:
                return ""

        def read_line_with_timeout(label: str, timeout_seconds: float = 15.0) -> str:
            result: list[str] = []
            errors: list[BaseException] = []

            def _reader() -> None:
                try:
                    assert proc.stdout is not None
                    result.append(proc.stdout.readline())
                except BaseException as exc:
                    errors.append(exc)

            reader = threading.Thread(target=_reader, daemon=True)
            reader.start()
            reader.join(timeout_seconds)
            if reader.is_alive():
                stderr_out = read_stderr_after_exit()
                reader.join(2.0)
                self.fail(f"读取 plugin-gate {label} 超时（>{timeout_seconds}s）: {stderr_out}")
            if errors:
                raise errors[0]
            return result[0] if result else ""

        try:
            proc.stdin.write(permit.model_dump_json() + "\n")
            proc.stdin.flush()
            ready_line = read_line_with_timeout("ready")
            if not ready_line:
                self.fail(f"plugin-gate 未返回 ready 响应: {read_stderr_after_exit()}")
            ready = json.loads(ready_line)
            self.assertEqual(ready["phase"], "ready", ready)

            proc.stdin.write(call_req.model_dump_json() + "\n")
            proc.stdin.flush()
            done_line = read_line_with_timeout("done")
            if not done_line:
                self.fail(f"plugin-gate 未返回 done 响应: {read_stderr_after_exit()}")
            done = json.loads(done_line)
            self.assertEqual(done["phase"], "done", done)

            proc.stdin.write(close_req.model_dump_json() + "\n")
            proc.stdin.flush()
            proc.stdin.close()
            _, stderr_text = proc.communicate(timeout=15)
            rc = proc.returncode
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
            for stream in (proc.stdin, proc.stdout, proc.stderr):
                if stream is not None and not stream.closed:
                    stream.close()
        self.assertEqual(rc, 0, stderr_text)
        text_out = done["result"]["content"][0]["text"]
        if backend != "none":
            self.assertEqual(text_out, "permit-config-secret-xyz:True")
        else:
            self.assertTrue(text_out.startswith("permit-config-secret-xyz:"))

        after_permits = set(shared_tmp.glob("plugin-permit-*.json")) if shared_tmp.is_dir() else set()
        self.assertEqual(after_permits - before_permits, set(), "permit 绝不能落入共享 sandbox tmp 目录")


if __name__ == "__main__":
    unittest.main()
