# Changelog

All notable changes to AmazMe are documented in this file.

## [0.1.0] - 2026-12-22

### Added
- Rebuilt AmazMe from the ground up as a pure Rust + GPUI Kit native desktop cockpit (zero Electron, zero WebView, zero Node runtime).
- **`amazme-core`**:
  - Unified multi-harness domain types (`HarnessDriver`, `HarnessEvent`, `TimelineEntry`, `ApprovalRequest`, `ContextBudget`, `SandboxAuditInfo`).
  - Production unified diff parser (`parse_unified_diff`) and text diff generator (`diff_texts`).
  - Deterministic O(1)-indexed client state reducer (`AppState`, `AppStateStore`) and cross-session `ApprovalInbox`.
  - Atomic `0600` explicit-only preferences persistence (`PreferencesStore`) with zero implicit memory.
- **`amazme-harness`**:
  - Real wire-protocol drivers for `Pi RPC` (`pi --mode rpc` LF-only JSONL, `details.patch` inline diffs, `get_available_models`, `get_messages`, deduplicated compaction), `DeepSeek Harness` (`dsh --profile acp` + active-tool permission hydration + OS sandbox audit metadata), and `ACP v1` (JSON-RPC 2.0 over stdio, fail-safe `cancelled` on Deny, `-32601` for unknown reverse requests).
  - Non-blocking local harness discovery (`discover_harnesses_async_with_custom`) honoring `custom_harness_paths` and honest adapter detection for `claude-agent-acp` / `codex-acp`.
  - Git diff inspector (`workspace_git_diff`, `current_branch`) and bounded traversal-safe file reader (`read_workspace_file`).
  - Loopback HTTP/1.1 `DesktopBridgeServer` (`127.0.0.1:0`, loopback `Host` header check, 256-bit random Bearer token, `/v1/status`, `/v1/context`, `/v1/sessions`, `/v1/open`, `/v1/action`).
- **`amazme-cli` (`amazme-ctl`)**:
  - Bidirectional CLI supporting `discover`, `status`, `context`, `sessions`, `open <path>[:line[:col]] [--diff]`, `focus`, `prompt`, and `notify`.
- **`amazme-ui`**:
  - Dual Light/Dark restrained design system, macOS borderless fused `TitleBar`, resizable 3-pane cockpit with persisted layout widths, IME-friendly multi-line composer with capability-gated `Steer`/`Follow-Up`, "Start & Send" prompt queueing, explicit context attachment chip, markdown streaming timeline keyed by unique entry IDs with smart auto-scroll, 4-in-1 Inspector (Diff & Files with line jump, responsive Context & Session Tree, Cross-session ApprovalInbox, embedded PTY Terminal with bridge env injection and child reaping), and `⌘K` fuzzy Command Palette.
- **`amazme-app` (`amazme`)**:
  - Native macOS GPUI desktop runtime (`AppRuntime`) wiring all 20 `UiCommand` actions, real-time `UiEvent` delivery, automatic post-mutation Git diff refresh, native macOS menu bar (`AmazMe`, `File`, `Edit`, `View`), initial window focus, and concurrent zero-orphan teardown on quit.
