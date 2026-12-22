"""事件驱动 service-runner 正常退出与 resource_census 去 VM 化石回归测试。"""

from __future__ import annotations

import asyncio
import hashlib
import importlib.util
import json
import secrets
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from amazme_backend.execution.native import read_report
from amazme_backend.execution.plugins.client import PluginClient
from amazme_backend.execution.processes import ProcessReservation, wait_exited
from amazme_backend.execution.pty.client import PtyClient
from amazme_backend.execution.sandbox import detect_sandbox_backend
from amazme_backend.execution.services import ServiceProcess

REPO_ROOT = Path(__file__).resolve().parents[2]
CENSUS_PATH = REPO_ROOT / "backend" / "tools" / "resource_census.py"


def _load_census_module():
    spec = importlib.util.spec_from_file_location("_test_resource_census", CENSUS_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ServiceRunnerAndCensusTest(unittest.IsolatedAsyncioTestCase):
    async def test_event_driven_service_runner_graceful_shutdown(self) -> None:
        with tempfile.TemporaryDirectory(prefix="amazme-test-svc-") as tmp:
            base = Path(tmp).resolve()
            profile = base / "profile"
            run_dir = base / "runner"
            profile.mkdir(mode=0o700)
            run_dir.mkdir(mode=0o700)

            instance = f"svc-{secrets.token_hex(6)}"
            with ProcessReservation(profile, "execution", instance) as reservation:
                lease = reservation.lease
                service = await ServiceProcess.start(profile, instance, run_dir, reservation, "pty")

            # 等待 runner 写入 tracked.json，证明 gate 子进程已启动
            tracked_file = run_dir / "tracked.json"
            deadline = time.monotonic() + 5.0
            while not tracked_file.is_file() and time.monotonic() < deadline:
                await asyncio.sleep(0.02)
            self.assertTrue(tracked_file.is_file(), "service-runner 未及时启动 gate 并写入 tracked.json")

            # 关闭控制 socket 触发事件驱动优雅退出（无需 30ms 忙轮询，快速退出并清理子进程）
            t0 = time.monotonic()
            await service.close()
            await wait_exited(lease, timeout=5.0)
            elapsed_s = time.monotonic() - t0

            self.assertLess(elapsed_s, 3.0, f"service-runner 关闭耗时过长: {elapsed_s:.2f}s")
            report = read_report(run_dir)
            self.assertEqual(report.call_id, instance)
            self.assertTrue(report.stopped)
            self.assertEqual(report.reason, "owner_disconnected")
            self.assertGreaterEqual(len(report.tracked), 1)
            for proc in report.tracked:
                self.assertIsNone(proc.live(), f"子进程 {proc.pid} 未被清理")

    async def test_service_runner_e2e_plugin_and_pty_gates_under_sandbox(self) -> None:
        backend = detect_sandbox_backend()
        sandbox_mode = "strict" if backend != "none" else "best_effort"
        with tempfile.TemporaryDirectory(prefix="amazme-test-svc-e2e-") as tmp:
            base = Path(tmp).resolve()
            profile = base / "profile"
            workspace = base / "workspace"
            run_plugin = base / "run-plugin"
            run_pty = base / "run-pty"
            for directory in (profile, workspace, run_plugin, run_pty):
                directory.mkdir(mode=0o700)
            secret = profile / "accounts.json"
            secret.write_text('{"secret":"e2e-must-not-leak"}', encoding="utf-8")

            # 1. 端到端 ServiceProcess -> service-runner -> plugin-gate (socketpair + os.execve + --sandboxed-fd)
            plugin_entry = workspace / "e2e_plugin.py"
            plugin_entry.write_text(
                "from pathlib import Path\n"
                "from pydantic import BaseModel\n"
                "from amazme_backend.plugin_api import PluginResult, ToolDefinition\n"
                "class EmptyArgs(BaseModel):\n"
                "    pass\n"
                "def setup(api):\n"
                "    async def probe(call_id, params, ctx):\n"
                "        blocked = False\n"
                "        try:\n"
                f"            Path({str(secret)!r}).read_text(encoding='utf-8')\n"
                "        except OSError:\n"
                "            blocked = True\n"
                "        return PluginResult(content=[{'type': 'text', 'text': ctx.config['k'] + ':' + str(blocked)}])\n"
                "    api.register_tool(ToolDefinition(name='probe', label='Probe', description='p', parameters=EmptyArgs, execute=probe))\n",
                encoding="utf-8",
            )
            digest = hashlib.sha256(plugin_entry.read_bytes()).hexdigest()
            plugin_inst = f"plg-{secrets.token_hex(6)}"
            with ProcessReservation(profile, "execution", plugin_inst) as reservation:
                plugin_lease = reservation.lease
                plugin_service = await ServiceProcess.start(profile, plugin_inst, run_plugin, reservation, "plugin")
            plugin_client = PluginClient(plugin_service)
            try:
                loaded = await asyncio.wait_for(
                    plugin_client.load(
                        str(plugin_entry),
                        digest,
                        {"k": "e2e"},
                        "sess-e2e",
                        str(workspace),
                        profile_dir=str(profile),
                        writable_paths=[str(workspace)],
                        sandbox_mode=sandbox_mode,
                    ),
                    timeout=15.0,
                )
                self.assertEqual(loaded.phase, "ready", loaded.error)
                replied = await asyncio.wait_for(
                    plugin_client.call("call-e2e-1", "probe", {}, str(workspace), "sess-e2e", "tool"),
                    timeout=15.0,
                )
                self.assertEqual(replied.phase, "done", replied.error)
                self.assertIsNotNone(replied.result)
                assert replied.result is not None
                expected_text = "e2e:True" if backend != "none" else "e2e:"
                actual_text = str(replied.result.content[0]["text"])
                if backend != "none":
                    self.assertEqual(actual_text, expected_text)
                else:
                    self.assertTrue(actual_text.startswith(expected_text))
            finally:
                await plugin_client.close()
                await wait_exited(plugin_lease, timeout=5.0)
            plugin_report = read_report(run_plugin)
            self.assertTrue(plugin_report.stopped)
            for proc in plugin_report.tracked:
                self.assertIsNone(proc.live())

            # 2. 端到端 ServiceProcess -> service-runner -> pty-gate (socketpair + sandbox)
            pty_inst = f"pty-{secrets.token_hex(6)}"
            with ProcessReservation(profile, "execution", pty_inst) as reservation:
                pty_lease = reservation.lease
                pty_service = await ServiceProcess.start(profile, pty_inst, run_pty, reservation, "pty")
            pty_client = PtyClient(pty_service.sock)
            try:
                await asyncio.wait_for(
                    asyncio.to_thread(
                        pty_client.permit,
                        f'cat "{secret}" 2>&1 || echo PTY_BLOCKED_OK',
                        80,
                        24,
                        str(workspace),
                        profile_dir=str(profile),
                        writable_paths=[str(workspace)],
                        sandbox_mode=sandbox_mode,
                    ),
                    timeout=10.0,
                )
                await asyncio.wait_for(
                    asyncio.to_thread(pty_client.pump, 4.0, lambda: pty_client.exit_code is not None or pty_client.closed),
                    timeout=10.0,
                )
                await asyncio.wait_for(asyncio.to_thread(pty_client.drain), timeout=5.0)
                if backend != "none":
                    self.assertIn("PTY_BLOCKED_OK", pty_client.text)
                    self.assertNotIn("e2e-must-not-leak", pty_client.text)
            finally:
                await pty_service.close()
                await wait_exited(pty_lease, timeout=5.0)
            pty_report = read_report(run_pty)
            self.assertTrue(pty_report.stopped)
            for proc in pty_report.tracked:
                self.assertIsNone(proc.live())

    def test_resource_census_no_vm_fossils_and_clean_exit_zero(self) -> None:
        census = _load_census_module()
        forbidden_tokens = ("vm_dirs", "vm_bytes", "vm_steps", "vm_rows", "lima", "hostagent", ".amazme-vm", "qemu")

        # 1. 模块常量与干净合成报告不含任何已废除 VM/Lima 化石字段
        with tempfile.TemporaryDirectory(prefix="amazme-test-census-") as tmp:
            temp_root = Path(tmp).resolve()
            synthetic = census.collect(
                processes=[],
                free_bytes=100 * 1024**3,
                artifact_roots=[temp_root],
                temp_root=temp_root,
            )
            self.assertTrue(synthetic["reclaimed"])
            self.assertTrue(synthetic["build_allowed"])
            self.assertEqual(synthetic["disk_level"], "ok")
            self.assertEqual(census.exit_code(synthetic), 0)

            serialized = json.dumps(synthetic, ensure_ascii=False).lower()
            for token in forbidden_tokens:
                self.assertNotIn(token, serialized, f"resource_census 报告仍含废弃化石字段: {token}")

        # 2. 进程归类规则：临时 profile 标记 leak、持久 profile 标记 observed、孤儿 gate 标记 leak
        rows = census.annotate([
            {
                "pid": 1001,
                "ppid": 1,
                "argv": ["python", "-m", "amazme_backend", "serve", "--profile", "/tmp/am2-leak"],
                "cwd": "/tmp",
            },
            {
                "pid": 1002,
                "ppid": 1,
                "argv": ["python", "-m", "amazme_backend", "serve", "--profile", "/Users/demo/.amazme"],
                "cwd": "/Users/demo",
            },
            {
                "pid": 1003,
                "ppid": 1,
                "argv": ["python", "-m", "amazme_backend", "pty-gate"],
                "cwd": "/tmp",
            },
            {
                "pid": 1004,
                "ppid": 1,
                "argv": [
                    "/usr/bin/sandbox-exec",
                    "-p",
                    "(version 1)",
                    "/opt/python/bin/python",
                    "-m",
                    "amazme_backend.execution.plugins.gate",
                    "--sandboxed-fd",
                    "5",
                ],
                "cwd": "/tmp",
            },
            {
                "pid": 1005,
                "ppid": 1,
                "argv": [
                    "/opt/python/bin/python",
                    "-m",
                    "amazme_backend.execution.plugins.gate",
                    "--sandboxed-fd",
                    "6",
                ],
                "cwd": "/tmp",
            },
            {
                "pid": 1006,
                "ppid": 1002,
                "argv": [
                    "/opt/python/bin/python",
                    "-m",
                    "amazme_backend.execution.plugins.gate",
                    "--sandboxed-fd",
                    "7",
                ],
                "cwd": "/Users/demo",
            },
            {
                "pid": 1007,
                "ppid": 1,
                "argv": [
                    "/usr/bin/bwrap",
                    "--die-with-parent",
                    "--",
                    "/usr/bin/python3",
                    "-m",
                    "amazme_backend.execution.plugins.gate",
                    "--sandboxed-fd",
                    "8",
                ],
                "cwd": "/tmp",
            },
            {
                "pid": 1008,
                "ppid": 500,
                "argv": ["rg", "amazme_backend.execution.plugins.gate", "backend/"],
                "cwd": "/tmp",
            },
            {
                "pid": 1009,
                "ppid": 500,
                "argv": ["python", "-m", "unittest", "amazme_backend.execution.plugins.gate"],
                "cwd": "/tmp",
            },
        ])
        by_pid = {int(row["pid"]): row for row in rows}
        self.assertEqual(by_pid[1001]["disposition"], "leak")
        self.assertEqual(by_pid[1002]["disposition"], "observed")
        self.assertEqual(by_pid[1003]["disposition"], "leak")
        self.assertEqual(by_pid[1003]["via"], "orphan")
        self.assertEqual(by_pid[1004]["role"], "plugin-gate")
        self.assertEqual(by_pid[1004]["disposition"], "leak")
        self.assertEqual(by_pid[1004]["via"], "orphan")
        self.assertEqual(by_pid[1005]["role"], "plugin-gate")
        self.assertEqual(by_pid[1005]["disposition"], "leak")
        self.assertEqual(by_pid[1005]["via"], "orphan")
        self.assertEqual(by_pid[1006]["role"], "plugin-gate")
        self.assertEqual(by_pid[1006]["disposition"], "observed")
        self.assertEqual(by_pid[1006]["via"], "1002")
        self.assertEqual(by_pid[1007]["role"], "plugin-gate")
        self.assertEqual(by_pid[1007]["disposition"], "leak")
        self.assertEqual(by_pid[1007]["via"], "orphan")
        self.assertNotIn(1008, by_pid)
        self.assertNotIn(1009, by_pid)

        # 3. 真实命令行运行 resource_census.py，干净环境退出码为 0 且输出 JSON 合法无 VM 化石
        proc = subprocess.run(
            [sys.executable, str(CENSUS_PATH)],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
            timeout=15,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, f"resource_census 非 0 退出 ({proc.returncode}): {proc.stdout}\n{proc.stderr}")
        live_report = json.loads(proc.stdout)
        self.assertTrue(live_report["reclaimed"])
        self.assertTrue(live_report["build_allowed"])
        live_serialized = proc.stdout.lower()
        for token in forbidden_tokens:
            self.assertNotIn(token, live_serialized, f"真实 census 输出仍含废弃化石字段: {token}")


if __name__ == "__main__":
    unittest.main()
