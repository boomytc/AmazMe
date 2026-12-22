//! Local HTTP/1.1 loopback bridge server (`127.0.0.1:0`) connecting external tools and
//! `amazme-ctl` to the running AmazMe desktop cockpit.
//!
//! Zero external web-framework dependencies: implemented directly over `tokio::net::TcpListener`
//! with a per-launch 256-bit random Bearer token, strict body-size limits, and request timeouts.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use amazme_core::{
    AppStateStore, BridgeAction, BridgeRequest, BridgeResponse, CoreError, CoreResult,
    DesktopContext, SessionId, SessionSummary,
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// Environment variable carrying the loopback bridge base URL (e.g. `http://127.0.0.1:54321`).
pub const ENV_BRIDGE_URL: &str = "AMAZME_BRIDGE_URL";
/// Environment variable carrying the per-session/per-launch 256-bit bridge auth token.
pub const ENV_BRIDGE_TOKEN: &str = "AMAZME_BRIDGE_TOKEN";
/// Environment variable carrying the active AmazMe session id injected into harness children.
pub const ENV_SESSION_ID: &str = "AMAZME_SESSION_ID";

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);

/// Environment variables injected into spawned harness processes so tools inside a session
/// can inspect desktop context or request file/diff navigation via `amazme-ctl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeEnv {
    pub url: String,
    pub token: String,
    pub session_id: Option<String>,
}

impl BridgeEnv {
    /// Apply bridge environment variables to a child process command.
    pub fn apply_to_command(&self, cmd: &mut tokio::process::Command) {
        cmd.env(ENV_BRIDGE_URL, &self.url)
            .env(ENV_BRIDGE_TOKEN, &self.token);
        if let Some(session_id) = &self.session_id {
            cmd.env(ENV_SESSION_ID, session_id);
        }
    }

    /// Return a copy bound to a specific AmazMe session id.
    pub fn with_session_id(&self, session_id: &SessionId) -> Self {
        Self {
            url: self.url.clone(),
            token: self.token.clone(),
            session_id: Some(session_id.as_str().to_owned()),
        }
    }
}

/// Payload accepted by `POST /v1/open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeOpenPayload {
    pub path: PathBuf,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub column: Option<u32>,
    #[serde(default)]
    pub diff: bool,
}

/// Payload returned by `GET /v1/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeStatusPayload {
    pub ok: bool,
    pub version: String,
    pub pid: u32,
    pub bridge_url: String,
}

/// Generate a 256-bit cryptographically random hex token (64 lowercase hex characters).
pub fn generate_bridge_token() -> String {
    let part1 = Uuid::new_v4();
    let part2 = Uuid::new_v4();
    format!("{:032x}{:032x}", part1.as_u128(), part2.as_u128())
}

/// Format an explicit, user-opted-in desktop context snapshot into transparent prompt text.
///
/// Follows the "Zero Hidden Context" invariant: callers MUST only invoke this when the user
/// has explicitly enabled attaching desktop context to their prompt.
pub fn format_explicit_desktop_context(ctx: &DesktopContext) -> String {
    let mut lines = Vec::new();

    if let Some(workspace) = &ctx.active_workspace {
        lines.push(format!("- Workspace: {}", workspace.display()));
    }
    if let Some(branch) = &ctx.git_branch {
        lines.push(format!(
            "- Git branch: {} ({} dirty)",
            branch, ctx.git_dirty_count
        ));
    } else if ctx.git_dirty_count > 0 {
        lines.push(format!("- Git dirty files: {}", ctx.git_dirty_count));
    }
    if let Some(file) = &ctx.active_file {
        if let Some(sel) = ctx.selection {
            lines.push(format!(
                "- Active file: {} (selection L{}:C{}..L{}:C{})",
                file.display(),
                sel.start_line,
                sel.start_col,
                sel.end_line,
                sel.end_col
            ));
        } else {
            lines.push(format!("- Active file: {}", file.display()));
        }
    }
    if let Some(term_cwd) = &ctx.terminal_cwd {
        lines.push(format!("- Terminal cwd: {}", term_cwd.display()));
    }
    if !ctx.open_files.is_empty() {
        let joined = ctx
            .open_files
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("- Open files: {joined}"));
    }

    if lines.is_empty() {
        return String::new();
    }

    format!(
        "<desktop_context source=\"explicit_user_attachment\">\n{}\n</desktop_context>",
        lines.join("\n")
    )
}

