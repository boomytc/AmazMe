# AmazMe storage locations

The [server](../../../apps/roam/src/files.ts), [environment client](../src/paths.ts) and
[daemon](../daemon/src/paths.rs) use the directories in [the shared test fixture](platform-paths.json).
For the current instance, run `node --conditions=source apps/roam/src/bin.ts paths` from the project root.
The Mac runtime, device policy and agent configuration are listed separately from the fixture.

## The layout

A Pi in the upstream documentation corresponds to an AmazMe instance. Its name is `default` unless specified
with `--pi <name>`. The family folder is `AmazMe` in Apple's Library and Windows local app data, and
`amazme` under XDG and `.config`. These locations are independent of a Pi Roam installation.

| What | macOS | Linux and Android | Windows |
| --- | --- | --- | --- |
| Shared plugin root | `~/.config/amazme/plugins` | `$XDG_CONFIG_HOME/amazme/plugins` | `%USERPROFILE%\.config\amazme\plugins` |
| Agent files (`AGENTS.md`, `skills/`, `prompts/`) | `~/.config/amazme` | `~/.config/amazme` | `%USERPROFILE%\.config\amazme` |
| Machine MCP configuration | `~/.config/amazme/mcp.json` | `~/.config/amazme/mcp.json` | `%USERPROFILE%\.config\amazme\mcp.json` |
| Instance configuration (`pi.json`, `mcp.json`, `plugins/`) | `~/.config/amazme/server/<name>` | `$XDG_CONFIG_HOME/amazme/server/<name>` | `%USERPROFILE%\.config\amazme\server\<name>` |
| The machine's device policy (read only by Pi's tools; each file also from `<stem>.d/*.json`) | `/Library/Application Support/AmazMe/<file>`; for `pi.json` then the managed preferences `app.amazingboom.amazme`, key `Policy` | `/etc/amazme/<file>` | for `pi.json` only the registry value `HKLM\SOFTWARE\Policies\AmazMe\Policy` (a REG_SZ) |
| A Pi's data (stores, sign-ins, sockets) | `~/Library/Application Support/AmazMe/pis/<name>` | `$XDG_DATA_HOME/amazme/pis/<name>` | `%LOCALAPPDATA%\AmazMe\pis\<name>` |
| A Pi's state (its log, `logs/server.log`) | `~/Library/Logs/AmazMe/pis/<name>` | `$XDG_STATE_HOME/amazme/pis/<name>` | `%LOCALAPPDATA%\AmazMe\logs\pis\<name>` |
| A Pi's cache (Node's compile cache) | `~/Library/Caches/AmazMe/pis/<name>` | `$XDG_CACHE_HOME/amazme/pis/<name>` | `%LOCALAPPDATA%\AmazMe\cache\pis\<name>` |
| pi-env's data (enrollment, credentials, installed binary) | `~/Library/Application Support/AmazMe/env` | `~/.local/share/amazme/env` | `%LOCALAPPDATA%\AmazMe\env` |
| pi-env's state (`agent.log`, `status.json`) | `~/Library/Logs/AmazMe/env` | `~/.local/state/amazme/env` | `%LOCALAPPDATA%\AmazMe\logs\env` |
| The pi-env binary deployed over SSH | `~/Library/Application Support/AmazMe/tools` | `~/.local/share/amazme/tools` | `%LOCALAPPDATA%\AmazMe\tools` |
| The uploads (files the composer attaches, images the agents make), one folder per session, on every machine the agents work on | `~/Library/Application Support/AmazMe/uploads/<session>` | `~/.local/share/amazme/uploads/<session>` | `%LOCALAPPDATA%\AmazMe\uploads\<session>` |
| The Mac app's own files | `~/Library/Application Support/AmazMe/runtime`, `…/backups` | no app | no app yet |

- **The variables.** On Linux and Android each `XDG_*_HOME` that is an absolute path moves its kind; unset, empty or
  relative, its default is used (`~/.config`, `~/.local/share`, `~/.local/state`, `~/.cache`). On Windows the same
  holds for `LOCALAPPDATA` (default `<home>\AppData\Local`); the config is `.config\amazme` in the home, one tree with
  macOS's and Linux's default, made with its parents in one make. macOS reads no variable: an app started from Finder does not see a shell's
  variables, and the Mac app and `pi-roam` in Terminal must find one Pi in one place. Every other POSIX system follows
  Linux.
