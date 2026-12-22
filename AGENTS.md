# AGENTS.md — AmazMe Development Guide

AmazMe is a pure Rust + GPUI Kit native desktop cockpit for orchestrating multiple AI coding-agent harnesses (`Pi`, `DeepSeek Harness`, and `ACP`-compatible agents) side by side.

## Workspace Layout

```text
crates/
├── amazme-core     # Shared domain types, unified diff engine, AppStateStore reducer, PreferencesStore
├── amazme-harness  # Pi RPC, DeepSeek Harness, ACP drivers, discovery, Git/file helpers, loopback Bridge server
├── amazme-cli      # Bidirectional CLI (`amazme-ctl`) for inspecting & driving a running cockpit
├── amazme-ui       # Native GPUI Kit views, 4-in-1 Inspector, embedded PTY terminal, ⌘K command palette
└── amazme-app      # Native desktop entry point (`amazme`), AppRuntime actor, macOS menu bar
```

Dependency direction is strictly acyclic:

- `amazme-core` has zero UI, runtime, or driver dependencies.
- `amazme-harness` depends only on `amazme-core`.
- `amazme-ui` depends only on `amazme-core` and `gpui-kit` (+ `portable-pty` / `alacritty_terminal`).
- `amazme-cli` depends on `amazme-core` and `amazme-harness`.
- `amazme-app` wires `amazme-core`, `amazme-harness`, and `amazme-ui`.

## Mandatory Quality Gates

Run all three gates before considering any change complete:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Or via `./start.sh check && ./start.sh test`.

## Architectural Invariants

1. **Zero Hidden Context / Zero Implicit Memory**
   - `PreferencesStore` persists only explicit UI layout, theme mode, registered workspaces, and default/custom harness settings (`0600` atomic write).
   - Never persist or silently inject user profiles, prompt history, or implicit editor state.
   - Desktop context is attached to prompts only when the user explicitly opts in, transparently formatted via `amazme_harness::format_explicit_desktop_context`.

2. **Zero Orphan Processes**
   - Every harness subprocess (`PiRpcDriver`, `DshDriver`, `AcpDriver`) and embedded PTY (`TerminalPaneView`) must close stdin / drop PTY master, wait briefly for graceful exit, force-kill on timeout, and clean up inside `Drop`.
   - `AppRuntime::shutdown` must terminate all active harness sessions and stop `DesktopBridgeServer` on app quit or window close.
   - Verify zero lingering child processes after running integration or manual tests.

3. **Security & Isolation**
   - `DesktopBridgeServer` binds strictly to `127.0.0.1:0`, rejects non-loopback `Host` headers (`403`), and requires a per-launch 256-bit random Bearer token checked in constant time.
   - File reads (`read_workspace_file`) use bounded reads (`AsyncReadExt::take`) and canonicalize paths to block traversal and symlink escape; external opens (`validate_external_target`) block non-`http(s)` URI schemes and shell interpolation (`rundll32.exe` / `explorer.exe` on Windows, `open` on macOS, `xdg-open` on Linux).
   - ACP permission denial (`ApprovalOutcome::Deny`) never falls back to approving an `allow_*` option; when no `reject_*` option exists, it replies with `cancelled`.
   - Never interpolate untrusted strings into a shell command.

4. **Strict Lints & Code Hygiene**
   - Workspace lints deny `unsafe_code`, `clippy::dbg_macro`, `clippy::todo`, and `clippy::unimplemented`.
   - Keep code identifiers in English, avoid dead compatibility shims, and avoid adding new external crates unless strictly necessary.
   - Keep all file path handling cross-platform (`std::path::Path` / `PathBuf`).
