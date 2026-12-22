# AmazMe Architecture

AmazMe is a native desktop cockpit written in Rust on top of GPUI Kit (`gpui-kit`) and Tokio. It separates protocol transport, client state reduction, GPU-accelerated rendering, and process lifecycle management across five workspace crates.

## Crate Topology

```mermaid
flowchart TD
    app["amazme-app (Desktop Binary, AppRuntime & Bilingual Menus)"]
    ui["amazme-ui (GPUI Views, Settings Modal, i18n, Inspector & IME PTY)"]
    cli["amazme-cli (amazme-ctl Bridge CLI)"]
    harness["amazme-harness (Pi RPC, DSH, ACP, Providers, Git & Bridge)"]
    core["amazme-core (Domain Types, Diff Engine, AppStateStore, Preferences)"]

    app --> ui
    app --> harness
    app --> core
    cli --> harness
    cli --> core
    ui --> core
    harness --> core
```

### Crate Responsibilities

| Crate | Purpose |
| --- | --- |
| `amazme-core` | Pure domain contracts (`HarnessDriver`, `HarnessEvent`, `TimelineEntry`, `ApprovalRequest`, `ContextBudget`, `SandboxAuditInfo`, `ProviderSummary`, `ProviderUpdateRequest`, `ModelCatalogEntry`, `HistoricalSessionEntry`, `WorkspaceFileItem`), unified diff parser/generator (`parse_unified_diff`, `diff_texts`), deterministic O(1)-indexed state store (`AppStateStore`, `ApprovalInbox`, auto-titling, unread indicators, session pinning), and atomic `0600` `PreferencesStore` (locale, theme, layout, window size, per-harness default/recent/favorite models, `CustomHarnessConfig`). |
| `amazme-harness` | Concrete harness drivers (`PiRpcDriver`, `DshDriver`, `AcpDriver`), redacted provider configuration & stateless model catalog (`load_provider_summaries`, `update_provider_config`, `load_stateless_model_catalog`), local binary discovery & command probing (`discover_harnesses_async_with_configs`, `test_harness_command`), Git diff + workspace file indexing (`list_workspace_files`, `filter_workspace_files`) + traversal-safe file preview (`read_workspace_file`), and the loopback HTTP/1.1 `DesktopBridgeServer`. |
| `amazme-cli` | Standalone CLI (`amazme-ctl`) used by users, scripts, or agent tools to inspect cockpit context, jump to files/diffs, and probe local harnesses offline honoring `custom_harnesses`. |
| `amazme-ui` | GPUI Kit presentation layer: compile-time verified bilingual Chinese/English `i18n` (`LocaleTable`, `MenuStrings`), WCAG AA dual Light/Dark/System themes, `CockpitView`, `TitleBar`, `Sidebar` (native OS folder picker, workspace grouping, pinned & attention-watermarked sessions, inline rename, collapsible local session history), Codex-grade `Composer` (searchable grouped Model Popover, capability-gated Thinking & Permission Mode Popovers, `@file` fuzzy completion & attachments, isolated session approval takeover), centered 2-column `SettingsView` modal (General / Providers & Models / Harnesses / Bridge & Shortcuts), 4-in-1 `Inspector` (`Diff \| Files \| Preview`, `Context & Tree`, `Approvals`, auto-resizing IME-capable `TerminalPaneView`), floating toast notifications, and `⌘K` bilingual `CommandPalette`. |
| `amazme-app` | Application bootstrap: dedicated multi-thread Tokio `AppRuntime` wiring all 33 `UiCommand` intents and 16 `UiEvent` streams, dynamic bilingual native macOS menu bar (`AmazMe`/`File`/`Edit`/`View`), window size restore & persistence, and concurrent zero-orphan teardown. |

## Harness Wire Protocols

Every harness adapts its native wire protocol into the uniform `HarnessDriver` trait and broadcasts `HarnessEvent` frames:

- **Pi RPC (`PiRpcDriver`)**: Spawns one `pi --mode rpc` subprocess per session using LF-only JSONL over stdio. Supports `prompt` (`Normal` / `Steer` / `FollowUp`), `abort`, `get_state`, `get_available_models`, `get_session_stats`, `get_messages`, `compact`, `set_model`, `set_thinking_level`, `set_session_name`, `fork`, `get_tree`, inline `result.details.patch` diffs, bidirectional `extension_ui_request` / `extension_ui_response`, and local `~/.pi/agent/sessions/**/*.jsonl` historical session discovery & `--session` resumption.
- **DeepSeek Harness (`DshDriver`)**: Speaks ACP v1 via `dsh --profile acp` (or `pnpm --dir <repo> run --silent dsh --profile acp` for local checkouts), extracting real `supported_thinking_levels` from `configOptions`, supporting `set_approval_mode` when advertised, hydrating minimal `toolCallId` permission requests from tracked active tools, and parsing OS sandbox metadata (`Seatbelt` / workspace-write / read-only / full isolation) into `ToolCallState.sandbox: Option<SandboxAuditInfo>`.
- **ACP v1 (`AcpDriver`)**: Standard JSON-RPC 2.0 over stdio (`initialize`, `session/new`, `session/prompt`, `session/cancel`, `session/set_config_option`, `session/set_mode`, `session/list`, `session/load`, `session/close`) with streaming `session/update` notifications, honest capability probing (`agentCapabilities`), reverse `session/request_permission` handling (fail-safe `cancelled` on Deny when no reject option exists), and JSON-RPC `-32601 Method not found` replies for unknown reverse requests.

