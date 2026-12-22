# AmazMe Architecture

AmazMe is a native desktop cockpit written in Rust on top of GPUI Kit (`gpui-kit`) and Tokio. It separates protocol transport, client state reduction, GPU-accelerated rendering, and process lifecycle management across five workspace crates.

## Crate Topology

```mermaid
flowchart TD
    app["amazme-app (Desktop Binary & AppRuntime)"]
    ui["amazme-ui (GPUI Views, Inspector & PTY Terminal)"]
    cli["amazme-cli (amazme-ctl Bridge CLI)"]
    harness["amazme-harness (Pi RPC, DSH, ACP, Git & Bridge Server)"]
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
| `amazme-core` | Pure domain contracts (`HarnessDriver`, `HarnessEvent`, `TimelineEntry`, `ApprovalRequest`, `ContextBudget`, `SandboxAuditInfo`), unified diff parser/generator (`parse_unified_diff`, `diff_texts`), deterministic state store (`AppStateStore`, `ApprovalInbox`), and atomic `PreferencesStore`. |
| `amazme-harness` | Concrete harness drivers (`PiRpcDriver`, `DshDriver`, `AcpDriver`), local binary discovery, Git diff & safe workspace file inspection, and the loopback HTTP/1.1 `DesktopBridgeServer`. |
| `amazme-cli` | Standalone CLI (`amazme-ctl`) used by users, scripts, or agent tools to inspect cockpit context, jump to files/diffs, and probe local harnesses offline. |
| `amazme-ui` | GPUI Kit presentation layer: `CockpitView`, `TitleBar`, `Sidebar`, streaming `Conversation` + IME `Composer`, 4-in-1 `Inspector` (`Diff & Files`, `Context & Tree`, `Approvals`, embedded `TerminalPaneView`), and `⌘K` `CommandPalette`. |
| `amazme-app` | Application bootstrap: dedicated multi-thread Tokio `AppRuntime`, GPUI foreground event pump, native macOS menu bar (`AmazMe`/`File`/`Edit`/`View`), and graceful teardown. |

## Harness Wire Protocols

Every harness adapts its native wire protocol into the uniform `HarnessDriver` trait and broadcasts `HarnessEvent` frames:

- **Pi RPC (`PiRpcDriver`)**: Spawns one `pi --mode rpc` subprocess per session using LF-only JSONL over stdio. Supports `prompt` (`Normal` / `Steer` / `FollowUp`), `abort`, `get_state`, `get_available_models`, `get_session_stats`, `get_messages`, `compact`, `set_model`, `set_thinking_level`, `fork`, `get_tree`, inline `result.details.patch` diffs, and bidirectional `extension_ui_request` / `extension_ui_response`.
- **DeepSeek Harness (`DshDriver`)**: Speaks ACP v1 via `dsh --profile acp` (or `pnpm --dir <repo> run --silent dsh --profile acp` for local checkouts), hydrating minimal `toolCallId` permission requests from tracked active tools and parsing OS sandbox metadata (`Seatbelt` / workspace-write / read-only / full isolation) into `ToolCallState.sandbox: Option<SandboxAuditInfo>`.
- **ACP v1 (`AcpDriver`)**: Standard JSON-RPC 2.0 over stdio (`initialize`, `session/new`, `session/prompt`, `session/cancel`, `session/set_config_option`, `session/close`) with streaming `session/update` notifications, reverse `session/request_permission` handling (fail-safe `cancelled` on Deny when no reject option exists), and JSON-RPC `-32601 Method not found` replies for unknown reverse requests.

Every spawned harness child and embedded PTY inherits the per-launch bridge credentials, while per-session `Pi` children (and embedded PTYs restarted after a session is active) also inherit the session identifier (shared multi-session ACP/DSH children do not bind a single session ID):

- `AMAZME_BRIDGE_URL` — `http://127.0.0.1:<ephemeral-port>` (all harness children & embedded PTY)
- `AMAZME_BRIDGE_TOKEN` — 256-bit random hex token with constant-time Bearer verification (all harness children & embedded PTY)
- `AMAZME_SESSION_ID` — active AmazMe session identifier (per-session `Pi` children & restarted PTYs after a session becomes active)

## Runtime & UI Data Flow

```mermaid
sequenceDiagram
    participant UI as CockpitView (GPUI Main Thread)
    participant RT as AppRuntime (Tokio Actor)
    participant DRV as HarnessDriver Subprocess
    participant BR as DesktopBridgeServer (127.0.0.1:0)

    UI->>RT: UiCommand (unbounded mpsc)
    RT->>DRV: async RPC / JSONL / ACP call
    DRV-->>RT: broadcast::Receiver<HarnessEvent>
    RT->>RT: AppStateStore::apply_harness_event + sync DesktopContext
    RT-->>UI: UiEvent::HarnessEventReceived / StateUpdated
    BR-->>RT: BridgeAction (from amazme-ctl)
    RT-->>UI: UiEvent::BridgeActionReceived
```

- **Non-blocking command dispatch**: Long-running operations (`SendPrompt`, `CompactSession`, `RefreshGitDiff`, `RefreshHarnesses`) execute on background Tokio tasks so `AbortSession` and `ResolveApproval` are never blocked by head-of-line stalls.
- **Cross-session `ApprovalInbox`**: All pending approval requests across concurrent sessions aggregate into `AppState::approval_inbox`. Resolving an approval looks up its true owning `SessionId` by `request_id` and routes the `ApprovalDecision` back to the originating harness driver.

## Zero Hidden Context

AmazMe never stores implicit personal memory, prompt history, or hidden system instructions:

1. `PreferencesStore` persists only explicit desktop settings (`theme_mode`, `sidebar_width`, `inspector_width`, `inspector_visible`, `workspaces`, `default_harness`, `custom_harness_paths`) via same-directory temp file + `sync_all` + `0600` + atomic `rename`.
2. Desktop context (`active_workspace`, `active_file`, `selection`, `git_branch`, `git_dirty_count`, `terminal_cwd`) is exposed on demand via `GET /v1/context` (alongside `GET /v1/sessions` for live session listings, protected by loopback `Host` validation and constant-time 256-bit Bearer authentication) and is included in prompts **only** when the user explicitly toggles the context attachment chip in the composer, formatted transparently via `<desktop_context source="explicit_user_attachment">`.

## Process Lifecycle & Zero-Orphan Discipline

- Closing a session (`UiCommand::CloseSession`) invokes the driver's `close_session` method (closing stdin / sending `session/close`, awaiting graceful exit up to 600ms, then force-killing if needed).
- Exiting AmazMe (`⌘Q`, menu `Quit`, or closing the main window) triggers `AppRuntime::shutdown()`, which aborts background tasks, stops `DesktopBridgeServer`, and shuts down all active drivers concurrently via `futures::future::join_all` within `SHUTDOWN_TIMEOUT`.
- Every subprocess handle and the embedded PTY terminal (`PtySession::drop` reaps with `try_wait` + `kill` + `wait`) also implement `Drop` cleanup as a final safety net.