/// Running loopback desktop bridge server.
///
/// Stops its background accept task automatically when dropped.
pub struct DesktopBridgeServer {
    addr: SocketAddr,
    url: String,
    token: String,
    accept_task: Option<JoinHandle<()>>,
}

impl DesktopBridgeServer {
    /// Bind `127.0.0.1:0` and start serving authenticated bridge HTTP endpoints.
    pub async fn start(
        context: Arc<RwLock<DesktopContext>>,
        state_store: AppStateStore,
        action_tx: mpsc::UnboundedSender<BridgeAction>,
    ) -> CoreResult<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let url = format!("http://{addr}");
        let token = generate_bridge_token();

        let shared_token = Arc::new(token.clone());
        let shared_url = Arc::new(url.clone());

        let accept_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _peer)) = listener.accept().await else {
                    break;
                };
                let ctx = Arc::clone(&context);
                let store = state_store.clone();
                let tx = action_tx.clone();
                let tok = Arc::clone(&shared_token);
                let base_url = Arc::clone(&shared_url);
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(
                        CONNECTION_TIMEOUT,
                        handle_connection(stream, ctx, store, tx, tok, base_url),
                    )
                    .await;
                });
            }
        });

        Ok(Self {
            addr,
            url,
            token,
            accept_task: Some(accept_task),
        })
    }

    /// Bound loopback socket address.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Base HTTP URL (`http://127.0.0.1:<port>`).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Random 256-bit hex authentication token required on every request.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Build a [`BridgeEnv`] suitable for injecting into spawned harness child processes.
    pub fn bridge_env(&self, session_id: Option<&SessionId>) -> BridgeEnv {
        BridgeEnv {
            url: self.url.clone(),
            token: self.token.clone(),
            session_id: session_id.map(|id| id.as_str().to_owned()),
        }
    }

    /// Explicitly stop accepting new connections.
    pub fn shutdown(&mut self) {
        if let Some(handle) = self.accept_task.take() {
            handle.abort();
        }
    }
}

impl Drop for DesktopBridgeServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

enum HttpParseError {
    BadRequest(String),
    PayloadTooLarge(String),
}

