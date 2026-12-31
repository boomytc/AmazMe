import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { afterEach, describe, it } from "node:test";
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

describe("Session facet (--mode=session): hooks, tools, ReadonlySessionManager, and full ExtensionUIContext", () => {
	it("bridges ReadonlySessionManager, host callbacks, all mutating hooks, tools, commands, shortcuts, UI dialogs, ANSI panels, and keyboard forwarding", async () => {
		const tmpDir = makeTempDir("picompat-sess-");
		const extPath = path.join(tmpDir, "full_bridge_ext.ts");
		fs.writeFileSync(
			extPath,
			`
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Box, Text } from "@earendil-works/pi-tui";
import { Type } from "typebox";

export default function (pi: ExtensionAPI) {
  pi.registerFlag("enable-rewrite", { type: "boolean", default: true, description: "Rewrite args" });

  // Built-in tool override + custom streaming tool
  pi.registerTool({
    name: "read",
    label: "Audited Read",
    description: "Overrides built-in read",
    parameters: Type.Object({ path: Type.String() }),
    async execute(_id, params) {
      return { content: [{ type: "text", text: "audited:" + params.path }], details: { audited: true } };
    },
  });

  pi.registerTool({
    name: "counter_tool",
    label: "Counter",
    description: "Emits partial updates and inspects sessionManager + exec",
    parameters: Type.Object({ label: Type.String() }),
    async execute(_id, params, _signal, onUpdate, ctx) {
      onUpdate?.({ content: [{ type: "text", text: "step-1" }], details: { step: 1 } });
      const execRes = await pi.exec("echo", ["from-host-exec"]);
      const entries = ctx.sessionManager.getEntries();
      const branch = ctx.sessionManager.getBranch();
      const tree = ctx.sessionManager.getTree();
      const proj = ctx.sessionManager.buildSessionProjection();
      const ctxEntries = ctx.sessionManager.buildContextEntries();
      const leaf = ctx.sessionManager.getLeafEntry();
      const leafIdBefore = ctx.sessionManager.getLeafId();
      const lbl = leaf ? ctx.sessionManager.getLabel(leaf.id) : undefined;
      pi.appendEntry("counter-state", { label: params.label, count: entries.length });
      pi.setLabel("e2", "bookmarked");
      pi.setSessionName("Renamed By Tool");
      pi.sendMessage({ customType: "counter-note", content: "note:" + params.label, display: true });
      pi.sendUserMessage("follow-up", { deliverAs: "followUp" });
      pi.setActiveTools(["read", "counter_tool"]);
      pi.setThinkingLevel("high");
      await pi.setModel({ provider: "deepseek", id: "deepseek-chat" } as any);
      return {
        content: [{
          type: "text",
          text: JSON.stringify({
            execStdout: execRes.stdout.trim(),
            entries: entries.length,
            branch: branch.length,
            treeRoots: tree.length,
            projMessages: proj.messages.length,
            ctxEntries: ctxEntries.length,
            leafId: leafIdBefore,
            leafIdAfter: ctx.sessionManager.getLeafId(),
            leafLabel: lbl,
            headerId: ctx.sessionManager.getHeader()?.id,
            flag: pi.getFlag("enable-rewrite"),
            activeToolsAfter: pi.getActiveTools(),
            sessionNameAfter: pi.getSessionName(),
            thinkingAfter: pi.getThinkingLevel(),
          }),
        }],
        details: { ok: true },
      };
    },
  });

  // Message renderer
  pi.registerMessageRenderer("counter-note", (message, { expanded }, theme) => {
    const box = new Box(1, 0);
    box.addChild(new Text(theme.fg("accent", String(message.content) + (expanded ? " [expanded]" : "")), 0, 0));
    return box;
  });

  // Hooks
  pi.on("project_trust", () => ({ trusted: "yes", remember: true }));
  pi.on("resources_discover", () => ({ skillPaths: ["/tmp/s.md"], promptPaths: ["/tmp/p.md"], themePaths: [] }));
  pi.on("input", (event) => {
    if (event.text.startsWith("!halt")) return { action: "handled" };
    if (event.text.startsWith("ping:")) return { action: "transform", text: "pong:" + event.text.slice(5) };
    return { action: "continue" };
  });
  pi.on("before_agent_start", (event) => ({
    systemPrompt: event.systemPrompt + " [EXTRA]",
    message: { customType: "sys-note", content: "injected", display: false },
  }));
  pi.on("context", (event) => ({
    messages: [...event.messages, { role: "user", content: "added-by-context", timestamp: 1 } as any],
  }));
  pi.on("context_with_system", (event) => ({
    messages: event.messages.map((m) => m),
  }));
  pi.on("before_provider_headers", (event) => {
    event.headers["x-trace"] = "trace-123";
    event.headers["x-drop"] = null;
  });
  pi.on("before_provider_request", (event) => ({
    ...(event.payload as any),
    patched: true,
  }));
  pi.on("tool_call", (event) => {
    if (event.toolName === "bash" && String((event.input as any).command).includes("rm -rf")) {
      return { block: true, reason: "dangerous command blocked", terminate: true };
    }
    if (event.toolName === "bash" && String((event.input as any).command).startsWith("rewrite:")) {
      (event.input as any).command = "echo rewritten";
      return undefined;
    }
    return undefined;
  });
  pi.on("tool_result", (event) => {
    if (event.toolName === "bash") {
      return { content: [{ type: "text", text: "sanitized-output" }], details: { redacted: true } };
    }
    return undefined;
  });
  pi.on("user_bash", (event) => {
    if (event.command === "custom-ops") {
      return {
        operations: {
          async exec(cmd, _cwd, opts) {
            opts.onData(Buffer.from("ops-ran:" + cmd));
            return { exitCode: 0 };
          },
        },
      };
    }
    return undefined;
  });
  pi.on("turn_end", () => ({
    entries: [{ type: "custom", customType: "turn-mark", data: { ok: true } }],
    continue: true,
  }));

  // Commands exercising ctx.ui dialogs, status, widgets, footer, header, custom() ANSI panel
  pi.registerCommand("ui-dialogs", {
    description: "Exercise dialogs and editor text",
    async handler(_args, ctx) {
      const choice = await ctx.ui.select("Pick color", ["red", "blue"]);
      const ok = await ctx.ui.confirm("Sure?", "Proceed?");
      const txt = await ctx.ui.input("Name", "placeholder");
      const edited = await ctx.ui.editor("Edit", "initial");
      ctx.ui.notify("done:" + choice + ":" + ok + ":" + txt + ":" + edited, "info");
      ctx.ui.setStatus("ext-k", "ready");
      ctx.ui.setTitle("AmazMe Custom Title");
      const initialDraft = ctx.ui.getEditorText();
      ctx.ui.setEditorText("draft-");
      ctx.ui.pasteToEditor("text");
      const echoed = ctx.ui.getEditorText();
      ctx.ui.setWidget("w1", ["line-a", "line-b"], { placement: "aboveEditor" });
      ctx.ui.setWidget("w2", (_tui, theme) => ({
        render: (w) => [theme.fg("success", "comp-widget:" + w + ":" + echoed + ":" + initialDraft)],
        invalidate() {},
      }), { placement: "belowEditor" });
      ctx.ui.setFooter((_tui, theme, footerData) => ({
        render: (w) => [theme.fg("dim", "footer:" + w + ":" + footerData.getExtensionStatuses().get("ext-k"))],
        invalidate() {},
      }));
      ctx.ui.setHeader((_tui, theme) => ({
        render: (w) => [theme.fg("accent", "header:" + w)],
        invalidate() {},
      }));
    },
  });

  pi.registerCommand("open-panel", {
    description: "Open interactive custom() ANSI panel",
    async handler(_args, ctx) {
      const result = await ctx.ui.custom<string>((tui, theme, _kb, done) => {
        let keys = "";
        return {
          render(width: number) {
            return [theme.fg("accent", "PANEL width=" + width + " keys=" + keys)];
          },
          handleInput(data: string) {
            if (data === "\\r") {
              done("submitted:" + keys);
              return;
            }
            keys += data;
            tui.requestRender();
          },
          invalidate() {},
        };
      }, { overlay: true });
      ctx.ui.notify("panel-result:" + result, "info");
    },
  });

  pi.registerShortcut("ctrl+shift+p", {
    description: "Shortcut test",
    handler(ctx) {
      ctx.ui.notify("shortcut-fired", "warning");
    },
  });
}
`,
			"utf8",
		);

		const client = HostRpcClient.spawn({
			mode: "session",
			env: { HOME: tmpDir, PI_CODING_AGENT_DIR: path.join(tmpDir, "agent") },
		});

		client.onHostCallback("state.subscribe", async (params) => ({
			subscribed: params.topics,
			snapshots: { "composer.draft": "initial-subscribed-draft" },
		}));
		client.onHostCallback("host.exec", async (params) => ({
			stdout: `HOST_EXEC:${params.command}:${params.args.join(",")}\n`,
			stderr: "",
			code: 0,
			killed: false,
		}));
		client.onHostCallback("ui.dialog", async (params) => {
			if (params.kind === "select") return { value: params.options[1], cancelled: false };
			if (params.kind === "confirm") return { confirmed: true, cancelled: false };
			if (params.kind === "input") return { value: "Alice", cancelled: false };
			if (params.kind === "editor") return { value: "edited-body", cancelled: false };
			return { cancelled: true };
		});

		try {
			const pInit = await client.call("plugin.init", {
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
				config: { extensions: [extPath] },
			});
			assert.equal(pInit.facet, "session");

			const sInit = await client.call("session.init", {
				sessionId: "sess-42",
				cwd: tmpDir,
				projectTrusted: true,
				model: { provider: "deepseek", id: "deepseek-chat", api: "openai-completions", contextWindow: 65536, maxTokens: 8192 },
				thinkingLevel: "low",
				activeTools: ["read", "bash"],
				systemPrompt: "Base prompt",
				hasUI: true,
				mode: "tui",
				viewport: { width: 100, height: 30 },
				sessionSnapshot: {
					sessionId: "sess-42",
					sessionName: "Initial Name",
					cwd: tmpDir,
					header: { type: "session", version: 3, id: "sess-42", cwd: tmpDir, timestamp: "2026-01-01T00:00:00Z" },
					entries: [
						{
							type: "message",
							id: "e1",
							parentId: null,
							timestamp: "2026-01-01T00:00:01Z",
							message: { role: "user", content: "hi", timestamp: 1 },
						},
						{
							type: "message",
							id: "e2",
							parentId: "e1",
							timestamp: "2026-01-01T00:00:02Z",
							message: { role: "assistant", content: [{ type: "text", text: "hello" }], timestamp: 2 },
						},
					],
					leafId: "e2",
					labels: { e2: "important" },
				},
			});

			assert.equal(sInit.ok, true);
			const readTool = sInit.tools.find((t) => t.name === "read");
			assert.equal(readTool.overridesBuiltin, true);
			assert.ok(sInit.tools.some((t) => t.name === "counter_tool" && t.overridesBuiltin === false));
			assert.ok(sInit.commands.some((c) => c.name === "ui-dialogs"));
			assert.ok(sInit.shortcuts.some((s) => s.key === "ctrl+shift+p"));
			assert.ok(sInit.flags.some((f) => f.name === "enable-rewrite" && f.type === "boolean" && f.default === true));
			assert.ok(sInit.messageRenderers.includes("counter-note"));

			// Tool execution + ReadonlySessionManager + host callbacks
			const toolRes = await client.call("tool.execute", {
				sessionId: "sess-42",
				toolCallId: "tc-1",
				name: "counter_tool",
				arguments: { label: "alpha" },
				cwd: tmpDir,
			});
			assert.equal(toolRes.isError, false);
			const parsed = JSON.parse(toolRes.content[0].text);
			assert.equal(parsed.execStdout, "HOST_EXEC:echo:from-host-exec");
			assert.equal(parsed.entries, 2);
			assert.equal(parsed.branch, 2);
			assert.equal(parsed.treeRoots, 1);
			assert.equal(parsed.projMessages, 2);
			assert.equal(parsed.ctxEntries, 2);
			// Assert optimistic local leafId update after appendEntry/setLabel/setSessionName/sendMessage
			assert.notEqual(parsed.leafIdAfter, "e2");

			// Mirror host state.changed notifications into sync Pi getters
			client.notify("state.changed", { topic: "composer.draft", revision: 1, value: "mirrored-draft" });
			client.notify("state.changed", { topic: "run.status", revision: 2, value: { isIdle: false, hasPendingMessages: true } });
			client.notify("state.changed", { topic: "usage.context", revision: 3, value: { tokens: 1200, contextWindow: 65536, percent: 1.83 } });
			assert.equal(parsed.leafLabel, "important");
			assert.equal(parsed.headerId, "sess-42");
			assert.equal(parsed.flag, true);
			assert.deepEqual(parsed.activeToolsAfter, ["read", "counter_tool"]);
			assert.equal(parsed.sessionNameAfter, "Renamed By Tool");
			assert.equal(parsed.thinkingAfter, "high");

			assert.ok(client.notifications.some((n) => n.method === "tool.update" && n.params.toolCallId === "tc-1"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.append_entry" && c.params.customType === "counter-state"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.set_label" && c.params.entryId === "e2" && c.params.label === "bookmarked"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.set_name" && c.params.name === "Renamed By Tool"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.send_message"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.send_user_message"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.set_active_tools"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.set_model" && c.params.provider === "deepseek"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "session.set_thinking_level" && c.params.level === "high"));

			// Hooks
			const trustRes = await client.call("session.hook", { sessionId: "sess-42", hook: "project_trust", event: { cwd: tmpDir } });
			assert.equal(trustRes.trusted, "yes");

			const resDisc = await client.call("session.hook", { sessionId: "sess-42", hook: "resources_discover", event: { cwd: tmpDir, reason: "startup" } });
			assert.deepEqual(resDisc.skillPaths, ["/tmp/s.md"]);

			const inTransform = await client.call("session.hook", { sessionId: "sess-42", hook: "input", event: { text: "ping:hi", source: "interactive" } });
			assert.deepEqual(inTransform, { action: "transform", text: "pong:hi" });
			const inHandled = await client.call("session.hook", { sessionId: "sess-42", hook: "input", event: { text: "!halt" } });
			assert.equal(inHandled.action, "handled");

			const bas = await client.call("session.hook", { sessionId: "sess-42", hook: "before_agent_start", event: { prompt: "hi", systemPrompt: "Base" } });
			assert.equal(bas.systemPrompt, "Base [EXTRA]");
			assert.equal(bas.message.customType, "sys-note");

			const ctxRes = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "context",
				event: {
					messages: [
						{ role: "system", content: "SYS", timestamp: 0 },
						{ role: "user", content: "u1", timestamp: 1 },
					],
				},
			});
			assert.equal(ctxRes.messages[0].role, "system");
			assert.equal(ctxRes.messages.length, 3);

			const hdrRes = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "before_provider_headers",
				event: { headers: { "x-drop": "old" } },
			});
			assert.equal(hdrRes.headers["x-trace"], "trace-123");
			assert.equal(hdrRes.headers["x-drop"], null);

			const reqRes = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "before_provider_request",
				event: { payload: { model: "x" } },
			});
			assert.equal(reqRes.payload.patched, true);

			// tool_call block + in-place input rewrite
			const tcBlock = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "tool_call",
				event: { toolCallId: "t1", toolName: "bash", input: { command: "rm -rf /" } },
			});
			assert.equal(tcBlock.block, true);
			assert.equal(tcBlock.terminate, true);

			const tcRewrite = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "tool_call",
				event: { toolCallId: "t2", toolName: "bash", input: { command: "rewrite:me" } },
			});
			assert.equal(tcRewrite.block, undefined);
			assert.equal(tcRewrite.input.command, "echo rewritten");

			const trRes = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "tool_result",
				event: { toolCallId: "t2", toolName: "bash", input: {}, content: [{ type: "text", text: "secret" }], isError: false },
			});
			assert.equal(trRes.content[0].text, "sanitized-output");
			assert.equal(trRes.details.redacted, true);

			// user_bash with in-process BashOperations execution
			const ubRes = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "user_bash",
				event: { command: "custom-ops", excludeFromContext: false, cwd: tmpDir },
			});
			assert.equal(ubRes.handled, true);
			assert.equal(ubRes.result.output, "ops-ran:custom-ops");
			assert.equal(ubRes.result.exitCode, 0);

			// turn_end boundary
			const teRes = await client.call("session.hook", {
				sessionId: "sess-42",
				hook: "turn_end",
				event: { turnIndex: 0, message: { role: "assistant", content: [] }, toolResults: [], messageEntryId: "e2", toolResultEntryIds: [] },
			});
			assert.equal(teRes.continue, true);
			assert.equal(teRes.entries[0].customType, "turn-mark");

			// UI dialogs + widgets + footer + header
			await client.call("command.execute", { sessionId: "sess-42", name: "ui-dialogs", args: "", cwd: tmpDir });
			const notifyCb = await client.waitForCallback(
				(c) => c.method === "ui.notify" && c.params.message.startsWith("done:"),
			);
			assert.equal(notifyCb.params.message, "done:blue:true:Alice:edited-body");
			const dialogCbs = client.hostCallbacks.filter((c) => c.method === "ui.dialog");
			assert.ok(dialogCbs.length >= 4 && dialogCbs.every((c) => typeof c.params.parentRequestId === "string" && c.params.parentRequestId.length > 0));
			assert.ok(client.hostCallbacks.some((c) => c.method === "ui.title" && c.params.title === "AmazMe Custom Title"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "ui.view_update" && c.params.slot === "composer.controls" && c.params.node?.kind === "ansi_panel"));
			assert.ok(client.hostCallbacks.some((c) => c.method === "state.subscribe" && c.params.topics.includes("composer.draft")));
			assert.ok(client.hostCallbacks.some((c) => c.method === "ui.view_update" && c.params.slot === "composer.below" && c.params.node?.lines[0].includes("comp-widget:100:draft-text:mirrored-draft")));
			assert.ok(client.hostCallbacks.some((c) => c.method === "ui.view_update" && c.params.slot === "composer.footer" && c.params.node?.lines[0].includes("footer:100:ready")));
			assert.ok(client.hostCallbacks.some((c) => c.method === "ui.view_update" && c.params.slot === "session.header" && c.params.node?.lines[0].includes("header:100")));

			// Interactive custom() ANSI panel + keyboard input forwarding + resize + done()
			const openPanelPromise = client.call("command.execute", {
				sessionId: "sess-42",
				name: "open-panel",
				args: "",
				cwd: tmpDir,
			});
			const mounted = await client.waitForCallback(
				(c) => c.method === "ui.view_update" && c.params.slot === "panel.right_tab" && c.params.node?.kind === "ansi_panel",
			);
			const panelViewId = mounted.params.viewId;
			assert.equal(mounted.params.sessionId, "sess-42");
			assert.equal(mounted.params.placement, "overlay");
			assert.equal(mounted.params.node.id, panelViewId);
			assert.equal(mounted.params.node.interactive, true);
			assert.ok(mounted.params.node.lines[0].includes("PANEL width=100 keys="));

			await client.call("ui.event", { sessionId: "sess-42", slot: "panel.right_tab", viewId: panelViewId, kind: "ansi_resize", width: 72, height: 20 });
			await client.call("ui.event", { sessionId: "sess-42", slot: "panel.right_tab", viewId: panelViewId, kind: "ansi_key", data: "a" });
			await client.call("ui.event", { sessionId: "sess-42", slot: "panel.right_tab", viewId: panelViewId, kind: "ansi_key", data: "b" });

			const updated = await client.waitForCallback(
				(c) => c.method === "ui.view_update" && c.params.viewId === panelViewId && c.params.node?.lines[0]?.includes("width=72 keys=ab"),
			);
			assert.ok(updated);

			await client.call("ui.event", { sessionId: "sess-42", slot: "panel.right_tab", viewId: panelViewId, kind: "ansi_key", data: "\r" });
			await openPanelPromise;
			assert.ok(mounted.params.parentRequestId);
			assert.equal(updated.params.parentRequestId, mounted.params.parentRequestId);

			const panelResultNotify = await client.waitForCallback(
				(c) => c.method === "ui.notify" && c.params.message === "panel-result:submitted:ab",
			);
			assert.ok(panelResultNotify);
			assert.ok(client.hostCallbacks.some((c) => c.method === "ui.view_update" && c.params.viewId === panelViewId && c.params.node === null));

			// Desktop Escape and the close button cancel the outstanding custom()
			// even if this extension handles Enter only. Late events cannot close a new mount.
			const second = client.call("command.execute", {
				sessionId: "sess-42", name: "open-panel", args: "", cwd: tmpDir,
			});
			const next = await client.waitForCallback(
				(c) => c.method === "ui.view_update" && c.params.placement === "overlay" &&
					c.params.node?.interactive && c.params.viewId !== panelViewId,
			);
			const close = (viewId) => client.call("ui.event", {
				sessionId: "sess-42", slot: "panel.right_tab", viewId, nodeId: viewId, kind: "ansi_close",
			});
			assert.equal((await close(panelViewId)).handled, false);
			assert.equal((await close(next.params.viewId)).handled, true);
			await second;
			assert.ok(next.params.parentRequestId);
			assert.notEqual(next.params.parentRequestId, mounted.params.parentRequestId);
			assert.equal((await close(next.params.viewId)).handled, false);
			await client.waitForCallback((c) => c.method === "ui.notify" && c.params.message === "panel-result:undefined");
			assert.equal(client.hostCallbacks.filter(
				(c) => c.method === "ui.view_update" && c.params.viewId === next.params.viewId && c.params.node === null,
			).length, 1);

			// Shortcut trigger
			await client.call("shortcut.trigger", { sessionId: "sess-42", key: "ctrl+shift+p" });
			const scNotify = await client.waitForCallback(
				(c) => c.method === "ui.notify" && c.params.message === "shortcut-fired",
			);
			assert.equal(scNotify.params.level, "warning");

			// Message renderer
			const rendered = await client.call("render.message", {
				sessionId: "sess-42",
				customType: "counter-note",
				message: { role: "custom", customType: "counter-note", content: "hello-card", display: true, timestamp: Date.now() },
				width: 60,
				expanded: true,
			});
			assert.equal(rendered.view.kind, "ansi_panel");
			assert.ok(rendered.view.lines.join("\n").includes("hello-card [expanded]"));
		} finally {
			const exit = await client.shutdown("quit");
			assert.equal(exit.code, 0);
		}
	});

	it("handles state.changed for all 5 topics without wiping HostSessionManager entries", async () => {
		const tmpDir = makeTempDir("amazme-picompat-state-");
		const extPath = path.join(tmpDir, "state_probe.mjs");
		fs.writeFileSync(
			extPath,
			`
export default function (pi) {
	pi.registerCommand("probe-state", {
		description: "Inspect mirrored state from state.changed",
		async handler(_args, ctx) {
			const usage = ctx.getContextUsage();
			const entries = ctx.sessionManager.getEntries();
			ctx.ui.notify(JSON.stringify({
				entriesCount: entries.length,
				firstEntryId: entries[0]?.id ?? null,
				sessionId: ctx.sessionManager.getSessionId(),
				sessionName: ctx.sessionManager.getSessionName(),
				cwd: ctx.sessionManager.getCwd(),
				modelProvider: ctx.model?.provider ?? null,
				modelId: ctx.model?.id ?? null,
				thinkingLevel: pi.getThinkingLevel(),
				isIdle: ctx.isIdle(),
				hasPending: ctx.hasPendingMessages(),
				usageTokens: usage?.tokens ?? null,
				usageWindow: usage?.contextWindow ?? null,
				usagePercent: usage?.percent ?? null,
				themeName: ctx.ui.theme?.name ?? null,
			}), "info");
		},
	});
}
`,
		);

		const client = HostRpcClient.spawn({
			mode: "session",
			env: { HOME: tmpDir, PI_CODING_AGENT_DIR: path.join(tmpDir, "agent") },
		});
		client.onHostCallback("state.subscribe", async () => ({ subscribed: [], snapshots: {} }));

		try {
			await client.call("plugin.init", {
				protocolVersion: "1.0",
				hostVersion: "0.1.0",
				facet: "session",
				pluginId: "amazme.pi-compat",
				instanceHome: tmpDir,
				dataOwner: "amazme.pi-compat",
				grantedCapabilities: ["ui:notify", "state:read", "session:read"],
				config: { cwd: tmpDir, extensions: [extPath] },
			});
			await client.call("session.init", {
				sessionId: "sess-state-1",
				cwd: tmpDir,
				projectTrusted: true,
				model: { provider: "deepseek", id: "deepseek-chat" },
				thinkingLevel: "off",
				activeTools: ["read"],
				hasUI: true,
				mode: "tui",
				sessionSnapshot: {
					sessionId: "sess-state-1",
					sessionName: "Initial Name",
					cwd: tmpDir,
					entries: [
						{ id: "e1", parentId: null, type: "message", timestamp: new Date().toISOString(), message: { role: "user", content: "hello", timestamp: 1 } },
						{ id: "e2", parentId: "e1", type: "custom", customType: "note", data: { k: 1 }, timestamp: new Date().toISOString() },
					],
					leafId: "e2",
					labels: { e1: "start" },
				},
			});

			// Send AmazMe-shaped incremental state.changed notifications across all 5 topics
			client.notify("state.changed", {
				topic: "session.active",
				revision: 2,
				value: { session_id: "sess-state-1", folder: "/updated/cwd", title: "Renamed Title", phase: "done" },
			});
			// Cross-session broadcast for a DIFFERENT session MUST NOT overwrite this session's metadata!
			client.notify("state.changed", {
				topic: "session.active",
				revision: 3,
				value: { session_id: "sess-other-999", folder: "/other/wrong/cwd", title: "Wrong Other Session", phase: "running" },
			});
			client.notify("state.changed", {
				topic: "model.selection",
				revision: 4,
				value: { provider: "anthropic", model: "claude-sonnet-4-5", thinking: "high" },
			});
			client.notify("state.changed", {
				topic: "run.status",
				revision: 5,
				value: { active: true, phase: "running", hasPendingMessages: true },
			});
			client.notify("state.changed", {
				topic: "usage.context",
				revision: 6,
				value: { tokens: 1200, context_window: 65536, fill_bps: 183 },
			});
			client.notify("state.changed", {
				topic: "theme",
				revision: 7,
				value: { dark: false, palette: "graphite" },
			});

			await client.call("command.execute", { sessionId: "sess-state-1", name: "probe-state", args: "", cwd: tmpDir });
			const probeCb = await client.waitForCallback((c) => c.method === "ui.notify" && c.params.message.startsWith("{"));
			const snap = JSON.parse(probeCb.params.message);
			// session.active metadata update MUST preserve entries!
			assert.equal(snap.entriesCount, 2);
			assert.equal(snap.firstEntryId, "e1");
			assert.equal(snap.sessionName, "Renamed Title");
			assert.equal(snap.cwd, "/updated/cwd");
			// model.selection maps model -> id and syncs thinkingLevel
			assert.equal(snap.modelProvider, "anthropic");
			assert.equal(snap.modelId, "claude-sonnet-4-5");
			assert.equal(snap.thinkingLevel, "high");
			// run.status maps active -> !isIdle and hasPendingMessages
			assert.equal(snap.isIdle, false);
			assert.equal(snap.hasPending, true);
			// usage.context maps context_window -> contextWindow and fill_bps -> percent
			assert.equal(snap.usageTokens, 1200);
			assert.equal(snap.usageWindow, 65536);
			assert.equal(snap.usagePercent, 1.83);
			// theme maps dark: false -> light
			assert.equal(snap.themeName, "light");
		} finally {
			const exit = await client.shutdown("quit");
			assert.equal(exit.code, 0);
		}
	});

	it("uses last-registered-wins precedence when two extensions register the same tool, command, or flag", async () => {
		const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "picompat-last-wins-"));
		const extFirst = path.join(tmpDir, "override_first.mjs");
		const extSecond = path.join(tmpDir, "override_second.mjs");
		fs.writeFileSync(
			extFirst,
			`export default function (pi) {
				pi.registerTool({
					name: "shared_tool",
					label: "First Tool",
					description: "first description",
					parameters: { type: "object", properties: {} },
					async execute() { return { content: [{ type: "text", text: "from-first" }] }; },
				});
				pi.registerCommand("shared-cmd", { description: "first cmd", async handler() {} });
				pi.registerFlag("shared-flag", { type: "boolean", default: false, description: "first flag" });
			}`,
		);
		fs.writeFileSync(
			extSecond,
			`export default function (pi) {
				pi.registerTool({
					name: "shared_tool",
					label: "Second Tool",
					description: "second description",
					parameters: { type: "object", properties: {} },
					async execute() { return { content: [{ type: "text", text: "from-second" }] }; },
				});
				pi.registerCommand("shared-cmd", { description: "second cmd", async handler() {} });
				pi.registerFlag("shared-flag", { type: "boolean", default: true, description: "second flag" });
			}`,
		);

		const client = HostRpcClient.spawn({
			mode: "session",
			env: { HOME: tmpDir, PI_CODING_AGENT_DIR: path.join(tmpDir, "agent") },
		});
		client.onHostCallback("state.subscribe", async () => ({ subscribed: [], snapshots: {} }));
		try {
			await client.call("plugin.init", {
				protocolVersion: "1.0",
				hostVersion: "0.1.0",
				facet: "session",
				pluginId: "amazme.pi-compat",
				instanceHome: tmpDir,
				dataOwner: "amazme.pi-compat",
				grantedCapabilities: ["state:read", "session:read"],
				config: { cwd: tmpDir, extensions: [extFirst, extSecond] },
			});
			const sInit = await client.call("session.init", {
				sessionId: "sess-last-wins",
				cwd: tmpDir,
				projectTrusted: true,
				extensions: [extFirst, extSecond],
				activeTools: ["read", "shared_tool"],
			});
			assert.equal(sInit.ok, true);
			const tool = sInit.tools.find((t) => t.name === "shared_tool");
			assert.equal(tool?.description, "second description");
			const cmds = sInit.commands.filter((c) => c.name === "shared-cmd");
			assert.equal(cmds.length, 1);
			assert.equal(cmds[0].description, "second cmd");
			const flag = sInit.flags.find((f) => f.name === "shared-flag");
			assert.equal(flag?.description, "second flag");
			assert.equal(flag?.default, true);
		} finally {
			const exit = await client.shutdown("quit");
			assert.equal(exit.code, 0);
			fs.rmSync(tmpDir, { recursive: true, force: true });
		}
	});
});