- **pi-env reads no `XDG_*` variable.** Its folders are the Linux defaults, whatever the variables say: its commands
  run from login shells, plain `ssh host command`s, cron and service managers, which set the variables differently or
  not at all, and each must find the one enrollment (one shell's install would otherwise enroll the machine again,
  another's uninstall remove nothing). A variable that would move them is named in a warning
  ([agent.md](agent.md)). `%LOCALAPPDATA%` is the same in every process of a Windows user, so it counts.
- **The device policy** is the machine admin's: no variable moves it (a person sets their own variables), and every
  file, link and folder on the way must be root's (macOS: also the `admin` group's) and writable by nobody else. Each
  config file is read from the device policy before the Pi's own (`pi.json`, `mcp.json`, `models.json`,
  `keybindings.json`; drop-ins by name after the file). Pi's tools never write there or into a Pi's config.
- **The home** is the user's home folder (`HOME`; on Windows the profile folder), and every path derives from it: a
  test that sets `HOME` moves them all.
- **One folder.** `pi-roam --dir <path>` keeps all of a Pi's kinds in that folder (its log in `logs/`, its cache in
  `cache/`), `pi-env --state <dir>` all of pi-env's.
- **A Pi's plugin sources** live in its data: `plugin-sources/` (one link per source, a plugin root) and
  `plugin-copies/` (the fetched copies, outside every root), both private; `pi-roam paths` names them `sources` and
  `copies`.
- **Plugin roots.** An instance loads its own plugins before the shared AmazMe plugins. With `--dir`, only the
  instance root is used. The instance reads its own `pi.json` and the device policy.
- **Agent files.** Global instructions fall back to the sibling `pi` directory. Skills and prompt templates
  include both directories, with AmazMe taking priority within each scope. Machine MCP configuration
  stays in `~/.config/amazme/mcp.json` on the machine where the session works, independent of XDG overrides.
  Project `.pi/mcp.json` files are disabled by default.
- **The Pis of a machine** are the folders with a Pi's name in the Pis' data folder (`…/AmazMe/pis`, `…/amazme/pis`). The
  vault's key folders (`.<name>.secrets-key-*`) lie beside a Pi's data folder there.
- **The `pis`, `server` and `env` levels** keep each tool's folders apart under the family folder: a Pi may be named
  `env` or `tools`.
- **pi-env deployed over SSH** to another machine goes where that machine's system puts it: pi-env's probe reports
  the remote system, its home and (Windows) `LOCALAPPDATA`, and the column of that system applies. The binary is `pi-env-<content hash>` (`.exe` on Windows) in the Tools folder.
- **The uploads** are written by Pi Roam through the environment of the machine the agents work on, so they follow
  pi-env's rule: no `XDG_*` variable moves them, and on Windows `LOCALAPPDATA` comes from that machine (its daemon's
  `hello`, [protocol.md](protocol.md)). They belong to no one Pi: a session's id names its folder (a start screen's
  files, its workspace's id), and every Pi working on the machine shares the uploads folder.
- **The console host** a Windows daemon runs terminals with (`conpty.dll` and `OpenConsole.exe`, embedded in the
  daemon) is written on first use to `conpty-<content hash>` in the Tools folder, the daemon's own or a deployed one's.
- **Not in the layout yet:** the coding agent's `~/.pi/agent`.
- On macOS everything but the settings, logs and caches is one tree, `~/Library/Application Support/AmazMe/`. Time
  Machine skips `~/Library/Logs` and `~/Library/Caches`.

## Short paths for sockets

A Pi's server and its supervisor are reached through socket files in its data folder (`server.sock`,
`supervisor.sock`). A socket's path may be at most 103 bytes on macOS and 108 on Linux, and Application Support paths
are long. When a socket path is longer, Pi Roam binds and connects through a short link: a symbolic link to the data
folder, named by the first 16 hex digits of the SHA-256 of the data folder's real path, in a folder `amazme` of

- macOS: the per-user temporary folder (`getconf DARWIN_USER_TEMP_DIR`, private to the user, emptied at boot, its
  daily cleanup never removes links);
- Linux and Android: `$XDG_RUNTIME_DIR` when it is an absolute path; without it a too long path is refused.

The socket file stays in the data folder and stays the lock; the link holds no state, and any process of the user
remakes it. A program that can bind or connect with a longer address (the Mac app's `CommandChannel`) uses the socket
path itself.

On macOS, kept terminals use the system’s per-user temporary folder when the socket path under
`TMPDIR` would exceed 103 bytes. The daemon keeps the same scope and holder identifiers, so a
connection using the default temporary folder can reattach to the terminal. See [Where holders live](protocol.md#where-holders-live).
