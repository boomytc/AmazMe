"""运行时核心不变量回归测试：wait_for_events、preview 节流合并、上下文溢出单次压缩上限、无 /api/v1/rpc。"""

from __future__ import annotations

import asyncio
import json
import sqlite3
import tempfile
import time
import unittest
from collections.abc import AsyncGenerator
from pathlib import Path
from unittest import mock

import httpx

from amazme_backend.accounts.store import AccountDocument, AccountStore
from amazme_backend.agent.driver import Worker, WorkerContext, _is_context_overflow_error
from amazme_backend.agent.model import SummaryResult
from amazme_backend.ai.providers.sse import events as sse_events
from amazme_backend.ai.types import Auth
from amazme_backend.bootstrap.initialization import initialize as initialize_profile
from amazme_backend.bootstrap.worker import create_worker
from amazme_backend.contracts.execution import (
    EffectHold,
    ProcessLease,
    SupervisorHealth,
    WorkerInfo,
    WriteFile,
)
from amazme_backend.contracts.identity import HostFence, HostReady, Identity
from amazme_backend.contracts.ipc.host import PrepareFileWrite
from amazme_backend.contracts.mcp import McpState
from amazme_backend.contracts.models import Message, ModelCallUsage, ToolCall
from amazme_backend.contracts.plugins import PluginList
from amazme_backend.contracts.profiles import ProviderConfig
from amazme_backend.contracts.sessions import Preview, Submit
from amazme_backend.execution.client import SupervisorClient
from amazme_backend.host.service import Host
from amazme_backend.host.session_access import CachedWorker, WorkerSessions
from amazme_backend.host.workspaces import WorkspaceOperations
from amazme_backend.interfaces.http.application import application
from amazme_backend.profiles.layout import session_database
from amazme_backend.profiles.profile import Profile
from amazme_backend.sessions.service import SessionStore
from amazme_backend.sessions.types import (
    Completion,
    Continue,
    Failed,
    ModelInvocation,
    ModelReturned,
    Previewed,
    ToolInvocation,
)
from amazme_backend.shared.errors import BackendError

REPO_ROOT = Path(__file__).resolve().parents[2]


def _make_worker(store: SessionStore) -> Worker:
    supervisor = mock.AsyncMock(spec=SupervisorClient)
    supervisor.mcp_state.return_value = McpState(servers=[], calls=[])
    supervisor.list_plugins.return_value = PluginList(plugins=[])

    async def configured_model(config: ProviderConfig) -> tuple[ProviderConfig, Auth]:
        return config, Auth()

    context = WorkerContext(
        profile_id="prof-test",
        token="tok-test",
        identity=lambda state, epoch: Identity(
            profile_id="prof-test",
            role="worker",
            instance_id="w-1",
            host_epoch=epoch,
            state=state,
        ),
        current_provider=lambda: ProviderConfig(provider="faux"),
        configured_model=configured_model,
        secrets=lambda: (),
        contains_secret=lambda _text: False,
        prepare_messages=lambda msgs: list(msgs),
        workspace=lambda: "primary",
        host_ready=lambda: HostReady(
            profile_id="prof-test",
            role="host",
            instance_id="h-1",
            host_epoch=1,
            url="http://127.0.0.1:0",
        ),
        web_key=lambda _cfg: "",
        execute_web=mock.AsyncMock(),
        mcp_catalog=lambda _servers: [],
        catalog_payload=lambda _offers: "[]",
    )
    worker = Worker(
        store.session_id,
        "w-1",
        store=store,
        supervisor=supervisor,
        context=context,
    )
    worker.storage_ready = True
    worker.initialized = True
    return worker


async def _advance_to_model_invocation(store: SessionStore) -> ModelInvocation:
    for _ in range(16):
        action = await store.advance()
        if isinstance(action, Continue):
            continue
        if isinstance(action, ModelInvocation):
            return action
        raise AssertionError(f"意外动作: {action!r}")
    raise AssertionError("未推进至 ModelInvocation")


class RuntimeInvariantsTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="amazme-test-runtime-")
        self.root = Path(self._tmp.name).resolve()

    def tearDown(self) -> None:
        self._tmp.cleanup()

    async def test_wait_for_events_event_driven_immediate_wakeup(self) -> None:
        store = SessionStore(self.root / "session.sqlite", "sess-wake")
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            baseline = int((await store.snapshot()).seq)

            async def commit_later() -> None:
                await asyncio.sleep(0.02)
                await store.fence(HostFence(host_epoch=2))

            started = time.monotonic()
            committer = asyncio.create_task(commit_later())
            woke = await store.wait_for_events(baseline, timeout=4.0)
            elapsed_ms = (time.monotonic() - started) * 1000
            await committer

            self.assertTrue(woke)
            self.assertLess(elapsed_ms, 200.0, f"事件驱动唤醒过慢: {elapsed_ms:.1f}ms")

            # 无新事件时按较短超时返回 False
            latest = int((await store.snapshot()).seq)
            timed_out = await store.wait_for_events(latest, timeout=0.02)
            self.assertFalse(timed_out)
        finally:
            await store.close()

    async def test_streaming_preview_throttling_and_snapshot_live_preview_merge(self) -> None:
        store = SessionStore(self.root / "session.sqlite", "1" * 32)
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            await store.accept(Submit(request_id="req-p1", text="hi"), HostFence(host_epoch=1))
            invocation = await _advance_to_model_invocation(store)

            # 1. 首帧落库 + 后续非检查点帧仅更新内存 _live_previews，snapshot() 必须合并返回最新文本
            p1 = Preview(
                request_id=invocation.request_id,
                run_id=invocation.request_id,
                generation=invocation.generation,
                preview_seq="1",
                text="hello",
            )
            await store.advance(Previewed(invocation, p1, persist_row=True))

            p2 = Preview(
                request_id=invocation.request_id,
                run_id=invocation.request_id,
                generation=invocation.generation,
                preview_seq="2",
                text="hello world live",
            )
            await store.advance(Previewed(invocation, p2, persist_row=False))

            # 数据库 previews 表仍保持检查点 seq=1（未发生写放大）
            conn = sqlite3.connect(self.root / "session.sqlite")
            try:
                row = conn.execute(
                    "SELECT payload FROM previews WHERE request_id=?",
                    (invocation.request_id,),
                ).fetchone()
                self.assertIsNotNone(row)
                persisted = Preview.model_validate_json(str(row[0]))
                self.assertEqual(persisted.preview_seq, "1")
                self.assertEqual(persisted.text, "hello")
            finally:
                conn.close()

            # snapshot() 合并内存 _live_previews 返回更新的 seq=2
            snap = await store.snapshot()
            self.assertEqual(len(snap.previews), 1)
            self.assertEqual(snap.previews[0].preview_seq, "2")
            self.assertEqual(snap.previews[0].text, "hello world live")

            # 2. Worker.perform 流式吐字对高频小块做节流合并（不会每个 token 都写一次事务）
            worker = _make_worker(store)
            preview_calls: list[Previewed] = []
            original_advance = store.advance

            async def spy_advance(observation=None):
                if isinstance(observation, Previewed):
                    preview_calls.append(observation)
                return await original_advance(observation)

            async def fake_stream(*_args: object, **_kwargs: object) -> AsyncGenerator[str | Completion, None]:
                for idx in range(25):
                    yield f"t{idx}-"
                yield Completion(message=Message(role="assistant", content="done"), response_id="resp-preview")

            with (
                mock.patch.object(store, "advance", side_effect=spy_advance),
                mock.patch("amazme_backend.agent.driver.stream", side_effect=fake_stream),
            ):
                obs = await worker.perform(invocation)
            self.assertIsInstance(obs, ModelReturned)
            # 25 个快速小片段应被节流合并为远少于 25 次（仅首帧或极少数帧）
            self.assertGreaterEqual(len(preview_calls), 1)
            self.assertLess(len(preview_calls), 5)
            self.assertTrue(preview_calls[0].persist_row)
        finally:
            await store.close()

    async def test_context_overflow_detection_and_single_auto_compaction_retry_cap(self) -> None:
        # 1. 上下文溢出识别准确性
        self.assertTrue(_is_context_overflow_error(BackendError("model_http_413")))
        self.assertTrue(_is_context_overflow_error(BackendError("context_length_exceeded")))
        self.assertTrue(
            _is_context_overflow_error(
                BackendError("model_http_400", "This model's maximum context length is 128000 tokens")
            )
        )
        self.assertFalse(_is_context_overflow_error(BackendError("model_http_400", "invalid json schema")))
        self.assertFalse(_is_context_overflow_error(BackendError("rate_limit_exceeded", status=429)))

        class HttpOverflowError(Exception):
            status_code = 400
            code = "invalid_request_error"

        self.assertTrue(_is_context_overflow_error(HttpOverflowError("Prompt is too long for context window")))

        # 2. 单次自动压缩重试闭环：首次溢出后压缩并重试成功
        store = SessionStore(self.root / "session-compact.sqlite", "2" * 32)
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            # 先结算第一轮根请求，使后续请求拥有 history:* 上下文
            await store.accept(Submit(request_id="req-1", text="first prompt"), HostFence(host_epoch=1))
            inv1 = await _advance_to_model_invocation(store)
            await store.advance(
                ModelReturned(
                    inv1,
                    Completion(message=Message(role="assistant", content="first answer"), response_id="resp-1"),
                )
            )
            while isinstance(await store.advance(), Continue):
                pass

            # 提交第二轮请求（带 history:*），首次 stream 溢出 -> 自动压缩 -> 第二次 stream 成功
            await store.accept(Submit(request_id="req-2", text="second prompt"), HostFence(host_epoch=1))
            inv2 = await _advance_to_model_invocation(store)
            worker = _make_worker(store)

            stream_attempts: list[list[Message]] = []

            async def flaky_overflow_stream(
                _cfg: object,
                messages: list[Message],
                *_args: object,
                **_kwargs: object,
            ) -> AsyncGenerator[str | Completion, None]:
                stream_attempts.append(list(messages))
                if len(stream_attempts) == 1:
                    raise BackendError("model_http_413", "prompt is too long")
                yield "recovered"
                yield Completion(message=Message(role="assistant", content="recovered"), response_id="resp-2")

            summarize_mock = mock.AsyncMock(
                return_value=SummaryResult(
                    text="compacted summary of turn 1",
                    usage=ModelCallUsage(call_id="auto-1", provider="faux", model="faux"),
                )
            )

            with (
                mock.patch("amazme_backend.agent.driver.stream", side_effect=flaky_overflow_stream),
                mock.patch("amazme_backend.agent.driver.summarize", summarize_mock),
            ):
                obs = await worker.perform(inv2)

            self.assertIsInstance(obs, ModelReturned)
            self.assertEqual(len(stream_attempts), 2)
            self.assertEqual(summarize_mock.await_count, 1)
            self.assertTrue(
                any("compacted summary of turn 1" in msg.content for msg in stream_attempts[1]),
                "重试调用应携带压缩后的摘要消息",
            )

            # 结算第二轮后测试持续溢出场景：单次压缩重试上限防死循环
            await store.advance(obs)
            while isinstance(await store.advance(), Continue):
                pass

            await store.accept(Submit(request_id="req-3", text="third prompt"), HostFence(host_epoch=1))
            inv3 = await _advance_to_model_invocation(store)

            always_overflow_attempts = 0

            async def always_overflow_stream(*_args: object, **_kwargs: object) -> AsyncGenerator[str | Completion, None]:
                nonlocal always_overflow_attempts
                always_overflow_attempts += 1
                if False:
                    yield ""
                raise BackendError("model_http_413", "prompt is too long")

            summarize_cap_mock = mock.AsyncMock(
                return_value=SummaryResult(
                    text="compacted summary turn 2",
                    usage=ModelCallUsage(call_id="auto-2", provider="faux", model="faux"),
                )
            )

            with (
                mock.patch("amazme_backend.agent.driver.stream", side_effect=always_overflow_stream),
                mock.patch("amazme_backend.agent.driver.summarize", summarize_cap_mock),
            ):
                with self.assertRaises(BackendError) as overflow_ctx:
                    await worker.perform(inv3)

            self.assertEqual(overflow_ctx.exception.code, "model_http_413")
            self.assertEqual(summarize_cap_mock.await_count, 1, "单请求自动压缩严禁超过 1 次")
            self.assertEqual(always_overflow_attempts, 2, "最多尝试原调用 + 压缩后单次重试")
        finally:
            await store.close()

    def test_no_rpc_endpoint_in_fastapi_or_exported_openapi(self) -> None:
        app = application(mock.Mock(spec=Host))
        route_paths = {getattr(route, "path", "") for route in app.routes}
        self.assertNotIn("/api/v1/rpc", route_paths)

        live_openapi = app.openapi()
        self.assertNotIn("/api/v1/rpc", live_openapi.get("paths", {}))
        schemas = live_openapi.get("components", {}).get("schemas", {})
        self.assertNotIn("RpcCall", schemas)
        self.assertNotIn("RpcParams", schemas)

        exported_path = REPO_ROOT / "backend" / "contracts" / "openapi.json"
        self.assertTrue(exported_path.is_file(), "缺少导出的 openapi.json 契约文件")
        exported = json.loads(exported_path.read_text(encoding="utf-8"))
        self.assertNotIn("/api/v1/rpc", exported.get("paths", {}))
        exported_schemas = exported.get("components", {}).get("schemas", {})
        self.assertNotIn("RpcCall", exported_schemas)
        self.assertNotIn("RpcParams", exported_schemas)

    async def test_bidirectional_effect_hold_write_barrier(self) -> None:
        # 1. session.sqlite 中存在未核销的 inline EffectHold 时，写工具（write_file / shell / plugin_tool）均被阻断，只读工具放行
        store = SessionStore(self.root / "session-barrier.sqlite", "3" * 32, approval_policy="auto")
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            await store.accept(Submit(request_id="req-hold", text="write file"), HostFence(host_epoch=1))
            inv = await _advance_to_model_invocation(store)
            write_call = ToolCall(
                id="call-w1",
                name="write_file",
                arguments=WriteFile(path="a.txt", content="hello").model_dump_json(),
            )
            await store.advance(
                ModelReturned(
                    inv,
                    Completion(message=Message(role="assistant", content="", tool_calls=[write_call]), response_id="r-1"),
                )
            )
            action = await store.advance()
            while isinstance(action, Continue):
                action = await store.advance()
            self.assertIsInstance(action, ToolInvocation)
            assert isinstance(action, ToolInvocation)
            self.assertTrue(action.inline)

            # 模拟写落盘阶段中断：记录未核销 EffectHold
            await store.advance(Failed(action, "execution_interrupted"))
            while isinstance(await store.advance(), Continue):
                pass
            snap = await store.snapshot()
            self.assertEqual(len(snap.effects), 1)
            self.assertFalse(snap.effects[0].reconciled)

            # 后续任何写工具（write_file 与 shell）在 advance 派发前均被 unknown_effect_conflict 阻断
            for req_id, call in (
                ("req-next-write", ToolCall(id="c-w2", name="write_file", arguments=WriteFile(path="b.txt", content="x").model_dump_json())),
                ("req-next-shell", ToolCall(id="c-sh", name="shell", arguments='{"command":"echo hi"}')),
            ):
                await store.accept(Submit(request_id=req_id, text="try write"), HostFence(host_epoch=1))
                next_inv = await _advance_to_model_invocation(store)
                await store.advance(
                    ModelReturned(
                        next_inv,
                        Completion(message=Message(role="assistant", content="", tool_calls=[call]), response_id=req_id),
                    )
                )
                while isinstance(await store.advance(), Continue):
                    pass
                receipt = await store.get(req_id)
                self.assertEqual(receipt.status, "failed")
                self.assertEqual(receipt.error, "unknown_effect_conflict")

            # 只读工具 read_file 仍可正常派发，不受写屏障阻断
            await store.accept(Submit(request_id="req-read", text="read"), HostFence(host_epoch=1))
            read_inv = await _advance_to_model_invocation(store)
            read_call = ToolCall(id="c-r1", name="read_file", arguments='{"path":"a.txt"}')
            await store.advance(
                ModelReturned(
                    read_inv,
                    Completion(message=Message(role="assistant", content="", tool_calls=[read_call]), response_id="r-read"),
                )
            )
            read_action = await store.advance()
            while isinstance(read_action, Continue):
                read_action = await store.advance()
            self.assertIsInstance(read_action, ToolInvocation)
            assert isinstance(read_action, ToolInvocation)
            self.assertEqual(read_action.call.name, "read_file")
        finally:
            await store.close()

        # 2. Supervisor 存在未核销 EffectHold 时，Host _admit_file_preparation 也阻断内联写准备
        lifecycle = mock.Mock()
        lifecycle.admit = mock.Mock()
        lifecycle.fence = HostFence(host_epoch=1)
        sup_lease = ProcessLease(
            instance_id="sup-1",
            role="supervisor",
            profile_path=str(self.root),
            path=str(self.root / "sup.lease"),
            device=1,
            inode=1,
        )
        worker_lease = ProcessLease(
            instance_id="w-1",
            role="worker",
            profile_path=str(self.root),
            path=str(self.root / "w.lease"),
            device=1,
            inode=2,
        )
        service_info = mock.Mock(state="running", process_lease=sup_lease)
        lifecycle.store = mock.AsyncMock()
        lifecycle.store.service.return_value = service_info
        health = SupervisorHealth(
            identity=Identity(profile_id="p1", role="supervisor", instance_id="sup-1", pid=1001, host_epoch=1, state="ready"),
            registry_revision="rev-1",
            epochs=[],
            workers=[
                WorkerInfo(
                    session_id="s-1",
                    worker_id="w-1",
                    pid=1002,
                    host_epoch=1,
                    execution_epoch=0,
                    purpose="business",
                    state="ready",
                    socket="/tmp/w.sock",
                    process_lease=worker_lease,
                )
            ],
            effects=[
                EffectHold(
                    call_id="sup-call-1",
                    session_id="s-1",
                    request_id="req-1",
                    reason="tool_outcome_unknown",
                    resource_clean=True,
                    reconciled=False,
                )
            ],
        )
        lifecycle.supervisor = mock.AsyncMock()
        lifecycle.supervisor.call.return_value = health
        lifecycle.check_supervisor = mock.Mock()
        workspaces = WorkspaceOperations(lifecycle)
        req = PrepareFileWrite(
            host_epoch=1,
            session_id="s-1",
            worker_id="w-1",
            execution_epoch=0,
            supervisor_id="",
            call_id="inline-w-1",
            write=WriteFile(path="a.txt", content="x"),
        )
        with mock.patch("amazme_backend.host.workspaces.exited", return_value=False):
            with self.assertRaises(BackendError) as ctx:
                await workspaces._admit_file_preparation(req)
        self.assertEqual(ctx.exception.code, "unknown_effect_conflict")

    async def test_sse_http_400_overflow_detection_and_compaction_conflict_fallback(self) -> None:
        # 1. sse.py 对 HTTP 400 读取有界前缀识别上下文溢出且不外泄原始响应体
        def handler(request: httpx.Request) -> httpx.Response:
            if request.url.path == "/overflow":
                return httpx.Response(
                    400,
                    content=b'{"error":{"message":"This model maximum context length is 128000 tokens; secret-upstream-detail"}}',
                )
            return httpx.Response(400, content=b'{"error":{"message":"invalid parameter"}}')

        transport = httpx.MockTransport(handler)
        async with httpx.AsyncClient(transport=transport) as client:
            with self.assertRaises(BackendError) as overflow_err:
                async for _ in sse_events(client, "https://example.test/overflow", {}, {}):
                    pass
            self.assertEqual(overflow_err.exception.code, "model_context_overflow")
            self.assertNotIn("secret-upstream-detail", overflow_err.exception.message)

            with self.assertRaises(BackendError) as generic_err:
                async for _ in sse_events(client, "https://example.test/generic", {}, {}):
                    pass
            self.assertEqual(generic_err.exception.code, "model_http_400")

        # 2. _try_auto_compact_on_overflow 遇到 compaction_conflict 返回 None，绝不掩盖原始溢出错误
        store = SessionStore(self.root / "session-compact-conflict.sqlite", "4" * 32)
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            await store.accept(Submit(request_id="req-1", text="turn 1"), HostFence(host_epoch=1))
            inv1 = await _advance_to_model_invocation(store)
            await store.advance(
                ModelReturned(inv1, Completion(message=Message(role="assistant", content="ans 1"), response_id="r1"))
            )
            while isinstance(await store.advance(), Continue):
                pass
            await store.accept(Submit(request_id="req-2", text="turn 2"), HostFence(host_epoch=1))
            inv2 = await _advance_to_model_invocation(store)
            worker = _make_worker(store)

            async def overflow_stream(*_args: object, **_kwargs: object) -> AsyncGenerator[str | Completion, None]:
                if False:
                    yield ""
                raise BackendError("model_context_overflow", status=503)

            with (
                mock.patch("amazme_backend.agent.driver.stream", side_effect=overflow_stream),
                mock.patch.object(store, "begin_compaction", side_effect=BackendError("compaction_conflict")),
            ):
                with self.assertRaises(BackendError) as ctx:
                    await worker.perform(inv2)
            self.assertEqual(ctx.exception.code, "model_context_overflow")
        finally:
            await store.close()

    async def test_create_worker_shares_single_account_store_instance(self) -> None:
        profile_dir = self.root / "worker-profile"
        workspace_dir = self.root / "worker-workspace"
        workspace_dir.mkdir(mode=0o700)
        initialize_profile(profile_dir, workspace_dir, ProviderConfig(provider="faux"))
        profile = Profile(profile_dir)
        AccountStore(profile.path).write(AccountDocument())

        constructed: list[AccountStore] = []
        original_store = AccountStore

        class SpyAccountStore(original_store):
            def __init__(self, path: Path):
                super().__init__(path)
                constructed.append(self)

        with mock.patch("amazme_backend.bootstrap.worker.AccountStore", SpyAccountStore):
            worker = create_worker(profile, "5" * 32, "w-share-1", validation=True)

        self.assertEqual(len(constructed), 1)
        _ = worker.context.secrets()
        _ = worker.context.web_key(ProviderConfig(provider="deepseek"))
        await worker.context.configured_model(ProviderConfig(provider="faux"))
        self.assertEqual(len(constructed), 1, "secrets/web_key/configured_model 必须复用同一个 AccountStore 实例")
        await worker.store.close()
        await worker.supervisor.close()

    async def test_session_access_concurrent_reader_close_and_refcounted_peer(self) -> None:
        profile_dir = self.root / "access-profile"
        workspace_dir = self.root / "access-workspace"
        workspace_dir.mkdir(mode=0o700)
        initialize_profile(profile_dir, workspace_dir, ProviderConfig(provider="faux"))
        profile = Profile(profile_dir)
        session_id = "6" * 32
        db_path = session_database(profile.path, session_id)
        db_path.parent.mkdir(parents=True, exist_ok=True)
        seed = SessionStore(db_path, session_id)
        await seed.initialize()
        await seed.close()

        lifecycle = mock.Mock()
        lifecycle.profile = profile
        lifecycle.attached = True
        lifecycle.fence = HostFence(host_epoch=1)
        access = WorkerSessions(mock.Mock(), lifecycle)

        # 1. 并发冷打开竞争：落败方新建的 SessionStore 必须被立即 close()，不能泄漏
        closed_stores: list[SessionStore] = []
        original_close = SessionStore.close
        gate_a = asyncio.Event()
        gate_b = asyncio.Event()
        init_count = 0
        original_init = SessionStore.initialize

        async def slow_init(this: SessionStore) -> None:
            nonlocal init_count
            init_count += 1
            await original_init(this)
            if init_count == 1:
                gate_a.set()
                await gate_b.wait()
            else:
                gate_b.set()

        async def spy_close(this: SessionStore) -> None:
            closed_stores.append(this)
            await original_close(this)

        try:
            with (
                mock.patch.object(SessionStore, "initialize", slow_init),
                mock.patch.object(SessionStore, "close", spy_close),
            ):
                t1 = asyncio.create_task(access._acquire_reader(session_id))
                await gate_a.wait()
                t2 = asyncio.create_task(access._acquire_reader(session_id))
                e1, e2 = await asyncio.gather(t1, t2)
            self.assertIs(e1, e2)
            self.assertEqual(len(closed_stores), 1, "并发冷打开落败的冗余 SessionStore 必须立即关闭")
            await access._release_reader(e1)
            await access._release_reader(e2)

            # 2. 在途请求期间 invalidate_worker 必须延后关闭底层 peer，待在途调用结束后再关闭
            in_call = asyncio.Event()
            release_call = asyncio.Event()
            peer_closed = False

            class SlowPeer:
                async def call(self, _method: str, _path: str, response: type[Identity], _body: object = None) -> Identity:
                    in_call.set()
                    await release_call.wait()
                    return response(profile_id="p", role="worker", instance_id="w-1", pid=1002, host_epoch=1, state="ready")

                async def close(self) -> None:
                    nonlocal peer_closed
                    peer_closed = True

            cached = CachedWorker(
                worker_id="w-1",
                peer=SlowPeer(),  # type: ignore[arg-type]
                process_lease=None,
                verified_at=time.monotonic(),
            )
            access.worker_peers[session_id] = cached
            read_peer = await access._fast_cached_reader(session_id)
            self.assertIsNotNone(read_peer)
            assert read_peer is not None
            call_task = asyncio.create_task(read_peer.call("GET", "/identity", Identity))
            await in_call.wait()
            await access.invalidate_worker(session_id)
            self.assertFalse(peer_closed, "在途请求未完成前不得关闭底层 peer")
            release_call.set()
            identity = await call_task
            self.assertEqual(identity.instance_id, "w-1")
            self.assertTrue(peer_closed, "在途请求归零后必须自动关闭已淘汰 peer")

            # 3. discard_session_signal 唤醒并清理信号字典
            sig = access.session_signal(session_id)
            self.assertFalse(sig.is_set())
            access.discard_session_signal(session_id)
            self.assertTrue(sig.is_set())
            self.assertNotIn(session_id, access._session_signals)
        finally:
            await access.close_all()

    async def test_live_previews_not_polluted_on_failed_transaction_and_cleared_on_failure(self) -> None:
        store = SessionStore(self.root / "session-live-preview.sqlite", "7" * 32)
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            await store.accept(Submit(request_id="req-lp", text="stream"), HostFence(host_epoch=1))
            inv = await _advance_to_model_invocation(store)

            # 事务失败（陈旧 generation）不应污染 _live_previews
            stale_preview = Preview(
                request_id=inv.request_id,
                run_id=inv.request_id,
                generation=inv.generation + 99,
                preview_seq="99",
                text="stale",
            )
            with self.assertRaises(BackendError):
                await store.advance(Previewed(inv, stale_preview, persist_row=False))
            self.assertNotIn(inv.request_id, store._live_previews)

            # 正常写入后遇到 Failed 应清理 _live_previews
            valid_preview = Preview(
                request_id=inv.request_id,
                run_id=inv.request_id,
                generation=inv.generation,
                preview_seq="1",
                text="good",
            )
            await store.advance(Previewed(inv, valid_preview, persist_row=False))
            self.assertIn(inv.request_id, store._live_previews)
            await store.advance(Failed(inv, "model_stream_interrupted"))
            self.assertNotIn(inv.request_id, store._live_previews)
        finally:
            await store.close()

    async def test_inline_unclean_effect_hold_recovers_in_process_and_after_worker_restart(self) -> None:
        from amazme_backend.contracts.execution import Cleanup
        from amazme_backend.execution.inline import InlineCleanupPendingError

        db_path = self.root / "session-inline-unclean.sqlite"
        session_id = "8" * 32

        # 1. 同进程内联取消超时后，后台线程退出时 Worker.refresh_effect_proofs 自动将 resource_clean 置为 True
        store = SessionStore(db_path, session_id, approval_policy="auto", instance="worker-a")
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            await store.accept(Submit(request_id="req-u1", text="glob"), HostFence(host_epoch=1))
            inv = await _advance_to_model_invocation(store)
            glob_call = ToolCall(id="c-g1", name="glob", arguments='{"path":".","pattern":"*.py"}')
            await store.advance(
                ModelReturned(
                    inv,
                    Completion(message=Message(role="assistant", content="", tool_calls=[glob_call]), response_id="r-u1"),
                )
            )
            action = await store.advance()
            while isinstance(action, Continue):
                action = await store.advance()
            self.assertIsInstance(action, ToolInvocation)
            assert isinstance(action, ToolInvocation)

            done_event = asyncio.Event()
            worker = _make_worker(store)
            worker.context = WorkerContext(
                **{
                    **worker.context.__dict__,
                    "primary_workspace": lambda: self.root,
                }
            )
            with mock.patch(
                "amazme_backend.agent.driver.run_inline_tool",
                side_effect=InlineCleanupPendingError(finished=done_event),
            ):
                obs = await worker.perform(action)
            self.assertIsInstance(obs, Failed)
            assert isinstance(obs, Failed)
            self.assertFalse(obs.resource_clean)

            await store.advance(obs)
            while isinstance(await store.advance(), Continue):
                pass
            snap = await store.snapshot()
            self.assertEqual(len(snap.effects), 1)
            self.assertFalse(snap.effects[0].resource_clean)
            self.assertFalse(snap.effects[0].reconciled)

            # 后台线程尚未退出时保持 resource_clean=False
            await worker.refresh_effect_proofs()
            self.assertFalse((await store.snapshot()).effects[0].resource_clean)

            # 后台线程退出后，refresh_effect_proofs 立即将 inline EffectHold 翻转为 resource_clean=True
            done_event.set()
            await worker.refresh_effect_proofs()
            snap_after = await store.snapshot()
            self.assertTrue(snap_after.effects[0].resource_clean)
            self.assertFalse(snap_after.effects[0].reconciled)

            # 2. 构造另一条未清理内联 EffectHold，模拟 worker 崩溃重启由新 driver_id 接管 recover()
            await store.accept(Submit(request_id="req-u2", text="glob2"), HostFence(host_epoch=1))
            inv2 = await _advance_to_model_invocation(store)
            glob_call2 = ToolCall(id="c-g2", name="glob", arguments='{"path":".","pattern":"*.txt"}')
            await store.advance(
                ModelReturned(
                    inv2,
                    Completion(message=Message(role="assistant", content="", tool_calls=[glob_call2]), response_id="r-u2"),
                )
            )
            action2 = await store.advance()
            while isinstance(action2, Continue):
                action2 = await store.advance()
            self.assertIsInstance(action2, ToolInvocation)
            assert isinstance(action2, ToolInvocation)
            await store.advance(Failed(action2, "execution_interrupted", effect_possible=True, resource_clean=False))
            while isinstance(await store.advance(), Continue):
                pass
            unclean_before = [e for e in (await store.snapshot()).effects if e.call_id == action2.step_id]
            self.assertEqual(len(unclean_before), 1)
            self.assertFalse(unclean_before[0].resource_clean)
        finally:
            await store.close()

        restarted = SessionStore(db_path, session_id, approval_policy="auto", instance="worker-b")
        try:
            await restarted.initialize()
            await restarted.recover(
                initial_cleanup=Cleanup(
                    session_id=session_id,
                    execution_epoch=1,
                    state="clean",
                    proof_id="proof-restart-1",
                    resources=[],
                )
            )
            recovered = [e for e in (await restarted.snapshot()).effects if e.request_id == "req-u2"]
            self.assertEqual(len(recovered), 1)
            self.assertTrue(recovered[0].resource_clean, "新 worker 接管恢复后，旧进程内联 EffectHold 必须转为 resource_clean=True")
            self.assertFalse(recovered[0].reconciled, "reconciled 仍需等待用户显式核销")
        finally:
            await restarted.close()

    async def test_worker_resolve_refreshes_inline_proof_and_waits_past_park_race(self) -> None:
        from amazme_backend.contracts.execution import EffectResolution
        from amazme_backend.contracts.ipc.worker import ResolutionEnvelope
        from amazme_backend.execution.inline import InlineCleanupPendingError

        db_path = self.root / "session-inline-resolve.sqlite"
        session_id = "9" * 32
        store = SessionStore(db_path, session_id, approval_policy="auto", instance="w-1")
        try:
            await store.initialize()
            await store.fence(HostFence(host_epoch=1))
            await store.accept(Submit(request_id="req-res-1", text="glob"), HostFence(host_epoch=1))
            inv = await _advance_to_model_invocation(store)
            glob_call = ToolCall(id="c-res-1", name="glob", arguments='{"path":".","pattern":"*.py"}')
            await store.advance(
                ModelReturned(
                    inv,
                    Completion(message=Message(role="assistant", content="", tool_calls=[glob_call]), response_id="r-res-1"),
                )
            )
            action = await store.advance()
            while isinstance(action, Continue):
                action = await store.advance()
            self.assertIsInstance(action, ToolInvocation)
            assert isinstance(action, ToolInvocation)

            worker = _make_worker(store)
            worker.state = "ready"
            worker.context = WorkerContext(
                **{
                    **worker.context.__dict__,
                    "primary_workspace": lambda: self.root,
                }
            )
            done_event = asyncio.Event()
            with mock.patch(
                "amazme_backend.agent.driver.run_inline_tool",
                side_effect=InlineCleanupPendingError(finished=done_event),
            ):
                obs = await worker.perform(action)
            await store.advance(obs)
            while isinstance(await store.advance(), Continue):
                pass

            # 1. 后台线程未退出前，resolve() 必须 fail-closed 拒绝核销
            pending_env = ResolutionEnvelope(
                host_epoch=1,
                value=EffectResolution(
                    resolution_id="res-pending-1",
                    call_id=action.step_id,
                    outcome="not_applied",
                    evidence="premature",
                ),
            )
            with self.assertRaises(BackendError) as pending_err:
                await worker.resolve(pending_env)
            self.assertEqual(pending_err.exception.code, "execution_cleanup_pending")

            # 2. 暂停 loop() 在 Park 内务检查期间，模拟 done_event.set() 后立即并发调用 resolve()：
            #    resolve() 必须立即刷新 inline proof 且不能被陈旧 Park 提前唤醒，返回时 reconciled 必为 True
            in_park_activity = asyncio.Event()
            resume_park_activity = asyncio.Event()
            orig_activity = store.activity
            park_hits = 0

            async def hooked_activity():
                nonlocal park_hits
                park_hits += 1
                if park_hits == 1:
                    in_park_activity.set()
                    await resume_park_activity.wait()
                return await orig_activity()

            with mock.patch.object(store, "activity", side_effect=hooked_activity):
                worker.loop_task = asyncio.create_task(worker.loop())
                try:
                    await in_park_activity.wait()
                    done_event.set()
                    started = time.monotonic()
                    resolve_env = ResolutionEnvelope(
                        host_epoch=1,
                        value=EffectResolution(
                            resolution_id="res-ok-1",
                            call_id=action.step_id,
                            outcome="not_applied",
                            evidence="verified clean",
                        ),
                    )
                    resolve_task = asyncio.create_task(worker.resolve(resolve_env))
                    await asyncio.sleep(0.02)
                    resume_park_activity.set()
                    receipt = await asyncio.wait_for(resolve_task, timeout=2.0)
                    elapsed_s = time.monotonic() - started
                finally:
                    worker.stop.set()
                    worker.wake.set()
                    await worker.loop_task

            self.assertEqual(receipt.request_id, "req-res-1")
            self.assertLess(elapsed_s, 0.5, f"resolve() 不应落入 1 秒 Park 轮询等待: {elapsed_s:.3f}s")
            snap = await store.snapshot()
            self.assertEqual(len(snap.effects), 1)
            self.assertTrue(snap.effects[0].resource_clean)
            self.assertTrue(snap.effects[0].reconciled, "resolve() 返回时必须已完成 ReconcileEffect 提交")
        finally:
            await store.close()


if __name__ == "__main__":
    unittest.main()