Every spawned harness child and embedded PTY inherits the per-launch bridge credentials, while per-session `Pi` children (and embedded PTYs restarted after a session is active) also inherit the session identifier (shared multi-session ACP/DSH children do not bind a single session ID):

- `AMAZME_BRIDGE_URL` — `http://127.0.0.1:<ephemeral-port>` (all harness children & embedded PTY)
- `AMAZME_BRIDGE_TOKEN` — 256-bit random hex token with constant-time Bearer verification (all harness children & embedded PTY)
- `AMAZME_SESSION_ID` — active AmazMe session identifier (per-session `Pi` children & restarted PTYs after a session becomes active)

## Runtime & UI Data Flow

```mermaid
sequenceDiagram
    participant UI as CockpitView & Settings (GPUI Main Thread)
    participant RT as AppRuntime (Tokio Actor)
    participant DRV as HarnessDriver Subprocess
    participant BR as DesktopBridgeServer (127.0.0.1:0)

    RT-->>UI: Boot: PreferencesUpdated + ProvidersLoaded + ModelCatalogLoaded
    UI->>RT: UiCommand (unbounded mpsc, 33 variants)
    RT->>DRV: async RPC / JSONL / ACP / Provider / Git call
    DRV-->>RT: broadcast::Receiver<HarnessEvent>
    RT->>RT: AppStateStore::apply_harness_event + sync DesktopContext
    RT-->>UI: UiEvent (16 variants: State, Harness, Models, Files, History, Prefs)
    BR-->>RT: BridgeAction (from amazme-ctl)
    RT-->>UI: UiEvent::BridgeActionReceived
```

- **Boot hydration**: On startup, `AppRuntime::start` immediately loads `PreferencesStore`, reads redacted provider summaries (`load_provider_summaries`) and the stateless model catalog (`load_stateless_model_catalog`) so model selection works before creating any session, runs non-blocking `discover_harnesses_async_with_configs`, and indexes active workspace Git diffs, files (`list_workspace_files`), and historical sessions.
- **Non-blocking command dispatch**: Long-running operations (`SendPrompt`, `CompactSession`, `RefreshGitDiff`, `ListWorkspaceFiles`, `ListHistoricalSessions`, `RefreshHarnesses`, `RefreshProviders`, `UpdateProviderConfig`, `TestHarnessCommand`, `ListAvailableModels`) execute on background Tokio tasks so `AbortSession` and `ResolveApproval` are never blocked by head-of-line stalls.
- **Dynamic locale, theme & window persistence**: When `UiEvent::PreferencesUpdated` updates `language` or `theme_mode`, the desktop shell refreshes the native macOS menu bar via `install_app_menus(cx, locale)`, applies `set_theme_preference` (including restoring live OS tracking for `System`), and calls `CockpitView::apply_preferences_in_window`. Window bounds are restored on launch and persisted cleanly on resize/close/quit.
- **Cross-session `ApprovalInbox` & inline writeback**: All pending approval requests across concurrent sessions aggregate into `AppState::approval_inbox`. Resolving an approval routes the `ApprovalDecision` by `request_id` to the true owning driver and writes `resolution` back onto inline timeline approval cards.

## Zero Hidden Context & Secret Hygiene

AmazMe never stores implicit personal memory, prompt history, or hidden system instructions:

1. `PreferencesStore` persists only explicit desktop settings (`theme_mode`, `language`, `sidebar_width`, `sidebar_visible`, `inspector_width`, `inspector_visible`, `send_on_enter`, `approval_mode`, `workspaces`, `default_harness`, `default_models`, `favorite_models`, `recent_models`, `custom_harnesses`, `window_size`) via same-directory temp file + `sync_all` + `0600` + atomic `rename`.
2. Provider credentials (`~/.pi/agent/auth.json`) and custom base URLs (`~/.pi/agent/models.json`) are written atomically with `0600` permissions; UI state receives only `ProviderSummary` with masked hints (`sk-...a1b2`, `env:*`, or `OAuth`) — never plaintext API keys. `ProviderUpdateRequest`'s `Debug` implementation redacts `api_key`.
3. Desktop context (`active_workspace`, `active_file`, `selection`, `git_branch`, `git_dirty_count`, `terminal_cwd`) is exposed on demand via `GET /v1/context` (alongside `GET /v1/sessions`, protected by loopback `Host` validation and constant-time 256-bit Bearer authentication) and is included in prompts **only** when the user explicitly toggles the context attachment chip in the composer, formatted transparently via `<desktop_context source="explicit_user_attachment">`.

## Process Lifecycle & Zero-Orphan Discipline

- Closing a session (`UiCommand::CloseSession`) invokes the driver's `close_session` method (closing stdin / sending `session/close`, awaiting graceful exit up to 600ms, then force-killing if needed).
- Command connectivity probes (`test_harness_command`) enforce a 3s timeout for `--version`/direct commands and an 8s timeout for ACP `initialize` handshakes, with forced kill + wait on timeout.
- Exiting AmazMe (`⌘Q`, menu `Quit`, or closing the main window) persists the latest window size and triggers `AppRuntime::shutdown()`, which aborts background tasks, stops `DesktopBridgeServer`, and shuts down all active drivers concurrently via `futures::future::join_all` within `SHUTDOWN_TIMEOUT`.
- Every subprocess handle and the embedded PTY terminal (`PtySession::drop` reaps with `try_wait` + `kill` + `wait`) also implement `Drop` cleanup as a final safety net.
