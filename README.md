# AmazMe

**Native Rust + GPUI multi-harness desktop cockpit for AI coding agents.**

English | [简体中文](README.zh.md)

AmazMe orchestrates `Pi`, `DeepSeek Harness`, and `ACP`-compatible coding agents side by side in a single Metal-accelerated native macOS workspace. Built directly on Rust, [GPUI Kit](https://crates.io/crates/gpui-kit), and Tokio — with **zero Electron**, **zero WebView**, **zero hidden context**, and **zero gamified clutter**.

## Why AmazMe

- **Pure Native Performance**: Metal GPU rendering via GPUI Kit with native macOS borderless fused titlebar, standard macOS menu bar (`AmazMe` / `File` / `Edit` / `View`), crisp Light & Dark themes, and CJK IME-friendly multiline input.
- **Multi-Harness First-Class Citizens**: Run `Pi RPC`, `DeepSeek Harness`, and `ACP v1` agents concurrently across workspaces without locking into a single vendor CLI.
- **Zero Hidden Context**: AmazMe persists only explicit UI preferences and workspace paths (`0600` atomic JSON) — never personal profiles, prompt history, or invisible system prompts. Desktop context is attached to a turn **only** when you explicitly toggle it in the composer, formatted transparently in `<desktop_context>`.
- **OS Sandbox & Approval Transparency**: Inspect OS-level sandbox enforcement (`Seatbelt` / workspace-write / read-only / blocked roots) directly on tool cards, and resolve permissions across all parallel sessions from a unified **Approval Inbox**.
- **Bidirectional Desktop Bridge (`amazme-ctl`)**: Every harness child process and embedded PTY receives loopback bridge credentials (`$AMAZME_BRIDGE_URL`, `$AMAZME_BRIDGE_TOKEN`), and per-session `Pi` children (plus embedded PTYs restarted after a session becomes active) also receive `$AMAZME_SESSION_ID` (shared multi-session ACP/DSH children do not bind a single session ID), so scripts and agent tools can query workspace context or jump straight to files and Git diffs in the Inspector.

## Supported Harnesses

| Harness | Protocol | Capabilities |
| --- | --- | --- |
| **Pi** | `pi --mode rpc` (LF-only JSONL over stdio) | Streaming text & thinking, `steer` / `follow_up`, live model & thinking-level switching, context stats & compaction, session tree & `fork`, bidirectional `extension_ui_request` |
| **DeepSeek Harness (DSH)** | `dsh --profile acp` (or local workspace `pnpm --dir <repo> run --silent dsh --profile acp`) | Streaming updates, thinking-level control, approvals (hydrated from active tools), OS sandbox enforcement audit metadata (`SandboxAuditInfo`) |
| **ACP v1 Agents** (`Claude Code` via `claude-agent-acp`, `Codex` via `codex-acp`, `Gemini CLI`, `OpenCode`, custom) | JSON-RPC 2.0 ACP v1 over stdio | `initialize`, `session/new`, `session/prompt`, `session/cancel`, streaming `session/update` (including inline diffs & usage), reverse `session/request_permission` |

## Cockpit Architecture

```mermaid
flowchart LR
    UI["amazme-ui\nGPUI Views · 4-in-1 Inspector · PTY"] <--> APP["amazme-app\nAppRuntime · Menus · Lifecycle"]
    APP <--> HARNESS["amazme-harness\nPi RPC · DSH · ACP · Git · Bridge"]
    CTL["amazme-ctl\nCLI Client"] <-->|127.0.0.1:0 + 256-bit Bearer| HARNESS
    UI --> CORE["amazme-core\nDomain · Diff · AppStateStore · Prefs"]
    HARNESS --> CORE
    APP --> CORE
```

See [docs/architecture.md](docs/architecture.md) for the full 5-crate architecture, protocol boundaries, and zero-orphan process lifecycle guarantees.

### 4-in-1 Right Inspector

1. **Diff & Files**: Workspace Git diff (`Unified` / `Split`) plus syntax-labeled file preview with line highlighting.
2. **Context & Tree**: Stacked token budget breakdown (System / History / Tool Outputs / Images / Remaining), Prompt Cache hit rate, cost, one-click `Compact`, and recursive **Session Branch Tree** with per-node `Fork`.
3. **Approvals**: Global cross-session `ApprovalInbox` aggregating pending tool, shell, and extension requests across every running harness.
4. **Terminal**: Embedded native PTY terminal (`portable-pty` + `alacritty_terminal`) synced to your active workspace with full ANSI color and theme support.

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
amazme-ctl notify "Build Ready" "All 54 workspace tests passed" --level info
```

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘K` | Open fuzzy Command Palette |
| `⌘N` | Create new session in active workspace |
| `⌘B` | Toggle left Sidebar |
| `⌘I` | Toggle right 4-in-1 Inspector |
| `⌘J` | Open & focus embedded PTY Terminal |
| `⌘⇧T` | Toggle Light / Dark theme |
| `⌘⏎` | Approve top pending request (when Approvals panel is focused) |
| `⌘⌫` | Deny top pending request (when Approvals panel is focused) |
| `Esc` | Dismiss palette/input or abort active streaming turn (passes raw `0x1b` when Terminal is focused) |
| `Enter` / `⇧Enter` | Send prompt / Insert newline |
| `⌘Q` | Quit AmazMe gracefully (terminates all child harnesses & bridge) |

## Quick Start

### Prerequisites

- Rust toolchain (`edition = 2024`, tested on macOS Apple Silicon / Intel)
- Optional local harnesses on `PATH`: `pi`, `dsh`, `claude-agent-acp`, `codex-acp`, `gemini`, `opencode`, or custom paths in `preferences.json` (`custom_harness_paths`)

### Build & Run

```bash
# Launch desktop cockpit (debug)
./start.sh

# Launch desktop cockpit (optimized release)
./start.sh --release

# Build release binaries for the entire workspace
./start.sh build --release

# Run quality gates (fmt + strict clippy -D warnings + all tests)
./start.sh check
./start.sh test
```

### Measured Release Binary Sizes (macOS arm64)

| Binary | Size |
| --- | --- |
| `target/release/amazme` | **31.07 MiB** (`32,576,640` bytes) |
| `target/release/amazme-ctl` | **2.24 MiB** (`2,352,112` bytes) |

## License

MIT — see [LICENSE](LICENSE).
