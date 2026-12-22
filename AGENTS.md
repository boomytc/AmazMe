# AmazMe Repository Guide

AmazMe is a native macOS desktop and web AI workspace built on the **Pi Roam 1.11.0** architecture (`apps/roam` + `apps/roam-mac` + 8 core `packages/*`), branded as **AmazMe** (`AmazingBoom`) and fully isolated for zero-conflict side-by-side operation alongside installed `/Applications/Pi Roam.app`.

## Architecture

- **`packages/*`** (8 workspace libraries): `telemetry`, `schema`, `codemode`, `mcp`, `ai`, `chord`, `durable`, `env`.
- **`apps/roam`**: Node + TypeScript server, web app, and built-in plugins (`apps/roam/plugins/*`).
  - **Compatibility invariant**: Keep `@earendil-works/pi-roam/v1*` package exports and `/_pi-roam/` internal routes unchanged so built-in and third-party Pi Roam plugins remain 100% compatible.
- **`apps/roam-mac`**: Native macOS SwiftUI + WebKit shell (`App/`, `PiKit/` SwiftPM package, `AppTests/`, `UITests/`).
- **`./start.sh`**: Single entry point for launching (`run [--build]`), foreground dev server (`dev`), stopping (`stop`), status (`status`), checking (`check`), testing (`test`), and building (`build`).

## Toolchain & Node Requirement

- **Node `>= 26.15.1`** is strictly required (`apps/roam/src/minimum-node.ts` and `engines.node`).
- On macOS hosts where login-shell `PATH` puts an older Node (e.g. `node@22`) before `/opt/homebrew/bin/node`, always prepend `/opt/homebrew/bin` or set `AMAZME_NODE` / `PI_ROAM_NODE`:
  ```bash
  export PATH="/opt/homebrew/bin:$PATH"
  node -v  # must be >= v26.15.1
  ```
- `apps/roam-mac/PiKit/Sources/Pi/PiRoamCommand.swift` resolves Node in order: explicit `AMAZME_NODE` / `PI_ROAM_NODE` overrides (honored directly without `--version` validation), then auto-discovered `/opt/homebrew/opt/node@26/bin/node` → `/opt/homebrew/bin/node` → `/usr/local/bin/node` → `PATH`, selecting the first binary whose `--version` is `>= 26.15.1`.
- Model provider data under `packages/ai/src/providers/data/` is gitignored; regenerate with `PATH="/opt/homebrew/bin:$PATH" npm run hydrate:model-data` when needed.

## Side-by-Side Isolation Invariants (vs `/Applications/Pi Roam.app`)

AmazMe MUST NEVER collide with Pi Roam (`com.earendil.pi-roam`, port `8799`, `~/Library/Application Support/Pi`, `~/.config/pi`, `pi-roam-socket:*`):

| Resource | Pi Roam | AmazMe |
| --- | --- | --- |
| Default HTTP port | `8799` | **`8899`** (`apps/roam/src/files.ts`) |
| macOS config / data / state / cache | `~/.config/pi`, `~/Library/{Application Support,Logs,Caches}/Pi` | **`~/.config/amazme`**, **`~/Library/{Application Support,Logs,Caches}/AmazMe`** (`packages/env/src/paths.ts`, `Pi.swift`) |
| Windows config / local appdata | `<home>\.config\pi`, `%LOCALAPPDATA%\Pi` | **`<home>\.config\amazme`**, **`%LOCALAPPDATA%\AmazMe`** |
| Linux / XDG | `$XDG_*_HOME/pi` | **`$XDG_*_HOME/amazme`** |
| Socket short-link folder & take lock | `pi`, `pi-roam-socket:*` | **`amazme`**, **`amazme-socket:*`** (`apps/roam/src/local-socket.ts`) |
| Windows named pipe & HMAC domain | `\\.\pipe\pi-roam-`, `pi-roam-channel-v1\0` | **`\\.\pipe\amazme-`**, **`amazme-channel-v1\0`** (`apps/roam/src/local-pipe.ts`) |
| Managed preferences / policy paths | `com.earendil.pi`, `/Library/Application Support/Pi`, `/etc/pi`, `HKLM\SOFTWARE\Policies\Pi` | **`app.amazingboom.amazme`**, **`/Library/Application Support/AmazMe`**, **`/etc/amazme`**, **`HKLM\SOFTWARE\Policies\AmazMe`** (`apps/roam/src/config/places.ts`) |
| macOS bundle IDs & product names | `com.earendil.pi-roam[.dev]`, `Pi Roam[ Dev]` | **`app.amazingboom.amazme[.dev]`**, **`AmazMe[ Dev]`** (`apps/roam-mac/Config/App.xcconfig`) |
| macOS WebKit data store / runtime / menu bar | `pi-roam:<key>`, `Pi/runtime`, autosave `Pi` | **`amazme:<key>`**, **`AmazMe/runtime`**, autosave **`AmazMe`** |

`./start.sh stop` must ONLY terminate AmazMe desktop apps and AmazMe checkout/server processes, never touching `/Applications/Pi Roam.app` or port `8799`.

Note: While AmazMe's own server, daemon, socket, and desktop app state are fully isolated under `~/.config/amazme` and `~/Library/*/AmazMe`, user-authored agent prompt and skill locations (`~/.config/pi/AGENTS.md`, `~/.config/pi/skills`, `~/.agents/skills`) intentionally remain shared with Pi CLI/Roam.

## Mandatory Verification Gates

Run with `PATH="/opt/homebrew/bin:$PATH"`:

1. **Lint, typecheck & machine-path check**:
   ```bash
   PATH="/opt/homebrew/bin:$PATH" npm run check
   ```
2. **Packages & Roam tests**:
   ```bash
   PATH="/opt/homebrew/bin:$PATH" npm --prefix packages/env run build
   PATH="/opt/homebrew/bin:$PATH" PI_ENV_DAEMON="" npm --prefix packages/env test -- test/paths.test.ts
   PATH="/opt/homebrew/bin:$PATH" npm --prefix apps/roam test
   ```
3. **macOS Swift lint (`swift-format --strict`) & PiKit tests**:
   ```bash
   (cd apps/roam-mac && ./scripts/test-pikit.sh)
   ```
4. **macOS App build (`AmazMe Dev.app`)**:
   ```bash
   (cd apps/roam-mac && xcodebuild -scheme Pi -destination 'platform=macOS,arch=arm64' -derivedDataPath build/dd -quiet build)
   ```

## Security, Privacy & Attribution Rules

- **Zero personal secrets / identifiers**: Never commit API keys, OAuth tokens, personal account IDs/UUIDs, machine-specific absolute paths, or local session state.
- **MIT license & upstream attribution**: Preserve `LICENSE` attribution for both **Earendil Inc.** (upstream Pi Roam) and **AmazingBoom / AmazMe Contributors**.
