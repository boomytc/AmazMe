# AmazMe

**Native Rust + GPUI multi-harness desktop cockpit for AI coding agents.**

English | [简体中文](README.zh.md)

AmazMe orchestrates `Pi`, `DeepSeek Harness`, and `ACP`-compatible coding agents side by side in a single Metal-accelerated native macOS workspace. Built directly on Rust, [GPUI Kit](https://crates.io/crates/gpui-kit), and Tokio — with **zero Electron**, **zero WebView**, **zero hidden context**, and **zero gamified clutter**.

## Why AmazMe

- **Pure Native Bilingual Experience**: Metal GPU rendering via GPUI Kit with native macOS borderless fused titlebar, dynamic Chinese / English i18n (`LocaleTable`), live bilingual native menu bar (`AmazMe` / `File` / `Edit` / `View`), WCAG AA Light / Dark / System themes, window size memory, and native CJK IME input.
- **Multi-Harness First-Class Citizens**: Run `Pi RPC`, `DeepSeek Harness`, and `ACP v1` agents concurrently across workspaces with a centered 2-column **Settings** modal (`⌘,`) for redacted provider keys/base URLs, custom harness binaries/args, and connectivity probes (3s direct / 8s ACP `initialize`).
- **Codex / Zed-Grade Composer**: Searchable, provider-grouped **Model Picker Popover** (`⌘/`) with Favorites, Recent (MRU), and pre-session stateless model catalog; capability-gated **Thinking Depth** & **Permission Mode** (`Shift+Tab`) popovers; live `@file` fuzzy workspace file completion & attachments; and session-isolated approval takeover cards.
- **Workspace File Tree, Session History & Clean Timeline**: Native OS directory picker, workspace file browsing (`Diff | Files | Preview`), local **Historical Session** scanning & one-click resumption, automatic session naming from the first prompt, inline renaming, pinning, unread indicators, and collapsed consecutive read-only tool calls.
- **Zero Hidden Context & Secret Hygiene**: AmazMe persists only explicit UI preferences and workspace paths (`0600` atomic JSON) — never personal profiles, prompt history, or invisible system prompts. Provider keys are stored atomically with `0600` permissions and surfaced to the UI strictly as redacted masks (`sk-...a1b2`). Desktop context is attached to a turn **only** when you explicitly toggle it in the composer, formatted transparently in `<desktop_context>`.
- **OS Sandbox & Approval Transparency**: Inspect OS-level sandbox enforcement (`Seatbelt` / workspace-write / read-only / blocked roots) directly on tool cards, and resolve permissions across all parallel sessions from a unified **Approval Inbox** with inline timeline resolution writeback.
- **Bidirectional Desktop Bridge (`amazme-ctl`)**: Every harness child process and embedded PTY receives loopback bridge credentials (`$AMAZME_BRIDGE_URL`, `$AMAZME_BRIDGE_TOKEN`), and per-session `Pi` children (plus embedded PTYs restarted after a session becomes active) also receive `$AMAZME_SESSION_ID` (shared multi-session ACP/DSH children do not bind a single session ID), so scripts and agent tools can query workspace context or jump straight to files and Git diffs in the Inspector.

## Supported Harnesses

| Harness | Protocol | Capabilities |
| --- | --- | --- |
| **Pi** | `pi --mode rpc` (LF-only JSONL over stdio) | Streaming text & thinking, `steer` / `follow_up`, live model & thinking-level switching, context stats & compaction, session tree & `fork`, session rename, local JSONL historical session resume, bidirectional `extension_ui_request` |
| **DeepSeek Harness (DSH)** | `dsh --profile acp` (or local workspace `pnpm --dir <repo> run --silent dsh --profile acp`) | Streaming updates, real `configOptions` thinking-level control, permission mode switching, approvals (hydrated from active tools), OS sandbox enforcement audit metadata (`SandboxAuditInfo`) |
| **ACP v1 Agents** (`Claude Code` via `claude-agent-acp`, `Codex` via `codex-acp`, `Gemini CLI`, `OpenCode`, custom) | JSON-RPC 2.0 ACP v1 over stdio | `initialize`, `session/new`, `session/prompt`, `session/cancel`, `session/set_config_option` / `session/set_mode`, capability-gated `session/list` & `session/load`, streaming `session/update` (including inline diffs & usage), reverse `session/request_permission` |

## Cockpit Architecture

```mermaid
flowchart LR
    UI["amazme-ui\nGPUI Views · Settings · i18n · 4-in-1 Inspector · IME PTY"] <--> APP["amazme-app\nAppRuntime · Bilingual Menus · Lifecycle"]
    APP <--> HARNESS["amazme-harness\nPi RPC · DSH · ACP · Providers · Git · Bridge"]
    CTL["amazme-ctl\nCLI Client"] <-->|127.0.0.1:0 + 256-bit Bearer| HARNESS
    UI --> CORE["amazme-core\nDomain · Diff · AppStateStore · Prefs"]
    HARNESS --> CORE
    APP --> CORE
```

See [docs/architecture.md](docs/architecture.md) for the full 5-crate architecture, protocol boundaries, and zero-orphan process lifecycle guarantees.

### 4-in-1 Right Inspector

1. **Diff & Files**: Workspace Git diff (`Unified` / `Split`), searchable workspace file tree (`Files`), and syntax-labeled file preview with line highlighting and one-click attach to prompt.
2. **Context & Tree**: Honest non-zero stacked token budget breakdown (System / History / Tool Outputs / Images / Remaining), Prompt Cache hit rate, cost, capability-gated one-click `Compact`, and recursive **Session Branch Tree** with per-node `Fork`.
3. **Approvals**: Global cross-session `ApprovalInbox` aggregating pending tool, shell, and extension requests across every running harness with per-request reply inputs and inline diff previews.
4. **Terminal**: Embedded native PTY terminal (`portable-pty` + `alacritty_terminal`) with live canvas-driven auto-resizing, native macOS CJK IME (`EntityInputHandler`) without double-sending, one-click output copy, and safe shell-escaped `Sync CWD`.

## Bidirectional CLI (`amazme-ctl`)

When AmazMe is running, it starts a loopback-only HTTP/1.1 bridge on `127.0.0.1:0` authenticated with a per-launch 256-bit random Bearer token.

```bash
# Probe locally installed harnesses (works offline without a running desktop app)
./start.sh ctl discover
./start.sh ctl discover --json

# Inside an AmazMe harness session or embedded PTY terminal (or with --url / --token):
amazme-ctl status
amazme-ctl context --json
amazme-ctl sessions --json
amazme-ctl open src/main.rs:42
amazme-ctl open crates/amazme-app/src/runtime.rs --diff
amazme-ctl prompt "Run cargo test and summarize failures" --mode follow-up
amazme-ctl notify "Build Ready" "All 101 workspace tests passed" --level info
```

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘,` | Open centered Settings modal |
| `⌘K` | Open bilingual fuzzy Command Palette |
| `⌘/` | Open searchable Model Picker Popover |
| `⌘L` | Focus prompt Composer |
| `Shift+Tab` | Cycle Permission Mode (when not in Terminal) |
| `⌘O` | Add workspace folder |
| `⌘N` | Create new session in active workspace |
| `⌘W` | Close active session |
| `⌘B` | Toggle left Sidebar |
| `⌘I` | Toggle right 4-in-1 Inspector |
| `⌘J` | Open & focus embedded PTY Terminal |
| `⌘⇧T` | Toggle Light / Dark theme |
| `⌘⏎` | Approve top pending request (when Approvals panel is focused) |
| `⌘⌫` | Deny top pending request (when Approvals panel is focused) |
| `Esc` | Dismiss palette/popover or abort active streaming turn (passes raw `0x1b` when Terminal is focused) |
| `Enter` / `⇧Enter` | Send prompt / Insert newline (configurable to `⌘Enter` in Settings) |
| `⌘Q` | Quit AmazMe gracefully (persists window size & terminates all child harnesses & bridge) |

## Quick Start

### Prerequisites

- Rust toolchain (`edition = 2024`, tested on macOS Apple Silicon / Intel)
- Optional local harnesses on `PATH`: `pi`, `dsh`, `claude-agent-acp`, `codex-acp`, `gemini`, `opencode`, or custom paths/args configured in **Settings → Harnesses** (`preferences.json`)

### Build & Run

```bash
# Launch desktop cockpit (debug)
./start.sh

# Launch desktop cockpit (optimized release)
./start.sh --release

# Build release binaries for the entire workspace
./start.sh build --release

# Run quality gates (fmt + strict clippy -D warnings + all 101 tests)
./start.sh check
./start.sh test
```

### Measured Release Binary Sizes (macOS arm64)

| Binary | Size |
| --- | --- |
| `target/release/amazme` | **33.24 MiB** (`34,858,368` bytes) |
| `target/release/amazme-ctl` | **2.33 MiB** (`2,443,392` bytes) |

## License

MIT — see [LICENSE](LICENSE).
