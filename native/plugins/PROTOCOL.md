# AmazMe Native Plugin Process Wire Protocol (v1.0)

Line-delimited **JSON-RPC 2.0** over stdio (`stdin` = Host → Plugin, `stdout` = Plugin → Host).
`stderr` is reserved for diagnostic logs and is never parsed as protocol traffic.

Both native external plugins (any language) and the built-in `amazme.pi-compat` Node host speak this exact wire protocol.

---

## 1. Framing & Multiplexing

- **Encoding**: UTF-8. Each JSON-RPC message is a single compact JSON object terminated by `\n` (`0x0A`). Literal `\r` or `\n` MUST NOT appear inside a serialized frame.
- **Max frame size**: `1_048_576` bytes (1 MiB) per line.
- **Bidirectional RPC**: Both Host and Plugin may send requests (expecting a response) and notifications (no `id`, no response).
- **ID namespaces**:
  - Host → Plugin requests use positive JSON integers (`1`, `2`, `3`, …).
  - Plugin → Host callback requests use string IDs prefixed with `"p:"` (e.g. `"p:1"`, `"p:2"`).
  - Responses MUST echo the exact `id` value from the request.
- **Envelopes**:
  - Request: `{"jsonrpc":"2.0","id":1,"method":"...","params":{...}}`
  - Notification: `{"jsonrpc":"2.0","method":"...","params":{...}}`
  - Success response: `{"jsonrpc":"2.0","id":1,"result":{...}}`
  - Error response: `{"jsonrpc":"2.0","id":1,"error":{"code":-32001,"message":"...","data":...}}`

### Error Codes

| Code | Meaning |
| --- | --- |
| `-32700` | Parse error |
| `-32600` | Invalid request |
| `-32601` | Method not found |
| `-32602` | Invalid params |
| `-32603` | Internal error |
| `-32001` | Capability denied (plugin called a host callback without declaring the capability) |
| `-32002` | Protocol or `engines.amazme` version mismatch |
| `-32003` | Resource not found (provider, tool, command, or contract) |
| `-32004` | Cancelled / aborted |
| `-32005` | Timeout |
| `-32006` | Untrusted project / permission denied |
| `-32007` | Contract version range mismatch |
| `-32008` | Facet mismatch (method not allowed on this facet) |

---

## 2. Capabilities

Capabilities declared in `amazme-plugin.json` and returned in `plugin.init` are enforced by the host before honoring any plugin → host callback.

| Capability | Authorizes |
| --- | --- |
| `network:hosts` / `network:<host>` | Outbound provider HTTP/streaming |
| `fs:project` | Project file access |
| `approve:tools` | Intercepting/blocking/rewriting `tool_call` |
| `secrets:provider/<id>` (or `secrets:provider/*`) | Provider auth / OAuth credential exchange |
| `providers:register` | Dynamic `provider.register` / `provider.unregister` |
| `storage:read` / `storage:rw` | `storage.get`, `storage.query` (`rw` adds `storage.set`, `storage.delete`) |
| `ui:dialogs` | `ui.dialog`, `ui.notify` |
| `ui:notify` | `ui.notify` |
| `ui:views` | `ui.view_update`, `ui.status`, `ui.title` |
| `ui:editor` | `ui.editor_text` |
| `state:read` | `state.subscribe`, `state.get` |
| `session:read` | `session.snapshot`, `session.get_active_tools` |
| `session:write` | `session.append_entry`, `session.append_usage`, `session.set_label`, `session.set_name`, `session.send_message`, `session.send_user_message`, `session.set_active_tools`, `session.set_model`, `session.set_thinking_level` |
| `host:exec` | `host.exec` |
| `contracts:call` | `contract.invoke` |
| `contracts:export` | `contract.emit` (broadcasts versioned `contract.event` to matching importers) |

---

## 3. Lifecycle Handshake (Both Facets)

