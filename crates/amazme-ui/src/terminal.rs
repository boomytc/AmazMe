//! Native GPUI embedded PTY terminal backed by `portable-pty` and `alacritty_terminal`.
//!
//! Features:
//! - Automatic container-driven PTY resizing via `canvas` prepaint bounds + `window.defer`
//! - Native macOS Chinese IME support via `EntityInputHandler` with zero double-send
//! - One-click Copy Output to clipboard with floating notification feedback
//! - Non-destructive `Sync CWD` (`cd <quoted>\r`) preserving scrollback and shell state

use std::cell::Cell;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use alacritty_terminal::Term;
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Processor};
use amazme_core::ResolvedLocale;
use gpui_kit::component::{
    Icon, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Paste,
    notification::Notification,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parking_lot::Mutex;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::Notify;

use crate::i18n::strings;
use crate::theme::{CockpitPalette, MONO_FONT_FAMILY, palette};

const INITIAL_COLS: usize = 80;
const INITIAL_ROWS: usize = 24;
const MIN_TERM_COLS: usize = 20;
const MAX_TERM_COLS: usize = 300;
const MIN_TERM_ROWS: usize = 4;
const MAX_TERM_ROWS: usize = 120;
const CELL_WIDTH_PX: f32 = 7.25;
const CELL_HEIGHT_PX: f32 = 16.0;
const VIEWPORT_PAD_X: f32 = 20.0;
const VIEWPORT_PAD_Y: f32 = 16.0;
const MAX_READ_BUFFER: usize = 8192;

/// Compute discrete `(cols, rows)` from container pixel bounds and cell metrics.
///
/// Returns `None` if container dimensions are non-positive or too small to measure reliably.
pub fn compute_terminal_dimensions(
    width_px: f32,
    height_px: f32,
    cell_width_px: f32,
    cell_height_px: f32,
) -> Option<(usize, usize)> {
    if !width_px.is_finite()
        || !height_px.is_finite()
        || width_px <= 1.0
        || height_px <= 1.0
        || cell_width_px <= 0.0
        || cell_height_px <= 0.0
    {
        return None;
    }
    let inner_w = (width_px - VIEWPORT_PAD_X).max(cell_width_px * MIN_TERM_COLS as f32);
    let inner_h = (height_px - VIEWPORT_PAD_Y).max(cell_height_px * MIN_TERM_ROWS as f32);
    let cols = ((inner_w / cell_width_px).floor() as usize).clamp(MIN_TERM_COLS, MAX_TERM_COLS);
    let rows = ((inner_h / cell_height_px).floor() as usize).clamp(MIN_TERM_ROWS, MAX_TERM_ROWS);
    Some((cols, rows))
}

/// Format a safe, shell-quoted `cd` command for non-destructive CWD synchronization.
pub fn format_cd_command(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(target_os = "windows")]
    {
        let escaped = raw.replace('"', "\"\"");
        format!("cd /d \"{escaped}\"\r")
    }
    #[cfg(not(target_os = "windows"))]
    {
        let escaped = raw.replace('\'', "'\\''");
        format!("cd '{escaped}'\r")
    }
}

#[derive(Debug, Clone, Copy)]
struct GridSize {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// Visual styling attributes for a contiguous run of terminal cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSpanStyle {
    pub fg: AnsiColor,
    pub bg: AnsiColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
    pub inverse: bool,
}

impl Default for TerminalSpanStyle {
    fn default() -> Self {
        Self {
            fg: AnsiColor::Named(NamedColor::Foreground),
            bg: AnsiColor::Named(NamedColor::Background),
            bold: false,
            italic: false,
            underline: false,
            dim: false,
            inverse: false,
        }
    }
}

/// Run-length encoded span of characters sharing the same style inside one terminal row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpan {
    pub text: String,
    pub style: TerminalSpanStyle,
}

/// Snapshot of a single visible terminal row ready for GPUI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalRow {
    pub row_index: usize,
    pub spans: Vec<TerminalSpan>,
}

/// Snapshot of the terminal cursor position and visibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalCursor {
    pub row: usize,
    pub col: usize,
    pub visible: bool,
}

/// Off-screen VT100/xterm terminal grid backed by `alacritty_terminal`.
pub struct TerminalGrid {
    term: Term<VoidListener>,
    processor: Processor,
}

impl TerminalGrid {
    pub fn new(columns: usize, screen_lines: usize) -> Self {
        let size = GridSize {
            columns: columns.max(2),
            screen_lines: screen_lines.max(2),
        };
        let term = Term::new(Config::default(), &size, VoidListener);
        Self {
            term,
            processor: Processor::new(),
        }
    }

