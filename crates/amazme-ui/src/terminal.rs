//! Native GPUI embedded PTY terminal backed by `portable-pty` and `alacritty_terminal`.
//!
//! Zero WebView: a background reader thread drains the OS PTY master into an
//! `alacritty_terminal::Term` state machine and wakes the GPUI entity to repaint
//! run-length-merged monospace rows styled with the active light/dark palette.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use alacritty_terminal::Term;
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Processor};
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Paste,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use parking_lot::Mutex;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::Notify;

use crate::theme::{CockpitPalette, palette};

const DEFAULT_COLS: usize = 88;
const DEFAULT_ROWS: usize = 28;
const MAX_READ_BUFFER: usize = 8192;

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

/// Convert a GPUI [`Keystroke`] into VT100/xterm terminal input bytes.
pub fn encode_keystroke(keystroke: &Keystroke) -> Option<Vec<u8>> {
    // Allow platform shortcuts (Cmd+K, Cmd+B, Cmd+Q, etc.) to propagate to the cockpit.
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

    // Handle Alt/Option (Meta) modified keys (e.g., Alt+B/F word motion, Alt+Backspace, Alt+Arrows).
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
        "space" => Some(b" ".to_vec()),
        _ => {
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
    }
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
            .unwrap_or_else(|| "/bin/zsh".to_owned());
        let shell_name = Path::new(&shell_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("zsh")
            .to_owned();

        let resolved_cwd = cwd
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));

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

/// Interactive GPUI view hosting an embedded PTY terminal (`portable-pty` + `alacritty_terminal`).
pub struct TerminalPaneView {
    focus_handle: FocusHandle,
    grid: Arc<Mutex<TerminalGrid>>,
    generation: Arc<AtomicU64>,
    wakeup: Arc<Notify>,
    pty: Option<PtySession>,
    cwd: Option<PathBuf>,
    bridge_env: Option<TerminalBridgeEnv>,
    last_error: Option<String>,
    _pump_task: Task<()>,
}

impl TerminalPaneView {
    pub fn new(
        cwd: Option<PathBuf>,
        bridge_env: Option<TerminalBridgeEnv>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let grid = Arc::new(Mutex::new(TerminalGrid::new(DEFAULT_COLS, DEFAULT_ROWS)));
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
            last_error: None,
            _pump_task: pump_task,
        };
        view.spawn_shell();
        view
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
        self.grid.lock().clear();
        self.spawn_shell();
        cx.notify();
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
                self.grid
                    .lock()
                    .advance(format!("Failed to start embedded PTY: {err}\r\n").as_bytes());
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.platform && event.keystroke.key == "v" {
            self.paste_clipboard(cx);
            cx.stop_propagation();
            return;
        }
        if event.keystroke.modifiers.platform {
            return;
        }
        if let Some(bytes) = encode_keystroke(&event.keystroke)
            && let Some(ref pty) = self.pty
        {
            pty.write_bytes(&bytes);
            cx.stop_propagation();
        }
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
        let is_focused = self.focus_handle.is_focused(window);
        let (cols, rows_count, rendered_rows) = {
            let g = self.grid.lock();
            (g.columns(), g.screen_lines(), g.snapshot_rows())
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

        v_flex()
            .size_full()
            .bg(p.terminal_bg)
            .child(
                // Compact terminal toolbar
                h_flex()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.border)
                    .bg(p.inspector_bg)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(7.)).rounded_full().bg(status_dot_color))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.fg)
                                    .child(format!("{shell_label} · {cwd_label}")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.fg_muted)
                                    .child(format!("{cols}×{rows_count}")),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Button::new("term-size-compact")
                                    .ghost()
                                    .xsmall()
                                    .label("80×24")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.resize_grid(80, 24, cx);
                                    })),
                            )
                            .child(
                                Button::new("term-size-wide")
                                    .ghost()
                                    .xsmall()
                                    .label("110×32")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.resize_grid(110, 32, cx);
                                    })),
                            )
                            .child(
                                Button::new("term-clear")
                                    .ghost()
                                    .xsmall()
                                    .label("Clear")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear(cx);
                                    })),
                            )
                            .when(cwd_differs, |bar| {
                                bar.child(
                                    Button::new("term-sync-cwd")
                                        .secondary()
                                        .xsmall()
                                        .label("Sync CWD")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.restart(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("term-restart")
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(IconName::RotateCw))
                                    .label("Restart")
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
                // Terminal viewport surface (key_context("Terminal") ensures Escape reaches PTY
                // and overflow_hidden avoids double-scrolling against alacritty_terminal's scrollback).
                div()
                    .id("embedded-terminal-viewport")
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
                    .font_family("Menlo")
                    .text_xs()
                    .line_height(px(16.))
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
                            ScrollDelta::Pixels(pt) => (f32::from(pt.y) / 16.0).round() as i32,
                        };
                        if delta_y != 0 {
                            this.grid.lock().scroll_display(delta_y);
                            cx.notify();
                        }
                    }))
                    .child(
                        v_flex()
                            .w_full()
                            .children(rendered_rows.into_iter().map(|row| {
                                h_flex().h(px(16.)).w_full().whitespace_nowrap().children(
                                    row.spans.into_iter().map(|span| {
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
                                    }),
                                )
                            })),
                    ),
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
                        "Terminal focused · Ctrl+C interrupts · ⌘V pastes"
                    } else {
                        "Click terminal surface to type"
                    })
                    .child(if exited { "Exited" } else { "PTY live" }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{TerminalGrid, encode_keystroke, resolve_ansi_color};
    use crate::theme::palette_for;
    use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{Keystroke, Modifiers};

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
    fn keystroke_encoding_handles_ctrl_c_arrows_and_unicode() {
        let ctrl_c = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: "c".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&ctrl_c), Some(vec![0x03]));

        let up = Keystroke {
            modifiers: Modifiers::default(),
            key: "up".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&up), Some(b"\x1b[A".to_vec()));

        let enter = Keystroke {
            modifiers: Modifiers::default(),
            key: "enter".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&enter), Some(b"\r".to_vec()));

        let cjk = Keystroke {
            modifiers: Modifiers::default(),
            key: "你".to_owned(),
            key_char: Some("你".to_owned()),
        };
        assert_eq!(encode_keystroke(&cjk), Some("你".as_bytes().to_vec()));

        // Shift+Tab backtab sequence (M12.3)
        let shift_tab = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            key: "tab".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&shift_tab), Some(b"\x1b[Z".to_vec()));

        // Alt/Meta word navigation and deletion (M12.3)
        let alt_b = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Modifiers::default()
            },
            key: "b".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&alt_b), Some(b"\x1bb".to_vec()));

        let alt_bs = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Modifiers::default()
            },
            key: "backspace".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&alt_bs), Some(vec![0x1b, 0x7f]));

        let esc = Keystroke {
            modifiers: Modifiers::default(),
            key: "escape".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&esc), Some(vec![0x1b]));

        // Platform shortcuts must pass through to GPUI actions.
        let cmd_k = Keystroke {
            modifiers: Modifiers {
                platform: true,
                ..Modifiers::default()
            },
            key: "k".to_owned(),
            key_char: None,
        };
        assert_eq!(encode_keystroke(&cmd_k), None);
    }
}