### `plugin.init` (Host → Plugin)
Params:
```json
{
  "protocolVersion": "1.0",
  "hostVersion": "0.1.0",
  "facet": "service",
  "pluginId": "amazme.example",
  "instanceHome": "/path/to/instance",
  "dataOwner": "amazme.example",
  "grantedCapabilities": ["storage:rw", "ui:views", "state:read"],
  "config": {}
}
```
Result:
```json
{
  "protocolVersion": "1.0",
  "id": "amazme.example",
  "title": "Example Plugin",
  "version": "1.0.0",
  "engines": { "amazme": ">=0.1.0" },
  "data_owner": "amazme.example",
  "facet": "service",
  "capabilities": ["storage:rw", "ui:views", "state:read"],
  "requires": [
    { "id": "other.plugin", "range": "^1.0.0", "optional": false }
  ],
  "contracts": {
    "exports": [
      { "name": "example.math", "version": "1.0.0", "methods": ["add"], "events": ["computed"] }
    ],
    "imports": [
      { "name": "other.api", "range": "^1.0.0", "optional": false }
    ]
  },
  "contributes": {
    "providers": ["example-provider"],
    "tools": ["example_tool"],
    "commands": ["example"],
    "hooks": ["tool_call", "context"],
    "slots": ["composer.footer"],
    "shortcuts": [],
    "flags": ["my-flag"],
    "messageRenderers": []
  }
}
```
- `data_owner` defaults to `id` if omitted or empty.
- `engines.amazme` is checked against `hostVersion`; mismatch aborts startup with `-32002`.

### `plugin.shutdown` (Host → Plugin)
Params: `{"reason": "quit" | "idle" | "reload" | "disable" | "session_close"}`
Result: `{"ok": true}`

---

## 4. `service` Facet RPCs (Host → Plugin)

One shared process per AmazMe instance.

| Method | Params | Result |
| --- | --- | --- |
| `provider.list` | `{}` | `{"providers": [ProviderDescriptor...], "unregistered": [string...]}` |
| `provider.refresh_models` | `{"provider": string, "auth": {"apiKey"?: string, "headers"?: object}}` | `{"models": [ProviderModel...], "defaultModelId"?: string}` |
| `provider.authorize` | `{"provider": string, "model"?: string, "credentials": {"apiKey"?: string, "oauth"?: OAuthCredentials}}` | `{"apiKey"?: string, "headers"?: object, "baseUrl"?: string}` |
| `provider.oauth_login` | `{"provider": string}` | `{"credentials": OAuthCredentials, "apiKey"?: string}` |
| `provider.oauth_refresh` | `{"provider": string, "credentials": OAuthCredentials}` | `{"credentials": OAuthCredentials, "apiKey"?: string}` |
| `provider.stream_request` | `{"streamId": string, "provider": string, "api": string, "model": object, "context": {"systemPrompt"?: string, "messages": array, "tools"?: array}, "includeRawEvents"?: boolean, "options": {"apiKey"?: string, "headers"?: object, "baseUrl"?: string, "reasoning"?: string, "maxTokens"?: number, "temperature"?: number, "serviceTier"?: string, "sessionId"?: string, "includeRawEvents"?: boolean}}` | `{"streamId": string, "message": object, "usage"?: object, "stopReason": string, "errorMessage"?: string}` |
| `provider.usage` | `{"provider": string, "auth": {"apiKey"?: string, "headers"?: object}}` | `{"available": boolean, "balance"?: number, "currency"?: string, "quotaUsed"?: number, "quotaLimit"?: number, "quotaUnit"?: string, "resetAt"?: string, "label"?: string, "details"?: object}` |
| `contract.call` | `{"contract": string, "version": string, "method": string, "caller": string, "params": any}` | `{"value": any}` |

A provider must declare `hasUsage: true` and have `secrets:provider/<id>` or `secrets:provider/*` to receive `provider.usage`. The desktop asks an extension for its balance only on explicit refresh. The service verifies the registered owner and permission before resolving credentials and again before accepting the reply. An absent or failed extension never falls back to an inherited provider endpoint.

### Streaming & Async Notifications (`service` facet)
- Plugin → Host notification `provider.stream_chunk`:
  `{"streamId": string, "seq": number, "event": AssistantMessageEvent}`
  where `event.type` is one of Pi `pi-ai` events (`start`, `text_start`, `text_delta`, `text_end`, `thinking_start`, `thinking_delta`, `thinking_end`, `toolcall_start`, `toolcall_delta`, `toolcall_end`, `done`, `error`) or host transport events (`response_meta`, `raw_event`).
- Host → Plugin notification `provider.stream_cancel`:
  `{"streamId": string}`
