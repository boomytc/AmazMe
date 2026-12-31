import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { afterEach, describe, it } from "node:test";
import { getExamplesPath } from "@earendil-works/pi-coding-agent";
import { expandExtensionPaths } from "../src/loader.mjs";
import { HostRpcClient } from "./rpc_client.mjs";

const PI_EXAMPLES_DIR = process.env.PI_EXAMPLES_DIR || path.join(getExamplesPath(), "extensions");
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

describe("Pi 1.12.0 79-example compatibility gate (all 78 extensions + README.md)", () => {
	it("discovers and loads ALL 78 example extensions through JSON-RPC stdio session process with zero load errors", async () => {
		assert.ok(fs.existsSync(PI_EXAMPLES_DIR), `Pi examples directory missing: ${PI_EXAMPLES_DIR}`);
		const rawDirEntries = fs.readdirSync(PI_EXAMPLES_DIR);
		assert.equal(rawDirEntries.length, 79, `Expected 79 entries (78 extensions + README.md), got ${rawDirEntries.length}`);

		const expanded = expandExtensionPaths([PI_EXAMPLES_DIR], process.cwd());
		assert.equal(expanded.length, 78, `Expected 78 loadable example extensions, got ${expanded.length}`);

		const tmpDir = makeTempDir("picompat-gate-all-");
		const client = HostRpcClient.spawn({
			mode: "session",
			env: { HOME: tmpDir, PI_CODING_AGENT_DIR: path.join(tmpDir, "agent") },
		});

		try {
			await client.call("plugin.init", {
				protocolVersion: "1.0",
				hostVersion: "0.1.0",
				facet: "session",
				pluginId: "amazme.pi-compat",
				instanceHome: tmpDir,
				dataOwner: "amazme.pi-compat",
				grantedCapabilities: [
					"network:hosts",
					"fs:project",
					"approve:tools",
					"secrets:provider/*",
					"providers:register",
					"ui:dialogs",
					"ui:notify",
					"ui:views",
					"ui:editor",
					"session:read",
					"session:write",
					"host:exec",
				],
				config: {},
			});

			// Load all 78 extensions in batches to avoid tool/flag name collisions from masking individual load checks,
			// AND also verify every single extension individually in one session process by re-running session.init per batch.
			const batchSize = 20;
			let totalLoadedTools = 0;
			let totalLoadedCommands = 0;
			let totalLoadedHooks = 0;
			const allLoadErrors = [];

			for (let i = 0; i < expanded.length; i += batchSize) {
				const batch = expanded.slice(i, i + batchSize);
				const init = await client.call(
					"session.init",
					{
						sessionId: `gate-batch-${i}`,
						cwd: tmpDir,
						projectTrusted: true,
						activeTools: ["read", "bash", "edit", "write", "grep", "find", "ls"],
						hasUI: true,
						mode: "tui",
						viewport: { width: 100, height: 30 },
						extensions: batch,
						sessionSnapshot: {
							sessionId: `gate-batch-${i}`,
							cwd: tmpDir,
							entries: [],
							leafId: null,
							labels: {},
						},
					},
					30000,
				);
				assert.equal(init.ok, true);
				if (Array.isArray(init.loadErrors) && init.loadErrors.length > 0) {
					allLoadErrors.push(...init.loadErrors);
				}
				totalLoadedTools += init.tools.length;
				totalLoadedCommands += init.commands.length;
				totalLoadedHooks += init.hooks.length;
			}

			assert.deepEqual(allLoadErrors, [], `Extension load errors: ${JSON.stringify(allLoadErrors, null, 2)}`);
			assert.ok(totalLoadedTools >= 15, `Expected >= 15 tools across examples, got ${totalLoadedTools}`);
			assert.ok(totalLoadedCommands >= 30, `Expected >= 30 commands across examples, got ${totalLoadedCommands}`);
			assert.ok(totalLoadedHooks >= 20, `Expected >= 20 hooks across examples, got ${totalLoadedHooks}`);
		} finally {
			const exit = await client.shutdown("quit");
			assert.equal(exit.code, 0);
		}
	});

	it("exercises representative Pi examples end-to-end (tools, overrides, hooks, dialogs, ANSI rendering + keyboard input, providers, and two-process init)", async () => {
		const tmpDir = makeTempDir("picompat-gate-e2e-");
		fs.writeFileSync(path.join(tmpDir, "hello.txt"), "world-content\n", "utf8");
		fs.writeFileSync(path.join(tmpDir, ".env"), "SECRET=1\n", "utf8");

		const ext = (rel) => path.join(PI_EXAMPLES_DIR, rel);
		const sharedExtensions = [
			ext("custom-provider-anthropic"),
			ext("custom-provider-gitlab-duo"),
			ext("hello.ts"),
			ext("with-deps"),
			ext("tool-override.ts"),
			ext("permission-gate.ts"),
			ext("protected-paths.ts"),
			ext("input-transform.ts"),
			ext("pirate.ts"),
			ext("project-trust.ts"),
			ext("dynamic-resources"),
			ext("message-renderer.ts"),
			ext("custom-header.ts"),
			ext("custom-footer.ts"),
			ext("widget-placement.ts"),
			ext("question.ts"),
			ext("snake.ts"),
			ext("rpc-demo.ts"),
		];

		const env = { HOME: tmpDir, PI_CODING_AGENT_DIR: path.join(tmpDir, "agent") };

		// Two-process init: BOTH service and session processes load the same enabled extension set concurrently!
		const serviceClient = HostRpcClient.spawn({ mode: "service", env });
		const sessionClient = HostRpcClient.spawn({ mode: "session", env });

		let confirmDecision = false;
		sessionClient.onHostCallback("ui.dialog", async (params) => {
			if (params.kind === "confirm") return { confirmed: confirmDecision, cancelled: false };
			if (params.kind === "select") {
				if (Array.isArray(params.options) && params.options.includes("Yes") && params.options.includes("No")) {
					return { value: confirmDecision ? "Yes" : "No", cancelled: false };
				}
				return { value: params.options?.[0] ?? "", cancelled: false };
			}
			if (params.kind === "input") return { value: "demo-input", cancelled: false };
			return { cancelled: true };
		});

		try {
			const [svcInit, sessPluginInit] = await Promise.all([
				serviceClient.call("plugin.init", {
					protocolVersion: "1.0",
					hostVersion: "0.1.0",
					facet: "service",
					pluginId: "amazme.pi-compat",
					instanceHome: tmpDir,
					dataOwner: "amazme.pi-compat",
					grantedCapabilities: ["providers:register", "secrets:provider/*", "ui:dialogs", "ui:notify"],
					config: { cwd: tmpDir, extensions: sharedExtensions },
				}),
				sessionClient.call("plugin.init", {
					protocolVersion: "1.0",
					hostVersion: "0.1.0",
					facet: "session",
					pluginId: "amazme.pi-compat",
					instanceHome: tmpDir,
					dataOwner: "amazme.pi-compat",
					grantedCapabilities: [
						"approve:tools",
						"ui:dialogs",
						"ui:notify",
						"ui:views",
						"ui:editor",
						"session:read",
						"session:write",
						"host:exec",
					],
					config: { cwd: tmpDir, extensions: sharedExtensions },
				}),
			]);

			assert.equal(svcInit.loadErrors, undefined);
			assert.equal(sessPluginInit.facet, "session");

			// 1. Service facet provider registration (custom-provider-anthropic + custom-provider-gitlab-duo)
			const providerList = await serviceClient.call("provider.list", {});
			const anthropicCustom = providerList.providers.find((p) => p.id === "custom-anthropic");
			const gitlabDuo = providerList.providers.find((p) => p.id === "gitlab-duo");
			assert.ok(anthropicCustom, "custom-anthropic should be registered in service process");
			assert.equal(anthropicCustom.hasOAuth, true);
			assert.equal(anthropicCustom.hasCustomStream, true);
			assert.equal(anthropicCustom.models.length, 2);

			assert.ok(gitlabDuo, "gitlab-duo should be registered in service process");
			assert.equal(gitlabDuo.hasOAuth, true);
			assert.equal(gitlabDuo.hasCustomStream, true);
			assert.ok(gitlabDuo.models.length >= 5);

			const gitlabAuthz = await serviceClient.call("provider.authorize", {
				provider: "gitlab-duo",
				credentials: { oauth: { access: "glpat-test", refresh: "r", expires: 9999999999999 } },
			});
			assert.equal(gitlabAuthz.apiKey, "glpat-test");

			// 2. Session facet initialization
			const sessInit = await sessionClient.call("session.init", {
				sessionId: "gate-e2e",
				cwd: tmpDir,
				projectTrusted: true,
				model: { provider: "deepseek", id: "deepseek-chat", api: "openai-completions", contextWindow: 65536, maxTokens: 8192 },
				activeTools: ["read", "bash", "edit", "write"],
				hasUI: true,
				mode: "tui",
				viewport: { width: 100, height: 30 },
				sessionSnapshot: {
					sessionId: "gate-e2e",
					cwd: tmpDir,
					entries: [],
					leafId: null,
					labels: {},
				},
			});
			assert.equal(sessInit.ok, true);
			assert.equal(sessInit.loadErrors, undefined);

			// 3. hello.ts tool
			const helloRes = await sessionClient.call("tool.execute", {
				sessionId: "gate-e2e",
				toolCallId: "tc-hello",
				name: "hello",
				arguments: { name: "AmazMe" },
				cwd: tmpDir,
			});
			assert.equal(helloRes.isError, false);
			assert.ok(helloRes.content[0].text.includes("AmazMe"));

			// 4. with-deps tool (uses npm package `ms`)
			const durRes = await sessionClient.call("tool.execute", {
				sessionId: "gate-e2e",
				toolCallId: "tc-ms",
				name: "parse_duration",
				arguments: { duration: "2h" },
				cwd: tmpDir,
			});
			assert.equal(durRes.isError, false);
			assert.ok(durRes.content[0].text.includes("7200000"));

			// 5. tool-override.ts (overrides built-in `read`)
			const readSpec = sessInit.tools.find((t) => t.name === "read");
			assert.equal(readSpec.overridesBuiltin, true);
			const readAllowed = await sessionClient.call("tool.execute", {
				sessionId: "gate-e2e",
				toolCallId: "tc-read-ok",
				name: "read",
				arguments: { path: "hello.txt" },
				cwd: tmpDir,
			});
			assert.ok(readAllowed.content[0].text.includes("world-content"));
			const readBlocked = await sessionClient.call("tool.execute", {
				sessionId: "gate-e2e",
				toolCallId: "tc-read-env",
				name: "read",
				arguments: { path: ".env" },
				cwd: tmpDir,
			});
			assert.ok(readBlocked.content[0].text.includes("Access denied"));

			// 6. permission-gate.ts (confirm dialog -> block when false, allow when true)
			confirmDecision = false;
			const blockedBash = await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "tool_call",
				event: { toolCallId: "tc-rm", toolName: "bash", input: { command: "rm -rf /tmp/foo" } },
			});
			assert.equal(blockedBash.block, true);

			confirmDecision = true;
			const allowedBash = await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "tool_call",
				event: { toolCallId: "tc-rm2", toolName: "bash", input: { command: "rm -rf /tmp/foo" } },
			});
			assert.notEqual(allowedBash.block, true);

			// 7. protected-paths.ts
			const blockedWrite = await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "tool_call",
				event: { toolCallId: "tc-w", toolName: "write", input: { path: ".env", content: "x" } },
			});
			assert.equal(blockedWrite.block, true);

			// 8. input-transform.ts
			const transformed = await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "input",
				event: { text: "?quick hello", source: "interactive" },
			});
			assert.equal(transformed.action, "transform");
			assert.ok(transformed.text.includes("hello"));

			// 9. pirate.ts (command toggles pirate mode -> before_agent_start modifies systemPrompt)
			await sessionClient.call("command.execute", { sessionId: "gate-e2e", name: "pirate", args: "", cwd: tmpDir });
			const pirateStart = await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "before_agent_start",
				event: { prompt: "hi", systemPrompt: "Base" },
			});
			assert.ok(pirateStart.systemPrompt?.toLowerCase().includes("pirate"));

			// 10. dynamic-resources (resources_discover)
			const discovered = await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "resources_discover",
				event: { cwd: tmpDir, reason: "startup" },
			});
			assert.ok(discovered.skillPaths.some((p) => p.endsWith("SKILL.md")));

			// 11. custom-header.ts (session_start -> setHeader ANSI panel) & custom-footer.ts & widget-placement.ts
			await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "session_start",
				event: { reason: "startup" },
			});
			const headerUpdate = await sessionClient.waitForCallback(
				(c) => c.method === "ui.view_update" && c.params.slot === "session.header" && c.params.node?.kind === "ansi_panel",
			);
			assert.ok(headerUpdate.params.node.lines.length >= 6);

			await sessionClient.call("command.execute", { sessionId: "gate-e2e", name: "footer", args: "", cwd: tmpDir });
			const footerUpdate = await sessionClient.waitForCallback(
				(c) => c.method === "ui.view_update" && c.params.slot === "composer.footer" && c.params.node?.kind === "ansi_panel",
			);
			assert.ok(footerUpdate.params.node.lines[0].includes("deepseek-chat"));

			// 12. message-renderer.ts
			await sessionClient.call("command.execute", { sessionId: "gate-e2e", name: "status", args: "warn disk low", cwd: tmpDir });
			const renderedMsg = await sessionClient.call("render.message", {
				sessionId: "gate-e2e",
				customType: "status-update",
				message: {
					role: "custom",
					customType: "status-update",
					content: "disk low",
					display: true,
					details: { level: "warn", timestamp: Date.now() },
					timestamp: Date.now(),
				},
				width: 80,
				expanded: true,
			});
			assert.equal(renderedMsg.view.kind, "ansi_panel");
			assert.ok(renderedMsg.view.lines.join("\n").includes("disk low"));

			// 13. question.ts (interactive ctx.ui.custom() ANSI panel + keyboard input Enter selects first option!)
			const questionPromise = sessionClient.call("tool.execute", {
				sessionId: "gate-e2e",
				toolCallId: "tc-q",
				name: "question",
				arguments: {
					question: "Choose a fruit?",
					options: [{ label: "Apple" }, { label: "Banana" }],
				},
				cwd: tmpDir,
			});
			const questionPanel = await sessionClient.waitForCallback(
				(c) =>
					c.method === "ui.view_update" &&
					c.params.slot === "composer.below" &&
					c.params.node?.kind === "ansi_panel" &&
					c.params.node?.interactive === true,
			);
			assert.ok(questionPanel.params.node.lines.join("\n").includes("Choose a fruit?"));
			await sessionClient.call("ui.event", {
				sessionId: "gate-e2e",
				slot: "composer.below",
				viewId: questionPanel.params.viewId,
				kind: "ansi_key",
				data: "\r",
			});
			const qResult = await questionPromise;
			assert.equal(qResult.isError, false);
			assert.ok(qResult.content[0].text.includes("Apple"));

			// 14. Exercise rpc-demo.ts commands (/rpc-input, /rpc-prefill) and session_before_switch confirm cancel
			await sessionClient.call("command.execute", { sessionId: "gate-e2e", name: "rpc-input", args: "", cwd: tmpDir });
			await sessionClient.call("command.execute", { sessionId: "gate-e2e", name: "rpc-prefill", args: "hello prefill", cwd: tmpDir });
			assert.ok(sessionClient.hostCallbacks.some((c) => c.method === "ui.editor_text" && c.params.action === "set"));
			assert.ok(sessionClient.hostCallbacks.some((c) => c.method === "ui.title" && c.params.title === "pi RPC Demo"));
			assert.ok(sessionClient.hostCallbacks.some((c) => c.method === "ui.view_update" && c.params.viewId === "widget:rpc-demo"));

			confirmDecision = false;
			const switchCancel = await sessionClient.call("session.hook", {
				sessionId: "gate-e2e",
				hook: "session_before_switch",
				event: { reason: "new" },
			});
			assert.equal(switchCancel.cancel, true);

			// 15. Exercise snake.ts interactive ANSI game via ctx.ui.custom() + keyboard 'q' exit
			const snakePromise = sessionClient.call("command.execute", { sessionId: "gate-e2e", name: "snake", args: "", cwd: tmpDir });
			const snakePanel = await sessionClient.waitForCallback(
				(c) =>
					c.method === "ui.view_update" &&
					c.params.slot === "composer.below" &&
					c.params.node?.kind === "ansi_panel" &&
					c.params.node?.interactive === true &&
					c.params.node?.lines.join("\n").includes("SNAKE"),
			);
			assert.ok(snakePanel.params.node.rows >= 15);
			await sessionClient.call("ui.event", {
				sessionId: "gate-e2e",
				slot: "composer.below",
				viewId: snakePanel.params.viewId,
				kind: "ansi_key",
				data: "q",
			});
			await snakePromise;
		} finally {
			const [svcExit, sessExit] = await Promise.all([
				serviceClient.shutdown("quit"),
				sessionClient.shutdown("quit"),
			]);
			assert.equal(svcExit.code, 0);
			assert.equal(sessExit.code, 0);
		}
	});
});
