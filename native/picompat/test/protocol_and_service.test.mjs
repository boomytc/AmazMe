import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { afterEach, describe, it } from "node:test";
import { ERROR_CODES } from "../src/protocol.mjs";
import { HostRpcClient } from "./rpc_client.mjs";

const tempDirs = [];

function makeTempDir(prefix) {
	const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
	tempDirs.push(dir);
	return dir;
}

afterEach(() => {
	while (tempDirs.length > 0) {
		const dir = tempDirs.pop();
		fs.rmSync(dir, { recursive: true, force: true });
	}
});

describe("Service facet (--mode=service) & JSON-RPC 2.0 wire protocol", () => {
	it("enforces protocolVersion, facet allowlist, and clean shutdown", async () => {
		const tmpHome = makeTempDir("picompat-proto-");
		const client = HostRpcClient.spawn({
			mode: "service",
			env: { HOME: tmpHome, PI_CODING_AGENT_DIR: path.join(tmpHome, "agent") },
		});

		try {
			await assert.rejects(
				() =>
					client.call("plugin.init", {
						protocolVersion: "9.9",
						hostVersion: "0.1.0",
						facet: "service",
						pluginId: "amazme.pi-compat",
						instanceHome: tmpHome,
					}),
				(err) => err.code === ERROR_CODES.VERSION_MISMATCH,
			);

			await assert.rejects(
				() => client.call("session.init", { sessionId: "s1", cwd: tmpHome }),
				(err) => err.code === ERROR_CODES.FACET_MISMATCH,
			);

			const init = await client.call("plugin.init", {
				protocolVersion: "1.0",
				hostVersion: "0.1.0",
				facet: "service",
				pluginId: "amazme.pi-compat",
				instanceHome: tmpHome,
				dataOwner: "amazme.pi-compat",
				grantedCapabilities: ["providers:register", "ui:dialogs", "ui:notify", "secrets:provider/*"],
				config: { extensions: [] },
			});
			assert.equal(init.protocolVersion, "1.0");
			assert.equal(init.id, "amazme.pi-compat");
			assert.equal(init.facet, "service");
			assert.equal(init.data_owner, "amazme.pi-compat");
			assert.ok(init.capabilities.includes("approve:tools"));
		} finally {
			const exit = await client.shutdown("quit");
			assert.equal(exit.code, 0);
		}
	});

	it("collects registerProvider/unregisterProvider, runs refreshModels, authorize, oauth_login/refresh (zero plaintext disk writes), and stream_request + stream_cancel", async () => {
		const tmpDir = makeTempDir("picompat-svc-");
		const instanceHome = path.join(tmpDir, "instance");
		fs.mkdirSync(instanceHome, { recursive: true });

		const extPath = path.join(tmpDir, "mock_provider_ext.ts");
		fs.writeFileSync(
			extPath,
			`
import { createAssistantMessageEventStream } from "@earendil-works/pi-ai";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

export default function (pi: ExtensionAPI) {
  let defaultId = "mock-1";
  pi.registerProvider("mock-cloud", {
    name: "Mock Cloud",
    baseUrl: "https://mock.example.com/v1",
    apiKey: "$MOCK_CLOUD_KEY",
    api: "mock-cloud-api",
    authHeader: true,
    headers: { "x-custom-provider": "yes" },
    models: [
      {
        id: "mock-1",
        name: "Mock One",
        reasoning: false,
        input: ["text"],
        cost: { input: 1, output: 2, cacheRead: 0, cacheWrite: 0 },
        contextWindow: 64000,
        maxTokens: 4096,
      },
    ],
    getDefaultModelId: () => defaultId,
    async refreshModels(ctx) {
      defaultId = "mock-2";
      return [
        {
          id: "mock-2",
          name: "Mock Two (" + (ctx.auth?.apiKey ?? "none") + ")",
          reasoning: true,
          input: ["text", "image"],
          cost: { input: 2, output: 4, cacheRead: 0, cacheWrite: 0 },
          contextWindow: 128000,
          maxTokens: 8192,
        },
      ];
    },
    oauth: {
      name: "Mock Cloud SSO",
      isSubscription: true,
      async login(callbacks) {
        callbacks.onAuth({ url: "https://mock.example.com/oauth/authorize?state=abc", instructions: "Paste code" });
        callbacks.onProgress?.("Waiting for user code...");
        const code = await callbacks.onPrompt({ message: "Enter Mock SSO code:" });
        return {
          access: "tok_access_" + code,
          refresh: "tok_refresh_" + code,
          expires: 1893456000000,
          tenant: "acme",
        };
      },
      async refreshToken(credentials) {
        return {
          access: credentials.access + "_refreshed",
          refresh: credentials.refresh + "_2",
          expires: 1893460000000,
          tenant: (credentials as any).tenant,
        };
      },
      getApiKey(credentials) {
        return "key_from_oauth_" + credentials.access;
      },
    },
    streamSimple(model, context, options) {
      const stream = createAssistantMessageEventStream();
      (async () => {
        options?.onResponse?.({ status: 200, headers: { "x-request-id": "req-42" } });
        options?.onProviderStreamEvent?.({ raw: "chunk-0" }, model);

        const partial = {
          role: "assistant" as const,
          content: [{ type: "text" as const, text: "" }],
          api: model.api,
          provider: model.provider,
          model: model.id,
          usage: { input: 5, output: 7, cacheRead: 0, cacheWrite: 0, totalTokens: 12, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
          stopReason: "stop" as const,
          timestamp: Date.now(),
        };
        stream.push({ type: "start", partial });

        const wantsSlow = context.messages.some((m: any) => typeof m.content === "string" && m.content.includes("SLOW_STREAM"));
        if (wantsSlow) {
          await new Promise((resolve) => {
            const t = setTimeout(resolve, 10000);
            options?.signal?.addEventListener("abort", () => {
              clearTimeout(t);
              resolve(undefined);
            }, { once: true });
          });
          if (options?.signal?.aborted) {
            partial.stopReason = "aborted" as any;
            stream.push({ type: "error", reason: "aborted", error: { ...partial, errorMessage: "Cancelled by host" } });
            stream.end();
            return;
          }
        }

        const reply = "echo:" + (options?.apiKey ?? "no-key");
        partial.content[0].text = reply;
        stream.push({ type: "text_delta", contentIndex: 0, delta: reply, partial });
        stream.push({ type: "done", reason: "stop", message: partial });
        stream.end();
      })();
      return stream;
    },
  });

  // Override a built-in provider to test overridesBuiltin tracking
  pi.registerProvider("anthropic", {
    baseUrl: "https://proxy.anthropic.example.com",
  });

  // Register a native Pi 1.12.0 Provider with auth.oauth (login/refresh/toAuth)
  pi.registerProvider({
    id: "native-oauth-provider",
    name: "Native OAuth Provider",
    baseUrl: "https://native.example.com/v1",
    headers: { "x-native": "1" },
    getModels: () => [],
    auth: {
      oauth: {
        name: "Native SSO",
        isSubscription: true,
        async login(interaction: any) {
          const method = await interaction.prompt({
            type: "select",
            message: "Choose login method:",
            options: [
              { id: "copy", label: "Copy code" },
              { id: "browser", label: "Browser" },
            ],
            default: "copy",
          });
          interaction.notify({ type: "auth_url", url: "https://native.example.com/auth?m=" + method });
          const code = await interaction.prompt({ type: "manual_code", message: "Paste code:" });
          return { type: "oauth", access: "nat_" + method + "_" + code, refresh: "nref_" + code, expires: 1893456000000 };
        },
        async refresh(cred: any) {
          return { type: "oauth", access: cred.access + "_r2", refresh: cred.refresh, expires: 1893466000000 };
        },
        async toAuth(cred: any) {
          return { apiKey: "native_key_" + cred.access, headers: { "x-oauth-resolved": "true" } };
        },
      },
    },
  } as any);

  // Register and immediately unregister a temporary provider
  pi.registerProvider("ephemeral", { baseUrl: "https://ephemeral.example.com" });
  pi.unregisterProvider("ephemeral");
}
`,
			"utf8",
		);

		const client = HostRpcClient.spawn({
			mode: "service",
			env: { HOME: tmpDir, PI_CODING_AGENT_DIR: path.join(tmpDir, "agent") },
		});

		const dialogsSeen = [];
		client.onHostCallback("ui.dialog", async (params) => {
			dialogsSeen.push(params);
			if (params.kind === "select") {
				return { value: params.options[0], cancelled: false };
			}
			return { value: "CODE999", cancelled: false };
		});

		try {
			const init = await client.call("plugin.init", {
				protocolVersion: "1.0",
				hostVersion: "0.1.0",
				facet: "service",
				pluginId: "amazme.pi-compat",
				instanceHome,
				dataOwner: "amazme.pi-compat",
				grantedCapabilities: ["providers:register", "ui:dialogs", "ui:notify", "secrets:provider/*"],
				config: { cwd: tmpDir, extensions: [extPath] },
			});
			assert.deepEqual(init.contributes.providers.sort(), ["anthropic", "mock-cloud", "native-oauth-provider"]);

			const listed = await client.call("provider.list", {});
			const mockProvider = listed.providers.find((p) => p.id === "mock-cloud");
			const anthropicOverride = listed.providers.find((p) => p.id === "anthropic");
			assert.ok(mockProvider);
			assert.equal(mockProvider.overridesBuiltin, false);
			assert.equal(mockProvider.hasOAuth, true);
			assert.equal(mockProvider.oauthName, "Mock Cloud SSO");
			assert.equal(mockProvider.oauthIsSubscription, true);
			assert.equal(mockProvider.hasCustomStream, true);
			assert.equal(mockProvider.hasRefreshModels, true);
			assert.equal(mockProvider.defaultModelId, "mock-1");

			assert.ok(anthropicOverride);
			assert.equal(anthropicOverride.overridesBuiltin, true);
			assert.equal(anthropicOverride.baseUrl, "https://proxy.anthropic.example.com");
			assert.ok(!listed.providers.some((p) => p.id === "ephemeral"));

			// refreshModels
			const refreshed = await client.call("provider.refresh_models", {
				provider: "mock-cloud",
				auth: { apiKey: "live-key" },
			});
			assert.equal(refreshed.models.length, 1);
			assert.equal(refreshed.models[0].id, "mock-2");
			assert.ok(refreshed.models[0].name.includes("live-key"));
			assert.equal(refreshed.defaultModelId, "mock-2");

			// OAuth login delegates URL + prompt to host and returns credentials without writing disk files
			const login = await client.call("provider.oauth_login", { provider: "mock-cloud" });
			assert.equal(login.credentials.access, "tok_access_CODE999");
			assert.equal(login.credentials.refresh, "tok_refresh_CODE999");
			assert.equal(login.credentials.extra.tenant, "acme");
			assert.equal(login.apiKey, "key_from_oauth_tok_access_CODE999");
			assert.equal(dialogsSeen.length, 1);
			assert.equal(dialogsSeen[0].kind, "input");

			const authUrlNotif = client.notifications.find((n) => n.method === "oauth.auth_url");
			assert.ok(authUrlNotif);
			assert.ok(authUrlNotif.params.url.startsWith("https://mock.example.com/oauth/authorize"));

			// OAuth refresh
			const refreshedCreds = await client.call("provider.oauth_refresh", {
				provider: "mock-cloud",
				credentials: login.credentials,
			});
			assert.equal(refreshedCreds.credentials.access, "tok_access_CODE999_refreshed");
			assert.equal(refreshedCreds.credentials.extra.tenant, "acme");
			assert.equal(refreshedCreds.apiKey, "key_from_oauth_tok_access_CODE999_refreshed");

			// Authorize
			const authz = await client.call("provider.authorize", {
				provider: "mock-cloud",
				credentials: { oauth: refreshedCreds.credentials },
			});
			assert.equal(authz.apiKey, "key_from_oauth_tok_access_CODE999_refreshed");
			assert.equal(authz.headers.Authorization, "Bearer key_from_oauth_tok_access_CODE999_refreshed");
			assert.equal(authz.headers["x-custom-provider"], "yes");

			// Native Pi 1.12.0 Provider auth.oauth (select + auth_url + manual_code + refresh + toAuth)
			const nativeDesc = listed.providers.find((p) => p.id === "native-oauth-provider");
			assert.ok(nativeDesc);
			assert.equal(nativeDesc.hasOAuth, true);
			assert.equal(nativeDesc.oauthName, "Native SSO");
			assert.equal(nativeDesc.oauthIsSubscription, true);

			const natLogin = await client.call("provider.oauth_login", { provider: "native-oauth-provider" });
			assert.equal(natLogin.credentials.access, "nat_copy_CODE999");
			assert.equal(natLogin.apiKey, "native_key_nat_copy_CODE999");
			const natRefresh = await client.call("provider.oauth_refresh", {
				provider: "native-oauth-provider",
				credentials: natLogin.credentials,
			});
			assert.equal(natRefresh.credentials.access, "nat_copy_CODE999_r2");
			assert.equal(natRefresh.apiKey, "native_key_nat_copy_CODE999_r2");
			const natAuthz = await client.call("provider.authorize", {
				provider: "native-oauth-provider",
				credentials: { oauth: natRefresh.credentials },
			});
			assert.equal(natAuthz.apiKey, "native_key_nat_copy_CODE999_r2");
			assert.equal(natAuthz.headers["x-oauth-resolved"], "true");
			assert.equal(natAuthz.headers["x-native"], "1");

			// Verify zero plaintext secret files were written to instanceHome or tmpDir
			const instanceEntries = fs.readdirSync(instanceHome);
			assert.deepEqual(instanceEntries, []);

			// Custom streamSimple execution with per-request auth (default omits raw_event to avoid 2x frame overhead)
			const streamRes = await client.call("provider.stream_request", {
				streamId: "str-1",
				provider: "mock-cloud",
				api: "mock-cloud-api",
				model: { id: "mock-2", provider: "mock-cloud", api: "mock-cloud-api" },
				context: {
					systemPrompt: "Be helpful",
					messages: [
						{ role: "user", content: [{ type: "text", text: "hello" }, { type: "image", data: "aGVsbG8=", mimeType: "image/png" }] },
						{ role: "assistant", content: [{ type: "thinking", thinking: "plan" }, { type: "toolCall", id: "tc-1", name: "read", arguments: { path: "a.txt" } }] },
						{ role: "toolResult", toolCallId: "tc-1", toolName: "read", isError: false, content: [{ type: "text", text: "file-body" }] },
					],
					tools: [{ name: "read", description: "Read file", parameters: { type: "object", properties: { path: { type: "string" } }, required: ["path"] } }],
				},
				options: { apiKey: "req-secret-123" },
			});
			assert.equal(streamRes.streamId, "str-1");
			assert.equal(streamRes.stopReason, "stop");
			assert.equal(streamRes.message.content[0].text, "echo:req-secret-123");

			const chunks = client.notifications.filter(
				(n) => n.method === "provider.stream_chunk" && n.params.streamId === "str-1",
			);
			assert.ok(chunks.some((c) => c.params.event.type === "response_meta"));
			assert.ok(!chunks.some((c) => c.params.event.type === "raw_event"), "raw_event must not be emitted by default");
			assert.ok(chunks.some((c) => c.params.event.type === "text_delta" && c.params.event.delta === "echo:req-secret-123"));
			assert.ok(chunks.some((c) => c.params.event.type === "done"));

			// Opt-in includeRawEvents: true emits raw_event chunks
			const rawRes = await client.call("provider.stream_request", {
				streamId: "str-raw-1",
				provider: "mock-cloud",
				api: "mock-cloud-api",
				model: { id: "mock-2", provider: "mock-cloud", api: "mock-cloud-api" },
				context: {
					systemPrompt: "Be helpful",
					messages: [{ role: "user", content: "hello" }],
					tools: [],
				},
				includeRawEvents: true,
				options: { apiKey: "req-secret-123" },
			});
			assert.equal(rawRes.stopReason, "stop");
			const rawChunks = client.notifications.filter(
				(n) => n.method === "provider.stream_chunk" && n.params.streamId === "str-raw-1",
			);
			assert.ok(rawChunks.some((c) => c.params.event.type === "raw_event"));

			// Stream cancellation
			const slowPromise = client.call("provider.stream_request", {
				streamId: "str-cancel",
				provider: "mock-cloud",
				api: "mock-cloud-api",
				model: { id: "mock-2", provider: "mock-cloud", api: "mock-cloud-api" },
				context: { messages: [{ role: "user", content: "SLOW_STREAM" }] },
				options: { apiKey: "req-secret-123" },
			});
			await client.waitForNotification(
				(n) => n.method === "provider.stream_chunk" && n.params.streamId === "str-cancel" && n.params.event.type === "start",
			);
			client.notify("provider.stream_cancel", { streamId: "str-cancel" });
			const cancelRes = await slowPromise;
			assert.equal(cancelRes.stopReason, "aborted");
		} finally {
			const exit = await client.shutdown("quit");
			assert.equal(exit.code, 0);
		}
	});
});