- Plugin → Host notification `oauth.auth_url`:
  `{"provider": string, "url": string, "instructions"?: string}`
- Host → Plugin notification `contract.event` (routed to running plugins whose `contracts.imports` match `contract` & `version`):
  `{"contract": string, "version": string, "event": string, "payload": any, "from_plugin": string}`

### `ProviderDescriptor` Schema
```json
{
  "id": "my-provider",
  "name": "My Provider",
  "api": "openai-completions",
  "baseUrl": "https://api.example.com/v1",
  "apiKeySpec": "$MY_API_KEY",
  "authHeader": true,
  "headers": {},
  "hasCustomStream": false,
  "hasRefreshModels": false,
  "hasOAuth": false,
  "oauthName": "",
  "oauthIsSubscription": false,
  "hasUsage": false,
  "defaultModelId": "",
  "overridesBuiltin": false,
  "models": [
    {
      "id": "model-1",
      "name": "Model 1",
      "api": "openai-completions",
      "baseUrl": "https://api.example.com/v1",
      "reasoning": false,
      "input": ["text"],
      "contextWindow": 128000,
      "maxTokens": 8192,
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "compat": {}
    }
  ]
}
```

### `OAuthCredentials` Schema
```json
{
  "access": "...",
  "refresh": "...",
  "expires": 1735689600000,
  "extra": {}
}
```
Plugins MUST NOT persist OAuth tokens or API keys to plaintext files; returned credentials are stored by Host in macOS Keychain.

---

## 5. `session` Facet RPCs (Host → Plugin)

One on-demand process per active session, reaped after idle timeout.

| Method | Params | Result |
| --- | --- | --- |
| `session.init` | `{"sessionId": string, "cwd": string, "projectTrusted": boolean, "model"?: object, "thinkingLevel"?: string, "activeTools": [string...], "scopedModels"?: array, "systemPrompt"?: string, "hasUI": boolean, "mode": "tui" \| "rpc", "viewport"?: {"width": number, "height": number}, "theme"?: object, "extensions"?: [string...], "flags"?: object, "sessionSnapshot": SessionSnapshot}` | `{"ok": true, "tools": [ToolSpec...], "commands": [CommandSpec...], "shortcuts": [ShortcutSpec...], "flags": [FlagSpec...], "hooks": [string...], "messageRenderers": [string...], "providers"?: [ProviderDescriptor...]}` |
| `session.hook` | `{"sessionId": string, "hook": HookName, "event": object, "context": HookContext}` | Hook-specific result object (or `{"handled": false}` / `{}`) |
| `tool.execute` | `{"sessionId": string, "toolCallId": string, "parentToolCallId"?: string, "name": string, "arguments": object, "cwd": string}` | `{"content": [ContentBlock...], "details"?: any, "structuredContent"?: any, "isError": boolean}` |
| `command.execute` | `{"sessionId": string, "name": string, "args": string, "cwd": string}` | `{"ok": boolean, "output"?: string}` |
| `shortcut.trigger` | `{"sessionId": string, "key": string}` | `{"ok": boolean}` |
| `ui.event` | `{"sessionId": string, "slot": string, "viewId": string, "nodeId"?: string, "kind": "click" \| "toggle" \| "change" \| "submit" \| "select" \| "ansi_key" \| "ansi_resize" \| "ansi_close", "value"?: any, "data"?: string, "width"?: number, "height"?: number}` | `{"handled": boolean}` |
| `render.message` | `{"sessionId": string, "customType": string, "message": object, "width": number, "expanded": boolean}` | `{"view": ViewNode \| null}` |

### Session Notifications
- Host → Plugin `state.changed`: `{"topic": StateTopic, "revision": number, "value": any, "sessionId"?: string}`
- Host → Plugin `tool.cancel`: `{"sessionId": string, "toolCallId": string}`
- Plugin → Host `tool.update`: `{"sessionId": string, "toolCallId": string, "partialResult": {"content": array, "details"?: any}}`

### Session Sub-Schemas

#### `ToolSpec`
```json
{
  "name": "my_tool",
  "label": "My Tool",
  "description": "What this tool does",
  "parameters": { "type": "object", "properties": {}, "required": [] },
  "promptSnippet": "",
  "promptGuidelines": [],
  "exposure": "direct",
  "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
  "defaultActive": true,
  "executionMode": "sequential",
  "overridesBuiltin": false
}
```

