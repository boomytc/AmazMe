"""静态加密的凭据存储与按 provider 双检锁隔离的 OAuth 刷新。"""

from __future__ import annotations

import asyncio
import contextlib
import hashlib
import json
import os
import re
import secrets
import subprocess
import sys
import tempfile
import time
from collections.abc import AsyncGenerator, Awaitable, Callable
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Annotated, Literal, cast

import httpx
from cryptography.fernet import Fernet, InvalidToken
from pydantic import Field, SecretStr

from amazme_backend.accounts.configuration import ProviderTransport
from amazme_backend.accounts.oauth.flow import OAuthCredential, refresh
from amazme_backend.contracts.accounts import (
    AccountInfo,
    AccountsView,
    ConfigureModel,
    ConfigureProvider,
    OAuthStart,
    OAuthView,
    ProviderConfigured,
)
from amazme_backend.contracts.models import ProviderApi, ProviderDefinition
from amazme_backend.contracts.profiles import ProviderConfig
from amazme_backend.platform.private_files import private_write
from amazme_backend.shared.errors import BackendError
from amazme_backend.shared.model import Model

if os.name == "posix":
    import fcntl
else:
    import msvcrt

_KEYCHAIN_SERVICE = "app.amazme.accounts"
_KEYCHAIN_BIN = Path("/usr/bin/security")
_KEYCHAIN_TIMEOUT_SECONDS = 3.0
_ENCRYPTION_SCHEME = "fernet"


class ApiKeyCredential(Model):
    type: Literal["api_key"] = "api_key"
    key: SecretStr

    def storage(self) -> dict[str, object]:
        return {"type": "api_key", "key": self.key.get_secret_value()}


Credential = Annotated[ApiKeyCredential | OAuthCredential, Field(discriminator="type")]


class LoginRecord(Model):
    request: OAuthStart
    view: OAuthView


class ConfigurationReceipt(Model):
    digest: str
    view: ProviderConfigured


class AccountDocument(Model):
    format: Literal[1] = 1
    revision: int = Field(default=0, ge=0)
    credentials: dict[str, Credential] = Field(default_factory=dict)
    uncertain_refresh: list[str] = Field(default_factory=list)
    logins: dict[str, LoginRecord] = Field(default_factory=dict)
    transports: dict[str, ProviderTransport] = Field(default_factory=dict)
    configuration_receipts: dict[str, ConfigurationReceipt] = Field(default_factory=dict)
    configuration_revision: int = 0


def _is_ephemeral_profile(profile: Path) -> bool:
    """临时目录中的测试/一次性 profile 不写入系统 Keychain，改用 profile 内 0600 密钥文件。"""
    if os.environ.get("AMAZME_DISABLE_KEYCHAIN", "").strip().lower() in {"1", "true", "yes"}:
        return True
    try:
        resolved = profile.resolve()
    except OSError:
        resolved = Path(os.path.abspath(profile))
    if any(part == ".artifacts" or part.startswith("am2-") for part in resolved.parts):
        return True
    temp_roots = [Path(tempfile.gettempdir())]
    if os.name == "posix":
        temp_roots.extend([Path("/tmp"), Path("/private/tmp")])
    for root in temp_roots:
        try:
            if resolved.is_relative_to(root.resolve()):
                return True
        except OSError:
            continue
    return False


def _try_acquire_nonblocking(fd: int) -> bool:
    if os.name == "posix":
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return True
        except BlockingIOError:
            return False
    try:
        msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
        return True
    except OSError:
        return False


def _release_lock(fd: int) -> None:
    if os.name != "posix":
        with contextlib.suppress(OSError):
            os.lseek(fd, 0, os.SEEK_SET)
            msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)


