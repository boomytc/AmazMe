"""Drive the existing durable session actions through injected capabilities."""
import asyncio
import contextlib
import hashlib
import json
import logging
import time
from collections.abc import Awaitable, Callable, Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Protocol

import httpx
from pydantic import JsonValue

from amazme_backend.agent.model import stream, summarize
from amazme_backend.agent.prompting import clock_context, job_completion_text
from amazme_backend.ai.types import Auth
from amazme_backend.contracts.execution import (
    ApplyPatch,
    Command,
    EditFile,
    EffectHold,
    FileGlob,
    FileGrep,
    FileObservation,
    GitDiff,
    JobOutputWait,
    JobQuery,
    Lease,
    OutputRead,
    PreparedPatch,
    ReadFile,
    Shell,
    ToolResult,
    WriteFile,
)
from amazme_backend.contracts.identity import HostFence, HostReady, Identity
from amazme_backend.contracts.ipc.host import (
    PreparedFileWrite,
    PrepareFileWrite,
    PreparePatch,
)
from amazme_backend.contracts.ipc.supervisor import (
    CancelCode,
    CancelPlugin,
    CodeStatus,
    JobOutputQuery,
    JobReference,
    JobSession,
    McpCallEnvelope,
    McpCallRef,
    McpDecisionEnvelope,
    McpSession,
    OpenCode,
    PluginCallEnvelope,
    ResolveEffect,
    RunTool,
    StopWorker,
    ToolLookup,
    WorkerRequest,
)
from amazme_backend.contracts.ipc.worker import (
    ApprovalEnvelope,
    Cancel,
    JobNoticeEnvelope,
    QuestionEnvelope,
    ResolutionEnvelope,
    Submission,
)
from amazme_backend.contracts.mcp import (
    McpCall,
    McpCallRequest,
    McpDecision,
    McpOffer,
    McpToolCall,
    McpView,
)
from amazme_backend.contracts.models import ImagePart, Message, ToolCall, checked_images
from amazme_backend.contracts.plugins import PluginCallView, PluginOffer, PluginToolCall
from amazme_backend.contracts.profiles import ProviderConfig
from amazme_backend.contracts.sessions import Preview, Receipt, WorkerState
from amazme_backend.contracts.web import WebCallRequest, WebCallView, WebFetch, WebSearch
from amazme_backend.execution.client import SupervisorClient
from amazme_backend.execution.inline import (
    InlineCleanupPendingError,
    InlineToolContext,
    can_run_inline,
    run_inline_tool,
)
from amazme_backend.sessions.service import TERMINAL, SessionOps, SessionStore
from amazme_backend.sessions.types import (
    Action,
    CloseEpoch,
    CodemodeInput,
    CodeRetrieval,
    CodeReturned,
    Completion,
    Continue,
    EffectResolved,
    EpochClosed,
    EpochOpened,
    Failed,
    McpRetrieval,
    McpReturned,
    ModelInvocation,
    ModelReturned,
    Observation,
    OpenEpoch,
    Park,
    PluginRetrieval,
    PluginReturned,
    Previewed,
    QueryTool,
    ReconcileEffect,
    ToolInvocation,
    ToolObserved,
    ToolReturned,
    WebRetrieval,
    WebReturned,
)
from amazme_backend.shared.errors import BackendError, ErrorBody
from amazme_backend.workspaces.paths import client_path, tool_path


class WebExecutor(Protocol):
    async def __call__(self, store: SessionOps, value: WebCallRequest, *, key: str, question: str,
                       client: httpx.AsyncClient | None, secrets: tuple[str, ...]) -> WebCallView: ...


@dataclass(frozen=True)
class WorkerContext:
    profile_id: str
    token: str
    identity: Callable[[WorkerState, int], Identity]
    current_provider: Callable[[], ProviderConfig]
    configured_model: Callable[[ProviderConfig], Awaitable[tuple[ProviderConfig, Auth]]]
    secrets: Callable[[], Sequence[str]]
    contains_secret: Callable[[str], bool]
    prepare_messages: Callable[[list[Message]], list[Message]]
    workspace: Callable[[], str]
    host_ready: Callable[[], HostReady]
    web_key: Callable[[ProviderConfig], str]
    execute_web: WebExecutor
    mcp_catalog: Callable[[list[McpView]], list[McpOffer]]
    catalog_payload: Callable[[list[McpOffer]], str]
    primary_workspace: Callable[[], Path] | None = None
    workspace_grants: Callable[[], Mapping[str, str]] | None = None
    profile_path: Path | None = None


PREVIEW_EMIT_INTERVAL_S = 0.2
PREVIEW_EMIT_MIN_CHARS = 512
PREVIEW_PERSIST_INTERVAL_S = 1.0
_OVERFLOW_CODES = frozenset({
    "model_http_413",
    "context_length_exceeded",
    "context_limit",
    "model_context_overflow",
})
_OVERFLOW_PHRASES = (
    "context_length_exceeded",
    "maximum context length",
    "prompt is too long",
    "input is too long",
    "too many tokens",
    "context window",
    "token limit",
    "request too large",
    "exceeds the maximum",
)


def _is_context_overflow_error(exc: Exception) -> bool:
    """识别各模型供应商返回的上下文窗口溢出错误，用于单次自动压缩重试。"""
    if isinstance(exc, BackendError):
        if exc.code in _OVERFLOW_CODES:
            return True
        if exc.code == "model_http_400":
            lowered = (exc.message or "").lower()
            return any(phrase in lowered for phrase in _OVERFLOW_PHRASES)
        return False
    status_code = getattr(exc, "status_code", None)
    if status_code not in {400, 413}:
        return False
    err_code = str(getattr(exc, "code", "") or "").lower()
    if err_code in _OVERFLOW_CODES:
        return True
    lowered = str(exc).lower()
    return any(phrase in lowered for phrase in _OVERFLOW_PHRASES)