#### `CommandSpec`, `ShortcutSpec`, `FlagSpec`
```json
// CommandSpec
{ "name": "my-cmd", "description": "Run custom command" }

// ShortcutSpec
{ "key": "ctrl+shift+k", "description": "Trigger shortcut" }

// FlagSpec (matches Pi registerFlag)
{ "name": "my-flag", "type": "boolean", "default": false, "description": "Enable feature" }
```

#### `SessionSnapshot`
```json
{
  "sessionId": "sess-123",
  "sessionFile": "/path/to/session.jsonl",
  "sessionName": "My Session",
  "cwd": "/path/to/project",
  "header": { "type": "session", "id": "sess-123", "cwd": "/path/to/project", "timestamp": "2026-01-01T00:00:00Z" },
  "entries": [],
  "leafId": null,
  "labels": {}
}
```
Note on sync Pi getters: synchronous Pi methods (`getEditorText`, `getActiveTools`, `getSessionName`, `getThinkingLevel`, `sessionManager.*`) cannot `await` RPC. The `amazme.pi-compat` session process mirrors state initialized from `session.init` + updated via `state.changed` notifications and local writes.

#### `HookContext`
```json
{
  "cwd": "/path/to/project",
  "projectTrusted": true,
  "model": { "provider": "deepseek", "id": "deepseek-chat", "api": "openai-completions", "contextWindow": 65536, "maxTokens": 8192 },
  "thinkingLevel": "off",
  "isIdle": true,
  "hasPendingMessages": false,
  "systemPrompt": "...",
  "contextUsage": { "tokens": 1200, "contextWindow": 65536, "percent": 1.83 }
}
```

### Complete `session.hook` Hook Names & Mutating Semantics