async fn handle_connection(
    mut stream: TcpStream,
    context: Arc<RwLock<DesktopContext>>,
    state_store: AppStateStore,
    action_tx: mpsc::UnboundedSender<BridgeAction>,
    expected_token: Arc<String>,
    bridge_url: Arc<String>,
) {
    let request = match read_http_request(&mut stream).await {
        Ok(req) => req,
        Err(HttpParseError::PayloadTooLarge(msg)) => {
            let body = serde_json::json!({ "error": "payload_too_large", "message": msg });
            let _ = write_json_response(&mut stream, 413, "Payload Too Large", &body).await;
            return;
        }
        Err(HttpParseError::BadRequest(msg)) => {
            let body = serde_json::json!({ "error": "bad_request", "message": msg });
            let _ = write_json_response(&mut stream, 400, "Bad Request", &body).await;
            return;
        }
    };

    if !is_loopback_host(&request.headers) {
        let body = serde_json::json!({
            "error": "forbidden",
            "message": "Host header must refer to loopback"
        });
        let _ = write_json_response(&mut stream, 403, "Forbidden", &body).await;
        return;
    }

    if !is_authorized(&request.headers, expected_token.as_str()) {
        let body = serde_json::json!({
            "error": "unauthorized",
            "message": "missing or invalid X-AmazMe-Token"
        });
        let _ = write_json_response(&mut stream, 401, "Unauthorized", &body).await;
        return;
    }

    let route = request
        .path
        .split('?')
        .next()
        .unwrap_or(request.path.as_str());

    match (request.method.as_str(), route) {
        ("GET", "/v1/status") => {
            let payload = BridgeStatusPayload {
                ok: true,
                version: env!("CARGO_PKG_VERSION").to_owned(),
                pid: std::process::id(),
                bridge_url: (*bridge_url).clone(),
            };
            let _ = write_json_response(&mut stream, 200, "OK", &payload).await;
        }
        ("GET", "/v1/context") => {
            let snapshot = context.read().clone();
            let _ = write_json_response(&mut stream, 200, "OK", &snapshot).await;
        }
        ("GET", "/v1/sessions") => {
            let sessions = live_session_summaries(&state_store);
            let _ = write_json_response(&mut stream, 200, "OK", &sessions).await;
        }
        ("POST", "/v1/open") => {
            let payload: BridgeOpenPayload = match serde_json::from_slice(&request.body) {
                Ok(p) => p,
                Err(err) => {
                    let body = serde_json::json!({
                        "error": "invalid_json",
                        "message": format!("failed to parse /v1/open payload: {err}")
                    });
                    let _ = write_json_response(&mut stream, 400, "Bad Request", &body).await;
                    return;
                }
            };

            if payload.path.as_os_str().is_empty() {
                let body = serde_json::json!({
                    "error": "invalid_argument",
                    "message": "path cannot be empty"
                });
                let _ = write_json_response(&mut stream, 400, "Bad Request", &body).await;
                return;
            }

            let action = if payload.diff {
                BridgeAction::ShowDiff {
                    path: Some(payload.path.clone()),
                    patch: None,
                }
            } else {
                BridgeAction::OpenFile {
                    path: payload.path.clone(),
                    line: payload.line,
                    column: payload.column,
                }
            };

            if action_tx.send(action).is_err() {
                let body = BridgeResponse::Error {
                    id: Uuid::new_v4().to_string(),
                    code: "cockpit_unavailable".to_owned(),
                    message: "desktop cockpit receiver is closed".to_owned(),
                };
                let _ = write_json_response(&mut stream, 503, "Service Unavailable", &body).await;
                return;
            }

            let response = BridgeResponse::Ok {
                id: Uuid::new_v4().to_string(),
                context: None,
                sessions: None,
                message: Some(format!("dispatched {}", payload.path.display())),
            };
            let _ = write_json_response(&mut stream, 200, "OK", &response).await;
        }
        ("POST", "/v1/action") => {
            let bridge_req: BridgeRequest = match serde_json::from_slice(&request.body) {
                Ok(req) => req,
                Err(err) => {
                    let body = serde_json::json!({
                        "error": "invalid_json",
                        "message": format!("failed to parse /v1/action payload: {err}")
                    });
                    let _ = write_json_response(&mut stream, 400, "Bad Request", &body).await;
                    return;
                }
            };

            match &bridge_req.action {
                BridgeAction::Status => {
                    let resp = BridgeResponse::Ok {
                        id: bridge_req.id,
                        context: None,
                        sessions: None,
                        message: Some("ok".to_owned()),
                    };
                    let _ = write_json_response(&mut stream, 200, "OK", &resp).await;
                }
                BridgeAction::GetContext => {
                    let snapshot = context.read().clone();
                    let resp = BridgeResponse::Ok {
                        id: bridge_req.id,
                        context: Some(snapshot),
                        sessions: None,
                        message: None,
                    };
                    let _ = write_json_response(&mut stream, 200, "OK", &resp).await;
                }
                BridgeAction::ListSessions => {
                    let sessions = live_session_summaries(&state_store);
                    let resp = BridgeResponse::Ok {
                        id: bridge_req.id,
                        context: None,
                        sessions: Some(sessions),
                        message: None,
                    };
                    let _ = write_json_response(&mut stream, 200, "OK", &resp).await;
                }
                _ => {
                    if action_tx.send(bridge_req.action).is_err() {
                        let resp = BridgeResponse::Error {
                            id: bridge_req.id,
                            code: "cockpit_unavailable".to_owned(),
                            message: "desktop cockpit receiver is closed".to_owned(),
                        };
                        let _ = write_json_response(&mut stream, 503, "Service Unavailable", &resp)
                            .await;
                        return;
                    }
                    let resp = BridgeResponse::Ok {
                        id: bridge_req.id,
                        context: None,
                        sessions: None,
                        message: Some("dispatched".to_owned()),
                    };
                    let _ = write_json_response(&mut stream, 200, "OK", &resp).await;
                }
            }
        }
        _ => {
            let body = serde_json::json!({
                "error": "not_found",
                "message": format!("unknown route {} {}", request.method, route)
            });
            let _ = write_json_response(&mut stream, 404, "Not Found", &body).await;
        }
    }
}

fn live_session_summaries(state_store: &AppStateStore) -> Vec<SessionSummary> {
    state_store.read(|state| state.sessions.iter().map(|s| s.summary.clone()).collect())
}

