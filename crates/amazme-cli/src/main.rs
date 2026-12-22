//! Bidirectional local desktop bridge CLI (`amazme-ctl`) for inspecting and driving a running
//! AmazMe desktop cockpit, plus offline local harness discovery.

use std::path::PathBuf;

use amazme_core::{
    BridgeAction, BridgeRequest, DesktopContext, NoticeLevel, PreferencesStore, PromptMode,
    SessionId, SessionSummary,
};
use amazme_harness::bridge::{
    BridgeOpenPayload, BridgeStatusPayload, ENV_BRIDGE_TOKEN, ENV_BRIDGE_URL, bridge_http_request,
};
use amazme_harness::discovery::discover_harnesses_async_with_configs;
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(
    name = "amazme-ctl",
    version,
    about = "Inspect and control a running AmazMe desktop cockpit"
)]
struct Cli {
    /// Loopback desktop bridge URL (defaults to $AMAZME_BRIDGE_URL).
    #[arg(long, env = ENV_BRIDGE_URL, global = true)]
    url: Option<String>,

    /// Per-launch 256-bit desktop bridge token (defaults to $AMAZME_BRIDGE_TOKEN).
    #[arg(long, env = ENV_BRIDGE_TOKEN, global = true)]
    token: Option<String>,

    /// Emit raw JSON responses.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliPromptMode {
    Normal,
    Steer,
    FollowUp,
}