    pub fn advance(&mut self, bytes: &[u8]) {
        self.processor.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, columns: usize, screen_lines: usize) {
        let size = GridSize {
            columns: columns.max(2),
            screen_lines: screen_lines.max(2),
        };
        self.term.resize(size);
    }

    pub fn clear(&mut self) {
        // Clear entire screen + scrollback and home cursor.
        self.advance(b"\x1b[3J\x1b[2J\x1b[H");
    }

    pub fn scroll_display(&mut self, delta_lines: i32) {
        self.term.scroll_display(Scroll::Delta(delta_lines));
    }

    pub fn columns(&self) -> usize {
        self.term.columns()
    }

    pub fn screen_lines(&self) -> usize {
        self.term.screen_lines()
    }

    pub fn cursor(&self) -> TerminalCursor {
        let point = self.term.grid().cursor.point;
        let visible = self.term.mode().contains(TermMode::SHOW_CURSOR)
            && self.term.grid().display_offset() == 0;
        TerminalCursor {
            row: point.line.0.max(0) as usize,
            col: point.column.0,
            visible,
        }
    }

    /// Snapshot visible rows as run-length encoded styled spans.
    pub fn snapshot_rows(&self) -> Vec<TerminalRow> {
        let cols = self.columns();
        let lines = self.screen_lines();
        let grid = self.term.grid();
        let display_offset = grid.display_offset() as i32;
        let cursor = self.cursor();

        let mut rows = Vec::with_capacity(lines);
        for row_idx in 0..lines {
            let line = Line(row_idx as i32 - display_offset);
            let mut spans: Vec<TerminalSpan> = Vec::new();
            let mut last_non_empty_col = 0usize;

            for col_idx in 0..cols {
                let cell = &grid[line][Column(col_idx)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let is_cursor = cursor.visible && cursor.row == row_idx && cursor.col == col_idx;
                let has_bg = !matches!(cell.bg, AnsiColor::Named(NamedColor::Background));
                if cell.c != ' ' || has_bg || is_cursor || cell.flags.contains(Flags::INVERSE) {
                    last_non_empty_col = col_idx + 1;
                }
            }

            let render_cols = last_non_empty_col.max(if cursor.visible && cursor.row == row_idx {
                (cursor.col + 1).min(cols)
            } else {
                0
            });

            for col_idx in 0..render_cols {
                let cell = &grid[line][Column(col_idx)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let is_cursor = cursor.visible && cursor.row == row_idx && cursor.col == col_idx;
                let style = TerminalSpanStyle {
                    fg: cell.fg,
                    bg: cell.bg,
                    bold: cell.flags.contains(Flags::BOLD),
                    italic: cell.flags.contains(Flags::ITALIC),
                    underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                    dim: cell.flags.contains(Flags::DIM),
                    inverse: cell.flags.contains(Flags::INVERSE) ^ is_cursor,
                };
                let ch = if cell.c == '\0' { ' ' } else { cell.c };

                if let Some(last) = spans.last_mut()
                    && last.style == style
                {
                    last.text.push(ch);
                } else {
                    spans.push(TerminalSpan {
                        text: ch.to_string(),
                        style,
                    });
                }
            }

            rows.push(TerminalRow {
                row_index: row_idx,
                spans,
            });
        }
        rows
    }

    /// Plain-text extraction of visible screen lines (useful for copy and unit testing).
    pub fn plain_text(&self) -> String {
        self.snapshot_rows()
            .into_iter()
            .map(|row| {
                row.spans
                    .into_iter()
                    .map(|span| span.text)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Resolve an `alacritty_terminal` ANSI color into a GPUI [`Hsla`] color for the active theme.
pub fn resolve_ansi_color(color: AnsiColor, palette: &CockpitPalette, is_fg: bool) -> Hsla {
    match color {
        AnsiColor::Named(named) => match named {
            NamedColor::Black => palette.ansi[0],
            NamedColor::Red => palette.ansi[1],
            NamedColor::Green => palette.ansi[2],
            NamedColor::Yellow => palette.ansi[3],
            NamedColor::Blue => palette.ansi[4],
            NamedColor::Magenta => palette.ansi[5],
            NamedColor::Cyan => palette.ansi[6],
            NamedColor::White => palette.ansi[7],
            NamedColor::BrightBlack => palette.ansi[8],
            NamedColor::BrightRed => palette.ansi[9],
            NamedColor::BrightGreen => palette.ansi[10],
            NamedColor::BrightYellow => palette.ansi[11],
            NamedColor::BrightBlue => palette.ansi[12],
            NamedColor::BrightMagenta => palette.ansi[13],
            NamedColor::BrightCyan => palette.ansi[14],
            NamedColor::BrightWhite => palette.ansi[15],
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                palette.terminal_fg
            }
            NamedColor::Background => palette.terminal_bg,
            NamedColor::Cursor => palette.terminal_cursor,
            NamedColor::DimBlack => palette.ansi[0].opacity(0.7),
            NamedColor::DimRed => palette.ansi[1].opacity(0.7),
            NamedColor::DimGreen => palette.ansi[2].opacity(0.7),
            NamedColor::DimYellow => palette.ansi[3].opacity(0.7),
            NamedColor::DimBlue => palette.ansi[4].opacity(0.7),
            NamedColor::DimMagenta => palette.ansi[5].opacity(0.7),
            NamedColor::DimCyan => palette.ansi[6].opacity(0.7),
            NamedColor::DimWhite => palette.ansi[7].opacity(0.7),
        },
        AnsiColor::Spec(rgb_val) => {
            let hex = ((rgb_val.r as u32) << 16) | ((rgb_val.g as u32) << 8) | (rgb_val.b as u32);
            rgb(hex).into()
        }
        AnsiColor::Indexed(idx) => {
            if (idx as usize) < 16 {
                palette.ansi[idx as usize]
            } else if idx < 232 {
                let offset = idx - 16;
                let r = offset / 36;
                let g = (offset % 36) / 6;
                let b = offset % 6;
                let to_byte = |v: u8| if v == 0 { 0u32 } else { (v as u32) * 40 + 55 };
                let hex = (to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b);
                rgb(hex).into()
            } else {
                let gray = (idx as u32 - 232) * 10 + 8;
                let hex = (gray << 16) | (gray << 8) | gray;
                let _ = is_fg;
                rgb(hex).into()
            }
        }
    }
}

/// Loopback bridge environment variables injected into the embedded PTY shell so
/// `amazme-ctl` commands work seamlessly from inside the built-in terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalBridgeEnv {
    pub url: String,
    pub token: String,
    pub session_id: Option<String>,
}

/// Encode control, navigation, and modifier keystrokes for `on_key_down`.
///
/// Pure printable characters (no Ctrl/Alt/Platform) return `None` here so they flow through
/// GPUI's `EntityInputHandler::replace_text_in_range` for unified macOS Chinese IME handling
/// without double-sending.
pub fn encode_control_keystroke(keystroke: &Keystroke) -> Option<Vec<u8>> {
    if keystroke.modifiers.platform {
        return None;
    }

    if keystroke.modifiers.control {
        if let Some(ch) = keystroke.key.chars().next()
            && keystroke.key.len() == 1
        {
            let lower = ch.to_ascii_lowercase();
            if lower.is_ascii_lowercase() {
                let ctrl_byte = (lower as u8) - b'a' + 1;
                return Some(vec![ctrl_byte]);
            }
            if ch == '[' {
                return Some(vec![0x1b]);
            }
            if ch == '\\' {
                return Some(vec![0x1c]);
            }
            if ch == ']' {
                return Some(vec![0x1d]);
            }
        }
        return None;
    }

    if keystroke.modifiers.alt {
        return match keystroke.key.as_str() {
            "left" => Some(b"\x1b[1;3D".to_vec()),
            "right" => Some(b"\x1b[1;3C".to_vec()),
            "up" => Some(b"\x1b[1;3A".to_vec()),
            "down" => Some(b"\x1b[1;3B".to_vec()),
            "backspace" => Some(vec![0x1b, 0x7f]),
            "delete" => Some(b"\x1b[3;3~".to_vec()),
            "enter" => Some(vec![0x1b, b'\r']),
            "space" => Some(vec![0x1b, b' ']),
            _ => {
                if keystroke.key.chars().count() == 1 {
                    let mut bytes = Vec::with_capacity(1 + keystroke.key.len());
                    bytes.push(0x1b);
                    bytes.extend_from_slice(keystroke.key.as_bytes());
                    Some(bytes)
                } else {
                    None
                }
            }
        };
    }

    match keystroke.key.as_str() {
        "enter" => Some(b"\r".to_vec()),
        "backspace" => Some(vec![0x7f]),
        "tab" if keystroke.modifiers.shift => Some(b"\x1b[Z".to_vec()),
        "tab" => Some(b"\t".to_vec()),
        "escape" => Some(vec![0x1b]),
        "up" => Some(b"\x1b[A".to_vec()),
        "down" => Some(b"\x1b[B".to_vec()),
        "right" => Some(b"\x1b[C".to_vec()),
        "left" => Some(b"\x1b[D".to_vec()),
        "home" => Some(b"\x1b[H".to_vec()),
        "end" => Some(b"\x1b[F".to_vec()),
        "pageup" => Some(b"\x1b[5~".to_vec()),
        "pagedown" => Some(b"\x1b[6~".to_vec()),
        "delete" => Some(b"\x1b[3~".to_vec()),
        _ => None,
    }
}

/// Convert any GPUI [`Keystroke`] (including printable text) into VT100/xterm terminal input bytes.
pub fn encode_keystroke(keystroke: &Keystroke) -> Option<Vec<u8>> {
    if let Some(ctrl) = encode_control_keystroke(keystroke) {
        return Some(ctrl);
    }
    if keystroke.modifiers.platform || keystroke.modifiers.control || keystroke.modifiers.alt {
        return None;
    }
    if keystroke.key == "space" {
        return Some(b" ".to_vec());
    }
    if let Some(ref key_char) = keystroke.key_char
        && !key_char.is_empty()
    {
        return Some(key_char.as_bytes().to_vec());
    }
    if keystroke.key.chars().count() == 1 {
        return Some(keystroke.key.as_bytes().to_vec());
    }
    None
}

/// Live OS PTY handle paired with a background reader thread feeding [`TerminalGrid`].
pub struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    exited: Arc<AtomicBool>,
    shell_name: String,
    cwd: PathBuf,
}

impl PtySession {
    /// Spawn a real interactive shell PTY at `cwd` and stream its bytes into `grid`.
    pub fn spawn(
        cwd: Option<&Path>,
        bridge_env: Option<&TerminalBridgeEnv>,
        cols: usize,
        rows: usize,
        grid: Arc<Mutex<TerminalGrid>>,
        generation: Arc<AtomicU64>,
        wakeup: Arc<Notify>,
    ) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let pty_size = PtySize {
            rows: rows.clamp(2, u16::MAX as usize) as u16,
            cols: cols.clamp(2, u16::MAX as usize) as u16,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system
            .openpty(pty_size)
            .map_err(|err| format!("failed to allocate PTY: {err}"))?;

        let shell_path = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if cfg!(target_os = "windows") {
                    "cmd.exe".to_owned()
                } else {
                    "/bin/zsh".to_owned()
                }
            });
        let shell_name = Path::new(&shell_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("shell")
            .to_owned();

        let resolved_cwd = cwd
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));

        let mut cmd = CommandBuilder::new(&shell_path);
        cmd.cwd(&resolved_cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if let Some(env) = bridge_env {
            cmd.env("AMAZME_BRIDGE_URL", &env.url);
            cmd.env("AMAZME_BRIDGE_TOKEN", &env.token);
            if let Some(ref sid) = env.session_id {
                cmd.env("AMAZME_SESSION_ID", sid);
            }
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|err| format!("failed to spawn shell '{shell_path}': {err}"))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|err| format!("failed to clone PTY reader: {err}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|err| format!("failed to acquire PTY writer: {err}"))?;

        let exited = Arc::new(AtomicBool::new(false));
        let exited_reader = Arc::clone(&exited);

        std::thread::Builder::new()
            .name("amazme-pty-reader".to_owned())
            .spawn(move || {
                let mut buf = [0u8; MAX_READ_BUFFER];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => {
                            exited_reader.store(true, Ordering::SeqCst);
                            generation.fetch_add(1, Ordering::Relaxed);
                            wakeup.notify_one();
                            break;
                        }
                        Ok(n) => {
                            grid.lock().advance(&buf[..n]);
                            generation.fetch_add(1, Ordering::Relaxed);
                            wakeup.notify_one();
                        }
                        Err(err) => {
                            tracing::debug!(?err, "embedded PTY reader exited");
                            exited_reader.store(true, Ordering::SeqCst);
                            generation.fetch_add(1, Ordering::Relaxed);
                            wakeup.notify_one();
                            break;
                        }
                    }
                }
            })
            .map_err(|err| format!("failed to spawn PTY reader thread: {err}"))?;

        Ok(Self {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            child: Mutex::new(child),
            exited,
            shell_name,
            cwd: resolved_cwd,
        })
    }

