"""AccountStore Fernet 静态加密、按 provider 刷新锁、取消屏蔽与瞬态/永久错误区分回归测试。"""

from __future__ import annotations

import asyncio
import json
import os
import stat
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

import httpx
from pydantic import SecretStr

from amazme_backend.accounts.oauth.flow import OAuthCredential
from amazme_backend.accounts.oauth.flow import refresh as oauth_refresh
from amazme_backend.accounts.store import AccountDocument, AccountStore, ApiKeyCredential
from amazme_backend.shared.errors import BackendError


class AccountsSecurityInvariantsTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="amazme-test-accounts-")
        self.profile = Path(self._tmp.name).resolve()
        self.store = AccountStore(self.profile)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    async def test_fernet_encryption_at_rest_and_legacy_v1_auto_upgrade(self) -> None:
        secret_value = "sk-super-secret-value-123456"
        self.store.write(AccountDocument())
        await self.store.set("openai", ApiKeyCredential(key=SecretStr(secret_value)), expected_revision=0)

        self.assertTrue(self.store.is_encrypted())
        raw_text = self.store.path.read_text(encoding="utf-8")
        self.assertNotIn(secret_value, raw_text)
        envelope = json.loads(raw_text)
        self.assertEqual(envelope["format"], 2)
        self.assertEqual(envelope["encryption"], "fernet")
        self.assertTrue(envelope["key_id"])
        self.assertTrue(envelope["ciphertext"])

        if os.name == "posix":
            self.assertEqual(stat.S_IMODE(self.store.key_path.stat().st_mode), 0o600)

        # 全新实例读盘解密一致
        reopened = AccountStore(self.profile)
        doc = reopened.read()
        cred = doc.credentials["openai"]
        self.assertIsInstance(cred, ApiKeyCredential)
        assert isinstance(cred, ApiKeyCredential)
        self.assertEqual(cred.key.get_secret_value(), secret_value)

        # 构造旧明文 format: 1 文件，验证兼容读取并在下次写入时自动升级为 Fernet 密文
        legacy_profile = self.profile / "legacy"
        legacy_profile.mkdir(mode=0o700)
        legacy_secret = "sk-legacy-plaintext-999"
        legacy_payload = {
            "format": 1,
            "revision": 3,
            "credentials": {"anthropic": {"type": "api_key", "key": legacy_secret}},
            "uncertain_refresh": [],
            "logins": {},
            "transports": {},
            "configuration_receipts": {},
            "configuration_revision": 0,
        }
        (legacy_profile / "accounts.json").write_text(json.dumps(legacy_payload), encoding="utf-8")

        legacy_store = AccountStore(legacy_profile)
        self.assertFalse(legacy_store.is_encrypted())
        loaded = legacy_store.read()
        loaded_cred = loaded.credentials["anthropic"]
        self.assertIsInstance(loaded_cred, ApiKeyCredential)
        assert isinstance(loaded_cred, ApiKeyCredential)
        self.assertEqual(loaded_cred.key.get_secret_value(), legacy_secret)

        # 追加另一个 provider 触发写盘自动升级加密，旧凭据完好且明文消失
        await legacy_store.set("openai", ApiKeyCredential(key=SecretStr("sk-new-2")), expected_revision=3)
        self.assertTrue(legacy_store.is_encrypted())
        upgraded_raw = legacy_store.path.read_text(encoding="utf-8")
        self.assertNotIn(legacy_secret, upgraded_raw)
        self.assertNotIn("sk-new-2", upgraded_raw)
        upgraded_doc = AccountStore(legacy_profile).read()
        self.assertIn("anthropic", upgraded_doc.credentials)
        self.assertIn("openai", upgraded_doc.credentials)

    async def test_per_provider_refresh_lock_does_not_block_unrelated_provider(self) -> None:
        now_ms = int(time.time() * 1000)
        self.store.write(
            AccountDocument(
                credentials={
                    "anthropic": OAuthCredential(
                        access=SecretStr("old-anth-access"),
                        refresh=SecretStr("old-anth-refresh"),
                        expires=now_ms - 10_000,
                    ),
                    "openai-codex": OAuthCredential(
                        access=SecretStr("old-oa-access"),
                        refresh=SecretStr("old-oa-refresh"),
                        expires=now_ms - 10_000,
                    ),
                }
            )
        )

        anth_entered = asyncio.Event()
        release_anth = asyncio.Event()

        async def fake_refresh(_client: httpx.AsyncClient, provider: str, cred: OAuthCredential) -> OAuthCredential:
            if provider == "anthropic":
                anth_entered.set()
                await release_anth.wait()
                return cred.model_copy(
                    update={"access": SecretStr("new-anth-access"), "expires": now_ms + 3_600_000}
                )
            return cred.model_copy(
                update={"access": SecretStr("new-oa-access"), "expires": now_ms + 3_600_000}
            )

        with mock.patch("amazme_backend.accounts.store.refresh", side_effect=fake_refresh):
            slow_task = asyncio.create_task(self.store.resolve("anthropic"))
            await asyncio.wait_for(anth_entered.wait(), timeout=2.0)

            t0 = time.monotonic()
            other = await asyncio.wait_for(self.store.resolve("openai-codex"), timeout=1.0)
            elapsed_ms = (time.monotonic() - t0) * 1000

            self.assertIsInstance(other, OAuthCredential)
            assert isinstance(other, OAuthCredential)
            self.assertEqual(other.access.get_secret_value(), "new-oa-access")
            self.assertLess(elapsed_ms, 300.0, f"无关 provider 被阻塞: {elapsed_ms:.1f}ms")
            self.assertFalse(slow_task.done())

            release_anth.set()
            anth_result = await asyncio.wait_for(slow_task, timeout=2.0)
            assert isinstance(anth_result, OAuthCredential)
            self.assertEqual(anth_result.access.get_secret_value(), "new-anth-access")

    async def test_caller_cancellation_shielded_preserves_rotated_refresh_token(self) -> None:
        now_ms = int(time.time() * 1000)
        self.store.write(
            AccountDocument(
                credentials={
                    "anthropic": OAuthCredential(
                        access=SecretStr("expired-access"),
                        refresh=SecretStr("one-time-refresh-1"),
                        expires=now_ms - 5_000,
                    )
                }
            )
        )

        entered = asyncio.Event()
        release = asyncio.Event()

        async def rotating_refresh(
            _client: httpx.AsyncClient,
            _provider: str,
            cred: OAuthCredential,
        ) -> OAuthCredential:
            entered.set()
            await release.wait()
            return cred.model_copy(
                update={
                    "access": SecretStr("rotated-access-2"),
                    "refresh": SecretStr("rotated-refresh-2"),
                    "expires": now_ms + 3_600_000,
                }
            )

        with mock.patch("amazme_backend.accounts.store.refresh", side_effect=rotating_refresh):
            caller = asyncio.create_task(self.store.resolve("anthropic"))
            await asyncio.wait_for(entered.wait(), timeout=2.0)

            # 调用方中途取消，但后台刷新任务必须受 asyncio.shield 保护并完整落盘新轮换 token
            caller.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await caller

            inflight = self.store._inflight_refreshes.get("anthropic")
            self.assertIsNotNone(inflight)
            assert inflight is not None
            release.set()
            await asyncio.wait_for(inflight, timeout=2.0)

        saved = self.store.read().credentials["anthropic"]
        self.assertIsInstance(saved, OAuthCredential)
        assert isinstance(saved, OAuthCredential)
        self.assertEqual(saved.access.get_secret_value(), "rotated-access-2")
        self.assertEqual(saved.refresh.get_secret_value(), "rotated-refresh-2")

    async def test_transient_503_does_not_mark_uncertain_while_401_and_invalid_grant_do(self) -> None:
        now_ms = int(time.time() * 1000)
        expired_cred = OAuthCredential(
            access=SecretStr("old-access"),
            refresh=SecretStr("old-refresh"),
            expires=now_ms - 5_000,
        )
        self.store.write(AccountDocument(credentials={"anthropic": expired_cred}))

        # 1. 验证 flow.refresh 对 503 与 400 invalid_grant / 401 的精确错误分类
        transport_503 = httpx.MockTransport(lambda _req: httpx.Response(503, json={"error": "unavailable"}))
        async with httpx.AsyncClient(transport=transport_503) as client:
            with self.assertRaises(BackendError) as err_503:
                await oauth_refresh(client, "anthropic", expired_cred)
        self.assertEqual(err_503.exception.code, "oauth_refresh_failed")
        self.assertEqual(err_503.exception.status, 503)

        transport_invalid_grant = httpx.MockTransport(
            lambda _req: httpx.Response(400, json={"error": "invalid_grant"})
        )
        async with httpx.AsyncClient(transport=transport_invalid_grant) as client:
            with self.assertRaises(BackendError) as err_grant:
                await oauth_refresh(client, "anthropic", expired_cred)
        self.assertEqual(err_grant.exception.code, "oauth_login_required")
        self.assertEqual(err_grant.exception.status, 401)

        # 2. AccountStore 遇到瞬态 503 绝不写入 uncertain_refresh，后续重试仍可正常刷新
        with mock.patch(
            "amazme_backend.accounts.store.refresh",
            side_effect=BackendError("oauth_refresh_failed", status=503),
        ):
            with self.assertRaises(BackendError) as store_503:
                await self.store.resolve("anthropic")
        self.assertEqual(store_503.exception.status, 503)
        self.assertNotIn("anthropic", self.store.read().uncertain_refresh)
        self.assertFalse(self.store.view().accounts[0].login_required)

        # 3. 遇到真实 401 / invalid_grant 时精确标记 uncertain_refresh，阻止无意义重试
        with mock.patch(
            "amazme_backend.accounts.store.refresh",
            side_effect=BackendError("oauth_login_required", status=401),
        ):
            with self.assertRaises(BackendError) as store_401:
                await self.store.resolve("anthropic")
        self.assertEqual(store_401.exception.code, "oauth_login_required")
        self.assertEqual(store_401.exception.status, 401)
        self.assertIn("anthropic", self.store.read().uncertain_refresh)
        self.assertTrue(self.store.view().accounts[0].login_required)

        # 再次 resolve 直接在快路径抛出 oauth_login_required，不再发起网络刷新
        with mock.patch("amazme_backend.accounts.store.refresh", side_effect=AssertionError("不应再发起刷新")):
            with self.assertRaises(BackendError) as cached_401:
                await self.store.resolve("anthropic")
        self.assertEqual(cached_401.exception.code, "oauth_login_required")

    def test_keychain_store_passes_secret_via_stdin_not_argv(self) -> None:
        secret = b"ZmFrZS1rZXktbWF0ZXJpYWwtMzItYnl0ZXM9PT0="
        captured_calls: list[tuple[list[str], str]] = []

        def fake_run(argv: list[str], **kwargs: object) -> mock.Mock:
            captured_calls.append((list(argv), str(kwargs.get("input", ""))))
            result = mock.Mock()
            result.returncode = 0
            return result

        with (
            mock.patch.object(self.store, "_can_use_keychain", return_value=True),
            mock.patch("amazme_backend.accounts.store.subprocess.run", side_effect=fake_run),
        ):
            ok = self.store._keychain_store("key-id-123", secret)

        self.assertTrue(ok)
        self.assertEqual(len(captured_calls), 1)
        argv, stdin_text = captured_calls[0]
        self.assertEqual(argv, ["/usr/bin/security", "-i"])
        self.assertNotIn(secret.decode("ascii"), " ".join(argv))
        self.assertIn("add-generic-password", stdin_text)
        self.assertIn(secret.decode("ascii"), stdin_text)


if __name__ == "__main__":
    unittest.main()