fn is_loopback_host(headers: &HashMap<String, String>) -> bool {
    let Some(host) = headers.get("host") else {
        return true;
    };
    let host_trimmed = host.trim();
    if host_trimmed.starts_with('[') {
        let addr = host_trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.split(']').next())
            .unwrap_or("");
        return addr == "::1";
    }
    let hostname = host_trimmed.split(':').next().unwrap_or("");
    hostname.eq_ignore_ascii_case("127.0.0.1") || hostname.eq_ignore_ascii_case("localhost")
}

fn is_authorized(headers: &HashMap<String, String>, expected_token: &str) -> bool {
    if let Some(token) = headers.get("x-amazme-token")
        && constant_time_eq(token.trim().as_bytes(), expected_token.as_bytes())
    {
        return true;
    }
    if let Some(auth) = headers.get("authorization")
        && let Some(bearer) = auth
            .trim()
            .strip_prefix("Bearer ")
            .or_else(|| auth.trim().strip_prefix("bearer "))
        && constant_time_eq(bearer.trim().as_bytes(), expected_token.as_bytes())
    {
        return true;
    }
    false
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

async fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, HttpParseError> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];

    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(HttpParseError::PayloadTooLarge(
                "HTTP headers exceed maximum size".to_owned(),
            ));
        }
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|e| HttpParseError::BadRequest(format!("read error: {e}")))?;
        if n == 0 {
            return Err(HttpParseError::BadRequest(
                "unexpected EOF while reading headers".to_owned(),
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let header_str = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| HttpParseError::BadRequest("headers are not valid UTF-8".to_owned()))?;
    let mut lines = header_str.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| HttpParseError::BadRequest("empty HTTP request".to_owned()))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpParseError::BadRequest("missing HTTP method".to_owned()))?
        .to_ascii_uppercase();
    let path = parts
        .next()
        .ok_or_else(|| HttpParseError::BadRequest("missing HTTP path".to_owned()))?
        .to_owned();

    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }

    let content_length = match headers.get("content-length") {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| HttpParseError::BadRequest("invalid Content-Length header".to_owned()))?,
        None => 0,
    };

    if content_length > MAX_BODY_BYTES {
        return Err(HttpParseError::PayloadTooLarge(format!(
            "request body ({content_length} bytes) exceeds limit ({MAX_BODY_BYTES} bytes)"
        )));
    }

    let body_start = header_end + 4;
    let mut body = Vec::with_capacity(content_length);
    if buf.len() > body_start {
        let available = (buf.len() - body_start).min(content_length);
        body.extend_from_slice(&buf[body_start..body_start + available]);
    }

    while body.len() < content_length {
        let remaining = content_length - body.len();
        let to_read = remaining.min(chunk.len());
        let n = stream
            .read(&mut chunk[..to_read])
            .await
            .map_err(|e| HttpParseError::BadRequest(format!("body read error: {e}")))?;
        if n == 0 {
            return Err(HttpParseError::BadRequest(
                "unexpected EOF while reading body".to_owned(),
            ));
        }
        body.extend_from_slice(&chunk[..n]);
    }

    Ok(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

async fn write_json_response<T: Serialize>(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    payload: &T,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.flush().await?;
    Ok(())
}

/// Raw HTTP response returned by [`bridge_http_request`].
#[derive(Debug, Clone)]
pub struct BridgeHttpResponse {
    pub status: u16,
    pub body: String,
}

/// Minimal zero-dependency HTTP/1.1 client for talking to [`DesktopBridgeServer`].
pub async fn bridge_http_request(
    base_url: &str,
    token: &str,
    method: &str,
    path: &str,
    json_body: Option<&str>,
) -> CoreResult<BridgeHttpResponse> {
    let authority = base_url
        .trim()
        .strip_prefix("http://")
        .ok_or_else(|| {
            CoreError::InvalidArgument(format!(
                "bridge URL must start with http:// (got `{base_url}`)"
            ))
        })?
        .trim_end_matches('/');

    let mut stream = tokio::time::timeout(CONNECTION_TIMEOUT, TcpStream::connect(authority))
        .await
        .map_err(|_| CoreError::Transport(format!("timed out connecting to bridge {base_url}")))?
        .map_err(|err| {
            CoreError::Transport(format!("failed to connect to bridge {base_url}: {err}"))
        })?;

    let body_bytes = json_body.unwrap_or("").as_bytes();
    let request = if json_body.is_some() {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {authority}\r\nX-AmazMe-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body_bytes.len()
        )
    } else {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {authority}\r\nX-AmazMe-Token: {token}\r\nConnection: close\r\n\r\n"
        )
    };

    tokio::time::timeout(CONNECTION_TIMEOUT, async {
        stream.write_all(request.as_bytes()).await?;
        if !body_bytes.is_empty() {
            stream.write_all(body_bytes).await?;
        }
        stream.flush().await?;

        let mut response_bytes = Vec::new();
        stream.read_to_end(&mut response_bytes).await?;
        Ok::<Vec<u8>, std::io::Error>(response_bytes)
    })
    .await
    .map_err(|_| CoreError::Transport(format!("bridge request to {base_url}{path} timed out")))?
    .map_err(|err| CoreError::Transport(format!("bridge I/O error: {err}")))
    .and_then(|raw| parse_http_response(&raw))
}