    pub fn write_bytes(&self, bytes: &[u8]) {
        let mut writer = self.writer.lock();
        if let Err(err) = writer.write_all(bytes) {
            tracing::debug!(?err, "failed to write bytes to PTY");
            return;
        }
        let _ = writer.flush();
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        let size = PtySize {
            rows: rows.clamp(2, u16::MAX as usize) as u16,
            cols: cols.clamp(2, u16::MAX as usize) as u16,
            pixel_width: 0,
            pixel_height: 0,
        };
        if let Err(err) = self.master.lock().resize(size) {
            tracing::debug!(?err, "failed to resize PTY");
        }
    }

    pub fn is_exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    pub fn shell_name(&self) -> &str {
        &self.shell_name
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn set_tracked_cwd(&mut self, cwd: PathBuf) {
        self.cwd = cwd;
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        let mut child = self.child.lock();
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Interactive GPUI view hosting an auto-resizing, IME-enabled embedded PTY terminal.
pub struct TerminalPaneView {
    focus_handle: FocusHandle,
    grid: Arc<Mutex<TerminalGrid>>,
    generation: Arc<AtomicU64>,
    wakeup: Arc<Notify>,
    pty: Option<PtySession>,
    cwd: Option<PathBuf>,
    bridge_env: Option<TerminalBridgeEnv>,
    locale: ResolvedLocale,
    last_error: Option<String>,
    last_measured_dims: Rc<Cell<(u16, u16)>>,
    ime_preedit: Option<String>,
    _pump_task: Task<()>,
}

impl TerminalPaneView {
    pub fn new(
        cwd: Option<PathBuf>,
        bridge_env: Option<TerminalBridgeEnv>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let grid = Arc::new(Mutex::new(TerminalGrid::new(INITIAL_COLS, INITIAL_ROWS)));
        let generation = Arc::new(AtomicU64::new(0));
        let wakeup = Arc::new(Notify::new());

        let wakeup_bg = Arc::clone(&wakeup);
        let generation_bg = Arc::clone(&generation);
        let pump_task = cx.spawn(async move |this, cx| {
            let mut last_seen = generation_bg.load(Ordering::Relaxed);
            loop {
                wakeup_bg.notified().await;
                let current = generation_bg.load(Ordering::Relaxed);
                if current != last_seen {
                    last_seen = current;
                    let updated = this.update(cx, |_, cx| {
                        cx.notify();
                    });
                    if updated.is_err() {
                        break;
                    }
                }
            }
        });

        let mut view = Self {
            focus_handle,
            grid,
            generation,
            wakeup,
            pty: None,
            cwd,
            bridge_env,
            locale: ResolvedLocale::EnUs,
            last_error: None,
            last_measured_dims: Rc::new(Cell::new((INITIAL_COLS as u16, INITIAL_ROWS as u16))),
            ime_preedit: None,
            _pump_task: pump_task,
        };
        view.spawn_shell();
        view
    }

    pub fn set_locale(&mut self, locale: ResolvedLocale, cx: &mut Context<Self>) {
        if self.locale != locale {
            self.locale = locale;
            cx.notify();
        }
    }

    pub fn set_active_session_id(&mut self, session_id: Option<String>) {
        if let Some(ref mut env) = self.bridge_env
            && env.session_id != session_id
        {
            env.session_id = session_id;
        }
    }

    pub fn dimensions(&self) -> (usize, usize) {
        let g = self.grid.lock();
        (g.columns(), g.screen_lines())
    }

    pub fn set_workspace_cwd(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.cwd == cwd {
            return;
        }
        self.cwd = cwd;
        cx.notify();
    }

    pub fn restart(&mut self, cx: &mut Context<Self>) {
        self.pty = None;
        self.ime_preedit = None;
        self.grid.lock().clear();
        self.spawn_shell();
        cx.notify();
    }

    /// Non-destructively sync the live shell's working directory via a quoted `cd` command,
    /// preserving terminal scrollback. Restarts only if the shell has exited.
    pub fn sync_cwd(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.cwd.clone() else {
            return;
        };
        if let Some(ref mut pty) = self.pty
            && !pty.is_exited()
        {
            let cmd = format_cd_command(&target);
            pty.write_bytes(cmd.as_bytes());
            pty.set_tracked_cwd(target);
            cx.notify();
        } else {
            self.restart(cx);
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.grid.lock().clear();
        if let Some(ref pty) = self.pty {
            // Send Ctrl+L so interactive shells redraw the prompt cleanly.
            pty.write_bytes(&[0x0c]);
        }
        cx.notify();
    }

    pub fn resize_grid(&mut self, cols: usize, rows: usize, cx: &mut Context<Self>) {
        let (cur_cols, cur_rows) = self.dimensions();
        if cur_cols == cols && cur_rows == rows {
            return;
        }
        self.grid.lock().resize(cols, rows);
        if let Some(ref pty) = self.pty {
            pty.resize(cols, rows);
        }
        cx.notify();
    }

    pub fn send_text(&self, text: &str) {
        if let Some(ref pty) = self.pty {
            pty.write_bytes(text.as_bytes());
        }
    }

    /// Copy trimmed visible terminal output to system clipboard and notify the user.
    pub fn copy_visible_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = {
            let g = self.grid.lock();
            g.plain_text()
                .lines()
                .map(str::trim_end)
                .collect::<Vec<_>>()
                .join("\n")
                .trim_end()
                .to_owned()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let t = strings(self.locale);
        window.push_notification(Notification::success(t.term_copied_notice), cx);
    }

    fn spawn_shell(&mut self) {
        let (cols, rows) = self.dimensions();
        match PtySession::spawn(
            self.cwd.as_deref(),
            self.bridge_env.as_ref(),
            cols,
            rows,
            Arc::clone(&self.grid),
            Arc::clone(&self.generation),
            Arc::clone(&self.wakeup),
        ) {
            Ok(session) => {
                self.pty = Some(session);
                self.last_error = None;
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                let prefix = strings(self.locale).term_pty_start_error;
                self.grid
                    .lock()
                    .advance(format!("{prefix}: {err}\r\n").as_bytes());
            }
        }
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            self.send_text(&text);
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // When IME composition is active, let macOS/OS IME process keys without interfering.
        if self.ime_preedit.is_some() {
            return;
        }
        let is_copy_paste_mod = event.keystroke.modifiers.secondary(cx)
            && (cx.platform_info().is_mac() || event.keystroke.modifiers.shift);
        if is_copy_paste_mod && event.keystroke.key == "v" {
            self.paste_clipboard(cx);
            cx.stop_propagation();
            return;
        }
        if is_copy_paste_mod && event.keystroke.key == "c" {
            self.copy_visible_output(window, cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.modifiers.platform {
            return;
        }
        // Only intercept control/navigation keys here; plain printable characters flow into
        // `EntityInputHandler::replace_text_in_range` to avoid double-sending or breaking IME.
        if let Some(bytes) = encode_control_keystroke(&event.keystroke)
            && let Some(ref pty) = self.pty
        {
            pty.write_bytes(&bytes);
            cx.stop_propagation();
        }
    }
}

impl EntityInputHandler for TerminalPaneView {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.ime_preedit.clone()
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self
            .ime_preedit
            .as_deref()
            .map(|s| s.encode_utf16().count())
            .unwrap_or(0);
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.ime_preedit.as_deref().map(|s| {
            let len = s.encode_utf16().count();
            0..len
        })
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.ime_preedit.take().is_some() {
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_preedit = None;
        if !text.is_empty() {
            self.send_text(text);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if new_text.is_empty() {
            self.ime_preedit = None;
        } else {
            self.ime_preedit = Some(new_text.to_owned());
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cursor = self.grid.lock().cursor();
        let x = element_bounds.origin.x + px(10.0 + cursor.col as f32 * CELL_WIDTH_PX);
        let y = element_bounds.origin.y + px(8.0 + cursor.row as f32 * CELL_HEIGHT_PX);
        Some(Bounds {
            origin: point(x, y),
            size: size(px(CELL_WIDTH_PX), px(CELL_HEIGHT_PX)),
        })
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }
}

impl Focusable for TerminalPaneView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let t = strings(self.locale);
        let is_focused = self.focus_handle.is_focused(window);
        let (cols, rows_count, rendered_rows, cursor) = {
            let g = self.grid.lock();
            (g.columns(), g.screen_lines(), g.snapshot_rows(), g.cursor())
        };
        let (shell_label, cwd_label, exited) = match &self.pty {
            Some(pty) => (
                pty.shell_name().to_owned(),
                pty.cwd()
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| pty.cwd().display().to_string()),
                pty.is_exited(),
            ),
            None => ("shell".to_owned(), "-".to_owned(), true),
        };

        let cwd_differs = self
            .cwd
            .as_deref()
            .zip(self.pty.as_ref().map(PtySession::cwd))
            .is_some_and(|(wanted, current)| wanted != current);

        let status_dot_color = if exited { p.danger_fg } else { p.success_fg };

        let view_entity = cx.entity();
        let view_weak = view_entity.downgrade();
        let focus_for_paint = self.focus_handle.clone();
        let last_dims = Rc::clone(&self.last_measured_dims);
        let ime_preedit = self.ime_preedit.clone();

        v_flex()
            .size_full()
            .bg(p.terminal_bg)
            .child(
                // Compact terminal toolbar (auto-sized, no fixed dimension presets)
                h_flex()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(p.border)
                    .bg(p.inspector_bg)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(status_dot_color),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.fg)
                                    .truncate()
                                    .child(format!("{shell_label} · {cwd_label}")),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .flex_shrink_0()
                            .child(
                                Button::new("term-copy")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::Copy))
                                    .label(t.term_copy_output)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.copy_visible_output(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("term-clear")
                                    .ghost()
                                    .xsmall()
                                    .label(t.term_clear)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear(cx);
                                    })),
                            )
                            .when(cwd_differs, |bar| {
                                bar.child(
                                    Button::new("term-sync-cwd")
                                        .secondary()
                                        .xsmall()
                                        .label(t.term_sync_cwd)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sync_cwd(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("term-restart")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::RotateCw))
                                    .label(t.term_restart)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.restart(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.last_error.clone(), |this, err| {
                this.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .bg(p.danger_bg)
                        .border_b_1()
                        .border_color(p.danger_border)
                        .text_xs()
                        .text_color(p.danger_fg)
                        .child(err),
                )
            })
            .child(
                // Terminal viewport surface with live canvas bounds resize + IME input registration
                div()
                    .id("embedded-terminal-viewport")
                    .relative()
                    .key_context("Terminal")
                    .track_focus(&self.focus_handle)
                    .flex_1()
                    .min_h_0()
                    .px_2p5()
                    .py_2()
                    .bg(p.terminal_bg)
                    .border_1()
                    .border_color(if is_focused {
                        p.accent_border
                    } else {
                        transparent_black()
                    })
                    .font_family(MONO_FONT_FAMILY)
                    .text_xs()
                    .line_height(px(CELL_HEIGHT_PX))
                    .overflow_hidden()
                    .on_action(cx.listener(|this, _: &Paste, _, cx| {
                        this.paste_clipboard(cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(Self::handle_key_down))
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        let delta_y = match ev.delta {
                            ScrollDelta::Lines(pt) => pt.y.round() as i32,
                            ScrollDelta::Pixels(pt) => {
                                (f32::from(pt.y) / CELL_HEIGHT_PX).round() as i32
                            }
                        };
                        if delta_y != 0 {
                            this.grid.lock().scroll_display(delta_y);
                            cx.notify();
                        }
                    }))
                    .child(
                        // Invisible overlay canvas for prepaint bounds resize + paint IME registration
                        canvas(
                            move |bounds, window, cx| {
                                let w = f32::from(bounds.size.width);
                                let h = f32::from(bounds.size.height);
                                if let Some((next_cols, next_rows)) =
                                    compute_terminal_dimensions(w, h, CELL_WIDTH_PX, CELL_HEIGHT_PX)
                                {
                                    let next_pair = (next_cols as u16, next_rows as u16);
                                    if last_dims.get() != next_pair {
                                        last_dims.set(next_pair);
                                        let weak = view_weak;
                                        window.defer(cx, move |_, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.resize_grid(next_cols, next_rows, cx);
                                            });
                                        });
                                    }
                                }
                            },
                            move |bounds, _, window, cx| {
                                window.handle_input(
                                    &focus_for_paint,
                                    ElementInputHandler::new(bounds, view_entity.clone()),
                                    cx,
                                );
                            },
                        )
                        .absolute()
                        .inset_0()
                        .size_full(),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .children(rendered_rows.into_iter().map(|row| {
                                h_flex()
                                    .h(px(CELL_HEIGHT_PX))
                                    .w_full()
                                    .whitespace_nowrap()
                                    .children(row.spans.into_iter().map(|span| {
                                        let mut fg = resolve_ansi_color(span.style.fg, &p, true);
                                        let mut bg = resolve_ansi_color(span.style.bg, &p, false);
                                        if span.style.inverse {
                                            std::mem::swap(&mut fg, &mut bg);
                                        }
                                        if span.style.dim {
                                            fg = fg.opacity(0.65);
                                        }
                                        let has_explicit_bg = span.style.inverse
                                            || !matches!(
                                                span.style.bg,
                                                AnsiColor::Named(NamedColor::Background)
                                            );
                                        div()
                                            .text_color(fg)
                                            .when(has_explicit_bg, |el| el.bg(bg))
                                            .when(span.style.bold, |el| {
                                                el.font_weight(FontWeight::BOLD)
                                            })
                                            .when(span.style.underline, |el| el.underline())
                                            .child(span.text)
                                    }))
                            })),
                    )
                    .when_some(ime_preedit, |viewport, preedit| {
                        let left_px = 10.0 + cursor.col as f32 * CELL_WIDTH_PX;
                        let top_px = 8.0 + cursor.row as f32 * CELL_HEIGHT_PX;
                        viewport.child(
                            div()
                                .absolute()
                                .left(px(left_px))
                                .top(px(top_px))
                                .px_0p5()
                                .bg(p.accent_soft)
                                .border_b_1()
                                .border_color(p.accent)
                                .text_color(p.terminal_fg)
                                .child(preedit),
                        )
                    }),
            )
            .child(
                h_flex()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .bg(p.inspector_bg)
                    .justify_between()
                    .text_xs()
                    .text_color(p.fg_muted)
                    .child(if is_focused {
                        t.term_focused_hint
                    } else {
                        t.term_unfocused_hint
                    })
                    .child(format!(
                        "{} · {cols}×{rows_count}",
                        if exited { t.term_exited } else { t.term_live }
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        TerminalGrid, compute_terminal_dimensions, encode_control_keystroke, encode_keystroke,
        format_cd_command, resolve_ansi_color,
    };
    use crate::theme::palette_for;
    use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{Keystroke, Modifiers};
    use std::path::Path;

    #[test]
    fn dynamic_terminal_dimension_calculation_scales_and_clamps() {
        assert_eq!(compute_terminal_dimensions(0.0, 200.0, 7.25, 16.0), None);
        assert_eq!(compute_terminal_dimensions(300.0, -5.0, 7.25, 16.0), None);

        let (cols, rows) =
            compute_terminal_dimensions(600.0, 400.0, 7.25, 16.0).expect("valid bounds");
        assert_eq!(cols, 80); // (600 - 20) / 7.25 = 80
        assert_eq!(rows, 24); // (400 - 16) / 16 = 24

        // Narrow panel clamps cleanly to minimum usable grid
        let (min_c, min_r) =
            compute_terminal_dimensions(100.0, 40.0, 7.25, 16.0).expect("clamped min");
        assert_eq!(min_c, 20);
        assert_eq!(min_r, 4);

        // Ultrawide panel clamps to maximum bounds
        let (max_c, max_r) =
            compute_terminal_dimensions(5000.0, 4000.0, 7.25, 16.0).expect("clamped max");
        assert_eq!(max_c, 300);
        assert_eq!(max_r, 120);
    }

    #[test]
    fn cd_command_quotes_spaces_and_single_quotes_safely() {
        let cmd = format_cd_command(Path::new("/Users/boom/My Project/it's here"));
        assert!(cmd.starts_with("cd "));
        assert!(cmd.ends_with('\r'));
        #[cfg(not(target_os = "windows"))]
        assert_eq!(cmd, "cd '/Users/boom/My Project/it'\\''s here'\r");
    }

    #[test]
    fn terminal_grid_parses_ansi_and_merges_runs() {
        let mut grid = TerminalGrid::new(40, 8);
        grid.advance(b"hello \x1b[32mgreen\x1b[0m world\r\nline2");

        let rows = grid.snapshot_rows();
        assert_eq!(rows.len(), 8);
        let first_line: String = rows[0].spans.iter().map(|s| s.text.as_str()).collect();
        assert!(first_line.starts_with("hello green world"));
        assert!(rows[0].spans.iter().any(|span| {
            span.text == "green" && span.style.fg == AnsiColor::Named(NamedColor::Green)
        }));
        let plain = grid.plain_text();
        assert!(plain.contains("line2"));
    }

    #[test]
    fn terminal_grid_resize_and_clear_work() {
        let mut grid = TerminalGrid::new(80, 24);
        grid.advance(b"AmazMe PTY test");
        assert!(grid.plain_text().contains("AmazMe PTY test"));

        grid.resize(100, 30);
        assert_eq!(grid.columns(), 100);
        assert_eq!(grid.screen_lines(), 30);

        grid.clear();
        assert!(!grid.plain_text().contains("AmazMe PTY test"));
    }

    #[test]
    fn ansi_color_resolution_supports_named_indexed_and_truecolor() {
        let dark = palette_for(ThemeMode::Dark);
        let light = palette_for(ThemeMode::Light);

        assert_ne!(
            resolve_ansi_color(AnsiColor::Named(NamedColor::Background), &dark, false),
            resolve_ansi_color(AnsiColor::Named(NamedColor::Background), &light, false)
        );
        let _indexed = resolve_ansi_color(AnsiColor::Indexed(196), &dark, true);
        let _gray = resolve_ansi_color(AnsiColor::Indexed(244), &light, true);
        let _truecolor = resolve_ansi_color(
            AnsiColor::Spec(alacritty_terminal::vte::ansi::Rgb {
                r: 0x38,
                g: 0xbd,
                b: 0xf8,
            }),
            &dark,
            true,
        );
    }

    #[test]
    fn control_vs_printable_keystroke_encoding_prevents_ime_double_send() {
        // Plain printable ASCII / CJK returns None in `encode_control_keystroke` so IME handles it.
        let plain_a = Keystroke {
            modifiers: Modifiers::default(),
            key: "a".to_owned(),
            key_char: Some("a".to_owned()),
        };
        assert_eq!(encode_control_keystroke(&plain_a), None);
        assert_eq!(encode_keystroke(&plain_a), Some(b"a".to_vec()));

        let ctrl_c = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: "c".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_control_keystroke(&ctrl_c), Some(vec![0x03]));

        let up = Keystroke {
            modifiers: Modifiers::default(),
            key: "up".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_control_keystroke(&up), Some(b"\x1b[A".to_vec()));

        let shift_tab = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            key: "tab".to_owned(),
            key_char: None,
        };
        assert_eq!(
            encode_control_keystroke(&shift_tab),
            Some(b"\x1b[Z".to_vec())
        );

        let alt_b = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Modifiers::default()
            },
            key: "b".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_control_keystroke(&alt_b), Some(b"\x1bb".to_vec()));

        let cmd_k = Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: "k".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_control_keystroke(&cmd_k), None);
        assert_eq!(encode_keystroke(&cmd_k), None);
    }
}
