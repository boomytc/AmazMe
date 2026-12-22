# Changelog

All notable changes to AmazMe are documented in this file.

## [0.2.0] - 2026-12-22

### Added
- **Bilingual i18n (Chinese / English) & Dynamic Native Menus**:
  - Compile-time verified `LocaleTable` (`ZH_CN` / `EN_US`) and `MenuStrings` with zero engineering jargon and localized `chrono::Local` timestamps.
  - Native macOS menu bar (`AmazMe` / `File` / `Edit` / `View`) dynamically switches languages at runtime and includes `Settings (⌘,)`, `Close Session (⌘W)`, `Switch Model (⌘/)`, `Focus Input (⌘L)`, and `Cycle Permission Mode (Shift+Tab)`.
  - WCAG AA contrast-verified Light / Dark themes plus true `System` appearance live tracking (`set_theme_preference`).
- **Centered 2-Column Settings Modal (`⌘,`)**:
  - Four dedicated tabs: **General** (language, theme, send key, default permission mode), **Providers & Models** (redacted API key / custom Base URL editor with `0600` atomic writes, per-harness default model), **Harnesses** (custom binary path, args, enable toggle, connectivity test with 3s direct / 8s ACP `initialize` timeouts, re-discovery), and **Bridge & Shortcuts** (one-click bridge env copy and shortcut cheatsheet).
- **Codex / Zed-Grade Composer & Stateless Model Catalog**:
  - Searchable, provider-grouped Model Picker Popover (`⌘/`) with Favorites, Recent (MRU), and pre-session stateless model catalog (`load_stateless_model_catalog`).
  - Capability-gated Thinking Depth Popover and Permission Mode Popover (`Shift+Tab`).
  - Live `@file` fuzzy workspace file autocomplete, `+` attachment picker, removable file attachment chips, and session-isolated Composer approval takeover cards.
- **Workspace File Tree, Historical Session Resumption & Session Ergonomics**:
  - Native OS directory picker for adding workspaces, workspace removal with persistence, and `git ls-files` / fallback workspace file indexing (`list_workspace_files`) powering Inspector Tab 1 (`Diff | Files | Preview`) and `@file` mentions.
  - Local historical session scanning (`~/.pi/agent/sessions/**/*.jsonl` + ACP capability-gated `session/list`) with one-click session resumption (`ResumeHistoricalSession`).
  - Automatic session naming from first user prompt (`auto_title_from_prompt`), inline session rename (`RenameSession`), pinning (`TogglePinSession`), unread indicators, attention-watermarked sidebar grouping, consecutive read-only tool call collapsing, and dismissible error banners with contextual CTAs.
- **Adaptive CJK IME Terminal & Window Persistence**:
  - Embedded PTY terminal (`TerminalPaneView`) automatically calculates dynamic rows/columns from live canvas bounds, implements `EntityInputHandler` for native macOS CJK IME input without double-sending, adds one-click output copy, and safely escapes `cd` commands without killing running shells.
  - Desktop window size is restored on startup and persisted safely on resize, window close, and quit.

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
  - Native macOS GPUI desktop runtime (`AppRuntime`) wiring all `UiCommand` actions, real-time `UiEvent` delivery, automatic post-mutation Git diff refresh, native macOS menu bar (`AmazMe`, `File`, `Edit`, `View`), initial window focus, and concurrent zero-orphan teardown on quit.