fn parse_http_response(raw: &[u8]) -> CoreResult<BridgeHttpResponse> {
    let header_end = find_header_end(raw)
        .ok_or_else(|| CoreError::Protocol("malformed HTTP response from bridge".to_owned()))?;
    let header_text = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| CoreError::Protocol("non-UTF-8 HTTP headers from bridge".to_owned()))?;
    let status_line = header_text
        .lines()
        .next()
        .ok_or_else(|| CoreError::Protocol("missing HTTP status line from bridge".to_owned()))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| CoreError::Protocol(format!("invalid HTTP status line: `{status_line}`")))?;
    let body = String::from_utf8_lossy(&raw[header_end + 4..]).into_owned();
    Ok(BridgeHttpResponse { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use amazme_core::TextSelectionRange;

    #[test]
    fn explicit_desktop_context_formats_only_present_fields() {
        let empty = DesktopContext::default();
        assert_eq!(format_explicit_desktop_context(&empty), "");

        let ctx = DesktopContext {
            active_workspace: Some(PathBuf::from("/repo")),
            active_session_id: Some(SessionId::new("sess-1")),
            active_file: Some(PathBuf::from("/repo/src/main.rs")),
            selection: Some(TextSelectionRange {
                start_line: 10,
                start_col: 0,
                end_line: 25,
                end_col: 4,
            }),
            open_files: vec![PathBuf::from("/repo/src/main.rs")],
            git_branch: Some("main".to_owned()),
            git_dirty_count: 2,
            terminal_cwd: Some(PathBuf::from("/repo")),
        };
        let formatted = format_explicit_desktop_context(&ctx);
        assert!(formatted.contains("explicit_user_attachment"));
        assert!(formatted.contains("/repo/src/main.rs"));
        assert!(formatted.contains("L10:C0..L25:C4"));
        assert!(formatted.contains("main (2 dirty)"));
    }

    #[tokio::test]
    async fn bridge_auth_and_end_to_end_roundtrip() {
        let ctx = Arc::new(RwLock::new(DesktopContext {
            active_workspace: Some(PathBuf::from("/tmp/demo")),
            git_branch: Some("main".to_owned()),
            git_dirty_count: 3,
            ..DesktopContext::default()
        }));
        let store = AppStateStore::default();
        store.upsert_session(SessionSummary {
            id: SessionId::new("sess-bridge-1"),
            harness: amazme_core::HarnessKind::Pi,
            title: "Bridge Session".to_owned(),
            workspace_path: Some(PathBuf::from("/tmp/demo")),
            git_branch: Some("main".to_owned()),
            provider: Some("anthropic".to_owned()),
            model_id: Some("claude-sonnet-4".to_owned()),
            thinking_level: amazme_core::ThinkingLevel::Medium,
            status: amazme_core::SessionStatus::Idle,
            message_count: 4,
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
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut server = DesktopBridgeServer::start(Arc::clone(&ctx), store, tx)
            .await
            .expect("bridge server should bind");

        assert_eq!(server.token().len(), 64);

        // Unauthorized request must be rejected with 401.
        let unauth = bridge_http_request(server.url(), "wrong-token", "GET", "/v1/status", None)
            .await
            .expect("request completes");
        assert_eq!(unauth.status, 401);

        // Non-loopback Host header must be rejected with 403.
        {
            let mut raw_stream = TcpStream::connect(server.addr())
                .await
                .expect("connect loopback");
            let req = format!(
                "GET /v1/status HTTP/1.1\r\nHost: evil.example.com\r\nX-AmazMe-Token: {}\r\nConnection: close\r\n\r\n",
                server.token()
            );
            raw_stream.write_all(req.as_bytes()).await.expect("write");
            let mut resp_bytes = Vec::new();
            raw_stream.read_to_end(&mut resp_bytes).await.expect("read");
            let parsed = parse_http_response(&resp_bytes).expect("parse 403");
            assert_eq!(parsed.status, 403);
        }

        // Authorized GET /v1/status.
        let status_resp =
            bridge_http_request(server.url(), server.token(), "GET", "/v1/status", None)
                .await
                .expect("status succeeds");
        assert_eq!(status_resp.status, 200);
        let parsed_status: BridgeStatusPayload =
            serde_json::from_str(&status_resp.body).expect("valid status JSON");
        assert!(parsed_status.ok);
        assert_eq!(parsed_status.bridge_url, server.url());

        // Authorized GET /v1/sessions.
        let sessions_resp =
            bridge_http_request(server.url(), server.token(), "GET", "/v1/sessions", None)
                .await
                .expect("sessions succeeds");
        assert_eq!(sessions_resp.status, 200);
        let returned_sessions: Vec<SessionSummary> =
            serde_json::from_str(&sessions_resp.body).expect("valid sessions JSON");
        assert_eq!(returned_sessions.len(), 1);
        assert_eq!(returned_sessions[0].id.as_str(), "sess-bridge-1");
        assert_eq!(returned_sessions[0].title, "Bridge Session");

        // Authorized POST /v1/action ListSessions returns sessions payload.
        let list_req = serde_json::to_string(&BridgeRequest {
            id: "req-list".to_owned(),
            action: BridgeAction::ListSessions,
        })
        .expect("serialize list_sessions");
        let list_resp = bridge_http_request(
            server.url(),
            server.token(),
            "POST",
            "/v1/action",
            Some(&list_req),
        )
        .await
        .expect("action list_sessions succeeds");
        assert_eq!(list_resp.status, 200);
        let parsed_list: BridgeResponse =
            serde_json::from_str(&list_resp.body).expect("valid BridgeResponse");
        assert!(matches!(
            parsed_list,
            BridgeResponse::Ok {
                sessions: Some(ref s),
                ..
            } if s.len() == 1 && s[0].id.as_str() == "sess-bridge-1"
        ));

        // Authorized GET /v1/context.
        let ctx_resp =
            bridge_http_request(server.url(), server.token(), "GET", "/v1/context", None)
                .await
                .expect("context succeeds");
        assert_eq!(ctx_resp.status, 200);
        let returned_ctx: DesktopContext =
            serde_json::from_str(&ctx_resp.body).expect("valid context JSON");
        assert_eq!(returned_ctx.git_branch.as_deref(), Some("main"));
        assert_eq!(returned_ctx.git_dirty_count, 3);

        // Authorized POST /v1/open (line jump).
        let open_body = serde_json::to_string(&BridgeOpenPayload {
            path: PathBuf::from("src/lib.rs"),
            line: Some(42),
            column: Some(5),
            diff: false,
        })
        .expect("serialize open payload");
        let open_resp = bridge_http_request(
            server.url(),
            server.token(),
            "POST",
            "/v1/open",
            Some(&open_body),
        )
        .await
        .expect("open succeeds");
        assert_eq!(open_resp.status, 200);

        let action = rx.recv().await.expect("cockpit receives BridgeAction");
        assert_eq!(
            action,
            BridgeAction::OpenFile {
                path: PathBuf::from("src/lib.rs"),
                line: Some(42),
                column: Some(5),
            }
        );

        // Authorized POST /v1/open with diff=true.
        let diff_body = serde_json::to_string(&BridgeOpenPayload {
            path: PathBuf::from("src/lib.rs"),
            line: None,
            column: None,
            diff: true,
        })
        .expect("serialize diff payload");
        let diff_resp = bridge_http_request(
            server.url(),
            server.token(),
            "POST",
            "/v1/open",
            Some(&diff_body),
        )
        .await
        .expect("diff open succeeds");
        assert_eq!(diff_resp.status, 200);

        let diff_action = rx.recv().await.expect("cockpit receives ShowDiff");
        assert_eq!(
            diff_action,
            BridgeAction::ShowDiff {
                path: Some(PathBuf::from("src/lib.rs")),
                patch: None,
            }
        );

        server.shutdown();
    }
}