impl From<CliPromptMode> for PromptMode {
    fn from(value: CliPromptMode) -> Self {
        match value {
            CliPromptMode::Normal => Self::Normal,
            CliPromptMode::Steer => Self::Steer,
            CliPromptMode::FollowUp => Self::FollowUp,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliNoticeLevel {
    Info,
    Warning,
    Error,
}

impl From<CliNoticeLevel> for NoticeLevel {
    fn from(value: CliNoticeLevel) -> Self {
        match value {
            CliNoticeLevel::Info => Self::Info,
            CliNoticeLevel::Warning => Self::Warning,
            CliNoticeLevel::Error => Self::Error,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check desktop cockpit bridge liveness.
    Status,
    /// Fetch active workspace, file, selection, and git context.
    Context,
    /// Open a file (supports `<path>[:line[:column]]`) or its Git diff in the cockpit inspector.
    Open {
        /// File path with optional `:line` or `:line:column` suffix.
        target: String,
        /// Explicit 1-based line number (overrides `:line` suffix).
        #[arg(long)]
        line: Option<u32>,
        /// Explicit 0-based column number (overrides `:column` suffix).
        #[arg(long)]
        column: Option<u32>,
        /// Open the file's diff view instead of plain file preview.
        #[arg(long)]
        diff: bool,
    },
    /// Probe locally installed coding-agent harnesses (`pi`, `dsh`, `claude`, `codex`, `gemini`, `opencode`).
    Discover,
    /// List active harness sessions via bridge.
    Sessions,
    /// Focus a session by id.
    Focus { session_id: String },
    /// Dispatch a prompt to the active or specified session.
    Prompt {
        message: String,
        #[arg(long)]
        session: Option<String>,
        #[arg(long, value_enum, default_value_t = CliPromptMode::Normal)]
        mode: CliPromptMode,
    },
    /// Push a desktop toast notification.
    Notify {
        title: String,
        body: String,
        #[arg(long, value_enum, default_value_t = CliNoticeLevel::Info)]
        level: CliNoticeLevel,
    },
}

/// Parsed file path and optional line/column from `<path>[:line[:col]]`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedOpenTarget {
    path: PathBuf,
    line: Option<u32>,
    column: Option<u32>,
}

fn parse_open_target(
    raw: &str,
    explicit_line: Option<u32>,
    explicit_column: Option<u32>,
) -> ParsedOpenTarget {
    let mut path_str = raw;
    let mut parsed_line = None;
    let mut parsed_col = None;

    // Parse optional trailing `:line` or `:line:col` while preserving Windows drive prefixes (e.g. `C:\...`).
    if let Some((prefix, last)) = path_str.rsplit_once(':')
        && !prefix.is_empty()
        && !(prefix.len() == 1 && prefix.chars().all(|c| c.is_ascii_alphabetic()))
        && let Ok(num1) = last.parse::<u32>()
    {
        if let Some((prefix2, mid)) = prefix.rsplit_once(':')
            && !prefix2.is_empty()
            && !(prefix2.len() == 1 && prefix2.chars().all(|c| c.is_ascii_alphabetic()))
            && let Ok(num0) = mid.parse::<u32>()
        {
            path_str = prefix2;
            parsed_line = Some(num0);
            parsed_col = Some(num1);
        } else {
            path_str = prefix;
            parsed_line = Some(num1);
        }
    }

    ParsedOpenTarget {
        path: PathBuf::from(path_str),
        line: explicit_line.or(parsed_line),
        column: explicit_column.or(parsed_col),
    }
}

fn require_bridge_credentials(cli: &Cli) -> Result<(&str, &str)> {
    let url = cli.url.as_deref().filter(|s| !s.trim().is_empty()).ok_or_else(|| {
        anyhow::anyhow!(
            "AmazMe desktop bridge URL is not configured. Set ${ENV_BRIDGE_URL} or pass --url (hint: run inside an AmazMe session or launch the desktop app)."
        )
    })?;
    let token = cli.token.as_deref().filter(|s| !s.trim().is_empty()).ok_or_else(|| {
        anyhow::anyhow!(
            "AmazMe desktop bridge token is not configured. Set ${ENV_BRIDGE_TOKEN} or pass --token."
        )
    })?;
    Ok((url, token))
}

async fn run_cli(cli: Cli) -> Result<String> {
    match &cli.command {
        Command::Discover => {
            let custom_harnesses = PreferencesStore::default_location()
                .ok()
                .map(|store| store.load_or_default().effective_custom_harnesses())
                .unwrap_or_default();
            let discovered = discover_harnesses_async_with_configs(&custom_harnesses).await;
            if cli.json {
                return Ok(serde_json::to_string_pretty(&discovered)?);
            }
            let mut lines = Vec::new();
            for item in discovered {
                let status = if item.available {
                    "available"
                } else {
                    "missing  "
                };
                let cmd = item
                    .command
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "-".to_owned());
                let ver = item
                    .version
                    .as_deref()
                    .map(|v| format!(" ({v})"))
                    .unwrap_or_default();
                lines.push(format!(
                    "[{status}] {:<18} {:?}  {}{}",
                    item.display_name, item.protocol, cmd, ver
                ));
            }
            Ok(lines.join("\n"))
        }
        Command::Status => {
            let (url, token) = require_bridge_credentials(&cli)?;
            let resp = bridge_http_request(url, token, "GET", "/v1/status", None)
                .await
                .with_context(|| format!("could not reach AmazMe desktop bridge at {url}"))?;
            ensure_http_ok(resp.status, &resp.body)?;
            if cli.json {
                return Ok(pretty_json_or_raw(&resp.body));
            }
            let status: BridgeStatusPayload = serde_json::from_str(&resp.body)?;
            Ok(format!(
                "AmazMe bridge online (version {}, pid {}, url {})",
                status.version, status.pid, status.bridge_url
            ))
        }
        Command::Context => {
            let (url, token) = require_bridge_credentials(&cli)?;
            let resp = bridge_http_request(url, token, "GET", "/v1/context", None)
                .await
                .with_context(|| format!("could not reach AmazMe desktop bridge at {url}"))?;
            ensure_http_ok(resp.status, &resp.body)?;
            if cli.json {
                return Ok(pretty_json_or_raw(&resp.body));
            }
            let ctx: DesktopContext = serde_json::from_str(&resp.body)?;
            Ok(format_human_context(&ctx))
        }
        Command::Open {
            target,
            line,
            column,
            diff,
        } => {
            let (url, token) = require_bridge_credentials(&cli)?;
            let parsed = parse_open_target(target, *line, *column);
            let payload = BridgeOpenPayload {
                path: parsed.path.clone(),
                line: parsed.line,
                column: parsed.column,
                diff: *diff,
            };
            let body = serde_json::to_string(&payload)?;
            let resp = bridge_http_request(url, token, "POST", "/v1/open", Some(&body))
                .await
                .with_context(|| format!("could not reach AmazMe desktop bridge at {url}"))?;
            ensure_http_ok(resp.status, &resp.body)?;
            if cli.json {
                return Ok(pretty_json_or_raw(&resp.body));
            }
            if *diff {
                Ok(format!("Opened diff for {}", parsed.path.display()))
            } else if let Some(ln) = parsed.line {
                Ok(format!("Opened {}:{}", parsed.path.display(), ln))
            } else {
                Ok(format!("Opened {}", parsed.path.display()))
            }
        }
        Command::Sessions => {
            let (url, token) = require_bridge_credentials(&cli)?;
            let resp = bridge_http_request(url, token, "GET", "/v1/sessions", None)
                .await
                .with_context(|| format!("could not reach AmazMe desktop bridge at {url}"))?;
            ensure_http_ok(resp.status, &resp.body)?;
            if cli.json {
                return Ok(pretty_json_or_raw(&resp.body));
            }
            let sessions: Vec<SessionSummary> = serde_json::from_str(&resp.body)?;
            Ok(format_human_sessions(&sessions))
        }
        Command::Focus { session_id } => {
            dispatch_action(
                &cli,
                BridgeAction::FocusSession {
                    session_id: SessionId::new(session_id.clone()),
                },
            )
            .await
        }
        Command::Prompt {
            message,
            session,
            mode,
        } => {
            dispatch_action(
                &cli,
                BridgeAction::SendPrompt {
                    session_id: session.clone().map(SessionId::new),
                    message: message.clone(),
                    mode: (*mode).into(),
                },
            )
            .await
        }
        Command::Notify { title, body, level } => {
            dispatch_action(
                &cli,
                BridgeAction::Notify {
                    level: (*level).into(),
                    title: title.clone(),
                    body: body.clone(),
                },
            )
            .await
        }
    }
}

async fn dispatch_action(cli: &Cli, action: BridgeAction) -> Result<String> {
    let (url, token) = require_bridge_credentials(cli)?;
    let req = BridgeRequest {
        id: Uuid::new_v4().to_string(),
        action,
    };
    let body = serde_json::to_string(&req)?;
    let resp = bridge_http_request(url, token, "POST", "/v1/action", Some(&body))
        .await
        .with_context(|| format!("could not reach AmazMe desktop bridge at {url}"))?;
    ensure_http_ok(resp.status, &resp.body)?;
    if cli.json {
        Ok(pretty_json_or_raw(&resp.body))
    } else {
        Ok("ok".to_owned())
    }
}

fn ensure_http_ok(status: u16, body: &str) -> Result<()> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    if status == 401 {
        bail!("bridge authentication failed (HTTP 401): check ${ENV_BRIDGE_TOKEN}");
    }
    bail!("bridge returned HTTP {status}: {body}");
}

fn pretty_json_or_raw(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .and_then(|v| serde_json::to_string_pretty(&v))
        .unwrap_or_else(|_| raw.to_owned())
}

fn format_human_sessions(sessions: &[SessionSummary]) -> String {
    if sessions.is_empty() {
        return "No active sessions.".to_owned();
    }
    let mut lines = Vec::with_capacity(sessions.len());
    for s in sessions {
        let model = s.model_id.as_deref().unwrap_or("-");
        lines.push(format!(
            "{}  [{:<16}]  {:?}  {}  ({})",
            s.id,
            s.harness.display_name(),
            s.status,
            s.title,
            model
        ));
    }
    lines.join("\n")
}

fn format_human_context(ctx: &DesktopContext) -> String {
    let mut lines = Vec::new();
    if let Some(ws) = &ctx.active_workspace {
        lines.push(format!("Workspace: {}", ws.display()));
    }
    if let Some(sid) = &ctx.active_session_id {
        lines.push(format!("Session:   {sid}"));
    }
    if let Some(file) = &ctx.active_file {
        if let Some(sel) = ctx.selection {
            lines.push(format!(
                "File:      {} (L{}:C{}..L{}:C{})",
                file.display(),
                sel.start_line,
                sel.start_col,
                sel.end_line,
                sel.end_col
            ));
        } else {
            lines.push(format!("File:      {}", file.display()));
        }
    }
    if let Some(branch) = &ctx.git_branch {
        lines.push(format!(
            "Git:       {branch} ({} dirty)",
            ctx.git_dirty_count
        ));
    }
    if let Some(cwd) = &ctx.terminal_cwd {
        lines.push(format!("Terminal:  {}", cwd.display()));
    }
    if lines.is_empty() {
        "No active desktop context.".to_owned()
    } else {
        lines.join("\n")
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let output = run_cli(cli).await?;
    println!("{output}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use amazme_harness::DesktopBridgeServer;
    use std::sync::Arc;

    #[test]
    fn parses_open_target_path_line_and_column() {
        let p1 = parse_open_target("src/main.rs:42", None, None);
        assert_eq!(p1.path, PathBuf::from("src/main.rs"));
        assert_eq!(p1.line, Some(42));
        assert_eq!(p1.column, None);

        let p2 = parse_open_target("src/main.rs:42:7", None, None);
        assert_eq!(p2.path, PathBuf::from("src/main.rs"));
        assert_eq!(p2.line, Some(42));
        assert_eq!(p2.column, Some(7));

        // Explicit --line overrides suffix.
        let p3 = parse_open_target("src/main.rs:42", Some(99), None);
        assert_eq!(p3.line, Some(99));

        // Windows drive path without line number stays intact.
        let p4 = parse_open_target(r"C:\repo\main.rs", None, None);
        assert_eq!(p4.path, PathBuf::from(r"C:\repo\main.rs"));
        assert_eq!(p4.line, None);
    }

    #[tokio::test]
    async fn cli_commands_roundtrip_against_live_bridge_server() {
        let ctx = Arc::new(parking_lot::RwLock::new(DesktopContext {
            active_workspace: Some(PathBuf::from("/tmp/repo")),
            git_branch: Some("main".to_owned()),
            git_dirty_count: 1,
            ..DesktopContext::default()
        }));
        let store = amazme_core::AppStateStore::default();
        store.upsert_session(SessionSummary {
            id: SessionId::new("cli-sess-1"),
            harness: amazme_core::HarnessKind::Pi,
            title: "CLI Live Session".to_owned(),
            workspace_path: Some(PathBuf::from("/tmp/repo")),
            git_branch: Some("main".to_owned()),
            provider: Some("anthropic".to_owned()),
            model_id: Some("claude-sonnet-4".to_owned()),
            thinking_level: amazme_core::ThinkingLevel::Medium,
            status: amazme_core::SessionStatus::Idle,
            message_count: 1,
            pending_message_count: 0,
            pending_approval_count: 0,
            context_budget: None,
            parent_session_id: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            is_pinned: false,
            has_unread: false,
            approval_mode: amazme_core::ApprovalModePreset::default(),
            supported_thinking_levels: Vec::new(),
        });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut server = DesktopBridgeServer::start(ctx, store, tx)
            .await
            .expect("bridge starts");

        // `sessions --json`
        let sessions_json = run_cli(Cli {
            url: Some(server.url().to_owned()),
            token: Some(server.token().to_owned()),
            json: true,
            command: Command::Sessions,
        })
        .await
        .expect("sessions command");
        let parsed_sessions: Vec<SessionSummary> =
            serde_json::from_str(&sessions_json).expect("valid sessions json");
        assert_eq!(parsed_sessions.len(), 1);
        assert_eq!(parsed_sessions[0].id.as_str(), "cli-sess-1");

        // `sessions` human format
        let sessions_human = run_cli(Cli {
            url: Some(server.url().to_owned()),
            token: Some(server.token().to_owned()),
            json: false,
            command: Command::Sessions,
        })
        .await
        .expect("sessions human command");
        assert!(sessions_human.contains("cli-sess-1"));
        assert!(sessions_human.contains("CLI Live Session"));

        // `status`
        let status_out = run_cli(Cli {
            url: Some(server.url().to_owned()),
            token: Some(server.token().to_owned()),
            json: false,
            command: Command::Status,
        })
        .await
        .expect("status command");
        assert!(status_out.contains("AmazMe bridge online"));

        // `context --json`
        let ctx_out = run_cli(Cli {
            url: Some(server.url().to_owned()),
            token: Some(server.token().to_owned()),
            json: true,
            command: Command::Context,
        })
        .await
        .expect("context command");
        let parsed: DesktopContext = serde_json::from_str(&ctx_out).expect("valid json context");
        assert_eq!(parsed.git_branch.as_deref(), Some("main"));

        // `open src/lib.rs:18`
        let open_out = run_cli(Cli {
            url: Some(server.url().to_owned()),
            token: Some(server.token().to_owned()),
            json: false,
            command: Command::Open {
                target: "src/lib.rs:18".to_owned(),
                line: None,
                column: None,
                diff: false,
            },
        })
        .await
        .expect("open command");
        assert!(open_out.contains("src/lib.rs:18"));
        assert_eq!(
            rx.recv().await.expect("receives open"),
            BridgeAction::OpenFile {
                path: PathBuf::from("src/lib.rs"),
                line: Some(18),
                column: None,
            }
        );

        // `discover --json` works without bridge credentials
        let discover_out = run_cli(Cli {
            url: None,
            token: None,
            json: true,
            command: Command::Discover,
        })
        .await
        .expect("discover works offline");
        assert!(discover_out.contains("Pi"));

        server.shutdown();
    }
}