class AccountStore:
    def __init__(self, profile: Path):
        self.profile = profile
        self.path = profile / "accounts.json"
        self.key_path = profile / "accounts.key"
        self._cached_key: tuple[str, bytes] | None = None
        self._inflight_refreshes: dict[str, asyncio.Task[Credential | None]] = {}

    @staticmethod
    def _provider(provider: str) -> None:
        if not re.fullmatch(r"[a-z][a-z0-9._-]{0,63}", provider):
            raise BackendError("invalid_provider")

    def _can_use_keychain(self) -> bool:
        return sys.platform == "darwin" and _KEYCHAIN_BIN.is_file() and not _is_ephemeral_profile(self.profile)

    def _keychain_store(self, key_id: str, key: bytes) -> bool:
        if not self._can_use_keychain():
            return False
        secret = key.decode("ascii")
        if any(ch in secret for ch in ("\r", "\n", "\x00", '"', "'", "\\")):
            return False
        if any(ch in key_id for ch in ("\r", "\n", "\x00", '"', "'", "\\")):
            return False
        command = f'add-generic-password -U -s "{_KEYCHAIN_SERVICE}" -a "{key_id}" -w "{secret}"\n'
        try:
            completed = subprocess.run(
                [str(_KEYCHAIN_BIN), "-i"],
                input=command,
                text=True,
                capture_output=True,
                timeout=_KEYCHAIN_TIMEOUT_SECONDS,
                check=False,
            )
            return completed.returncode == 0
        except (OSError, subprocess.TimeoutExpired):
            return False

    def _keychain_load(self, key_id: str) -> bytes | None:
        if sys.platform != "darwin" or not _KEYCHAIN_BIN.is_file():
            return None
        try:
            completed = subprocess.run(
                [
                    str(_KEYCHAIN_BIN),
                    "find-generic-password",
                    "-s",
                    _KEYCHAIN_SERVICE,
                    "-a",
                    key_id,
                    "-w",
                ],
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                timeout=_KEYCHAIN_TIMEOUT_SECONDS,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired):
            return None
        if completed.returncode != 0:
            return None
        secret = completed.stdout.strip()
        return secret.encode("ascii") if secret else None

    def _read_key_file(self, expected_key_id: str | None = None) -> tuple[str, bytes] | None:
        if not self.key_path.is_file():
            return None
        try:
            raw = json.loads(self.key_path.read_bytes())
        except (OSError, ValueError):
            return None
        if not isinstance(raw, dict):
            return None
        data = cast(dict[str, object], raw)
        key_id = data.get("key_id")
        key_text = data.get("key")
        if not isinstance(key_id, str) or not isinstance(key_text, str) or not key_id or not key_text:
            return None
        if expected_key_id is not None and key_id != expected_key_id:
            return None
        return key_id, key_text.encode("ascii")

    def _load_key(self, key_id: str) -> bytes:
        if self._cached_key is not None and self._cached_key[0] == key_id:
            return self._cached_key[1]
        from_file = self._read_key_file(key_id)
        if from_file is not None:
            self._cached_key = from_file
            return from_file[1]
        from_keychain = self._keychain_load(key_id)
        if from_keychain is not None:
            self._cached_key = (key_id, from_keychain)
            return from_keychain
        raise BackendError("account_key_missing", "无法加载凭据解密密钥", status=503)

    def _ensure_key(self) -> tuple[str, bytes]:
        if self._cached_key is not None:
            return self._cached_key
        # 若现有 accounts.json 已加密，沿用其 key_id 避免重复生成孤立密钥项。
        if self.path.is_file():
            try:
                raw = json.loads(self.path.read_bytes())
            except (OSError, ValueError):
                raw = None
            if isinstance(raw, dict):
                envelope = cast(dict[str, object], raw)
                existing_id = envelope.get("key_id")
                if envelope.get("encryption") == _ENCRYPTION_SCHEME and isinstance(existing_id, str) and existing_id:
                    return existing_id, self._load_key(existing_id)
        from_file = self._read_key_file()
        if from_file is not None:
            self._cached_key = from_file
            return from_file
        key_id = secrets.token_hex(16)
        key = Fernet.generate_key()
        if self._keychain_store(key_id, key):
            self.key_path.unlink(missing_ok=True)
        else:
            private_write(self.key_path, json.dumps({"key_id": key_id, "key": key.decode("ascii")}))
        self._cached_key = (key_id, key)
        return key_id, key

    def is_encrypted(self) -> bool:
        """检查磁盘上的 accounts.json 当前是否已是 Fernet 密文封装。"""
        if not self.path.is_file():
            return False
        try:
            raw = json.loads(self.path.read_bytes())
        except (OSError, ValueError):
            return False
        return isinstance(raw, dict) and cast(dict[str, object], raw).get("encryption") == _ENCRYPTION_SCHEME

    def read(self) -> AccountDocument:
        try:
            raw_bytes = self.path.read_bytes()
        except FileNotFoundError as exc:
            raise BackendError("account_store_missing", status=503) from exc
        try:
            parsed = json.loads(raw_bytes)
        except ValueError as exc:
            raise BackendError("account_store_corrupted", "凭据文件格式损坏", status=503) from exc
        if isinstance(parsed, dict):
            envelope = cast(dict[str, object], parsed)
            if envelope.get("encryption") == _ENCRYPTION_SCHEME:
                key_id = envelope.get("key_id")
                ciphertext = envelope.get("ciphertext")
                if not isinstance(key_id, str) or not key_id or not isinstance(ciphertext, str) or not ciphertext:
                    raise BackendError("account_store_corrupted", "加密凭据封装缺少必要字段", status=503)
                key = self._load_key(key_id)
                try:
                    plaintext = Fernet(key).decrypt(ciphertext.encode("ascii"))
                except (InvalidToken, ValueError) as exc:
                    raise BackendError("account_store_corrupted", "凭据解密失败", status=503) from exc
                return AccountDocument.model_validate_json(plaintext)
        # 兼容旧明文 accounts.json，下次写入时自动升级为 Fernet 密文。
        return AccountDocument.model_validate_json(raw_bytes)

    def write(self, value: AccountDocument) -> None:
        raw = {
            "format": value.format,
            "revision": value.revision,
            "credentials": {provider: credential.storage() for provider, credential in value.credentials.items()},
            "uncertain_refresh": value.uncertain_refresh,
            "logins": {key: row.model_dump(mode="json") for key, row in value.logins.items()},
            "transports": {key: row.model_dump() for key, row in value.transports.items()},
            "configuration_revision": value.configuration_revision,
            "configuration_receipts": {
                key: row.model_dump(mode="json") for key, row in value.configuration_receipts.items()
            },
        }
        key_id, key = self._ensure_key()
        token = Fernet(key).encrypt(json.dumps(raw).encode("utf-8")).decode("ascii")
        envelope = {
            "format": 2,
            "encryption": _ENCRYPTION_SCHEME,
            "key_id": key_id,
            "ciphertext": token,
        }
        private_write(self.path, json.dumps(envelope))

    @asynccontextmanager
    async def _file_lock(self, path: Path, *, timeout: float = 35.0) -> AsyncGenerator[None]:
        flags = os.O_CREAT | os.O_RDWR
        if hasattr(os, "O_NOFOLLOW"):
            flags |= os.O_NOFOLLOW
        fd = os.open(path, flags, 0o600)
        try:
            deadline = time.monotonic() + timeout
            while not _try_acquire_nonblocking(fd):
                if time.monotonic() >= deadline:
                    raise BackendError("credential_busy", status=503)
                await asyncio.sleep(0.025)
            try:
                yield
            finally:
                _release_lock(fd)
        finally:
            os.close(fd)

    @asynccontextmanager
    async def locked(self) -> AsyncGenerator[None]:
        """全局账本短锁：仅保护 accounts.json 的本地原子读改写，严禁在锁内执行网络 IO。"""
        async with self._file_lock(self.profile / "accounts.lock", timeout=15.0):
            yield

    @asynccontextmanager
    async def _provider_refresh_lock(self, provider: str) -> AsyncGenerator[None]:
        """按 provider 隔离的刷新锁：避免单 provider 30s 刷新阻塞其他 provider 或 worker。"""
        self._provider(provider)
        async with self._file_lock(self.profile / f"accounts-refresh-{provider}.lock", timeout=40.0):
            yield

    async def save_transport(
        self,
        config: ProviderConfig,
        guard: Callable[[], Awaitable[None]],
        *,
        api: ProviderApi | None,
    ) -> None:
        async with self.locked():
            await guard()
            document = self.read()
            current = document.transports.get(config.provider, ProviderTransport())
            updated = current.model_copy(
                update={
                    "proxy": config.proxy,
                    "headers": config.headers,
                    "base_url": config.base_url,
                    "api": api,
                }
            )
            if updated != current:
                document.configuration_revision += 1
            document.transports[config.provider] = updated
            self.write(document)

    async def configure(
        self,
        value: ConfigureProvider | ConfigureModel,
        guard: Callable[[], Awaitable[None]],
    ) -> ProviderConfigured:
        async with self.locked():
            await guard()
            document = self.read()
            digest = hashlib.sha256(value.model_dump_json().encode()).hexdigest()
            previous = document.configuration_receipts.get(value.operation_id)
            if previous:
                if previous.digest != digest:
                    raise BackendError("provider_configuration_conflict")
                return previous.view
            current = document.transports.get(value.provider, ProviderTransport())
            if isinstance(value, ConfigureModel):
                options = dict(current.model_options)
                if value.options.context_window is None and value.options.thinking_levels is None:
                    options.pop(value.model, None)
                else:
                    options[value.model] = value.options
                if len(options) > 4096:
                    raise BackendError("provider_configuration_capacity", status=429)
                updated = current.model_copy(update={"model_options": options})
            else:
                updated = ProviderTransport.model_validate(
                    {
                        **current.model_dump(),
                        **value.model_dump(
                            exclude_unset=True,
                            exclude={"provider", "expected_revision", "operation_id"},
                        ),
                    }
                )
            if document.configuration_revision != value.expected_revision:
                raise BackendError("provider_configuration_conflict")
            if len(document.configuration_receipts) >= 4096:
                raise BackendError("provider_configuration_capacity", status=429)
            document.transports[value.provider] = updated
            document.configuration_revision += 1
            view = ProviderConfigured(
                operation_id=value.operation_id,
                revision=document.configuration_revision,
                credential_revision=document.revision,
                provider=value.provider,
            )
            document.configuration_receipts[value.operation_id] = ConfigurationReceipt(digest=digest, view=view)
            self.write(document)
            return view

    def provider_definitions(self, document: AccountDocument | None = None) -> list[ProviderDefinition]:
        document = document if document is not None else self.read()
        return [
            ProviderDefinition(
                provider=name,
                name=value.name,
                base_url=value.base_url,
                api=value.api,
                model_ids=value.model_ids,
                model_options=value.model_options,
            )
            for name, value in document.transports.items()
            if value.base_url
        ]

    def view(self) -> AccountsView:
        return self._view(self.read())

    @staticmethod
    def _view(document: AccountDocument) -> AccountsView:
        return AccountsView(
            revision=document.revision,
            accounts=[
                AccountInfo(
                    provider=provider,
                    type=credential.type,
                    expires_ms=credential.expires if isinstance(credential, OAuthCredential) else None,
                    login_required=provider in document.uncertain_refresh,
                )
                for provider, credential in sorted(document.credentials.items())
            ],
        )

    async def set(
        self,
        provider: str,
        credential: Credential | None,
        expected_revision: int,
        guard: Callable[[], Awaitable[None]] | None = None,
    ) -> AccountsView:
        self._provider(provider)
        async with self.locked():
            if guard is not None:
                await guard()
            document = self.read()
            if document.revision != expected_revision:
                raise BackendError("credential_conflict")
            if credential is None:
                document.credentials.pop(provider, None)
            else:
                document.credentials[provider] = credential
            document.uncertain_refresh = [item for item in document.uncertain_refresh if item != provider]
            document.revision += 1
            self.write(document)
            return self._view(document)

    async def reserve_login(
        self,
        request: OAuthStart,
        view: OAuthView,
        guard: Callable[[], Awaitable[None]],
    ) -> OAuthView | None:
        async with self.locked():
            await guard()
            document = self.read()
            old = document.logins.get(request.login_id)
            if old is not None:
                if old.request != request:
                    raise BackendError("oauth_login_conflict")
                return old.view
            if document.revision != request.expected_revision:
                raise BackendError("credential_conflict")
            if len(document.logins) >= 4096:
                raise BackendError("oauth_identity_limit")
            document.logins[request.login_id] = LoginRecord(request=request, view=view)
            self.write(document)
            return None

    async def settle_login(self, login_id: str, view: OAuthView) -> None:
        async with self.locked():
            document = self.read()
            document.logins[login_id].view = view
            self.write(document)

    def secrets(self) -> tuple[str, ...]:
        values: set[str] = set()
        for credential in self.read().credentials.values():
            if isinstance(credential, ApiKeyCredential):
                values.add(credential.key.get_secret_value())
            else:
                values.update((credential.access.get_secret_value(), credential.refresh.get_secret_value()))
        values.discard("")
        return tuple(values)

    async def _refresh_under_provider_lock(self, provider: str, proxy: str) -> Credential | None:
        """持有单 provider 刷新锁执行双检与网络刷新，全程不阻塞全局 accounts.lock。"""
        async with self._provider_refresh_lock(provider):
            document = self.read()
            credential = document.credentials.get(provider)
            if credential is None or isinstance(credential, ApiKeyCredential):
                return credential
            if provider in document.uncertain_refresh:
                raise BackendError("oauth_login_required", status=401)
            if credential.expires > time.time() * 1000:
                return credential

            try:
                async with httpx.AsyncClient(proxy=proxy or None, trust_env=False, timeout=30) as client:
                    renewed = await refresh(client, provider, credential)
            except BackendError as error:
                if error.code == "oauth_login_required" or error.status == 401:
                    async with self.locked():
                        latest = self.read()
                        if (
                            latest.credentials.get(provider) == credential
                            and provider not in latest.uncertain_refresh
                        ):
                            latest.uncertain_refresh.append(provider)
                            self.write(latest)
                    raise BackendError("oauth_login_required", status=401) from error
                # 瞬态网络故障 / 超时 / 5xx / 429 绝不写入 uncertain_refresh，避免永久锁死。
                raise
            except (httpx.HTTPError, TimeoutError) as error:
                raise BackendError("oauth_refresh_failed", status=503) from error

            async with self.locked():
                latest = self.read()
                if latest.credentials.get(provider) != credential:
                    # 刷新期间用户已完成重新登录或清除凭据，保留更新后的用户意图。
                    return latest.credentials.get(provider)
                latest.credentials[provider] = renewed
                latest.uncertain_refresh = [item for item in latest.uncertain_refresh if item != provider]
                latest.revision += 1
                self.write(latest)
                return renewed

    async def resolve(self, provider: str, *, proxy: str = "") -> Credential | None:
        self._provider(provider)
        # 快速路径：未过期凭据无需任何文件锁。
        document = self.read()
        credential = document.credentials.get(provider)
        if credential is None or isinstance(credential, ApiKeyCredential):
            return credential
        if provider in document.uncertain_refresh:
            raise BackendError("oauth_login_required", status=401)
        if credential.expires > time.time() * 1000:
            return credential

        # 慢路径：同进程复用在途刷新任务，并通过 asyncio.shield 屏蔽调用方取消，防止丢弃已轮换的 refresh token。
        task = self._inflight_refreshes.get(provider)
        if task is None or task.done():
            task = asyncio.create_task(self._refresh_under_provider_lock(provider, proxy))
            self._inflight_refreshes[provider] = task

            def _cleanup(done: asyncio.Task[Credential | None]) -> None:
                if self._inflight_refreshes.get(provider) is done:
                    self._inflight_refreshes.pop(provider, None)
                if not done.cancelled():
                    with contextlib.suppress(BaseException):
                        done.exception()

            task.add_done_callback(_cleanup)
        return await asyncio.shield(task)

    async def resolve_token(self, provider: str) -> str:
        transport = self.read().transports.get(provider)
        credential = await self.resolve(provider, proxy=transport.proxy if transport else "")
        if credential is None:
            raise BackendError("provider_not_configured")
        token = credential.key if isinstance(credential, ApiKeyCredential) else credential.access
        return token.get_secret_value()

    async def configured(self, config: ProviderConfig) -> ProviderConfig:
        transport = self.read().transports.get(config.provider)
        if transport is not None:
            config = config.model_copy(update={"proxy": transport.proxy, "headers": dict(transport.headers)})
        if config.provider == "faux":
            return config.model_copy(update={"api_key": SecretStr("")})
        credential = await self.resolve(config.provider, proxy=config.proxy)
        if credential is None:
            raise BackendError("provider_not_configured")
        if isinstance(credential, ApiKeyCredential):
            return config.model_copy(update={"api_key": credential.key, "auth_type": "api_key"})
        return config.model_copy(
            update={
                "api_key": credential.access,
                "auth_type": "oauth",
                "base_url": credential.base_url or config.base_url,
            }
        )