All Pi 1.12.0 lifecycle & mutating hooks are supported:
- **Startup/Resource**: `project_trust` (`-> {"trusted": "yes"|"no"|"undecided", "remember"?: bool}`), `resources_discover` (`-> {"skillPaths"?: [], "promptPaths"?: [], "themePaths"?: []}`), `mcp_servers_change`
- **Session lifecycle**: `session_start`, `session_info_changed`, `session_before_switch` (`-> {"cancel"?: bool}`), `session_before_fork` (`-> {"cancel"?: bool, "skipConversationRestore"?: bool}`), `session_before_compact` (`-> {"cancel"?: bool, "compaction"?: object}`), `session_compact`, `session_compact_failed`, `session_before_tree` (`-> {"cancel"?: bool, "summary"?: object, "customInstructions"?: string, "replaceInstructions"?: bool, "label"?: string}`), `session_tree`, `session_shutdown`
- **Agent lifecycle**: `before_agent_start` (`-> {"systemPrompt"?: string, "message"?: CustomMessage, "messages"?: CustomMessage[]}`), `agent_start`, `agent_end`, `agent_before_settle` (`-> {"entries"?: [], "continue"?: bool}`), `agent_settled`, `turn_start`, `turn_end` (`-> {"entries"?: [], "continue"?: bool}`), `message_start`, `message_update`, `message_end` (`-> {"message"?: AgentMessage}`), `ui_prompt_start`, `ui_prompt_end`
- **Context & Provider**: `context` (`-> {"messages"?: AgentMessage[]}`), `context_with_system` (`-> {"messages"?: AgentMessage[]}`), `cache_warming_decision`, `before_provider_headers` (`-> {"headers": Record<string, string|null>}`), `before_provider_request` (`-> {"payload": any}`), `after_provider_response`, `provider_stream_event`
- **Model & Thinking**: `model_select`, `thinking_level_select`
- **Tools**:
  - `tool_call`: returns `{"block"?: bool, "reason"?: string, "terminate"?: bool, "input"?: object, "allow"?: bool, "approved"?: bool}`.
    - **Capability enforcement**: Host MUST check that the plugin has the `approve:tools` capability BEFORE honoring `block: true`, applying an `input` rewrite, or granting auto-approval; otherwise the mutation/block is ignored (or rejected with `-32001`).
    - If `block: true`, execution is blocked with `reason`.
    - If `input` is present, host rewrites the tool call arguments before execution (matching Pi's in-place `event.input` mutation semantics).
    - Passive observers returning `{}` MUST NOT auto-approve tool calls; auto-approval requires `approve:tools` AND either explicit `allow: true`/`approved: true` OR an actively confirmed `ui.dialog` during that `tool_call` hook.
  - `tool_execution_start`, `tool_execution_update`, `tool_execution_end`
  - `tool_result`: returns `{"content"?: [], "details"?: any, "structuredContent"?: any, "isError"?: bool, "usage"?: object}`.
- **User bash & input**:
  - `user_bash`: returns `{"handled"?: bool, "result"?: {"output": string, "exitCode": number, "cancelled": bool, "truncated": bool}}`. Note: if a Pi extension returns `{operations: BashOperations}` (JS callbacks), `amazme.pi-compat` executes `operations` in-process and returns `{handled: true, result}` on the wire.
  - `input`: returns `{"action": "continue" | "transform" | "handled", "text"?: string, "images"?: []}`

---

## 6. Host Callback RPCs (Plugin → Host)

| Method | Required Capability | Params | Result |
| --- | --- | --- | --- |
| `ui.dialog` | `ui:dialogs` | `{"kind": "select" \| "confirm" \| "input" \| "editor", "title": string, "message"?: string, "options"?: [string...], "placeholder"?: string, "prefill"?: string, "timeoutMs"?: number, "parentRequestId"?: string}` | `{"value"?: string, "confirmed"?: boolean, "cancelled": boolean}` |
| `ui.notify` | `ui:notify` or `ui:dialogs` | `{"message": string, "level": "info" \| "warning" \| "error"}` | `{"ok": true}` |
| `ui.status` | `ui:views` | `{"key": string, "text": string \| null}` | `{"ok": true}` |
| `ui.title` | `ui:views` | `{"title": string}` | `{"ok": true}` |
| `ui.editor_text` | `ui:editor` | `{"action": "set" \| "get" \| "paste", "text"?: string}` | `{"text": string}` |
| `ui.view_update` | `ui:views` | `{"sessionId"?: string, "slot": ViewSlot, "viewId": string, "parentRequestId"?: string, "placement"?: "aboveEditor" \| "belowEditor" \| "overlay" \| "inline", "title"?: string, "node": ViewNode \| null}` | `{"ok": true}` |
| `state.subscribe` | `state:read` | `{"topics": [StateTopic...]}` | `{"subscribed": [StateTopic...], "snapshots": Record<StateTopic, any>, "sessionId"?: string, "revisions"?: Record<string, number>}` |
| `state.get` | `state:read` | `{"topic": StateTopic}` | `{"topic": StateTopic, "revision": number, "value": any, "sessionId"?: string}` |
| `session.snapshot` | `session:read` | `{"sessionId": string}` | `SessionSnapshot` |
| `session.append_entry` | `session:write` | `{"sessionId": string, "customType": string, "data"?: any}` | `{"entryId": string}` |
| `session.append_usage` | `session:write` | `{"sessionId": string, "record": {"kind": string, "provider": string, "model": string, "usage": object, "note"?: string}}` | `{"ok": true}` |
| `session.set_label` | `session:write` | `{"sessionId": string, "entryId": string, "label": string \| null}` | `{"ok": true}` |
| `session.set_name` | `session:write` | `{"sessionId": string, "name": string}` | `{"ok": true}` |
| `session.send_message` | `session:write` | `{"sessionId": string, "message": CustomMessage, "options"?: {"triggerTurn"?: bool, "deliverAs"?: "steer" \| "followUp" \| "nextTurn"}}` | `{"ok": true}` |
| `session.send_user_message` | `session:write` | `{"sessionId": string, "content": string \| ContentBlock[], "options"?: {"deliverAs"?: "steer" \| "followUp", "expandPromptTemplates"?: bool}}` | `{"ok": true}` |
| `session.get_active_tools` | `session:read` | `{"sessionId": string}` | `{"tools": [string...]}` |
| `session.set_active_tools` | `session:write` | `{"sessionId": string, "tools": [string...]}` | `{"tools": [string...]}` |
| `session.set_model` | `session:write` | `{"sessionId": string, "provider": string, "model": string}` | `{"ok": boolean}` |
| `session.set_thinking_level` | `session:write` | `{"sessionId": string, "level": string}` | `{"ok": boolean}` |
| `host.exec` | `host:exec` | `{"command": string, "args": [string...], "cwd"?: string, "timeoutMs"?: number, "env"?: Record<string,string>}` | `{"stdout": string, "stderr": string, "code": number, "killed": boolean}` |
| `contract.invoke` | `contracts:call` | `{"contract": string, "range": string, "method": string, "params": any}` | `{"providerPlugin": string, "version": string, "value": any}` |
| `contract.emit` | `contracts:export` | `{"contract": string, "event": string, "payload": any}` | `{"ok": true, "contract": string, "version": string, "delivered": number}` |
| `storage.get` | `storage:read` or `storage:rw` | `{"namespace"?: string, "key": string}` | `{"found": boolean, "value": any}` |
| `storage.set` | `storage:rw` | `{"namespace"?: string, "key": string, "value": any}` | `{"ok": true}` |
| `storage.delete` | `storage:rw` | `{"namespace"?: string, "key": string}` | `{"deleted": boolean}` |
| `storage.query` | `storage:read` or `storage:rw` | `{"namespace"?: string, "prefix"?: string, "limit"?: number, "cursor"?: string}` | `{"items": [{"key": string, "value": any}...], "nextCursor"?: string}` |
| `provider.register` | `providers:register` | `{"provider": ProviderDescriptor}` | `{"ok": true}` |
| `provider.unregister` | `providers:register` | `{"id": string}` | `{"ok": true}` |

---

Each accepted `session.append_usage` queues a separate report, including repeated values. A session-bound caller must use its own session ID. The host checks `usage.input`, `output`, `cacheRead` and `cacheWrite` as integers from 0 through 1,000,000,000 each. It rounds the nonnegative USD amount in `usage.cost.total` to the nearest microdollar, up to 9,223,372,036,854 microdollars. Missing or null amounts count as zero. Invalid values return `ERR_INVALID_PARAMS`. A successful reply confirms queuing. If the destination is missing when the queue drains, the host warns the user.

A plugin withdrawing an unanswered dialog with a string request ID may send a `ui.dialog_cancel` notification with `{"id": string}` on the same connection. It has no reply. An explicit `timeoutMs` still applies while the host pauses the execution budget of an interactive command, shortcut or UI event. A dialog belonging to a session can only be listed and answered in that session. A selection must match a supplied option exactly.

## 7. Read-Only State Topics (`StateTopic`)

All 7 canonical topics use the following JSON schemas in `state.changed` notifications and `state.get` / `state.subscribe` responses:

| Topic | Canonical `value` Schema | Notes |
| --- | --- | --- |
| `model.selection` | `{"provider": string, "id": string, "model": string, "thinking": string, "fast_mode"?: boolean, "zdr"?: boolean}` | Both `id` (Pi canonical) and `model` (legacy alias) carry the model ID; `thinking` syncs `thinkingLevel`. |
| `composer.draft` | `{"text": string, "intent"?: string, "session"?: string}` | Session facets mirror only their own active draft for `getEditorText()`. Other sessions receive no notification and read a `null` snapshot. Edits stay with the originating session. A service facet targets the active editor at dispatch. |
| `session.active` | `{"sessionId": string, "session_id": string, "cwd": string, "folder": string, "branch"?: string, "sessionName": string, "title": string, "phase"?: string}` | **Incremental metadata update only.** Consumers MUST update metadata in-place without clearing `entries`/`labels`/`leafId` unless an explicit `entries` array is present. |
| `run.status` | `{"isIdle": boolean, "active": boolean, "hasPendingMessages": boolean, "phase": string, "run"?: string, "turn"?: number, "used"?: number}` | `isIdle === !active`. |
| `usage.context` | `{"tokens": number, "contextWindow": number, "context_window": number, "percent": number, "fill_bps": number, "session_cost_micros"?: number} \| null` | `percent` is `0..100` (`fill_bps / 100`). An explicit `null` clears usage. A measured `tokens: 0` is valid. |
| `usage.balance` | `{"balances": [BalanceSnapshot...]}` | The legacy snapshot represents one nonnegative balance per provider. Multiple currencies, negative balances, and disabled spending return `ok: false` with `error: "details_required"`. |
| `theme` | `{"name": "dark" \| "light" \| string, "dark": boolean, "palette"?: string, "shape"?: string, "font"?: string}` | `name` is `"dark"` or `"light"` (matching Pi themes); `dark` mirrors boolean dark mode. |

### Context usage ownership

The desktop publishes `usage.context` for the session in `plugin_state_push.session`. A usage object must contain a nonnegative integer token count and fit within 4096 bytes. A session facet reads and receives only its own usage. Callback parameters cannot select another session. A service facet follows the last desktop `session.active` selection. A targeted background refresh leaves this selection unchanged. Selecting another session updates the service facet even when the token totals match.

The host includes the usage owner in the outer `sessionId` of `state.get`, `state.changed` and subscriptions that include `usage.context`. The empty ID denotes no active selection. Subscription snapshots include `revisions["usage.context"]`. Within one host connection, ignore foreign owners in session facets and discard older or duplicate revisions. Older hosts may omit the owner and subscription revision. A delayed unversioned snapshot must never override a notification already received.

Unknown or cleared usage reads as `null` and Pi's `ctx.getContextUsage()` returns `undefined`. Legacy hook context can supply usage until a scoped or versioned snapshot or notification takes precedence. Warm sessions retain independent snapshots until cleared, closed, or evicted from the bounded in-memory cache. A session ID reused after deletion starts with unknown usage.

---

## 8. Declarative View Slots & Primitives

### Slots (`ViewSlot`)
`composer.controls`, `composer.footer`, `composer.below`, `composer.suggestions`, `titlebar.item`, `rail.section`, `session.header`, `session.side`, `message.foot`, `tool.card`, `settings.page`, `settings.section`, `popover.model`, `panel.right_tab`

### Canonical Pi `ctx.ui` → `ViewSlot` Mapping
| Pi `ctx.ui` call | `slot` | `placement` |
| --- | --- | --- |
| `setWidget(key, ..., { placement: "aboveEditor" })` (default) | `composer.controls` | `"aboveEditor"` |
| `setWidget(key, ..., { placement: "belowEditor" })` | `composer.below` | `"belowEditor"` |
| `setFooter(factory)` | `composer.footer` | `"inline"` |
| `setHeader(factory)` | `session.header` | `"inline"` |
| `custom(factory, { overlay: true })` | `panel.right_tab` | `"overlay"` |
| `custom(factory, { overlay: false })` | `composer.below` | `"inline"` |

### Node Primitives (`ViewNode.kind`)
- `text`: `{"kind":"text","id":"...","text":"...","tone":"default"|"muted"|"accent"|"success"|"warning"|"danger","bold"?:bool,"mono"?:bool}`
- `button`: `{"kind":"button","id":"...","label":"...","variant"?: "default"|"primary"|"ghost"|"danger","disabled"?:bool}`
- `toggle`: `{"kind":"toggle","id":"...","label":"...","checked":bool,"disabled"?:bool}`
- `slider`: `{"kind":"slider","id":"...","label":"...","value":number,"min":number,"max":number,"step"?:number,"disabled"?:bool}`
- `input`: `{"kind":"input","id":"...","label"?:string,"value":string,"placeholder"?:string,"disabled"?:bool}`
- `list`: `{"kind":"list","id":"...","items":[{"id":"...","label":"...","subtitle"?:string,"badge"?:string,"selected"?:bool}]}`
- `badge`: `{"kind":"badge","id":"...","text":"...","tone":"default"|"accent"|"success"|"warning"|"danger"}`
- `ring`: `{"kind":"ring","id":"...","value":number,"max":number,"label"?:string,"tone"?:string}`
- `group`: `{"kind":"group","id":"...","direction":"row"|"column","gap"?:number,"title"?:string,"children":[ViewNode...]}`
- `ansi_panel`: `{"kind":"ansi_panel","id":"...","cols":number,"rows":number,"lines":[string...],"interactive"?:bool,"nonCapturing"?:bool,"cursorRow"?:number,"cursorCol"?:number}`

An interactive Pi overlay may set `nonCapturing` to leave the keyboard with the current control. It stays available in the extension panel. The Pi compatibility bridge identifies a custom input by its session, view and original `parentRequestId`. Redrawing the same view preserves that association. While the input is mounted, only the owning command, shortcut or UI event pauses its execution deadline. An outstanding asynchronous request also keeps that session process out of idle cleanup.