def command_for(call: ToolCall) -> Command:
    if call.name == "shell":
        return Shell.model_validate_json(call.arguments)
    if call.name == "read_file":
        ReadFile.model_validate_json(call.arguments)
    elif call.name == "glob":
        FileGlob.model_validate_json(call.arguments)
    elif call.name == "grep":
        FileGrep.model_validate_json(call.arguments)
    elif call.name == "git_diff":
        GitDiff.model_validate_json(call.arguments)
    elif call.name == "write_file":
        WriteFile.model_validate_json(call.arguments)
    elif call.name == "edit_file":
        EditFile.model_validate_json(call.arguments)
    elif call.name == "apply_patch":
        ApplyPatch.model_validate_json(call.arguments)
    elif call.name == "tool_output":
        OutputRead.model_validate_json(call.arguments)
    else:
        raise BackendError("not_an_execution_tool")
    return Command(command=call.name)


class Worker:
    def __init__(self, session: str, instance: str, *, store: SessionStore, supervisor: SupervisorClient, context: WorkerContext, validation: bool = False):
        self.context, self.session, self.instance = context, session, instance
        self.validation = validation
        self.store = store
        self.supervisor = supervisor
        self.owner = WorkerRequest(session_id=session, worker_id=instance)
        self.state: WorkerState = "recovering"
        self.current: Action = Park("startup")
        self.run_task: asyncio.Task[Observation] | None = None
        self.loop_task: asyncio.Task[None] | None = None
        self.heartbeat_task: asyncio.Task[None] | None = None
        self.stop = asyncio.Event()
        self.wake = asyncio.Event()
        self.quiescent = asyncio.Event()
        self.last_demand = time.monotonic()
        self.initialized = False
        self.storage_ready = False
        self.stop_requested = False
        self.dispatch_lock = asyncio.Lock()
        self.web_client: httpx.AsyncClient | None = None
        self._overflow_compacted: set[str] = set()
        self._pending_inline_cleanups: dict[str, tuple[str, asyncio.Event]] = {}


    async def identity(self) -> Identity:
        return self.context.identity(self.state, await self.store.host_epoch())

    async def initialize(self) -> None:
        await self.store.initialize()
        self.storage_ready = True
        # The registry must remember this database before any fallible execution probe.
        self.owner.storage_ready = True
        heartbeat = await self.supervisor.heartbeat(self.owner)
        self._validate_supervisor(heartbeat)
        await self.store.fence(HostFence(host_epoch=heartbeat.host_epoch))
        # Even a metadata validation owner must obtain a real cleanup proof before
        # retiring old decisions or clearing a stored cleanup failure.
        initial = await self.supervisor.open_epoch(self.owner)
        self._validate_lease(initial)
        cleanup = await self.supervisor.cleanup(initial)
        if (cleanup.state != "clean" or not cleanup.proof_id or cleanup.session_id != self.session
                or cleanup.execution_epoch != initial.execution_epoch):
            raise BackendError("execution_cleanup_pending", status=503)
        if self.validation:
            await self.store.recover(validation=True, initial_cleanup=cleanup)
            snapshot = await self.store.snapshot()
            if snapshot.state == "blocked":
                raise BackendError("worker_blocked", status=503)
            self.quiescent.set()
        else:
            await self.store.recover(initial_cleanup=cleanup)
        self.state = (await self.store.activity()).state
        self.initialized = True
        if not self.validation:
            self.loop_task = asyncio.create_task(self.loop())
        self.heartbeat_task = asyncio.create_task(self.heartbeat())

    def _validate_supervisor(self, value: Identity) -> None:
        if ((value.profile_id != self.context.profile_id) or (value.role != "supervisor")):
            raise BackendError("supervisor_identity_mismatch")

    def _business(self) -> None:
        if self.validation:
            raise BackendError("validation_worker")
        if not self.initialized or self.stop.is_set() or self.state == "blocked":
            raise BackendError("worker_unavailable", status=503)

    def _validate_lease(self, lease: Lease) -> None:
        if ((lease.session_id != self.session) or (lease.worker_id != self.instance) or (not lease.supervisor_id) or (lease.execution_epoch <= 0)):
            raise BackendError("execution_lease_mismatch")

    async def heartbeat(self) -> None:
        misses = 0
        while not self.stop.is_set():
            try:
                current = await asyncio.wait_for(self.supervisor.heartbeat(self.owner), 2)
                self._validate_supervisor(current)
                await self.store.fence(HostFence(host_epoch=current.host_epoch))
                misses = 0
            except Exception as exc:
                misses += 1
                if misses >= 3:
                    self.state = "blocked"
                    self._interrupt()
                    self.stop.set()
                    self.wake.set()
                    self.quiescent.set()
                    try:
                        await self.store.block(exc.code if isinstance(exc, BackendError) else type(exc).__name__)
                    except Exception:
                        logging.exception("Worker heartbeat failure could not be persisted")
                    return
            await asyncio.sleep(1)

    async def fence(self, value: HostFence) -> Identity:
        await self.store.fence(value)
        return await self.identity()

    def _use_current_provider(self) -> None:
        self.store.config = self.context.current_provider()

    async def submit(self, value: Submission) -> Receipt:
        self._business()
        self._use_current_provider()
        self.last_demand = time.monotonic()
        receipt = await self.store.accept(value.value, value, accepted_config=value.provider)
        self.quiescent.clear()
        self.wake.set()
        return receipt

    async def receive_job_notice(self, value: JobNoticeEnvelope) -> Receipt:
        self._business()
        receipt = await self.store.accept_job_notice(value.value, job_completion_text(value.value), value)
        self.last_demand = time.monotonic()
        self.quiescent.clear()
        self.wake.set()
        return receipt

    def _interrupt(self) -> None:
        # Open/close/reconciliation boundaries are never cancelled with business work.
        if self.run_task and isinstance(self.current, (ModelInvocation, ToolInvocation, WebRetrieval, McpRetrieval, PluginRetrieval)):
            self.run_task.cancel()

    async def cancel(self, value: Cancel) -> Receipt:
        self._business()
        self.last_demand = time.monotonic()
        async with self.dispatch_lock:
            receipt = await self.store.cancel(value.request_id, value)
            if isinstance(self.current, (ModelInvocation, ToolInvocation, WebRetrieval, McpRetrieval, PluginRetrieval)):
                current = await self.store.get(self.current.request_id)
                if current.cancel_requested:
                    self._interrupt()
        self.quiescent.clear()
        self.wake.set()
        return receipt

    async def approve(self, value: ApprovalEnvelope) -> Receipt:
        self._business()
        self.last_demand = time.monotonic()
        receipt = await self.store.approve(value.value, value)
        self.quiescent.clear()
        self.wake.set()
        return receipt

    async def answer_question(self, value: QuestionEnvelope) -> Receipt:
        self._business()
        self.last_demand = time.monotonic()
        receipt = await self.store.answer_question(value.value, value)
        self.quiescent.clear()
        self.wake.set()
        return receipt

    async def resolve(self, value: ResolutionEnvelope) -> Receipt:
        self._business()
        self.last_demand = time.monotonic()
        await self.refresh_effect_proofs()
        resolved = await self.store.resolve(value.value, value)
        self.quiescent.clear()
        self.wake.set()
        await self.quiescent.wait()
        if self.state == "blocked":
            raise BackendError("effect_resolution_blocked", status=503)
        return await self.store.get(resolved.request_id)


    async def settle_validation_cancellations(self) -> None:
        """Settle persisted decisions using historical queries and cleanup only."""
        await self.store.recover()
        for _ in range(4096):
            action = await self.store.advance()
            if isinstance(action, Continue):
                continue
            if isinstance(action, Park):
                return
            if isinstance(action, CloseEpoch):
                proof = await self.supervisor.cleanup(action.lease)
                await self.store.advance(EpochClosed(action.request_id, action.lease, proof))
            elif isinstance(action, QueryTool):
                result = await self.supervisor.lookup_tool(ToolLookup(**self.owner.model_dump(), call_id=action.step_id))
                await self.store.advance(ToolObserved(action, result))
            else:
                raise BackendError("validation_recovery_pending", status=503)
        raise BackendError("validation_recovery_limit", status=503)


    async def request_stop(self, value: StopWorker) -> Identity:
        if value.worker_id != self.instance or value.session_id != self.session:
            raise BackendError("worker_identity_mismatch")
        # Local durable fence is authoritative. No Supervisor callback: it may be recovering.
        async with self.dispatch_lock:
            await self.store.stopping(value, value.execution_epoch,
                                      cancel_work=not self.validation and value.reason == "shutdown",
                                      require_idle=value.require_idle)
            self.stop_requested = True
            self.state = "stopping"
            self._interrupt()
            self.quiescent.clear()
            self.wake.set()
        # Reply first so Supervisor can close execution scopes while the driver drains.
        self.stop.set()
        return await self.identity()

    async def model_input(self, messages: list[Message]) -> list[Message]:
        prepared = self.context.prepare_messages(messages)
        if self.storage_ready:
            summary = await self.store.active_summary()
            if self.context.contains_secret(summary):
                prepared = [item for item in prepared if item.content != summary]
        return prepared

    async def _retrieve_web(self, action: WebRetrieval) -> WebReturned:
        self._use_current_provider()
        live = self.store.config
        key = self.context.web_key(live)
        if action.call.name == "web_search":
            args = WebSearch.model_validate_json(action.call.arguments)
            value = WebCallRequest(call_id=action.step_id, kind="search", query=args.query, count=args.count)
        elif action.call.name == "web_fetch":
            fetched = WebFetch.model_validate_json(action.call.arguments)
            value = WebCallRequest(call_id=action.step_id, kind="fetch", url=fetched.url)
        else:
            raise BackendError("not_an_execution_tool")
        messages = await self.store.messages(action.request_id)
        question = next((item.content for item in reversed(messages)
                         if item.role == "user" and item.content.strip()), "")
        try:
            view = await self.context.execute_web(
                self.store, value, key=key, question=question, client=self.web_client,
                secrets=tuple(self.context.secrets()))
        except BackendError as exc:
            if exc.code in {"web_disabled", "web_credential_missing"}:
                return WebReturned(action, "refused", exc.code)
            raise
        if view.call_id != action.step_id:
            raise BackendError("tool_result_identity_mismatch")
        return WebReturned(action, view.phase, view.error, view.result)

    async def _mcp_fence(self) -> HostFence:
        return HostFence(host_epoch=await self.store.host_epoch())

    async def _mcp_offers(self, request_id: str = ""):
        fence = await self._mcp_fence()
        state = await self.supervisor.mcp_state(McpSession(
            host_epoch=fence.host_epoch, session_id=self.session))
        loaded = set(await self.store.active_mcp_tools(request_id)) if request_id else set[str]()
        return [offer.model_copy(update={"active": offer.exposure == "direct" or offer.activation_key() in loaded})
                for offer in self.context.mcp_catalog(state.servers)]

    @staticmethod
    def _mcp_decision_id(step_id: str) -> str:
        return hashlib.sha256(f"mcp-decision:{step_id}".encode()).hexdigest()[:32]

    def _mcp_observation(self, action: McpRetrieval, call: McpCall) -> McpReturned:
        if call.phase == "done":
            data = dict(call.result_data or {})
            content = data.get("content")
            images: list[ImagePart] = []
            parts: list[JsonValue] = []
            for part in content if isinstance(content, list) else []:
                resource = part.get("resource") if isinstance(part, dict) else None
                image = {"media_type": part.get("mimeType"), "data_base64": part.get("data")} if isinstance(part, dict) and part.get("type") == "image" else (
                    {"media_type": resource.get("mimeType"), "data_base64": resource.get("blob")} if isinstance(resource, dict) and str(resource.get("mimeType", "")).startswith("image/") else None)
                if image is None:
                    parts.append(part)
                else:
                    try:
                        images.append(ImagePart.model_validate(image))
                    except ValueError:
                        parts.append({"type": "text", "text": "MCP completed; invalid image omitted. Do not repeat the call."})
            try:
                checked_images(images)
            except BackendError:
                images = []
                parts.append({"type": "text", "text": "MCP completed; invalid media omitted. Do not repeat the call."})
            if isinstance(content, list):
                data["content"] = parts
            summary = "\n".join(str(part["text"]) for part in parts if isinstance(part, dict) and isinstance(part.get("text"), str)) if isinstance(content, list) else call.result
            payload = json.dumps({"text": summary or "MCP result", "is_error": call.is_error, "data": data},
                                 ensure_ascii=False)
            return McpReturned(action, "done", result=payload[:64000], images=images)
        if call.phase == "denied":
            return McpReturned(action, "denied", "mcp_call_denied")
        if call.phase == "conflict":
            return McpReturned(action, "conflict", "mcp_tool_identity")
        if call.phase == "unknown":
            return McpReturned(action, "unknown", "mcp_outcome_unknown")
        if call.phase == "waiting_approval":
            return McpReturned(action, "cancelled")
        return McpReturned(action, "unknown", "mcp_outcome_unknown")

    async def _retrieve_mcp(self, action: McpRetrieval) -> McpReturned:
        args = McpToolCall.model_validate_json(action.call.arguments)
        fence = await self._mcp_fence()
        ref = McpCallRef(host_epoch=fence.host_epoch, session_id=self.session, server_id=args.server_id, call_id=args.call_id)
        if action.stop:
            try:
                current = await self.supervisor.lookup_mcp_call(ref)
            except BackendError as exc:
                if exc.code == "mcp_call_not_found":
                    return McpReturned(action, "cancelled")
                raise
            if current.phase not in {"done", "denied", "unknown", "conflict"}:
                current = await self.supervisor.cancel_mcp_call(ref)
            return self._mcp_observation(action, current)
        request = McpCallRequest(call_id=args.call_id, name=args.tool, arguments=args.arguments,
                                 schema_digest=args.schema_digest, origin="model")
        current = await self.supervisor.request_mcp_call(McpCallEnvelope(
            host_epoch=fence.host_epoch, session_id=self.session, server_id=args.server_id, call=request))
        if current.phase == "waiting_approval":
            decision = McpDecision(decision_id=self._mcp_decision_id(action.step_id), approve=True, digest=current.digest)
            try:
                current = await self.supervisor.decide_mcp_call(McpDecisionEnvelope(
                    host_epoch=fence.host_epoch, session_id=self.session, server_id=args.server_id, call_id=args.call_id, decision=decision))
            except BackendError as exc:
                if exc.code != "mcp_decision_conflict":
                    raise
                current = await self.supervisor.lookup_mcp_call(ref)
                if current.phase == "waiting_approval":
                    return McpReturned(action, "unknown", "mcp_outcome_unknown")
        while current.phase == "running":
            await asyncio.sleep(0.05)
            current = await self.supervisor.lookup_mcp_call(ref)
        return self._mcp_observation(action, current)

    async def _file_preparation_ready(self) -> tuple[HostReady, int]:
        ready = self.context.host_ready()
        epoch = await self.store.host_epoch()
        if ((ready.profile_id != self.context.profile_id) or (ready.role != "host") or (ready.host_epoch != epoch)):
            raise BackendError("stale_host_epoch")
        return ready, epoch

    async def _file_observations(self, request: str) -> dict[str, FileObservation]:
        observations: dict[str, FileObservation] = {}
        for message in reversed(await self.store.messages(request)):
            if message.role != "tool":
                continue
            try:
                result = ToolResult.model_validate_json(message.content)
            except ValueError:
                continue
            values = [*result.file_observations]
            if result.file_observation is not None:
                values.append(result.file_observation)
            for observation in values:
                observations.setdefault(observation.path, observation)
                if len(observations) >= 256:
                    return observations
        return observations

    async def prepare_file_write(self, action: ToolInvocation) -> PreparedFileWrite:
        ready, epoch = await self._file_preparation_ready()
        write = (EditFile.model_validate_json(action.call.arguments) if action.call.name == "edit_file"
                 else WriteFile.model_validate_json(action.call.arguments))
        name, inner = tool_path(self.context.workspace(), write.path)
        path = client_path(name, inner)
        observation = (await self._file_observations(action.request_id)).get(path)
        lease = action.lease or Lease(
            session_id=self.session, worker_id=self.instance, execution_epoch=0, supervisor_id=""
        )
        request = PrepareFileWrite(**lease.model_dump(), host_epoch=epoch,
                                   call_id=action.step_id, write=write, observation=observation)
        async with httpx.AsyncClient(timeout=10, trust_env=False) as client:
            response = await client.post(ready.url + "/control/file-writes/prepare", json=request.model_dump(),
                                         headers={"Authorization": "Bearer " + self.context.token})
        if response.is_error:
            error = ErrorBody.model_validate_json(response.content)
            raise BackendError(error.code, status=response.status_code)
        prepared = PreparedFileWrite.model_validate_json(response.content)
        if not prepared.root or prepared.call_id != action.step_id or prepared.path != client_path(name, inner):
            raise BackendError("file_preparation_mismatch")
        return prepared

    async def prepare_file_patch(self, action: ToolInvocation) -> PreparedPatch:
        ready, epoch = await self._file_preparation_ready()
        patch = ApplyPatch.model_validate_json(action.call.arguments)
        observations = await self._file_observations(action.request_id)
        lease = action.lease or Lease(
            session_id=self.session, worker_id=self.instance, execution_epoch=0, supervisor_id=""
        )
        request = PreparePatch(**lease.model_dump(), host_epoch=epoch, call_id=action.step_id,
                               input=patch.input, observations=list(observations.values()))
        async with httpx.AsyncClient(timeout=30, trust_env=False) as client:
            response = await client.post(ready.url + "/control/file-patches/prepare", json=request.model_dump(),
                                         headers={"Authorization": "Bearer " + self.context.token})
        if response.is_error:
            error = ErrorBody.model_validate_json(response.content)
            raise BackendError(error.code, error.message, status=response.status_code)
        prepared = PreparedPatch.model_validate_json(response.content)
        if prepared.call_id != action.step_id:
            raise BackendError("file_preparation_mismatch")
        return prepared

    async def refresh_effect_proofs(self) -> None:
        if self.validation or not self.storage_ready:
            return
        if self._pending_inline_cleanups:
            completed_inline: list[EffectHold] = []
            completed_ids: list[str] = []
            for call_id, (request_id, done_event) in list(self._pending_inline_cleanups.items()):
                if done_event.is_set():
                    completed_inline.append(
                        EffectHold(
                            call_id=call_id,
                            session_id=self.session,
                            request_id=request_id,
                            reason="inline_tool_outcome_unknown",
                            resource_clean=True,
                        )
                    )
                    completed_ids.append(call_id)
            if completed_inline:
                await self.store.refresh_effect_proofs(completed_inline)
                for call_id in completed_ids:
                    self._pending_inline_cleanups.pop(call_id, None)
        if not await self.store.has_unclean_effects():
            return
        try:
            health = await asyncio.wait_for(self.supervisor.health(), 2)
        except (OSError, BackendError, TimeoutError, ValueError):
            return
        if ((health.identity.profile_id != self.context.profile_id) or (health.identity.host_epoch != await self.store.host_epoch()) or (not any(worker.worker_id == self.instance and worker.session_id == self.session for worker in health.workers))):
            return
        await self.store.refresh_effect_proofs([hold for hold in health.effects if hold.session_id == self.session])

    async def _plugin_offers(self) -> list[PluginOffer]:
        workspace = self.context.workspace()
        loaded = await self.supervisor.list_plugins(self.session)
        if any(view.session_id != self.session for view in loaded.plugins):
            raise BackendError("plugin_session_mismatch")
        return [offer for view in loaded.plugins for offer in PluginOffer.from_view(view, workspace)]

    async def _retrieve_plugin(self, action: PluginRetrieval) -> PluginReturned:
        args = PluginToolCall.model_validate_json(action.call.arguments)
        fence = await self._mcp_fence()
        try:
            if action.stop:
                view = await self.supervisor.cancel_plugin(CancelPlugin(
                    **fence.model_dump(), session_id=self.session, plugin_id=args.plugin_id, call_id=args.call_id))
            else:
                view = await self.supervisor.call_plugin(PluginCallEnvelope(
                    **fence.model_dump(), origin="model", session_id=self.session, worker_id=self.instance,
                    plugin_id=args.plugin_id, call_id=args.call_id, name=args.name, arguments=args.arguments,
                    workspace=args.workspace, step_id=action.step_id, request_id=action.request_id,
                    expected_fingerprint=args.fingerprint, expected_load_id=args.load_id, expected_schema_digest=args.schema_digest))
        except BackendError as error:
            if error.code not in {"plugin_catalog_conflict", "plugin_session_mismatch", "plugin_disconnected", "plugin_busy",
                                  "plugin_tool_not_found", "workspace_mismatch", "plugin_model_identity", "unknown_effect_conflict"}:
                raise
            return PluginReturned(action, PluginCallView(call_id=args.call_id, phase="conflict", error=error.code))
        images: list[ImagePart] = []
        text = view.error or view.phase
        if view.result is not None:
            parts = [part for part in view.result.content if part.get("type") != "image"]
            for part in view.result.content:
                if part.get("type") == "image":
                    try:
                        images.append(ImagePart.model_validate({"media_type":part.get("mimeType"), "data_base64":part.get("data")}))
                    except ValueError:
                        parts.append({"type":"text", "text":"Plugin execution completed; an invalid image was omitted. Do not repeat the call."})
            try:
                checked_images(images)
            except BackendError:
                images = []
                parts.append({"type":"text", "text":"Plugin execution completed; invalid media was omitted. Do not repeat the call."})
            text = json.dumps({"content":parts, "details":view.result.details, "is_error":view.result.is_error}, ensure_ascii=False)[:64000]
        return PluginReturned(action, view, text, images)

    async def _job_tool(self, action: ToolInvocation) -> ToolReturned:
        fence = await self._mcp_fence()
        context = JobSession(**fence.model_dump(), session_id=self.session)
        try:
            if action.call.name == "job_list":
                result = await self.supervisor.list_jobs(context)
                return ToolReturned(action, ToolResult(call_id=action.step_id, exit_code=0,
                                                       stdout=result.model_dump_json(), stderr=""))
            if action.call.name == "job_kill":
                query = JobQuery.model_validate_json(action.call.arguments)
                killed = await self.supervisor.kill_job(JobReference(**context.model_dump(), **query.model_dump()))
                return ToolReturned(action, ToolResult(call_id=action.step_id, exit_code=0,
                                                       stdout=killed.model_dump_json(), stderr=""))
            arguments = JobOutputWait.model_validate_json(action.call.arguments)
            query_output = JobOutputQuery(**context.model_dump(), **arguments.model_dump(exclude={"wait_seconds"}))
            deadline = time.monotonic() + arguments.wait_seconds
            while True:
                # Clear before checking durable input: a simultaneous submission either appears in
                # the query or wakes the wait. Completion events do not count as user input.
                self.wake.clear()
                interrupted = await self.store.waiting_user_input(action.request_id)
                stopping = (await self.store.activity()).state in {"stopping", "blocked"}
                output = await self.supervisor.job_output(query_output)
                if interrupted:
                    output.wait_reason = "user_input"
                elif output.job.outcome != "pending":
                    output.wait_reason = "completed"
                elif stopping or time.monotonic() >= deadline:
                    output.wait_reason = "deadline"
                else:
                    with contextlib.suppress(TimeoutError):
                        await asyncio.wait_for(self.wake.wait(), min(0.2, max(0.001, deadline - time.monotonic())))
                    continue
                return ToolReturned(action, ToolResult(call_id=action.step_id, exit_code=1 if output.error else 0,
                                                       stdout=output.model_dump_json(), stderr=output.error))
        except BackendError as error:
            return ToolReturned(action, ToolResult(call_id=action.step_id, exit_code=1, stdout="", stderr=error.code))

    async def _try_auto_compact_on_overflow(
        self,
        action: ModelInvocation,
        config: ProviderConfig,
        auth: Auth,
    ) -> list[Message] | None:
        """模型上下文溢出时执行单次自动压缩并重建当前请求消息列表，防止死循环。"""
        if not self.storage_ready or self.stop.is_set() or action.request_id in self._overflow_compacted:
            return None
        self._overflow_compacted.add(action.request_id)
        target = await self.store.auto_compaction_target(action.request_id)
        if target is None:
            return None
        through_request_id, payloads, basis = target
        source_messages = [Message.model_validate_json(item) for item in payloads]
        instructions = "上下文超出模型窗口限制，请自动压缩历史对话，保留关键目标、约束、已修改文件与待办事项。"
        if self.context.contains_secret("\n".join(msg.content for msg in source_messages) + "\n" + instructions):
            return None
        compaction_id = "auto-" + action.step_id[:24]
        try:
            existing = await self.store.begin_compaction(compaction_id, through_request_id, instructions)
        except BackendError:
            return None
        if existing is None:
            try:
                summary = await summarize(
                    config,
                    source_messages,
                    instructions,
                    auth=auth,
                    call_id=compaction_id,
                )
            except Exception:
                with contextlib.suppress(BackendError):
                    await self.store.release_compaction(compaction_id)
                return None
            if self.context.contains_secret(summary.text):
                with contextlib.suppress(BackendError):
                    await self.store.release_compaction(compaction_id)
                return None
            try:
                existing = await self.store.commit_compaction(
                    compaction_id,
                    through_request_id,
                    summary.text,
                    basis,
                    instructions,
                    summary.usage,
                )
            except BackendError:
                with contextlib.suppress(BackendError):
                    await self.store.release_compaction(compaction_id)
                return None
        try:
            return await self.store.apply_auto_compaction(action.request_id, existing.summary)
        except BackendError:
            return None

    async def _prune_overflow_compacted(self) -> None:
        """在请求进入终态后清理自动压缩去重记录，防止长寿命 worker 集合无界增长。"""
        if not self._overflow_compacted:
            return
        for request_id in list(self._overflow_compacted):
            try:
                receipt = await self.store.get(request_id)
            except BackendError:
                self._overflow_compacted.discard(request_id)
                continue
            if receipt.status in TERMINAL:
                self._overflow_compacted.discard(request_id)

    async def perform(self, action: Action) -> Observation:
        if self.validation:
            raise BackendError("validation_worker")
        if isinstance(action, CodeRetrieval):
            fence = await self._mcp_fence()
            reference = CancelCode(**fence.model_dump(), session_id=self.session, run_id=action.step_id[:32])
            if action.stop:
                view = await self.supervisor.cancel_code(reference)
                try:
                    status = await self.supervisor.code_status(reference)
                except BackendError as error:
                    if error.code != "codemode_not_found":
                        raise
                    status = CodeStatus(view=view, running=False)
            elif action.start:
                source = CodemodeInput.model_validate_json(action.call.arguments)
                status = await self.supervisor.start_code(OpenCode(
                    **fence.model_dump(), session_id=self.session, run_id=action.step_id[:32], source=source.code,
                    worker_id=self.instance, parent_request_id=action.request_id, parent_step_id=action.step_id,
                    allowed_tools=action.config.allowed_tools, excluded_tools=action.config.excluded_tools,
                    state_scope=action.state_scope, initial_state=action.initial_state))
            else:
                status = await self.supervisor.code_status(reference)
            return CodeReturned(action, status)
        if isinstance(action, ModelInvocation):
            messages = await self.model_input(action.messages)
            # A direct model probe has no session database. A live turn binds the catalog before any token.
            offers = await self._mcp_offers(action.request_id) if self.storage_ready else []
            plugins = await self._plugin_offers() if self.storage_ready else []
            if self.storage_ready:
                await self.store.bind_model_tools(action.step_id, action.generation, self.context.catalog_payload([offer for offer in offers if offer.active]),
                    json.dumps([offer.model_dump() for offer in plugins], ensure_ascii=False, sort_keys=True), self.context.catalog_payload(offers))
            # Read the key after the awaits. A logout that landed first must not be sent.
            # A queued workflow check is not this turn's typed prompt. Leave that prompt intact.
            check = await self.store.workflow_check_text(action.request_id) if self.storage_ready else ""
            if self.context.contains_secret(check):
                raise BackendError("workflow_secret")
            context = clock_context(action.config.time_zone, action.started_at_ms)
            config, auth = await self.context.configured_model(action.config)
            preview_seq = 0
            for attempt in range(2):
                answer = ""
                completion: Completion | None = None
                emitted = False
                last_preview = 0.0
                last_preview_len = 0
                last_persisted_preview = 0.0
                try:
                    async with contextlib.aclosing(stream(config, messages, offers, plugins, auth=auth, context=context)) as response:
                        async for item in response:
                            emitted = True
                            if not isinstance(item, str):
                                completion = item
                            else:
                                answer += item
                                if len(answer) > 64000:
                                    raise BackendError("model_output_limit")
                                now = time.monotonic()
                                first_chunk = last_preview == 0.0 and bool(answer)
                                should_emit = (
                                    first_chunk
                                    or (now - last_preview >= PREVIEW_EMIT_INTERVAL_S)
                                    or (len(answer) - last_preview_len >= PREVIEW_EMIT_MIN_CHARS)
                                )
                                if should_emit:
                                    preview_seq += 1
                                    persist_row = first_chunk or (now - last_persisted_preview >= PREVIEW_PERSIST_INTERVAL_S)
                                    await self.store.advance(Previewed(
                                        action,
                                        Preview(
                                            request_id=action.request_id,
                                            run_id=action.request_id,
                                            generation=action.generation,
                                            preview_seq=str(preview_seq),
                                            text=answer,
                                        ),
                                        persist_row=persist_row,
                                    ))
                                    last_preview = now
                                    last_preview_len = len(answer)
                                    if persist_row:
                                        last_persisted_preview = now
                except Exception as exc:
                    if attempt == 0 and not emitted and _is_context_overflow_error(exc):
                        compacted = await self._try_auto_compact_on_overflow(action, config, auth)
                        if compacted is not None:
                            messages = await self.model_input(compacted)
                            continue
                    raise
                if completion is None:
                    raise BackendError("missing_model_completion")
                return ModelReturned(action, completion)
            raise BackendError("missing_model_completion")
        if isinstance(action, OpenEpoch):
            lease = await self.supervisor.open_epoch(self.owner)
            self._validate_lease(lease)
            return EpochOpened(action.request_id, lease)
        if isinstance(action, CloseEpoch):
            cleanup = await self.supervisor.cleanup(action.lease)
            return EpochClosed(action.request_id, action.lease, cleanup)
        if isinstance(action, WebRetrieval):
            return await self._retrieve_web(action)
        if isinstance(action, McpRetrieval):
            return await self._retrieve_mcp(action)
        if isinstance(action, PluginRetrieval):
            return await self._retrieve_plugin(action)
        if isinstance(action, ToolInvocation):
            if action.call.name in {"job_list", "job_output", "job_kill"}:
                return await self._job_tool(action)
            try:
                prepared = await self.prepare_file_write(action) if action.call.name in {"write_file", "edit_file"} else None
                patch = await self.prepare_file_patch(action) if action.call.name == "apply_patch" else None
            except BackendError as error:
                if error.code not in {"file_not_observed", "file_conflict", "file_observation_mismatch",
                                       "workspace_missing", "file_not_text", "file_too_large", "checkpoint_unavailable",
                                       "patch_syntax", "patch_mismatch", "patch_same_target", "patch_capacity",
                                       "invalid_workspace_path", "workspace_path_escape", "workspace_symlink_write",
                                       "workspace_not_file", "workspace_permission", "workspace_not_found"}:
                    if action.inline:
                        return Failed(action, error.code, effect_possible=False)
                    raise
                return ToolReturned(action, ToolResult(call_id=action.step_id, exit_code=1, stdout="", stderr=error.message))
            try:
                command = command_for(action.call)
                file = (WriteFile.model_validate_json(action.call.arguments) if action.call.name == "write_file" else
                        EditFile.model_validate_json(action.call.arguments) if action.call.name == "edit_file" else
                        ReadFile.model_validate_json(action.call.arguments) if action.call.name == "read_file" else
                        FileGlob.model_validate_json(action.call.arguments) if action.call.name == "glob" else
                        FileGrep.model_validate_json(action.call.arguments) if action.call.name == "grep" else
                        GitDiff.model_validate_json(action.call.arguments) if action.call.name == "git_diff" else None)
                output_read = OutputRead.model_validate_json(action.call.arguments) if action.call.name == "tool_output" else None
            except (BackendError, ValueError) as error:
                if action.inline:
                    code = error.code if isinstance(error, BackendError) else "invalid_tool_arguments"
                    return ToolReturned(action, ToolResult(call_id=action.step_id, exit_code=1, stdout="", stderr=code))
                raise
            if (
                action.inline
                and can_run_inline(action.call.name, run_in_background=command.run_in_background)
                and self.context.primary_workspace is not None
            ):
                inline_context = InlineToolContext(
                    session_id=self.session,
                    workspace=self.context.workspace(),
                    primary_workspace=self.context.primary_workspace(),
                    grants=self.context.workspace_grants() if self.context.workspace_grants else {},
                    profile_path=self.context.profile_path,
                )
                try:
                    result = await run_inline_tool(
                        action.call.name,
                        call_id=action.step_id,
                        context=inline_context,
                        file=file,
                        expected_digest=prepared.expected_digest if prepared else None,
                        expected_root=prepared.root if prepared else "",
                        patch=patch,
                        output_read=output_read,
                        timeout_seconds=command.timeout_seconds,
                    )
                except InlineCleanupPendingError as exc:
                    if exc.finished is not None:
                        self._pending_inline_cleanups[action.step_id] = (action.request_id, exc.finished)
                    return Failed(action, "execution_interrupted", effect_possible=True, resource_clean=False)
                return ToolReturned(action, result)
            if action.lease is None:
                raise BackendError("execution_lease_mismatch")
            try:
                result = await self.supervisor.run_tool(RunTool(
                    **action.lease.model_dump(), call_id=action.step_id, request_id=action.request_id,
                    command=command.command, timeout_seconds=command.timeout_seconds,
                    run_in_background=command.run_in_background, file=file,
                    expected_digest=prepared.expected_digest if prepared else None,
                    expected_root=prepared.root if prepared else "",
                    patch=patch,
                    output_read=output_read,
                    effect="read" if action.call.name in {"read_file", "glob", "grep", "git_diff", "tool_output"} else "write"))
            except BackendError as error:
                if error.code != "background_capacity":
                    raise
                result = ToolResult(call_id=action.step_id, exit_code=1, stdout="", stderr=error.code)
            return ToolReturned(action, result)
        if isinstance(action, QueryTool):
            observed = await self.supervisor.lookup_tool(ToolLookup(**self.owner.model_dump(), call_id=action.step_id))
            return ToolObserved(action, observed)
        if isinstance(action, ReconcileEffect):
            inline_hold = await self.store.inline_effect_hold(action.resolution.call_id)
            if inline_hold is not None:
                if not action.resolution.evidence.strip():
                    raise BackendError("effect_evidence_required")
                if not inline_hold.resource_clean:
                    raise BackendError("execution_cleanup_pending", status=503)
                return EffectResolved(action.resolution, inline_hold.model_copy(update={"reconciled": True}))
            hold = await self.supervisor.resolve_effect(ResolveEffect(**self.owner.model_dump(), resolution=action.resolution))
            return EffectResolved(action.resolution, hold)
        raise BackendError("invalid_driver_action")

    async def loop(self) -> None:
        if self.validation:
            raise BackendError("validation_worker")
        try:
            while True:
                self.wake.clear()
                async with self.dispatch_lock:
                    action = await self.store.advance()
                    self.current = action
                    if not isinstance(action, (Continue, Park)):
                        self.quiescent.clear()
                        self.run_task = asyncio.create_task(self.perform(action))
                if isinstance(action, Continue):
                    continue
                if isinstance(action, Park):
                    if self._pending_inline_cleanups:
                        await self.refresh_effect_proofs()
                    activity = await self.store.activity()
                    await self._prune_overflow_compacted()
                    self.state = activity.state
                    if self.state == "blocked":
                        self.stop.set()
                    if self.wake.is_set() and not self.stop.is_set():
                        continue
                    self.quiescent.set()
                    if self.stop.is_set():
                        return
                    # Host activity polling never counts as interactive demand. Pending work stays
                    # resident; Host may explicitly retire it after recording the durable wake.
                    if activity.pending == 0 and self.state == "ready" and time.monotonic() - self.last_demand > 120:
                        self.stop.set()
                        return
                    timeout = min(1.0, max(0.01, (action.next_wake_ms - (time.time_ns() // 1_000_000)) / 1000)) if action.next_wake_ms else 1.0
                    try:
                        await asyncio.wait_for(self.wake.wait(), timeout)
                    except TimeoutError:
                        pass
                    continue
                try:
                    assert self.run_task is not None
                    observation = await self.run_task
                except asyncio.CancelledError:
                    task = asyncio.current_task()
                    if task is not None and task.cancelling():
                        raise
                    observation = Failed(action, "execution_interrupted")
                except Exception as exc:
                    observation = Failed(action, exc.code if isinstance(exc, BackendError) else type(exc).__name__)
                finally:
                    self.run_task = None
                await self.store.advance(observation)
                if self._overflow_compacted:
                    await self._prune_overflow_compacted()
        except BaseException as exc:
            self.state = "blocked"
            self.quiescent.set()
            self.stop.set()
            try:
                await self.store.block(exc.code if isinstance(exc, BackendError) else type(exc).__name__)
            except Exception:
                logging.exception("Worker driver failure could not be persisted")
            raise

    async def shutdown(self) -> None:
        self.stop.set()
        self._interrupt()
        self.wake.set()
        try:
            if self.storage_ready and not self.stop_requested:
                fence = HostFence(host_epoch=await self.store.host_epoch())
                await self.store.stopping(fence, cancel_work=False)
            if self.loop_task:
                await self.loop_task
        finally:
            try:
                if self.loop_task and not self.loop_task.done():
                    self.loop_task.cancel()
                    with contextlib.suppress(asyncio.CancelledError):
                        await self.loop_task
            finally:
                try:
                    self.state = "stopping"
                    if self.heartbeat_task:
                        self.heartbeat_task.cancel()
                        with contextlib.suppress(asyncio.CancelledError):
                            await self.heartbeat_task
                finally:
                    try:
                        await self.store.close()
                    finally:
                        await self.supervisor.close()
