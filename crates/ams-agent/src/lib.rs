//! HTTP + WebSocket + MCP (Streamable HTTP JSON-RPC 2.0) server for `ams-term`.
//!
//! The server exposes the local `SessionManager` to AI agents and tooling:
//! - MCP over Streamable HTTP at `POST /mcp` (capability JSON at `GET /mcp`)
//! - REST endpoints under `/api/v1/...`
//! - A real-time `AgentEvent` stream over WebSocket at `/api/v1/ws`
//! - A liveness probe at `GET /health`

mod ops;

use std::borrow::Cow;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ams_core::runtime_info::{RuntimeInfo, remove_runtime_info, write_runtime_info};
use ams_core::{
    AgentCallDetail, AgentEvent, AgentPermissionMode, AuthMethod, CommandResult, OpenLocalRequest,
    OpenSshRequest, OutputSlice, SavedSession, ScreenSnapshot, SessionHandle, SessionManager,
    SessionSummary, WaitResult,
};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::header::{AUTHORIZATION, HOST, ORIGIN};
use axum::http::{Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, oneshot};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "ams-term";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

const DEFAULT_MAX_BYTES: usize = 65_536;
const DEFAULT_COMMAND_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_WAIT_TIMEOUT_MS: u64 = 15_000;

/// Maximum accepted request body size (4 MiB), enforced via `DefaultBodyLimit`.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// Server-side upper bound for tool `max_bytes` arguments.
const MAX_TOOL_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Server-side upper bound for `tail_scrollback`.
const MAX_TAIL_SCROLLBACK: u64 = 10_000;
/// Bounds for `timeout_ms` arguments (milliseconds).
const MIN_TIMEOUT_MS: u64 = 200;
const MAX_TIMEOUT_MS: u64 = 120_000;

fn clamp_timeout_ms(value: u64) -> u64 {
    value.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)
}

fn clamp_tail_scrollback(value: u64) -> usize {
    value.min(MAX_TAIL_SCROLLBACK) as usize
}

fn clamp_max_bytes_u64(value: u64) -> usize {
    value.clamp(1, MAX_TOOL_MAX_BYTES as u64) as usize
}

// ---------------------------------------------------------------------------
// Server lifecycle
// ---------------------------------------------------------------------------

/// Handle to a running agent HTTP server. Shutting it down (or dropping it)
/// stops the accept loop and, if enabled, removes the runtime info file.
pub struct AgentServerHandle {
    pub port: u16,
    pub addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
    write_runtime_file: bool,
    runtime_removed: bool,
}

impl AgentServerHandle {
    /// Signals the server to shut down and aborts its background task.
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if self.write_runtime_file && !self.runtime_removed {
            remove_runtime_info();
            self.runtime_removed = true;
        }
    }
}

impl Drop for AgentServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts the agent server on `127.0.0.1:<preferred_port>`, falling back to an
/// ephemeral port when the preferred one is unavailable.
pub async fn start_server(
    manager: Arc<SessionManager>,
    preferred_port: u16,
    write_runtime_file: bool,
) -> anyhow::Result<AgentServerHandle> {
    let preferred_addr = SocketAddr::from(([127, 0, 0, 1], preferred_port));
    let listener = match TcpListener::bind(preferred_addr).await {
        Ok(listener) => listener,
        Err(err) => {
            if preferred_port == 0 {
                return Err(err.into());
            }
            tracing::warn!(
                "Preferred port {preferred_port} unavailable ({err}); falling back to an ephemeral port"
            );
            TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?
        }
    };

    let addr = listener.local_addr()?;
    let port = addr.port();

    if write_runtime_file {
        let settings = manager.settings();
        let token = settings
            .agent_require_token
            .then(|| settings.agent_token.clone());
        let info = RuntimeInfo::new(port, token);
        write_runtime_info(&info)?;
    }

    let app = build_router(manager, port);
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let result = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
        if let Err(err) = result {
            tracing::error!("ams-agent server error: {err}");
        }
    });

    Ok(AgentServerHandle {
        port,
        addr,
        shutdown_tx: Some(shutdown_tx),
        task: Some(task),
        write_runtime_file,
        runtime_removed: false,
    })
}

// ---------------------------------------------------------------------------
// Client configuration snippets
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpConfigSnippets {
    pub http_url: String,
    pub claude_code: String,
    pub opencode: String,
    pub cursor: String,
    pub generic_http: String,
}

/// Generates ready-to-paste MCP client configurations for the server on `port`.
pub fn mcp_config_snippets(port: u16, token: Option<&str>) -> McpConfigSnippets {
    let http_url = format!("http://127.0.0.1:{port}/mcp");
    let auth_header = token.map(|t| format!("Bearer {t}"));

    let claude_code = {
        let mut http_entry = serde_json::Map::new();
        http_entry.insert("type".to_string(), json!("http"));
        http_entry.insert("url".to_string(), json!(http_url));
        if let Some(header) = &auth_header {
            http_entry.insert("headers".to_string(), json!({ "Authorization": header }));
        }
        let cfg = json!({
            "mcpServers": {
                "ams-term": {
                    "command": "ams-term-mcp"
                },
                "ams-term-http": Value::Object(http_entry)
            }
        });
        serde_json::to_string_pretty(&cfg).unwrap_or_default()
    };

    let opencode = {
        let cfg = json!({
            "mcp": {
                "ams-term": {
                    "type": "local",
                    "command": ["ams-term-mcp"]
                }
            }
        });
        serde_json::to_string_pretty(&cfg).unwrap_or_default()
    };

    let cursor = {
        let mut entry = serde_json::Map::new();
        entry.insert("url".to_string(), json!(http_url));
        if let Some(header) = &auth_header {
            entry.insert("headers".to_string(), json!({ "Authorization": header }));
        }
        let cfg = json!({
            "mcpServers": {
                "ams-term": Value::Object(entry)
            }
        });
        serde_json::to_string_pretty(&cfg).unwrap_or_default()
    };

    let generic_http = {
        let mut cfg = serde_json::Map::new();
        cfg.insert("url".to_string(), json!(http_url));
        if let Some(header) = &auth_header {
            cfg.insert("headers".to_string(), json!({ "Authorization": header }));
        }
        serde_json::to_string_pretty(&Value::Object(cfg)).unwrap_or_default()
    };

    McpConfigSnippets {
        http_url,
        claude_code,
        opencode,
        cursor,
        generic_http,
    }
}

// ---------------------------------------------------------------------------
// Shared state + auth middleware
// ---------------------------------------------------------------------------

type CancellationMap = Arc<Mutex<HashMap<String, tokio::task::AbortHandle>>>;

#[derive(Clone)]
struct AppState {
    manager: Arc<SessionManager>,
    bound_port: u16,
    cancellations: CancellationMap,
}

/// Constant-time byte-slice comparison, used to verify bearer tokens without
/// leaking match position through timing.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Returns true when `host` (an HTTP `Host` header value) denotes the loopback
/// interface, optionally with a port or bracketed IPv6 literal.
fn host_is_loopback(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();

    // Bracketed IPv6 literal: "[::1]" or "[::1]:7878".
    if let Some(inner) = host.strip_prefix('[') {
        let Some(end) = inner.find(']') else {
            return false;
        };
        let ip = &inner[..end];
        let suffix = &inner[end + 1..];
        let ok_suffix = suffix.is_empty()
            || (suffix.len() > 1
                && suffix.starts_with(':')
                && suffix[1..].bytes().all(|b| b.is_ascii_digit()));
        return ok_suffix && ip == "::1";
    }

    // Otherwise strip an optional `:port` and compare the hostname.
    let name = match host.rsplit_once(':') {
        Some((name, port))
            if !name.contains(':')
                && !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            name
        }
        _ => host.as_str(),
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

fn query_token(query: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        if key == "token" {
            Some(value.trim().to_string())
        } else {
            None
        }
    })
}

async fn auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    // DNS-rebinding defense: only loopback `Host` headers are allowed, so a
    // browser page resolving a hostile hostname to 127.0.0.1 cannot reach us.
    if let Some(host) = req.headers().get(HOST) {
        if !host.to_str().is_ok_and(host_is_loopback) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": "Forbidden: invalid Host header",
                    "code": "forbidden_host"
                })),
            )
                .into_response();
        }
    }

    // CSWSH defense: no web frontend talks to ams-agent directly, so any
    // request carrying a browser `Origin` header is rejected outright.
    if req.headers().get(ORIGIN).is_some() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "Forbidden: cross-origin browser requests are not allowed",
                "code": "forbidden_origin"
            })),
        )
            .into_response();
    }

    if req.method() == Method::GET && req.uri().path() == "/health" {
        return next.run(req).await;
    }

    let settings = state.manager.settings();
    if settings.agent_require_token {
        let expected = settings.agent_token.as_str();
        let expected_bytes = expected.as_bytes();
        let header_ok = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().split_once(' '))
            .is_some_and(|(scheme, token)| {
                scheme.eq_ignore_ascii_case("bearer")
                    && constant_time_eq(token.trim().as_bytes(), expected_bytes)
            });
        let query_ok = req.uri().path() == "/api/v1/ws"
            && req
                .uri()
                .query()
                .and_then(query_token)
                .is_some_and(|token| constant_time_eq(token.as_bytes(), expected_bytes));

        if !header_ok && !query_ok {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "Unauthorized: missing or invalid agent token",
                    "code": "unauthorized"
                })),
            )
                .into_response();
        }
    }

    next.run(req).await
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// Builds the full Axum router for the agent server.
pub fn build_router(manager: Arc<SessionManager>, bound_port: u16) -> Router {
    let state = AppState {
        manager,
        bound_port,
        cancellations: Arc::new(Mutex::new(HashMap::new())),
    };

    Router::new()
        .route("/health", get(health_handler))
        .route("/mcp", get(mcp_get_handler).post(mcp_post_handler))
        .route("/api/v1/sessions", get(list_sessions_handler))
        .route("/api/v1/sessions/local", post(open_local_handler))
        .route("/api/v1/sessions/ssh", post(open_ssh_handler))
        .route("/api/v1/sessions/{id}", delete(delete_session_handler))
        .route("/api/v1/sessions/{id}/screen", get(screen_handler))
        .route("/api/v1/sessions/{id}/output", get(output_handler))
        .route("/api/v1/sessions/{id}/input", post(input_handler))
        .route("/api/v1/sessions/{id}/exec", post(exec_handler))
        .route("/api/v1/sessions/{id}/wait", post(wait_handler))
        .route("/api/v1/saved-sessions", get(saved_sessions_handler))
        .route("/api/v1/events", get(events_handler))
        .route("/api/v1/mcp-config", get(mcp_config_handler))
        .route("/api/v1/ws", get(ws_handler))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// REST handlers
// ---------------------------------------------------------------------------

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "error": self.message })),
        )
            .into_response()
    }
}

fn ensure_permission(manager: &SessionManager, is_write: bool) -> Result<(), ApiError> {
    manager
        .check_agent_permission(is_write)
        .map_err(|err| ApiError::new(StatusCode::FORBIDDEN, err))
}

/// Whether agents may use a tool now: the guard allows its kind and the user has it turned on.
fn check_tool(manager: &SessionManager, tool: &ToolDef) -> Result<(), String> {
    manager.check_agent_permission(tool.is_write)?;
    if manager.settings().agent_disabled_tools.iter().any(|t| t == tool.name) {
        return Err(format!("The tool '{}' is turned off in Settings > AI agents", tool.name));
    }
    Ok(())
}

/// The check of a route that does the same as a tool.
fn ensure_tool(manager: &SessionManager, name: &str) -> Result<(), ApiError> {
    let tool = find_tool(name).ok_or_else(|| ApiError::internal(format!("Unknown tool: {name}")))?;
    check_tool(manager, tool).map_err(|err| ApiError::new(StatusCode::FORBIDDEN, err))
}

/// The sessions agents can use: not the views of their own commands, nor administrator terminals.
fn agent_sessions(manager: &SessionManager) -> Vec<SessionSummary> {
    let mut list = manager.list_sessions();
    list.retain(|s| s.agent_view_of.is_none() && !s.elevated);
    list
}

fn get_session_or_404(
    manager: &SessionManager,
    id: &str,
) -> Result<Arc<SessionHandle>, ApiError> {
    manager
        .get_session(id)
        .filter(|s| s.open_to_agents())
        .ok_or_else(|| ApiError::not_found(format!("Session '{id}' not found")))
}

async fn health_handler(State(state): State<AppState>) -> Json<Value> {
    let permission_mode: AgentPermissionMode = state.manager.permission_mode();
    Json(json!({
        "ok": true,
        "version": SERVER_VERSION,
        "port": state.bound_port,
        "sessions_count": agent_sessions(&state.manager).len(),
        "permission_mode": permission_mode,
    }))
}

async fn list_sessions_handler(
    State(state): State<AppState>,
) -> Result<Json<Vec<SessionSummary>>, ApiError> {
    ensure_tool(&state.manager, "list_sessions")?;
    Ok(Json(agent_sessions(&state.manager)))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LocalSessionBody {
    shell: Option<String>,
    command: Option<String>,
    args: Vec<String>,
    cwd: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
    title: Option<String>,
}

async fn open_local_handler(
    State(state): State<AppState>,
    Json(body): Json<LocalSessionBody>,
) -> Result<Json<SessionSummary>, ApiError> {
    ensure_tool(&state.manager, "open_local_session")?;
    let req = OpenLocalRequest {
        shell: body.shell,
        command: body.command,
        args: body.args,
        cwd: body.cwd,
        cols: body.cols,
        rows: body.rows,
        title: body.title,
        elevated: false,
    };
    let session = state
        .manager
        .open_local(req)
        .await
        .map_err(|err| ApiError::internal(format!("Failed to open local session: {err}")))?;
    session.set_agent_only(true);
    Ok(Json(session.summary()))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SshSessionBody {
    saved_id: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    username: Option<String>,
    password: Option<String>,
    key_path: Option<String>,
    passphrase: Option<String>,
    auth_method: Option<AuthMethod>,
    cols: Option<u16>,
    rows: Option<u16>,
    title: Option<String>,
    strict_host_key: Option<bool>,
}

async fn open_ssh_handler(
    State(state): State<AppState>,
    Json(body): Json<SshSessionBody>,
) -> Result<Json<SessionSummary>, ApiError> {
    ensure_tool(&state.manager, "open_ssh_session")?;
    ops::check_saved_target(&state.manager, body.saved_id.as_deref(), body.host.as_deref(), body.port, body.username.as_deref())
        .map_err(ApiError::bad_request)?;
    let req = OpenSshRequest {
        saved_id: body.saved_id,
        host: body.host,
        port: body.port,
        username: body.username,
        password: body.password,
        key_path: body.key_path,
        passphrase: body.passphrase,
        auth_method: body.auth_method,
        cols: body.cols,
        rows: body.rows,
        title: body.title,
        strict_host_key: body.strict_host_key,
        jump_host: None,
        jump_resolved: None,
        agent_forwarding: false,
        x11_forwarding: false,
    };
    let session = state
        .manager
        .open_ssh(req)
        .await
        .map_err(|err| ApiError::internal(format!("Failed to open SSH session: {err}")))?;
    session.set_agent_only(true);
    Ok(Json(session.summary()))
}

async fn delete_session_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    ensure_tool(&state.manager, "close_session")?;
    if state.manager.get_session(&id).is_some_and(|s| s.elevated()) {
        return Err(ApiError::not_found(format!("Session '{id}' not found")));
    }
    let closed = state
        .manager
        .close_session(&id)
        .await
        .map_err(|err| ApiError::internal(format!("Failed to close session: {err}")))?;
    if !closed {
        return Err(ApiError::not_found(format!("Session '{id}' not found")));
    }
    Ok(Json(json!({ "closed": true, "session_id": id })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ScreenQuery {
    tail: Option<usize>,
}

async fn screen_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<ScreenQuery>,
) -> Result<Json<ScreenSnapshot>, ApiError> {
    ensure_tool(&state.manager, "read_screen")?;
    let session = get_session_or_404(&state.manager, &id)?;
    Ok(Json(session.read_screen(query.tail.unwrap_or(0))))
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct OutputQuery {
    since: u64,
    max_bytes: usize,
    strip: bool,
}

impl Default for OutputQuery {
    fn default() -> Self {
        Self {
            since: 0,
            max_bytes: DEFAULT_MAX_BYTES,
            strip: true,
        }
    }
}

async fn output_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(query): Query<OutputQuery>,
) -> Result<Json<OutputSlice>, ApiError> {
    ensure_tool(&state.manager, "read_output_since")?;
    let session = get_session_or_404(&state.manager, &id)?;
    Ok(Json(session.read_output_since(
        query.since,
        query.max_bytes.clamp(1, MAX_TOOL_MAX_BYTES),
        query.strip,
    )))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct InputBody {
    text: Option<String>,
    keys: Option<Vec<String>>,
}

async fn input_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<InputBody>,
) -> Result<Json<Value>, ApiError> {
    if body.keys.is_some() {
        ensure_tool(&state.manager, "send_keys")?;
    }
    if body.text.is_some() || body.keys.is_none() {
        ensure_tool(&state.manager, "send_input")?;
    }
    let session = get_session_or_404(&state.manager, &id)?;
    if body.text.is_none() && body.keys.is_none() {
        return Err(ApiError::bad_request("Provide 'text' and/or 'keys'"));
    }
    if let Some(keys) = &body.keys {
        session
            .send_keys(keys)
            .await
            .map_err(|err| ApiError::internal(format!("Failed to send keys: {err}")))?;
    }
    if let Some(text) = &body.text {
        session
            .send_input(text)
            .await
            .map_err(|err| ApiError::internal(format!("Failed to send input: {err}")))?;
    }
    Ok(Json(json!({ "ok": true, "session_id": id })))
}

#[derive(Debug, Deserialize)]
struct ExecBody {
    command: String,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    max_bytes: Option<usize>,
}

async fn exec_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ExecBody>,
) -> Result<Json<CommandResult>, ApiError> {
    ensure_tool(&state.manager, "run_command")?;
    let session = get_session_or_404(&state.manager, &id)?;
    let result = session
        .run_command(
            &body.command,
            clamp_timeout_ms(body.timeout_ms.unwrap_or(DEFAULT_COMMAND_TIMEOUT_MS)),
            body.max_bytes
                .map(|v| v.clamp(1, MAX_TOOL_MAX_BYTES))
                .unwrap_or(DEFAULT_MAX_BYTES),
        )
        .await
        .map_err(|err| ApiError::internal(format!("Command execution failed: {err}")))?;
    Ok(Json(result))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WaitBody {
    pattern: Option<String>,
    is_regex: bool,
    idle_ms: Option<u64>,
    timeout_ms: Option<u64>,
    since_seq: Option<u64>,
}

async fn wait_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<WaitBody>,
) -> Result<Json<WaitResult>, ApiError> {
    ensure_tool(&state.manager, "wait_for_output")?;
    let session = get_session_or_404(&state.manager, &id)?;
    let result = session
        .wait_for_output(
            body.pattern.as_deref(),
            body.is_regex,
            body.idle_ms,
            clamp_timeout_ms(body.timeout_ms.unwrap_or(DEFAULT_WAIT_TIMEOUT_MS)),
            body.since_seq,
        )
        .await
        .map_err(|err| ApiError::internal(format!("Wait failed: {err}")))?;
    Ok(Json(result))
}

async fn saved_sessions_handler(
    State(state): State<AppState>,
) -> Result<Json<Vec<SavedSession>>, ApiError> {
    ensure_tool(&state.manager, "list_saved_sessions")?;
    Ok(Json(state.manager.saved_sessions()))
}

async fn events_handler(
    State(state): State<AppState>,
) -> Result<Json<Vec<AgentEvent>>, ApiError> {
    ensure_permission(&state.manager, false)?;
    Ok(Json(state.manager.recent_agent_events().iter().map(|ev| (**ev).clone()).collect()))
}

async fn mcp_config_handler(
    State(state): State<AppState>,
) -> Result<Json<McpConfigSnippets>, ApiError> {
    ensure_permission(&state.manager, false)?;
    let settings = state.manager.settings();
    let token = settings
        .agent_require_token
        .then(|| settings.agent_token.clone());
    Ok(Json(mcp_config_snippets(
        state.bound_port,
        token.as_deref(),
    )))
}

// ---------------------------------------------------------------------------
// WebSocket event stream
// ---------------------------------------------------------------------------

async fn ws_handler(State(state): State<AppState>, ws: WebSocketUpgrade) -> Response {
    if let Err(err) = ensure_permission(&state.manager, false) {
        return err.into_response();
    }
    // Subscribe before completing the upgrade so no events race the handshake.
    let rx = state.manager.subscribe_events();
    ws.on_upgrade(move |socket| ws_stream(socket, rx))
}

async fn ws_stream(mut socket: WebSocket, mut rx: broadcast::Receiver<Arc<AgentEvent>>) {
    let mut ping = tokio::time::interval(Duration::from_secs(30));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Skip the first immediate tick so we only start pinging after 30s.
    ping.tick().await;

    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(ev) => {
                        let Ok(text) = serde_json::to_string(&*ev) else {
                            continue;
                        };
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "websocket subscriber lagged; dropped events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = ping.tick() => {
                if socket.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// MCP JSON-RPC 2.0 implementation
// ---------------------------------------------------------------------------

struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

fn rpc_error_value(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}

async fn mcp_get_handler(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "name": SERVER_NAME,
        "version": SERVER_VERSION,
        "protocolVersion": MCP_PROTOCOL_VERSION,
        "transport": "streamable-http",
        "endpoint": "/mcp",
        "capabilities": {
            "tools": {},
            "resources": {}
        },
        "port": state.bound_port
    }))
}

async fn mcp_post_handler(State(state): State<AppState>, body: String) -> Response {
    let payload: Value = match serde_json::from_str(&body) {
        Ok(value) => value,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(rpc_error_value(
                    Value::Null,
                    -32700,
                    "Parse error: invalid JSON",
                )),
            )
                .into_response();
        }
    };

    match payload {
        Value::Array(items) => {
            let mut responses = Vec::new();
            for item in items {
                if let Some(response) = process_rpc_message(&state, item).await {
                    responses.push(response);
                }
            }
            if responses.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                Json(Value::Array(responses)).into_response()
            }
        }
        single => match process_rpc_message(&state, single).await {
            Some(response) => Json(response).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

fn id_key(id: &Value) -> String {
    id.to_string()
}

struct CancelGuard {
    map: CancellationMap,
    key: String,
    abort: Option<tokio::task::AbortHandle>,
}

impl CancelGuard {
    fn new(map: CancellationMap, key: String, abort: tokio::task::AbortHandle) -> Self {
        map.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone(), abort.clone());
        Self {
            map,
            key,
            abort: Some(abort),
        }
    }

    fn disarm(&mut self) {
        self.abort = None;
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
    }
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
    }
}

async fn handle_cancellation(state: &AppState, params: &Value) {
    let Some(request_id) = params.get("requestId") else {
        tracing::debug!("notifications/cancelled without requestId");
        return;
    };
    let key = id_key(request_id);
    if let Some(handle) = state
        .cancellations
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key)
    {
        handle.abort();
        tracing::debug!(request_id = %request_id, "cancelled in-flight MCP request");
    }
}

async fn process_rpc_message(state: &AppState, message: Value) -> Option<Value> {
    let has_id = message.get("id").is_some();
    let id = message.get("id").cloned();
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return Some(rpc_error_value(
            Value::Null,
            -32600,
            "Invalid Request: missing method",
        ));
    };

    // An explicit `"id": null` is not a valid JSON-RPC 2.0 request.
    if has_id && id.as_ref().is_some_and(|v| v.is_null()) {
        return Some(rpc_error_value(
            Value::Null,
            -32600,
            "Invalid Request: id must not be null",
        ));
    }

    let params = message.get("params").cloned().unwrap_or(Value::Null);

    // Notifications have no `id` and never receive a response body, but some
    // still have side effects (cancellation) that must run before we return.
    if !has_id {
        if method == "notifications/cancelled" {
            handle_cancellation(state, &params).await;
        }
        return None;
    }

    let id = id.expect("request has a non-null id");
    let result: Result<Value, RpcError> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": {},
                "resources": {}
            },
            "serverInfo": {
                "name": SERVER_NAME,
                "version": SERVER_VERSION
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools_list_json(&state.manager) })),
        "tools/call" => {
            let manager = state.manager.clone();
            let request_key = id_key(&id);
            let handle = tokio::spawn({
                let params = params.clone();
                async move { handle_tools_call(manager.as_ref(), &params).await }
            });
            let mut guard = CancelGuard::new(
                state.cancellations.clone(),
                request_key,
                handle.abort_handle(),
            );
            let outcome = handle.await;
            guard.disarm();
            match outcome {
                Ok(result) => result,
                Err(err) => {
                    if err.is_cancelled() {
                        Err(RpcError::new(-32800, "Request cancelled"))
                    } else {
                        Err(RpcError::new(-32603, format!("Internal error: {err}")))
                    }
                }
            }
        }
        "resources/list" => Ok(json!({
            "resources": resources_list_json(&state.manager)
        })),
        "resources/templates/list" => Ok(json!({
            "resourceTemplates": [{
                "uriTemplate": "ams-term://session/{id}/screen",
                "name": "Session screen",
                "description": "Current terminal screen text of a live session",
                "mimeType": "text/plain"
            }]
        })),
        "resources/read" => handle_resources_read(state, &params).await,
        _ => Err(RpcError::new(
            -32601,
            format!("Method not found: {method}"),
        )),
    };

    Some(match result {
        Ok(result) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        }),
        Err(err) => rpc_error_value(id, err.code, err.message),
    })
}

fn parse_resource_session_id(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("ams-term://session/")?;
    let id = rest.strip_suffix("/screen")?;
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

fn resources_list_json(manager: &SessionManager) -> Vec<Value> {
    let mut resources = vec![
        json!({
            "uri": "ams-term://sessions",
            "name": "Live sessions",
            "description": "Currently open terminal sessions as JSON",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "ams-term://saved-sessions",
            "name": "Saved sessions",
            "description": "Saved SSH and local session profiles as JSON",
            "mimeType": "application/json"
        }),
    ];
    let may_list = find_tool("list_sessions").is_some_and(|t| check_tool(manager, t).is_ok());
    for session in if may_list { agent_sessions(manager) } else { Vec::new() } {
        resources.push(json!({
            "uri": format!("ams-term://session/{}/screen", session.id),
            "name": format!("Screen: {}", session.title),
            "description": format!("Current terminal screen for session {}", session.id),
            "mimeType": "text/plain"
        }));
    }
    resources
}

async fn handle_resources_read(
    state: &AppState,
    params: &Value,
) -> Result<Value, RpcError> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::new(-32602, "Missing required argument 'uri'"))?;
    let session_id = parse_resource_session_id(uri);

    let tool = match uri {
        "ams-term://sessions" => "list_sessions",
        "ams-term://saved-sessions" => "list_saved_sessions",
        _ => "read_screen",
    };
    if let Err(err) = find_tool(tool).map_or(Ok(()), |t| check_tool(&state.manager, t)) {
        state.manager.record_agent_event(
            "mcp",
            "resources/read",
            session_id,
            err.clone(),
            false,
        );
        return Err(RpcError::new(-32000, err));
    }

    match uri {
        "ams-term://sessions" => {
            let text = serde_json::to_string(&agent_sessions(&state.manager))
                .map_err(|err| RpcError::new(-32603, err.to_string()))?;
            state.manager.record_agent_event(
                "mcp",
                "resources/read",
                None,
                "read sessions resource",
                true,
            );
            Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": text
                }]
            }))
        }
        "ams-term://saved-sessions" => {
            let text = serde_json::to_string(&state.manager.saved_sessions())
                .map_err(|err| RpcError::new(-32603, err.to_string()))?;
            state.manager.record_agent_event(
                "mcp",
                "resources/read",
                None,
                "read saved sessions resource",
                true,
            );
            Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": text
                }]
            }))
        }
        other => {
            let sid = session_id.ok_or_else(|| {
                RpcError::new(-32002, format!("Resource not found: {other}"))
            })?;
            let session = state
                .manager
                .get_session(&sid)
                .filter(|s| s.open_to_agents())
                .ok_or_else(|| RpcError::new(-32002, format!("Resource not found: {other}")))?;
            let snapshot = session.read_screen(0);
            let text = screen_text(&snapshot);
            state.manager.record_agent_event(
                "mcp",
                "resources/read",
                Some(sid),
                format!("read screen resource for {other}"),
                true,
            );
            Ok(json!({
                "contents": [{
                    "uri": other,
                    "mimeType": "text/plain",
                    "text": text
                }]
            }))
        }
    }
}

// ---------------------------------------------------------------------------
// MCP tool catalog
// ---------------------------------------------------------------------------

const GROUP_FILES: &str = "Files (SFTP)";

struct ToolDef {
    name: &'static str,
    group: &'static str,
    description: &'static str,
    is_write: bool,
    schema: Value,
}

fn object_schema(properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": properties
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn string_prop(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn integer_prop(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn boolean_prop(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn tool_definitions() -> &'static [ToolDef] {
    static DEFS: OnceLock<Vec<ToolDef>> = OnceLock::new();
    DEFS.get_or_init(|| {
        vec![
        ToolDef {
            name: "list_sessions",
            group: "Sessions",
            description: "List live terminal sessions with id, title, status, size and output sequence.",
            is_write: false,
            schema: object_schema(json!({}), &[]),
        },
        ToolDef {
            name: "list_saved_sessions",
            group: "Saved profiles and folders",
            description: "List saved SSH and local session profiles.",
            is_write: false,
            schema: object_schema(json!({}), &[]),
        },
        ToolDef {
            name: "open_local_session",
            group: "Sessions",
            description: "Open a new local terminal session and return its summary.",
            is_write: true,
            schema: object_schema(
                json!({
                    "shell": string_prop("Shell hint: powershell, pwsh, cmd, bash, wsl or wsl:<distro>."),
                    "cwd": string_prop("Working directory for the new shell."),
                    "cols": integer_prop("Terminal width in columns."),
                    "rows": integer_prop("Terminal height in rows."),
                    "title": string_prop("Session title.")
                }),
                &[],
            ),
        },
        ToolDef {
            name: "open_ssh_session",
            group: "Sessions",
            description: "Open an SSH terminal session from a saved profile or explicit connection details.",
            is_write: true,
            schema: object_schema(
                json!({
                    "saved_id": string_prop("Saved session profile id."),
                    "host": string_prop("SSH hostname or IP address."),
                    "port": integer_prop("SSH port (default 22)."),
                    "username": string_prop("SSH username."),
                    "password": string_prop("SSH password."),
                    "key_path": string_prop("Path to a private key file."),
                    "title": string_prop("Session title.")
                }),
                &[],
            ),
        },
        ToolDef {
            name: "close_session",
            group: "Sessions",
            description: "Close and remove a live terminal session.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Session id to close.")
                }),
                &["session_id"],
            ),
        },
        ToolDef {
            name: "read_screen",
            group: "Terminal",
            description: "Read the current visible terminal screen, optionally including recent scrollback lines.",
            is_write: false,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Session id to read."),
                    "tail_scrollback": integer_prop("Number of scrollback lines to include above the screen.")
                }),
                &["session_id"],
            ),
        },
        ToolDef {
            name: "read_output_since",
            group: "Terminal",
            description: "Read incremental terminal output starting at a byte sequence offset.",
            is_write: false,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Session id to read."),
                    "since_seq": integer_prop("Start output sequence offset (default 0)."),
                    "max_bytes": integer_prop("Maximum bytes to return (default 65536)."),
                    "strip_ansi": boolean_prop("Strip ANSI escape sequences (default true).")
                }),
                &["session_id"],
            ),
        },
        ToolDef {
            name: "send_input",
            group: "Terminal",
            description: "Send raw text to a session's input stream. Include \\n or \\r for Enter.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Target session id."),
                    "text": string_prop("Text to send.")
                }),
                &["session_id", "text"],
            ),
        },
        ToolDef {
            name: "send_keys",
            group: "Terminal",
            description: "Send named keys or key combinations (for example Enter, Ctrl+C, Up, Tab).",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Target session id."),
                    "keys": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Key names to send in order."
                    }
                }),
                &["session_id", "keys"],
            ),
        },
        ToolDef {
            name: "run_command",
            group: "Terminal",
            description: "Run a command in the interactive shell and capture output plus exit code using non-echoing markers.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Target session id."),
                    "command": string_prop("Shell command to execute."),
                    "timeout_ms": integer_prop("Timeout in milliseconds (default 30000)."),
                    "max_bytes": integer_prop("Maximum output bytes to return (default 65536).")
                }),
                &["session_id", "command"],
            ),
        },
        ToolDef {
            name: "wait_for_output",
            group: "Terminal",
            description: "Wait until output matches a pattern, becomes idle, or the timeout elapses.",
            is_write: false,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Target session id."),
                    "pattern": string_prop("Substring or regular expression to wait for."),
                    "is_regex": boolean_prop("Treat pattern as a regular expression."),
                    "idle_ms": integer_prop("Resolve once output has been idle for this many milliseconds."),
                    "timeout_ms": integer_prop("Maximum wait time in milliseconds (default 15000)."),
                    "since_seq": integer_prop("Only consider output after this sequence offset.")
                }),
                &["session_id"],
            ),
        },
        ToolDef {
            name: "resize_session",
            group: "Terminal",
            description: "Resize a session's terminal dimensions.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Target session id."),
                    "cols": integer_prop("New width in columns."),
                    "rows": integer_prop("New height in rows.")
                }),
                &["session_id", "cols", "rows"],
            ),
        },
        ToolDef {
            name: "exec_command",
            group: "Independent commands and jobs",
            description: "Run a command on a session's machine in its own channel, apart from the interactive terminal, so several can run in parallel. The user watches it live in an 'Agent' terminal tab. Returns the output (stdout and stderr together) and the exit code. If it outlives timeout_ms, or background is true, it keeps running as a job: use read_job and stop_job. It has no terminal, so nothing can answer prompts. For long scripts put the program in stdin (command: 'python3 -' or 'bash -s') and no quoting is needed.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Target session id."),
                    "command": string_prop("Command line for the login shell of the SSH user, or for the shell of a local session."),
                    "cwd": string_prop("Folder to run in. Default: the home folder over SSH, the folder of the terminal in local sessions."),
                    "stdin": string_prop("Text sent to the standard input of the command."),
                    "background": boolean_prop("Return at once with a job_id instead of waiting (default false)."),
                    "timeout_ms": integer_prop("How long to wait for it to end (default 30000, at most 110000). The command is not killed."),
                    "max_bytes": integer_prop("Maximum output bytes to return (default 65536).")
                }),
                &["session_id", "command"],
            ),
        },
        ToolDef {
            name: "follow_log",
            group: "Independent commands and jobs",
            description: "Follow a log file as it grows (tail -F, it survives rotation) in its own channel, without taking the terminal. Returns the last lines and a job_id; call read_job with since_seq and wait_ms to get new lines as they arrive. SSH and WSL sessions. Following stops with stop_job, or by itself when nobody reads it for 10 minutes.",
            is_write: false,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Target session id."),
                    "path": string_prop("Path of the log file."),
                    "lines": integer_prop("Lines from the end to start with (default 50, at most 5000)."),
                    "filter": string_prop("Only lines that match this extended regular expression (grep -E).")
                }),
                &["session_id", "path"],
            ),
        },
        ToolDef {
            name: "read_job",
            group: "Independent commands and jobs",
            description: "Read the output and state of a job started by exec_command, follow_log or sync_directory. Pass the next_seq of the previous answer as since_seq to get only what is new, and wait_ms to wait for it instead of polling.",
            is_write: false,
            schema: object_schema(
                json!({
                    "job_id": string_prop("Job id."),
                    "since_seq": integer_prop("Start at this output offset (default 0)."),
                    "wait_ms": integer_prop("Wait up to this long for new output or for the job to end (default 0, at most 110000)."),
                    "until_done": boolean_prop("With wait_ms, wait for the job to end and not just for new output."),
                    "max_bytes": integer_prop("Maximum output bytes to return (default 65536).")
                }),
                &["job_id"],
            ),
        },
        ToolDef {
            name: "list_jobs",
            group: "Independent commands and jobs",
            description: "List running jobs and the last ones that ended.",
            is_write: false,
            schema: object_schema(
                json!({
                    "session_id": string_prop("Only the jobs of this session.")
                }),
                &[],
            ),
        },
        ToolDef {
            name: "stop_job",
            group: "Independent commands and jobs",
            description: "Stop a running job and the command behind it.",
            is_write: true,
            schema: object_schema(
                json!({
                    "job_id": string_prop("Job id.")
                }),
                &["job_id"],
            ),
        },
        ToolDef {
            name: "sftp_list",
            group: GROUP_FILES,
            description: "List a remote directory over SFTP.",
            is_write: false,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "path": string_prop("Remote directory path.")
                }),
                &["session_id", "path"],
            ),
        },
        ToolDef {
            name: "sftp_read",
            group: GROUP_FILES,
            description: "Read a remote file over SFTP as UTF-8 text.",
            is_write: false,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "path": string_prop("Remote file path."),
                    "max_bytes": integer_prop("Maximum bytes to read (default 65536).")
                }),
                &["session_id", "path"],
            ),
        },
        ToolDef {
            name: "sftp_write",
            group: GROUP_FILES,
            description: "Write text content to a remote file over SFTP.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "path": string_prop("Remote file path."),
                    "content": string_prop("File content to write.")
                }),
                &["session_id", "path", "content"],
            ),
        },
        ToolDef {
            name: "sftp_upload",
            group: GROUP_FILES,
            description: "Upload a local file to a remote path over SFTP.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "local_path": string_prop("Local file path."),
                    "remote_path": string_prop("Remote destination path.")
                }),
                &["session_id", "local_path", "remote_path"],
            ),
        },
        ToolDef {
            name: "sftp_download",
            group: GROUP_FILES,
            description: "Download a remote file to a local path over SFTP.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "remote_path": string_prop("Remote source path."),
                    "local_path": string_prop("Local destination path.")
                }),
                &["session_id", "remote_path", "local_path"],
            ),
        },
        ToolDef {
            name: "sftp_mkdir",
            group: GROUP_FILES,
            description: "Create a remote directory over SFTP.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "path": string_prop("Remote directory path to create.")
                }),
                &["session_id", "path"],
            ),
        },
        ToolDef {
            name: "sftp_delete",
            group: GROUP_FILES,
            description: "Delete a remote file or directory over SFTP.",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "path": string_prop("Remote path to delete."),
                    "is_dir": boolean_prop("Set true to remove a directory instead of a file.")
                }),
                &["session_id", "path"],
            ),
        },
        ToolDef {
            name: "sync_directory",
            group: GROUP_FILES,
            description: "Copy a folder tree one way between this PC and a session's machine, transferring only files that are missing, differ in size or are newer at the source. By default it is a dry run that only lists what it would do: call it again with dry_run false to apply it. Symbolic links are skipped. A long sync continues as a job (see read_job).",
            is_write: true,
            schema: object_schema(
                json!({
                    "session_id": string_prop("SSH session id with SFTP available."),
                    "direction": json!({ "type": "string", "enum": ["upload", "download"], "description": "upload: this PC to the session's machine; download: the other way." }),
                    "local_path": string_prop("Absolute path of the folder on this PC."),
                    "remote_path": string_prop("Folder on the session's machine; created if missing."),
                    "dry_run": boolean_prop("Only list the changes (default true)."),
                    "delete": boolean_prop("Also delete what the destination has and the source does not (default false)."),
                    "compare_content": boolean_prop("Compare the contents of files of the same size instead of their dates; slower, it reads them over the network (default false)."),
                    "exclude": json!({ "type": "array", "items": { "type": "string" }, "description": "Patterns to leave alone on both sides: a name at any depth (.git, *.pyc) or a path from the root (build/*)." }),
                    "timeout_ms": integer_prop("How long to wait for it to end (default 60000, at most 110000)."),
                    "max_bytes": integer_prop("Maximum bytes of the list of changes to return (default 65536).")
                }),
                &["session_id", "direction", "local_path", "remote_path"],
            ),
        },
        ToolDef {
            name: "save_session_profile",
            group: "Saved profiles and folders",
            description: "Create a saved session profile, or change one by passing its id: fields left out keep their value and an empty string clears one. Passwords are not accepted: the user types them in the app.",
            is_write: true,
            schema: object_schema(
                json!({
                    "id": string_prop("Profile to change. Leave out to create one."),
                    "name": string_prop("Name shown in the list; required for a new profile."),
                    "protocol": json!({ "type": "string", "enum": ["ssh", "local"], "description": "Only for a new profile (default ssh)." }),
                    "host": string_prop("SSH host."),
                    "port": integer_prop("SSH port (default 22)."),
                    "username": string_prop("SSH username."),
                    "key_path": string_prop("Path to a private key file."),
                    "jump_host": string_prop("ProxyJump host: another profile, or user@host:port."),
                    "folder": string_prop("Folder it is listed in."),
                    "startup_command": string_prop("Command sent when the session opens."),
                    "shell": string_prop("For local profiles: powershell, pwsh, cmd, bash, wsl or wsl:<distro>."),
                    "cwd": string_prop("Folder a local session starts in."),
                    "favorite": boolean_prop("Pin it at the top of the list."),
                    "color": integer_prop("Label colour: 0 none, 1 red, 2 orange, 3 yellow, 4 green, 5 blue, 6 purple.")
                }),
                &[],
            ),
        },
        ToolDef {
            name: "delete_session_profile",
            group: "Saved profiles and folders",
            description: "Delete a saved session profile and its stored password. Returns the deleted profile.",
            is_write: true,
            schema: object_schema(
                json!({
                    "id": string_prop("Profile id.")
                }),
                &["id"],
            ),
        },
        ToolDef {
            name: "list_session_folders",
            group: "Saved profiles and folders",
            description: "List the folders of saved sessions and how many sessions each has.",
            is_write: false,
            schema: object_schema(json!({}), &[]),
        },
        ToolDef {
            name: "manage_session_folder",
            group: "Saved profiles and folders",
            description: "Create, rename or delete a folder of saved sessions. Deleting one keeps its sessions, outside any folder. To move a session, change its folder with save_session_profile.",
            is_write: true,
            schema: object_schema(
                json!({
                    "action": json!({ "type": "string", "enum": ["create", "rename", "delete"], "description": "What to do." }),
                    "name": string_prop("Folder name."),
                    "new_name": string_prop("New name, to rename.")
                }),
                &["action", "name"],
            ),
        },
        ToolDef {
            name: "list_snippets",
            group: "Snippets",
            description: "List the saved command snippets.",
            is_write: false,
            schema: object_schema(json!({}), &[]),
        },
        ToolDef {
            name: "save_snippet",
            group: "Snippets",
            description: "Create a command snippet, or change one by passing its id: fields left out keep their value. {{name}} and {{name:default}} in the command are asked for when the user runs it.",
            is_write: true,
            schema: object_schema(
                json!({
                    "id": string_prop("Snippet to change. Leave out to create one."),
                    "name": string_prop("Name; required for a new snippet."),
                    "command": string_prop("Command text; required for a new snippet."),
                    "category": string_prop("Category it is listed in."),
                    "description": string_prop("What it does."),
                    "send_enter": boolean_prop("Run it at once instead of only typing it (default true).")
                }),
                &[],
            ),
        },
        ToolDef {
            name: "delete_snippet",
            group: "Snippets",
            description: "Delete a snippet. Returns the deleted snippet.",
            is_write: true,
            schema: object_schema(
                json!({
                    "id": string_prop("Snippet id.")
                }),
                &["id"],
            ),
        },
        ToolDef {
            name: "reload_config",
            group: "App",
            description: "Read settings.toml, sessions.toml and snippets.toml from disk again and apply them without restarting. Nothing changes if a file is not valid. The settings of this agent server (port, token, allowed tools) are not reloaded.",
            is_write: true,
            schema: object_schema(json!({}), &[]),
        },
    ]
    })
}

/// The catalog agents see: without the tools the user turned off.
fn tools_list_json(manager: &SessionManager) -> Vec<Value> {
    let settings = manager.settings();
    tool_definitions()
        .iter()
        .filter(|tool| !settings.agent_disabled_tools.iter().any(|t| t == tool.name))
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": tool.schema,
                "annotations": {
                    "readOnlyHint": !tool.is_write,
                    "destructiveHint": tool.is_write
                }
            })
        })
        .collect()
}

/// A tool as the settings window lists it.
pub struct ToolInfo {
    pub name: &'static str,
    pub description: &'static str,
    pub is_write: bool,
}

/// Every tool, turned off or not, in the groups the settings window shows.
pub fn tool_catalog() -> &'static [(&'static str, Vec<ToolInfo>)] {
    static CATALOG: OnceLock<Vec<(&'static str, Vec<ToolInfo>)>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut groups: Vec<(&'static str, Vec<ToolInfo>)> = Vec::new();
        for t in tool_definitions() {
            let info = ToolInfo { name: t.name, description: t.description, is_write: t.is_write };
            match groups.iter_mut().find(|(g, _)| *g == t.group) {
                Some((_, tools)) => tools.push(info),
                None => groups.push((t.group, vec![info])),
            }
        }
        groups
    })
}

fn find_tool(name: &str) -> Option<&'static ToolDef> {
    tool_definitions().iter().find(|tool| tool.name == name)
}

// ---------------------------------------------------------------------------
// MCP tool execution
// ---------------------------------------------------------------------------

struct ToolOutcome {
    text: String,
    session_id: Option<String>,
    summary: String,
}

fn tool_result_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

async fn handle_tools_call(manager: &SessionManager, params: &Value) -> Result<Value, RpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::new(-32602, "Missing required argument 'name'"))?;
    let Some(tool) = find_tool(name) else {
        return Ok(tool_result_error(&format!("Unknown tool: {name}")));
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let session_id_for_event = args
        .get("session_id")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let request = Some(logged_request(&args));
    if let Err(err) = check_tool(manager, tool) {
        let detail = AgentCallDetail { request, response: Some(err.clone()), ..Default::default() };
        manager.record_agent_call("mcp", tool.name, session_id_for_event, err.clone(), false, detail);
        return Ok(tool_result_error(&err));
    }

    let started = std::time::Instant::now();
    let result = run_tool(manager, tool.name, &args).await;
    let duration_ms = Some(started.elapsed().as_millis() as u64);
    match result {
        Ok(outcome) => {
            let session_id = outcome.session_id.or(session_id_for_event);
            // Commands show themselves; files moved by the agent are told next to them.
            if tool.group == GROUP_FILES
                && tool.is_write
                && tool.name != "sync_directory"
                && let Some(session) = session_id.as_deref().and_then(|id| manager.get_session(id))
            {
                manager.agent_view_for(&session).note(&outcome.summary);
            }
            let detail = AgentCallDetail { request, response: Some(outcome.text.clone()), duration_ms, failed: false };
            manager.record_agent_call("mcp", tool.name, session_id, outcome.summary, true, detail);
            Ok(json!({
                "content": [{ "type": "text", "text": outcome.text }],
                "isError": false
            }))
        }
        Err(err) => {
            let detail = AgentCallDetail { request, response: Some(err.clone()), duration_ms, failed: true };
            manager.record_agent_call(
                "mcp",
                tool.name,
                session_id_for_event,
                format!("failed: {}", truncate_chars(&err, 160)),
                true,
                detail,
            );
            Ok(tool_result_error(&err))
        }
    }
}

/// A tool call's arguments for the activity log: pretty JSON with passwords and keys masked.
fn logged_request(args: &Value) -> String {
    fn mask(v: &mut Value) {
        match v {
            Value::Object(map) => {
                for (k, val) in map.iter_mut() {
                    let k = k.to_ascii_lowercase();
                    if ["password", "passphrase", "secret", "token", "private_key"].iter().any(|s| k.contains(s)) && !val.is_null() {
                        *val = Value::String("••••••".into());
                    } else {
                        mask(val);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(mask),
            _ => {}
        }
    }
    let mut args = args.clone();
    mask(&mut args);
    serde_json::to_string_pretty(&args).unwrap_or_default()
}

fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(ToString::to_string)
}

fn arg_u64(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(Value::as_u64)
}

fn arg_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

fn req_str(args: &Value, key: &str) -> Result<String, String> {
    arg_str(args, key).ok_or_else(|| format!("Missing or invalid string argument '{key}'"))
}

fn req_u16(args: &Value, key: &str) -> Result<u16, String> {
    let value = arg_u64(args, key)
        .ok_or_else(|| format!("Missing or invalid integer argument '{key}'"))?;
    u16::try_from(value).map_err(|_| format!("Argument '{key}' is out of range"))
}

fn req_str_array(args: &Value, key: &str) -> Result<Vec<String>, String> {
    let array = args
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("Missing or invalid array argument '{key}'"))?;
    array
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(ToString::to_string)
                .ok_or_else(|| format!("Argument '{key}' must contain only strings"))
        })
        .collect()
}

fn get_session_and_id(
    manager: &SessionManager,
    args: &Value,
) -> Result<(String, Arc<SessionHandle>), String> {
    let session_id = req_str(args, "session_id")?;
    let session = manager
        .get_session(&session_id)
        .filter(|s| s.open_to_agents())
        .ok_or_else(|| format!("Session '{session_id}' not found"))?;
    Ok((session_id, session))
}

fn json_text<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|err| format!("Serialization failed: {err}"))
}

fn truncate_chars(text: &str, max: usize) -> Cow<'_, str> {
    if text.chars().count() <= max {
        return Cow::Borrowed(text);
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    Cow::Owned(out)
}

fn summarize_command(command: &str) -> String {
    let single_line = command.replace(['\r', '\n'], " ");
    truncate_chars(single_line.trim(), 80).into_owned()
}

fn screen_payload(snapshot: &ScreenSnapshot) -> Value {
    // Trim trailing empty lines without cloning the whole line buffer.
    let end = snapshot
        .lines
        .iter()
        .rposition(|line| !line.is_empty())
        .map(|idx| idx + 1)
        .unwrap_or(0);
    let mut payload = json!({
        "title": &snapshot.title,
        "cols": snapshot.cols,
        "rows": snapshot.rows,
        "cursor": &snapshot.cursor,
        "alt_screen": snapshot.alt_screen,
        "display_offset": snapshot.display_offset,
        "lines": &snapshot.lines[..end]
    });
    if let Some(tail) = &snapshot.scrollback_tail {
        payload["scrollback_tail"] = json!(tail);
    }
    payload
}

fn screen_text(snapshot: &ScreenSnapshot) -> String {
    let end = snapshot
        .lines
        .iter()
        .rposition(|line| !line.is_empty())
        .map(|idx| idx + 1)
        .unwrap_or(0);
    snapshot.lines[..end].join("\n")
}

async fn run_tool(
    manager: &SessionManager,
    name: &str,
    args: &Value,
) -> Result<ToolOutcome, String> {
    match name {
        "list_sessions" => {
            let sessions = agent_sessions(manager);
            let count = sessions.len();
            Ok(ToolOutcome {
                text: json_text(&sessions)?,
                session_id: None,
                summary: format!("listed {count} live sessions"),
            })
        }
        "list_saved_sessions" => {
            let saved = manager.saved_sessions();
            let count = saved.len();
            Ok(ToolOutcome {
                text: json_text(&saved)?,
                session_id: None,
                summary: format!("listed {count} saved sessions"),
            })
        }
        "open_local_session" => {
            let req = OpenLocalRequest {
                shell: arg_str(args, "shell"),
                command: arg_str(args, "command"),
                args: req_str_array(args, "args").unwrap_or_default(),
                cwd: arg_str(args, "cwd"),
                cols: arg_u64(args, "cols").and_then(|v| u16::try_from(v).ok()),
                rows: arg_u64(args, "rows").and_then(|v| u16::try_from(v).ok()),
                title: arg_str(args, "title"),
                elevated: false,
            };
            let session = manager
                .open_local(req)
                .await
                .map_err(|err| format!("Failed to open local session: {err}"))?;
            session.set_agent_only(true);
            let summary = session.summary();
            let session_id = summary.id.clone();
            let title = summary.title.clone();
            Ok(ToolOutcome {
                text: json_text(&summary)?,
                session_id: Some(session_id.clone()),
                summary: format!("opened local session {session_id} ({title})"),
            })
        }
        "open_ssh_session" => {
            let port = arg_u64(args, "port").and_then(|v| u16::try_from(v).ok());
            ops::check_saved_target(manager, args["saved_id"].as_str(), args["host"].as_str(), port, args["username"].as_str())?;
            let req = OpenSshRequest {
                saved_id: arg_str(args, "saved_id"),
                host: arg_str(args, "host"),
                port,
                username: arg_str(args, "username"),
                password: arg_str(args, "password"),
                key_path: arg_str(args, "key_path"),
                passphrase: None,
                auth_method: None,
                cols: arg_u64(args, "cols").and_then(|v| u16::try_from(v).ok()),
                rows: arg_u64(args, "rows").and_then(|v| u16::try_from(v).ok()),
                title: arg_str(args, "title"),
                strict_host_key: None,
                jump_host: arg_str(args, "jump_host"),
                jump_resolved: None,
                agent_forwarding: false,
                x11_forwarding: false,
            };
            let session = manager
                .open_ssh(req)
                .await
                .map_err(|err| format!("Failed to open SSH session: {err}"))?;
            session.set_agent_only(true);
            let summary = session.summary();
            let session_id = summary.id.clone();
            let title = summary.title.clone();
            Ok(ToolOutcome {
                text: json_text(&summary)?,
                session_id: Some(session_id.clone()),
                summary: format!("opened SSH session {session_id} ({title})"),
            })
        }
        "close_session" => {
            let session_id = req_str(args, "session_id")?;
            if manager.get_session(&session_id).is_some_and(|s| s.elevated()) {
                return Err(format!("Session '{session_id}' not found"));
            }
            let closed = manager
                .close_session(&session_id)
                .await
                .map_err(|err| format!("Failed to close session: {err}"))?;
            if !closed {
                return Err(format!("Session '{session_id}' not found"));
            }
            Ok(ToolOutcome {
                text: json_text(&json!({ "closed": true, "session_id": session_id }))?,
                session_id: Some(session_id.clone()),
                summary: format!("closed session {session_id}"),
            })
        }
        "read_screen" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let tail = clamp_tail_scrollback(arg_u64(args, "tail_scrollback").unwrap_or(0));
            let snapshot = session.read_screen(tail);
            Ok(ToolOutcome {
                text: json_text(&screen_payload(&snapshot))?,
                session_id: Some(session_id.clone()),
                summary: format!("read screen of {session_id}"),
            })
        }
        "read_output_since" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let since_seq = arg_u64(args, "since_seq").unwrap_or(0);
            let max_bytes = arg_u64(args, "max_bytes")
                .map(clamp_max_bytes_u64)
                .unwrap_or(DEFAULT_MAX_BYTES);
            let strip_ansi = arg_bool(args, "strip_ansi").unwrap_or(true);
            let slice = session.read_output_since(since_seq, max_bytes, strip_ansi);
            Ok(ToolOutcome {
                text: json_text(&slice)?,
                session_id: Some(session_id.clone()),
                summary: format!(
                    "read output of {session_id} from seq {since_seq} ({} bytes)",
                    slice.raw_len
                ),
            })
        }
        "send_input" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let text = req_str(args, "text")?;
            session
                .send_input(&text)
                .await
                .map_err(|err| format!("Failed to send input: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&json!({ "ok": true, "session_id": session_id }))?,
                session_id: Some(session_id.clone()),
                summary: format!("sent {} bytes to {session_id}", text.len()),
            })
        }
        "send_keys" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let keys = req_str_array(args, "keys")?;
            session
                .send_keys(&keys)
                .await
                .map_err(|err| format!("Failed to send keys: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&json!({ "ok": true, "session_id": session_id }))?,
                session_id: Some(session_id.clone()),
                summary: format!("sent {} key(s) to {session_id}", keys.len()),
            })
        }
        "run_command" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let command = req_str(args, "command")?;
            let timeout_ms = clamp_timeout_ms(arg_u64(args, "timeout_ms").unwrap_or(DEFAULT_COMMAND_TIMEOUT_MS));
            let max_bytes = arg_u64(args, "max_bytes")
                .map(clamp_max_bytes_u64)
                .unwrap_or(DEFAULT_MAX_BYTES);
            let result = session
                .run_command(&command, timeout_ms, max_bytes)
                .await
                .map_err(|err| format!("Command execution failed: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&result)?,
                session_id: Some(session_id.clone()),
                summary: format!(
                    "run_command on {session_id}: {}",
                    summarize_command(&command)
                ),
            })
        }
        "wait_for_output" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let pattern = arg_str(args, "pattern");
            let is_regex = arg_bool(args, "is_regex").unwrap_or(false);
            let idle_ms = arg_u64(args, "idle_ms");
            let timeout_ms = clamp_timeout_ms(arg_u64(args, "timeout_ms").unwrap_or(DEFAULT_WAIT_TIMEOUT_MS));
            let since_seq = arg_u64(args, "since_seq");
            let result = session
                .wait_for_output(
                    pattern.as_deref(),
                    is_regex,
                    idle_ms,
                    timeout_ms,
                    since_seq,
                )
                .await
                .map_err(|err| format!("Wait failed: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&result)?,
                session_id: Some(session_id.clone()),
                summary: format!("waited on output of {session_id}"),
            })
        }
        "resize_session" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let cols = req_u16(args, "cols")?;
            let rows = req_u16(args, "rows")?;
            session
                .resize(cols, rows)
                .await
                .map_err(|err| format!("Failed to resize session: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&json!({
                    "ok": true,
                    "session_id": session_id,
                    "cols": cols,
                    "rows": rows
                }))?,
                session_id: Some(session_id.clone()),
                summary: format!("resized {session_id} to {cols}x{rows}"),
            })
        }
        "sftp_list" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let path = req_str(args, "path")?;
            let sftp = session
                .agent_sftp()
                .ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            let entries = sftp
                .list_dir(&path)
                .await
                .map_err(|err| format!("SFTP list failed: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&entries)?,
                session_id: Some(session_id.clone()),
                summary: format!("sftp listed {path} on {session_id}"),
            })
        }
        "sftp_read" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let path = req_str(args, "path")?;
            let max_bytes = arg_u64(args, "max_bytes")
                .map(clamp_max_bytes_u64)
                .unwrap_or(DEFAULT_MAX_BYTES);
            let sftp = session
                .agent_sftp()
                .ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            let bytes = sftp
                .read_file(&path, max_bytes)
                .await
                .map_err(|err| format!("SFTP read failed: {err}"))?;
            let len = bytes.len();
            Ok(ToolOutcome {
                text: String::from_utf8_lossy(&bytes).into_owned(),
                session_id: Some(session_id.clone()),
                summary: format!("sftp read {path} ({len} bytes) on {session_id}"),
            })
        }
        "sftp_write" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let path = req_str(args, "path")?;
            let content = req_str(args, "content")?;
            let sftp = session
                .agent_sftp()
                .ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            sftp.write_file(&path, content.as_bytes())
                .await
                .map_err(|err| format!("SFTP write failed: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&json!({
                    "ok": true,
                    "bytes_written": content.len(),
                    "path": path
                }))?,
                session_id: Some(session_id.clone()),
                summary: format!(
                    "sftp wrote {} bytes to {path} on {session_id}",
                    content.len()
                ),
            })
        }
        "sftp_upload" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let local_path = req_str(args, "local_path")?;
            let remote_path = req_str(args, "remote_path")?;
            let sftp = session
                .agent_sftp()
                .ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            let bytes = sftp
                .upload_file(Path::new(&local_path), &remote_path)
                .await
                .map_err(|err| format!("SFTP upload failed: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&json!({
                    "ok": true,
                    "bytes": bytes,
                    "remote_path": remote_path
                }))?,
                session_id: Some(session_id.clone()),
                summary: format!("sftp uploaded {local_path} to {remote_path} on {session_id}"),
            })
        }
        "sftp_download" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let remote_path = req_str(args, "remote_path")?;
            let local_path = req_str(args, "local_path")?;
            let sftp = session
                .agent_sftp()
                .ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            let bytes = sftp
                .download_file(&remote_path, Path::new(&local_path))
                .await
                .map_err(|err| format!("SFTP download failed: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&json!({
                    "ok": true,
                    "bytes": bytes,
                    "local_path": local_path
                }))?,
                session_id: Some(session_id.clone()),
                summary: format!(
                    "sftp downloaded {remote_path} to {local_path} on {session_id}"
                ),
            })
        }
        "sftp_mkdir" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let path = req_str(args, "path")?;
            let sftp = session
                .agent_sftp()
                .ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            sftp.mkdir(&path)
                .await
                .map_err(|err| format!("SFTP mkdir failed: {err}"))?;
            Ok(ToolOutcome {
                text: json_text(&json!({ "ok": true, "path": path }))?,
                session_id: Some(session_id.clone()),
                summary: format!("sftp created directory {path} on {session_id}"),
            })
        }
        "sftp_delete" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let path = req_str(args, "path")?;
            let is_dir = arg_bool(args, "is_dir").unwrap_or(false);
            let sftp = session
                .agent_sftp()
                .ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            if is_dir {
                sftp.remove_dir(&path)
                    .await
                    .map_err(|err| format!("SFTP remove directory failed: {err}"))?;
            } else {
                sftp.remove_file(&path)
                    .await
                    .map_err(|err| format!("SFTP delete file failed: {err}"))?;
            }
            Ok(ToolOutcome {
                text: json_text(&json!({
                    "ok": true,
                    "path": path,
                    "is_dir": is_dir
                }))?,
                session_id: Some(session_id.clone()),
                summary: format!("sftp deleted {path} on {session_id}"),
            })
        }
        other => ops::run(manager, other, args).await,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::pin::Pin;
    use std::sync::Mutex;
    use std::sync::Weak;

    use ams_core::{
        AppSettings, SftpClient, SftpEntry, SessionSpawner, SessionStore, SessionTransport,
    };
    use futures::future::Future;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    /// The README states how many MCP tools there are; adding or removing one must update it.
    #[test]
    fn readme_tool_count_matches_catalog() {
        let readme = include_str!("../../../README.md");
        let count = tool_definitions().len();
        assert!(
            readme.contains(&format!("**{count} tools**")),
            "README.md must say **{count} tools** (the MCP catalog in tool_definitions() has {count}). \
             Update the count and the tool list under \"AI agents (MCP)\"."
        );
    }

    // -- Mock transport / spawner / SFTP ------------------------------------

    struct MockSftp {
        files: Mutex<HashMap<String, Vec<u8>>>,
        dirs: Mutex<Vec<String>>,
        entries: Mutex<Vec<SftpEntry>>,
    }

    impl MockSftp {
        fn new() -> Self {
            let mut files = HashMap::new();
            files.insert("/remote/hello.txt".to_string(), b"hello sftp".to_vec());
            Self {
                files: Mutex::new(files),
                dirs: Mutex::new(vec!["/remote".to_string()]),
                entries: Mutex::new(vec![SftpEntry {
                    name: "hello.txt".to_string(),
                    path: "/remote/hello.txt".to_string(),
                    is_dir: false,
                    is_symlink: false,
                    size: 10,
                    modified_unix: None,
                    permissions: None,
                    owner: None,
                }]),
            }
        }
    }

    impl SftpClient for MockSftp {
        fn canonicalize<'life0, 'life1, 'async_trait>(
            &'life0 self,
            path: &'life1 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<String>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let path = path.to_string();
            Box::pin(async move { Ok(path) })
        }

        fn list_dir<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _path: &'life1 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<Vec<SftpEntry>>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move { Ok(self.entries.lock().unwrap().clone()) })
        }

        fn read_file<'life0, 'life1, 'async_trait>(
            &'life0 self,
            path: &'life1 str,
            max_bytes: usize,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<Vec<u8>>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let path = path.to_string();
            Box::pin(async move {
                let files = self.files.lock().unwrap();
                let data = files
                    .get(&path)
                    .ok_or_else(|| anyhow::anyhow!("No such file: {path}"))?;
                Ok(data.iter().copied().take(max_bytes).collect())
            })
        }

        fn write_file<'life0, 'life1, 'life2, 'async_trait>(
            &'life0 self,
            path: &'life1 str,
            data: &'life2 [u8],
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            'life2: 'async_trait,
            Self: 'async_trait,
        {
            let path = path.to_string();
            let data = data.to_vec();
            Box::pin(async move {
                self.files.lock().unwrap().insert(path, data);
                Ok(())
            })
        }

        fn upload_file<'life0, 'life1, 'life2, 'async_trait>(
            &'life0 self,
            local_path: &'life1 Path,
            remote_path: &'life2 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<u64>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            'life2: 'async_trait,
            Self: 'async_trait,
        {
            let local_path = local_path.to_path_buf();
            let remote_path = remote_path.to_string();
            Box::pin(async move {
                let data = std::fs::read(&local_path)
                    .map_err(|err| anyhow::anyhow!("read local file failed: {err}"))?;
                let len = data.len() as u64;
                self.files.lock().unwrap().insert(remote_path, data);
                Ok(len)
            })
        }

        fn download_file<'life0, 'life1, 'life2, 'async_trait>(
            &'life0 self,
            remote_path: &'life1 str,
            local_path: &'life2 Path,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<u64>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            'life2: 'async_trait,
            Self: 'async_trait,
        {
            let remote_path = remote_path.to_string();
            let local_path = local_path.to_path_buf();
            Box::pin(async move {
                let data = self
                    .files
                    .lock()
                    .unwrap()
                    .get(&remote_path)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("No such file: {remote_path}"))?;
                std::fs::write(&local_path, &data)
                    .map_err(|err| anyhow::anyhow!("write local file failed: {err}"))?;
                Ok(data.len() as u64)
            })
        }

        fn mkdir<'life0, 'life1, 'async_trait>(
            &'life0 self,
            path: &'life1 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let path = path.to_string();
            Box::pin(async move {
                self.dirs.lock().unwrap().push(path);
                Ok(())
            })
        }

        fn remove_file<'life0, 'life1, 'async_trait>(
            &'life0 self,
            path: &'life1 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let path = path.to_string();
            Box::pin(async move {
                self.files.lock().unwrap().remove(&path);
                Ok(())
            })
        }

        fn remove_dir<'life0, 'life1, 'async_trait>(
            &'life0 self,
            path: &'life1 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let path = path.to_string();
            Box::pin(async move {
                self.dirs.lock().unwrap().retain(|dir| dir != &path);
                Ok(())
            })
        }

        fn rename<'life0, 'life1, 'life2, 'async_trait>(
            &'life0 self,
            old_path: &'life1 str,
            new_path: &'life2 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            'life2: 'async_trait,
            Self: 'async_trait,
        {
            let old_path = old_path.to_string();
            let new_path = new_path.to_string();
            Box::pin(async move {
                let mut files = self.files.lock().unwrap();
                if let Some(data) = files.remove(&old_path) {
                    files.insert(new_path, data);
                }
                Ok(())
            })
        }

        fn stat<'life0, 'life1, 'async_trait>(
            &'life0 self,
            path: &'life1 str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<SftpEntry>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let path = path.to_string();
            Box::pin(async move {
                Ok(SftpEntry {
                    name: path.rsplit('/').next().unwrap_or(&path).to_string(),
                    path,
                    is_dir: false,
                    is_symlink: false,
                    size: self.files.lock().unwrap().values().next().map(|v| v.len() as u64).unwrap_or(0),
                    modified_unix: None,
                    permissions: None,
                    owner: None,
                })
            })
        }
    }

    struct MockTransport {
        session: Weak<SessionHandle>,
        sftp: Arc<MockSftp>,
    }

    fn extract_ps_token(text: &str) -> Option<String> {
        let needle = "__AMS_S_' + '";
        let start = text.find(needle)? + needle.len();
        let token: String = text[start..].chars().take(12).collect();
        if token.len() == 12 { Some(token) } else { None }
    }

    fn extract_wrapped_command(text: &str) -> String {
        let Some(start) = text.find("try { ") else {
            return String::new();
        };
        let rest = &text[start + "try { ".len()..];
        rest.split("; if ($null").next().unwrap_or(rest).trim().to_string()
    }

    fn simulate_command_output(command: &str) -> String {
        if let Some(rest) = command.trim().strip_prefix("echo ") {
            rest.trim_matches('"').trim_matches('\'').to_string()
        } else {
            format!("ran: {}", command.trim())
        }
    }

    impl SessionTransport for MockTransport {
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let data = data.to_vec();
            Box::pin(async move {
                let text = String::from_utf8_lossy(&data);
                if let Some(session) = self.session.upgrade() {
                    if let Some(token) = extract_ps_token(&text) {
                        let command = extract_wrapped_command(&text);
                        let output = simulate_command_output(&command);
                        let feed = format!(
                            "__AMS_S_{token}__\r\n{output}\r\n__AMS_E_{token}__:0\r\n"
                        );
                        session.feed_output(feed.as_bytes());
                    } else if !data.is_empty() {
                        // Echo raw input to the terminal like a live shell would.
                        session.feed_output(&data);
                    }
                }
                Ok(())
            })
        }

        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _cols: u16,
            _rows: u16,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }

        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }

        fn sftp(&self) -> Option<Arc<dyn SftpClient>> {
            Some(self.sftp.clone())
        }

        /// `forever` prints a line and runs until it is stopped; the rest answer at once.
        fn run_exec<'life0, 'async_trait>(
            &'life0 self,
            req: ams_core::ExecRequest,
            job: Arc<ams_core::Job>,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<i32>>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                if req.command == "forever" {
                    job.push_line("tick");
                    job.stopped().await;
                    return Ok(None);
                }
                job.push_line(&simulate_command_output(&req.command));
                Ok(Some(4))
            })
        }
    }

    struct MockSpawner;

    impl SessionSpawner for MockSpawner {
        fn spawn_local<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _req: &'life1 OpenLocalRequest,
            session: Arc<SessionHandle>,
        ) -> Pin<
            Box<
                dyn Future<Output = anyhow::Result<Arc<dyn SessionTransport>>>
                    + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                session.feed_output(b"mock shell ready\r\n");
                Ok(Arc::new(MockTransport {
                    session: Arc::downgrade(&session),
                    sftp: Arc::new(MockSftp::new()),
                }) as Arc<dyn SessionTransport>)
            })
        }

        fn spawn_ssh<'life0, 'life1, 'async_trait>(
            &'life0 self,
            req: &'life1 OpenSshRequest,
            session: Arc<SessionHandle>,
        ) -> Pin<
            Box<
                dyn Future<Output = anyhow::Result<Arc<dyn SessionTransport>>>
                    + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let banner = format!(
                "ssh connected to {}@{}\r\n",
                req.username.as_deref().unwrap_or("root"),
                req.host.as_deref().unwrap_or("unknown")
            );
            Box::pin(async move {
                session.feed_output(banner.as_bytes());
                Ok(Arc::new(MockTransport {
                    session: Arc::downgrade(&session),
                    sftp: Arc::new(MockSftp::new()),
                }) as Arc<dyn SessionTransport>)
            })
        }
    }

    // -- Helpers -----------------------------------------------------------

    /// The tests save settings, sessions and snippets: never the user's.
    fn use_test_config() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let dir = std::env::temp_dir().join(format!("ams-agent-tests-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            // SAFETY: every test comes through here before it reads this variable.
            unsafe { std::env::set_var("AMS_CONFIG_DIR", dir) };
        });
    }

    fn make_manager() -> Arc<SessionManager> {
        use_test_config();
        let manager = SessionManager::new(SessionStore::default(), AppSettings::default());
        manager.set_spawner(Arc::new(MockSpawner));
        manager
    }

    fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn decode_chunked(mut data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let Some(crlf) = find_subslice(data, b"\r\n") else {
                break;
            };
            let size_line = String::from_utf8_lossy(&data[..crlf]);
            let size_hex = size_line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(size_hex, 16).unwrap_or(0);
            data = &data[crlf + 2..];
            if size == 0 {
                break;
            }
            let take = size.min(data.len());
            out.extend_from_slice(&data[..take]);
            data = &data[take..];
            if data.starts_with(b"\r\n") {
                data = &data[2..];
            }
        }
        out
    }

    async fn http_request(
        addr: SocketAddr,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let body_bytes = body.unwrap_or("");
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n"
        );
        let mut has_content_type = false;
        let mut has_content_length = false;
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            if name.eq_ignore_ascii_case("content-length") {
                has_content_length = true;
            }
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        if body.is_some() {
            if !has_content_type {
                request.push_str("Content-Type: application/json\r\n");
            }
            if !has_content_length {
                request.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
            }
        }
        request.push_str("\r\n");
        request.push_str(body_bytes);
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();

        let header_end = find_subslice(&response, b"\r\n\r\n").expect("valid HTTP response");
        let header_text = String::from_utf8_lossy(&response[..header_end]).into_owned();
        let status = header_text
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .expect("status code");
        let raw_body = &response[header_end + 4..];
        let lower_headers = header_text.to_ascii_lowercase();
        let decoded = if lower_headers.contains("transfer-encoding: chunked") {
            decode_chunked(raw_body)
        } else if let Some(line) = header_text
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("content-length:"))
        {
            let len = line
                .split_once(':')
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(raw_body.len());
            raw_body[..len.min(raw_body.len())].to_vec()
        } else {
            raw_body.to_vec()
        };
        (status, String::from_utf8_lossy(&decoded).into_owned())
    }

    async fn get(addr: SocketAddr, path: &str) -> (u16, String) {
        http_request(addr, "GET", path, &[], None).await
    }

    async fn post_json(addr: SocketAddr, path: &str, body: Value) -> (u16, String) {
        let text = body.to_string();
        http_request(addr, "POST", path, &[], Some(&text)).await
    }

    async fn post_rpc(addr: SocketAddr, body: Value) -> (u16, Value) {
        let (status, text) = post_json(addr, "/mcp", body).await;
        let parsed = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|_| panic!("invalid JSON: {text}"))
        };
        (status, parsed)
    }

    async fn call_tool(addr: SocketAddr, id: u64, name: &str, args: Value) -> Value {
        let (status, rpc) = post_rpc(
            addr,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        )
        .await;
        assert_eq!(status, 200);
        rpc
    }

    fn tool_result_text(rpc: &Value) -> String {
        rpc["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("missing tool text in {rpc}"))
            .to_string()
    }

    fn tool_is_error(rpc: &Value) -> bool {
        rpc["result"]["isError"].as_bool().unwrap_or(false)
    }

    struct SettingsBackup {
        path: Option<std::path::PathBuf>,
        contents: Option<Vec<u8>>,
    }

    impl SettingsBackup {
        fn capture() -> Self {
            use_test_config();
            let path = ams_core::storage::settings_file_path();
            let contents = path.as_ref().and_then(|p| std::fs::read(p).ok());
            Self { path, contents }
        }
    }

    impl Drop for SettingsBackup {
        fn drop(&mut self) {
            if let Some(path) = &self.path {
                match &self.contents {
                    Some(bytes) => {
                        let _ = std::fs::write(path, bytes);
                    }
                    None => {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
        }
    }

    // -- Tests -------------------------------------------------------------

    #[tokio::test]
    async fn health_and_mcp_initialize_and_tools_list() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;
        assert_eq!(addr.ip().to_string(), "127.0.0.1");
        assert_eq!(handle.port, addr.port());
        assert_ne!(handle.port, 0);

        // Health endpoint
        let (status, body) = get(addr, "/health").await;
        assert_eq!(status, 200);
        let health: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(health["ok"], true);
        assert_eq!(health["version"], SERVER_VERSION);
        assert_eq!(health["port"], handle.port);
        assert_eq!(health["sessions_count"], 0);
        assert_eq!(health["permission_mode"], "full_access");

        // GET /mcp capability document
        let (status, body) = get(addr, "/mcp").await;
        assert_eq!(status, 200);
        let caps: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(caps["name"], "ams-term");
        assert_eq!(caps["version"], SERVER_VERSION);
        assert_eq!(caps["protocolVersion"], MCP_PROTOCOL_VERSION);
        assert!(caps["capabilities"]["tools"].is_object());
        assert!(caps["capabilities"]["resources"].is_object());

        // initialize
        let (status, rpc) = post_rpc(
            addr,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "test-client", "version": "1.0" }
                }
            }),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(rpc["jsonrpc"], "2.0");
        assert_eq!(rpc["id"], 1);
        assert_eq!(rpc["result"]["protocolVersion"], "2024-11-05");
        assert!(rpc["result"]["capabilities"]["tools"].is_object());
        assert!(rpc["result"]["capabilities"]["resources"].is_object());
        assert_eq!(rpc["result"]["serverInfo"]["name"], "ams-term");
        assert_eq!(rpc["result"]["serverInfo"]["version"], SERVER_VERSION);

        // notifications/initialized -> 202 with no body
        let (status, rpc) = post_rpc(
            addr,
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
        )
        .await;
        assert_eq!(status, 202);
        assert!(rpc.is_null());

        // ping
        let (status, rpc) = post_rpc(
            addr,
            json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(rpc["result"], json!({}));

        // tools/list
        let (status, rpc) = post_rpc(
            addr,
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        )
        .await;
        assert_eq!(status, 200);
        let tools = rpc["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), tool_definitions().len());
        let names: Vec<&str> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        for expected in [
            "list_sessions",
            "list_saved_sessions",
            "open_local_session",
            "open_ssh_session",
            "close_session",
            "read_screen",
            "read_output_since",
            "send_input",
            "send_keys",
            "run_command",
            "wait_for_output",
            "resize_session",
            "sftp_list",
            "sftp_read",
            "sftp_write",
            "sftp_upload",
            "sftp_download",
            "sftp_mkdir",
            "sftp_delete",
        ] {
            assert!(names.contains(&expected), "missing tool {expected}");
        }
        let open_local = tools
            .iter()
            .find(|tool| tool["name"] == "open_local_session")
            .unwrap();
        for prop in ["shell", "cwd", "cols", "rows", "title"] {
            assert!(open_local["inputSchema"]["properties"][prop].is_object());
        }
        assert_eq!(open_local["annotations"]["readOnlyHint"], false);
        let run_command = tools
            .iter()
            .find(|tool| tool["name"] == "run_command")
            .unwrap();
        let required = run_command["inputSchema"]["required"].as_array().unwrap();
        assert!(required.contains(&json!("session_id")));
        assert!(required.contains(&json!("command")));
        let read_screen = tools
            .iter()
            .find(|tool| tool["name"] == "read_screen")
            .unwrap();
        assert_eq!(read_screen["annotations"]["readOnlyHint"], true);

        // Unknown method returns a JSON-RPC error.
        let (status, rpc) = post_rpc(
            addr,
            json!({ "jsonrpc": "2.0", "id": 4, "method": "does/not/exist" }),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(rpc["error"]["code"], -32601);

        handle.shutdown();
    }

    #[tokio::test]
    async fn mcp_open_local_run_command_read_screen_and_permission_modes() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;

        // tools/call open_local_session (FullAccess default)
        let rpc = call_tool(
            addr,
            1,
            "open_local_session",
            json!({ "shell": "powershell", "cols": 80, "rows": 24, "title": "Mock Session" }),
        )
        .await;
        assert!(!tool_is_error(&rpc), "open failed: {rpc}");
        let opened: Value = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        let session_id = opened["id"].as_str().unwrap().to_string();
        assert!(session_id.starts_with("loc-"));
        assert_eq!(opened["title"], "Mock Session");

        // list_sessions
        let rpc = call_tool(addr, 2, "list_sessions", json!({})).await;
        assert!(!tool_is_error(&rpc));
        let sessions: Value = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        let sessions = sessions.as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["id"], session_id.as_str());

        // run_command
        let rpc = call_tool(
            addr,
            3,
            "run_command",
            json!({ "session_id": session_id, "command": "echo hello from mock", "timeout_ms": 3000 }),
        )
        .await;
        assert!(!tool_is_error(&rpc), "run_command failed: {rpc}");
        let result: CommandResult = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        assert_eq!(result.command, "echo hello from mock");
        assert_eq!(result.output, "hello from mock");
        assert_eq!(result.exit_code, Some(0));
        assert!(!result.timed_out);

        // read_screen
        let rpc = call_tool(addr, 4, "read_screen", json!({ "session_id": session_id })).await;
        assert!(!tool_is_error(&rpc));
        let screen_text = tool_result_text(&rpc);
        assert!(screen_text.contains("hello from mock"), "screen: {screen_text}");
        assert!(screen_text.contains("mock shell ready"), "screen: {screen_text}");
        let screen: Value = serde_json::from_str(&screen_text).unwrap();
        assert_eq!(screen["cols"], 80);
        assert_eq!(screen["rows"], 24);

        // send_input (FullAccess succeeds and echoes)
        let rpc = call_tool(
            addr,
            5,
            "send_input",
            json!({ "session_id": session_id, "text": "ls -la\r" }),
        )
        .await;
        assert!(!tool_is_error(&rpc), "send_input failed: {rpc}");

        // send_keys
        let rpc = call_tool(
            addr,
            6,
            "send_keys",
            json!({ "session_id": session_id, "keys": ["Enter"] }),
        )
        .await;
        assert!(!tool_is_error(&rpc));

        // read_output_since
        let rpc = call_tool(
            addr,
            7,
            "read_output_since",
            json!({ "session_id": session_id, "since_seq": 0, "max_bytes": 65536, "strip_ansi": true }),
        )
        .await;
        assert!(!tool_is_error(&rpc));
        let output: OutputSlice = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        assert!(output.text.contains("hello from mock"));

        // resize_session
        let rpc = call_tool(
            addr,
            8,
            "resize_session",
            json!({ "session_id": session_id, "cols": 100, "rows": 30 }),
        )
        .await;
        assert!(!tool_is_error(&rpc));
        let summary = manager.list_sessions().into_iter().next().unwrap();
        assert_eq!(summary.cols, 100);
        assert_eq!(summary.rows, 30);
        assert!(summary.ai_active_recently);

        // wait_for_output (pattern already present since_seq 0)
        let rpc = call_tool(
            addr,
            9,
            "wait_for_output",
            json!({ "session_id": session_id, "pattern": "hello from mock", "since_seq": 0, "timeout_ms": 500 }),
        )
        .await;
        assert!(!tool_is_error(&rpc));
        let wait: WaitResult = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        assert!(wait.matched);

        // Events were recorded and light up the session badge.
        let events = manager.recent_agent_events();
        assert!(events.iter().any(|ev| ev.source == "mcp"
            && ev.tool == "run_command"
            && ev.session_id.as_deref() == Some(session_id.as_str())
            && ev.allowed));
        assert!(events.iter().any(|ev| ev.tool == "open_local_session" && ev.allowed));

        // resources/list + resources/read
        let (status, rpc) = post_rpc(
            addr,
            json!({ "jsonrpc": "2.0", "id": 10, "method": "resources/list" }),
        )
        .await;
        assert_eq!(status, 200);
        let resources = rpc["result"]["resources"].as_array().unwrap();
        assert!(resources
            .iter()
            .any(|r| r["uri"] == "ams-term://sessions"));
        assert!(resources
            .iter()
            .any(|r| r["uri"] == session_uri(&session_id)));
        let (status, rpc) = post_rpc(
            addr,
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "resources/read",
                "params": { "uri": session_uri(&session_id) }
            }),
        )
        .await;
        assert_eq!(status, 200);
        assert!(rpc["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("hello from mock"));

        // ReadOnly: reads allowed, writes blocked.
        manager.set_permission_mode(AgentPermissionMode::ReadOnly);
        let rpc = call_tool(addr, 20, "read_screen", json!({ "session_id": session_id })).await;
        assert!(!tool_is_error(&rpc), "read_screen should work in ReadOnly: {rpc}");

        let rpc = call_tool(
            addr,
            21,
            "run_command",
            json!({ "session_id": session_id, "command": "echo blocked" }),
        )
        .await;
        assert!(tool_is_error(&rpc));
        assert!(tool_result_text(&rpc).contains("Read Only"));

        let rpc = call_tool(
            addr,
            22,
            "send_input",
            json!({ "session_id": session_id, "text": "nope\r" }),
        )
        .await;
        assert!(tool_is_error(&rpc));
        assert!(tool_result_text(&rpc).contains("Read Only"));

        let events = manager.recent_agent_events();
        assert!(events.iter().any(|ev| ev.tool == "run_command"
            && ev.session_id.as_deref() == Some(session_id.as_str())
            && !ev.allowed));
        assert!(events.iter().any(|ev| ev.tool == "send_input" && !ev.allowed));

        // Paused: everything blocked, including reads.
        manager.set_permission_mode(AgentPermissionMode::Paused);
        for (id, tool, args) in [
            (30, "list_sessions", json!({})),
            (31, "read_screen", json!({ "session_id": session_id })),
            (32, "read_output_since", json!({ "session_id": session_id })),
            (
                33,
                "run_command",
                json!({ "session_id": session_id, "command": "echo paused" }),
            ),
        ] {
            let rpc = call_tool(addr, id, tool, args).await;
            assert!(tool_is_error(&rpc), "{tool} should be blocked while Paused");
            assert!(tool_result_text(&rpc).contains("Paused"));
        }
        let events = manager.recent_agent_events();
        assert!(events.iter().any(|ev| ev.tool == "list_sessions" && !ev.allowed));
        assert!(events.iter().any(|ev| ev.tool == "read_screen" && !ev.allowed));

        // Restore FullAccess and close the session via MCP.
        manager.set_permission_mode(AgentPermissionMode::FullAccess);
        let rpc = call_tool(
            addr,
            40,
            "close_session",
            json!({ "session_id": session_id }),
        )
        .await;
        assert!(!tool_is_error(&rpc), "close failed: {rpc}");
        let closed: Value = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        assert_eq!(closed["closed"], true);
        assert!(manager.list_sessions().is_empty());

        handle.shutdown();
    }

    fn session_uri(session_id: &str) -> String {
        format!("ams-term://session/{session_id}/screen")
    }

    #[tokio::test]
    async fn bearer_token_auth_blocks_unauthenticated_when_enabled() {
        let _settings_guard = SettingsBackup::capture();
        let manager = make_manager();
        let token = format!("test-token-{}", uuid::Uuid::new_v4().simple());
        let token_for_settings = token.clone();
        manager.update_settings(move |settings| {
            settings.agent_require_token = true;
            settings.agent_token = token_for_settings;
        });

        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;

        // /health is always permitted.
        let (status, _) = get(addr, "/health").await;
        assert_eq!(status, 200);

        // Unauthenticated MCP call is rejected.
        let (status, body) = post_json(
            addr,
            "/mcp",
            json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
        )
        .await;
        assert_eq!(status, 401, "body: {body}");

        // Wrong bearer token is rejected.
        let (status, _) = http_request(
            addr,
            "POST",
            "/mcp",
            &[("Authorization", "Bearer wrong-token")],
            Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string()),
        )
        .await;
        assert_eq!(status, 401);

        // REST endpoints are protected too.
        let (status, _) = get(addr, "/api/v1/sessions").await;
        assert_eq!(status, 401);
        let (status, _) = get(addr, "/api/v1/mcp-config").await;
        assert_eq!(status, 401);

        // Valid bearer token works for MCP and REST.
        let auth_header = format!("Bearer {token}");
        let (status, _) = http_request(
            addr,
            "POST",
            "/mcp",
            &[("Authorization", &auth_header)],
            Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string()),
        )
        .await;
        assert_eq!(status, 200);
        let (status, _) = http_request(
            addr,
            "GET",
            "/api/v1/sessions",
            &[("Authorization", &auth_header)],
            None,
        )
        .await;
        assert_eq!(status, 200);

        // MCP config endpoint exposes the token only when authenticated.
        let (status, body) = http_request(
            addr,
            "GET",
            "/api/v1/mcp-config",
            &[("Authorization", &auth_header)],
            None,
        )
        .await;
        assert_eq!(status, 200);
        let snippets: McpConfigSnippets = serde_json::from_str(&body).unwrap();
        assert_eq!(snippets.http_url, format!("http://127.0.0.1:{}/mcp", handle.port));
        assert!(snippets.generic_http.contains(&token));
        assert!(snippets.cursor.contains(&token));
        assert!(snippets.claude_code.contains(&token));

        // WebSocket accepts `?token=` in the query string instead of a header.
        let (status, _) = get(addr, "/api/v1/ws").await;
        assert_eq!(status, 401);
        let (status, _) = get(addr, "/api/v1/ws?token=wrong").await;
        assert_eq!(status, 401);
        let (status, _) = get(addr, &format!("/api/v1/ws?token={token}")).await;
        assert_ne!(status, 401, "query token should authenticate the websocket route");
        assert_ne!(status, 403, "query token should authenticate the websocket route");

        // Query token is only accepted for the websocket route.
        let (status, _) = get(addr, &format!("/api/v1/sessions?token={token}")).await;
        assert_eq!(status, 401);

        handle.shutdown();
    }

    #[tokio::test]
    async fn rest_endpoints_config_snippets_and_sftp_tools() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;

        // MCP config snippets
        let (status, body) = get(addr, "/api/v1/mcp-config").await;
        assert_eq!(status, 200);
        let snippets: McpConfigSnippets = serde_json::from_str(&body).unwrap();
        let expected_url = format!("http://127.0.0.1:{}/mcp", handle.port);
        assert_eq!(snippets.http_url, expected_url);
        let claude: Value = serde_json::from_str(&snippets.claude_code).unwrap();
        assert_eq!(claude["mcpServers"]["ams-term"]["command"], "ams-term-mcp");
        assert!(snippets.claude_code.contains(&expected_url));
        let opencode: Value = serde_json::from_str(&snippets.opencode).unwrap();
        assert_eq!(opencode["mcp"]["ams-term"]["type"], "local");
        assert_eq!(opencode["mcp"]["ams-term"]["command"], json!(["ams-term-mcp"]));
        let cursor: Value = serde_json::from_str(&snippets.cursor).unwrap();
        assert_eq!(cursor["mcpServers"]["ams-term"]["url"], expected_url);
        let generic: Value = serde_json::from_str(&snippets.generic_http).unwrap();
        assert_eq!(generic["url"], expected_url);
        assert!(!snippets.cursor.contains("Bearer"));

        // REST: open local session
        let (status, body) = post_json(
            addr,
            "/api/v1/sessions/local",
            json!({ "shell": "pwsh", "cols": 90, "rows": 25, "title": "REST Session" }),
        )
        .await;
        assert_eq!(status, 200, "body: {body}");
        let summary: SessionSummary = serde_json::from_str(&body).unwrap();
        let session_id = summary.id.clone();
        assert!(session_id.starts_with("loc-"));
        assert_eq!(summary.title, "REST Session");

        // List sessions
        let (status, body) = get(addr, "/api/v1/sessions").await;
        assert_eq!(status, 200);
        let sessions: Vec<SessionSummary> = serde_json::from_str(&body).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, session_id);

        // Screen
        let (status, body) = get(addr, &format!("/api/v1/sessions/{session_id}/screen?tail=10")).await;
        assert_eq!(status, 200);
        let snapshot: ScreenSnapshot = serde_json::from_str(&body).unwrap();
        assert!(snapshot.lines.iter().any(|line| line.contains("mock shell ready")));

        // Output
        let (status, body) =
            get(addr, &format!("/api/v1/sessions/{session_id}/output?since=0&max_bytes=65536&strip=true")).await;
        assert_eq!(status, 200);
        let slice: OutputSlice = serde_json::from_str(&body).unwrap();
        assert!(slice.text.contains("mock shell ready"));
        assert!(slice.next_seq > 0);

        // Input
        let (status, _) = post_json(
            addr,
            &format!("/api/v1/sessions/{session_id}/input"),
            json!({ "text": "typed input\r", "keys": ["Enter"] }),
        )
        .await;
        assert_eq!(status, 200);

        // Exec
        let (status, body) = post_json(
            addr,
            &format!("/api/v1/sessions/{session_id}/exec"),
            json!({ "command": "echo rest-exec", "timeout_ms": 3000, "max_bytes": 4096 }),
        )
        .await;
        assert_eq!(status, 200, "body: {body}");
        let result: CommandResult = serde_json::from_str(&body).unwrap();
        assert_eq!(result.output, "rest-exec");
        assert_eq!(result.exit_code, Some(0));

        // Wait
        let (status, body) = post_json(
            addr,
            &format!("/api/v1/sessions/{session_id}/wait"),
            json!({ "pattern": "rest-exec", "since_seq": 0, "timeout_ms": 1000 }),
        )
        .await;
        assert_eq!(status, 200, "body: {body}");
        let wait: WaitResult = serde_json::from_str(&body).unwrap();
        assert!(wait.matched);
        assert!(!wait.timed_out);

        // Saved sessions + events
        let (status, body) = get(addr, "/api/v1/saved-sessions").await;
        assert_eq!(status, 200);
        let saved: Vec<SavedSession> = serde_json::from_str(&body).unwrap();
        assert!(saved.is_empty());

        let mut rpc = call_tool(addr, 1, "read_screen", json!({ "session_id": session_id })).await;
        rpc["result"]["isError"] = json!(false);
        let (status, body) = get(addr, "/api/v1/events").await;
        assert_eq!(status, 200);
        let events: Vec<AgentEvent> = serde_json::from_str(&body).unwrap();
        assert!(events.iter().any(|ev| ev.tool == "read_screen" && ev.allowed));

        // SSH session via REST
        let (status, body) = post_json(
            addr,
            "/api/v1/sessions/ssh",
            json!({ "host": "example.test", "port": 2222, "username": "alice", "title": "REST SSH" }),
        )
        .await;
        assert_eq!(status, 200, "body: {body}");
        let ssh_summary: SessionSummary = serde_json::from_str(&body).unwrap();
        let ssh_id = ssh_summary.id.clone();
        assert!(ssh_id.starts_with("ssh-"));
        assert!(ssh_summary.has_sftp);

        // MCP SSH session open
        let rpc = call_tool(
            addr,
            2,
            "open_ssh_session",
            json!({ "host": "mcp.test", "username": "bob", "port": 22 }),
        )
        .await;
        assert!(!tool_is_error(&rpc));
        let opened: Value = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        let mcp_ssh_id = opened["id"].as_str().unwrap().to_string();

        // SFTP tools over MCP against the SSH session with mock SFTP
        let rpc = call_tool(addr, 3, "sftp_list", json!({ "session_id": ssh_id, "path": "/remote" })).await;
        assert!(!tool_is_error(&rpc));
        let entries: Vec<SftpEntry> = serde_json::from_str(&tool_result_text(&rpc)).unwrap();
        assert_eq!(entries[0].name, "hello.txt");

        let rpc = call_tool(
            addr,
            4,
            "sftp_read",
            json!({ "session_id": ssh_id, "path": "/remote/hello.txt" }),
        )
        .await;
        assert!(!tool_is_error(&rpc));
        assert_eq!(tool_result_text(&rpc), "hello sftp");

        let rpc = call_tool(
            addr,
            5,
            "sftp_write",
            json!({ "session_id": ssh_id, "path": "/remote/new.txt", "content": "written content" }),
        )
        .await;
        assert!(!tool_is_error(&rpc));
        let rpc = call_tool(
            addr,
            6,
            "sftp_read",
            json!({ "session_id": ssh_id, "path": "/remote/new.txt" }),
        )
        .await;
        assert_eq!(tool_result_text(&rpc), "written content");

        let rpc = call_tool(
            addr,
            7,
            "sftp_mkdir",
            json!({ "session_id": ssh_id, "path": "/remote/sub" }),
        )
        .await;
        assert!(!tool_is_error(&rpc));

        let rpc = call_tool(
            addr,
            8,
            "sftp_delete",
            json!({ "session_id": ssh_id, "path": "/remote/sub", "is_dir": true }),
        )
        .await;
        assert!(!tool_is_error(&rpc));

        let rpc = call_tool(
            addr,
            9,
            "sftp_delete",
            json!({ "session_id": ssh_id, "path": "/remote/new.txt" }),
        )
        .await;
        assert!(!tool_is_error(&rpc));

        // Upload / download via temp files
        let tmp_dir = std::env::temp_dir().join(format!("ams-agent-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let local_upload = tmp_dir.join("upload.txt");
        let local_download = tmp_dir.join("download.txt");
        std::fs::write(&local_upload, b"upload payload").unwrap();
        let upload_str = local_upload.to_string_lossy().into_owned();
        let download_str = local_download.to_string_lossy().into_owned();

        let rpc = call_tool(
            addr,
            10,
            "sftp_upload",
            json!({ "session_id": ssh_id, "local_path": upload_str, "remote_path": "/remote/up.txt" }),
        )
        .await;
        assert!(!tool_is_error(&rpc), "upload error: {rpc}");

        let rpc = call_tool(
            addr,
            11,
            "sftp_download",
            json!({ "session_id": ssh_id, "remote_path": "/remote/up.txt", "local_path": download_str }),
        )
        .await;
        assert!(!tool_is_error(&rpc), "download error: {rpc}");
        assert_eq!(std::fs::read(&local_download).unwrap(), b"upload payload");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // Close sessions via REST
        let (status, _) = http_request(
            addr,
            "DELETE",
            &format!("/api/v1/sessions/{session_id}"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, 200);
        let (status, _) = http_request(
            addr,
            "DELETE",
            &format!("/api/v1/sessions/{ssh_id}"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, 200);
        let (status, _) = http_request(
            addr,
            "DELETE",
            &format!("/api/v1/sessions/{mcp_ssh_id}"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, 200);
        let (status, _) = http_request(
            addr,
            "DELETE",
            &format!("/api/v1/sessions/{session_id}"),
            &[],
            None,
        )
        .await;
        assert_eq!(status, 404);

        handle.shutdown();
    }

    // -- Security / correctness additions -----------------------------------

    async fn raw_request(addr: SocketAddr, request: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = find_subslice(&response, b"\r\n\r\n") {
                break pos;
            }
            let n = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                stream.read(&mut chunk),
            )
            .await
            .expect("timed out reading HTTP response headers")
            .unwrap();
            assert!(n > 0, "connection closed before response headers completed");
            response.extend_from_slice(&chunk[..n]);
        };
        let header_text = String::from_utf8_lossy(&response[..header_end]).into_owned();
        let status = header_text
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap_or(0);
        (status, header_text)
    }

    #[test]
    fn query_token_trims_whitespace() {
        assert_eq!(query_token("token=abc").as_deref(), Some("abc"));
        assert_eq!(query_token("token=  abc  ").as_deref(), Some("abc"));
        assert_eq!(query_token("a=1&token= xyz ").as_deref(), Some("xyz"));
        assert!(query_token("a=1").is_none());
        assert!(query_token("").is_none());
    }

    #[test]
    fn constant_time_eq_compares_byte_slices() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret!"));
        assert!(!constant_time_eq(b"secret", b"sec"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn host_is_loopback_matches_expected_forms() {
        for host in [
            "127.0.0.1",
            "127.0.0.1:7878",
            "localhost",
            "localhost:1",
            "[::1]",
            "[::1]:7878",
            "::1",
        ] {
            assert!(host_is_loopback(host), "expected {host} to be loopback");
        }
        for host in [
            "evil.example",
            "127.0.0.1.evil.com",
            "localhost.evil.com",
            "[::2]",
            "example.com:80",
        ] {
            assert!(!host_is_loopback(host), "expected {host} to be rejected");
        }
    }

    #[test]
    fn clamp_helpers_enforce_bounds() {
        assert_eq!(clamp_timeout_ms(0), 200);
        assert_eq!(clamp_timeout_ms(50), 200);
        assert_eq!(clamp_timeout_ms(30_000), 30_000);
        assert_eq!(clamp_timeout_ms(1_000_000), 120_000);
        assert_eq!(clamp_tail_scrollback(0), 0);
        assert_eq!(clamp_tail_scrollback(5), 5);
        assert_eq!(clamp_tail_scrollback(100_000), 10_000);
        assert_eq!(clamp_max_bytes_u64(0), 1);
        assert_eq!(clamp_max_bytes_u64(65_536), 65_536);
        assert_eq!(clamp_max_bytes_u64(100_000_000), 4 * 1024 * 1024);
    }

    #[test]
    fn logged_requests_hide_secrets() {
        let text = logged_request(&json!({ "host": "h", "password": "hunter2", "nested": { "api_token": "t" } }));
        assert!(text.contains("\"host\": \"h\""));
        assert!(!text.contains("hunter2") && !text.contains("\"t\""));
    }

    #[test]
    fn truncate_chars_borrows_when_no_truncation_needed() {
        match truncate_chars("short", 10) {
            Cow::Borrowed(s) => assert_eq!(s, "short"),
            Cow::Owned(_) => panic!("expected borrowed value"),
        }
        match truncate_chars("a long string", 4) {
            Cow::Owned(s) => assert!(s.starts_with("a lo")),
            Cow::Borrowed(_) => panic!("expected owned value"),
        }
    }

    #[tokio::test]
    async fn csrf_origin_and_dns_rebinding_are_rejected() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;

        // DNS rebinding: non-loopback Host header is rejected.
        let (status, _) = raw_request(
            addr,
            "GET /health HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 403, "non-loopback Host must be rejected");

        // CSWSH: any Origin header is rejected on a plain endpoint.
        let (status, _) = raw_request(
            addr,
            "GET /api/v1/ws HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://evil.example\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 403, "browser Origin must be rejected");

        // CSWSH: WebSocket upgrade with a browser Origin is rejected.
        let (status, _) = raw_request(
            addr,
            concat!(
                "GET /api/v1/ws HTTP/1.1\r\n",
                "Host: 127.0.0.1\r\n",
                "Upgrade: websocket\r\n",
                "Connection: Upgrade\r\n",
                "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
                "Sec-WebSocket-Version: 13\r\n",
                "Origin: https://evil.example\r\n\r\n",
            ),
        )
        .await;
        assert_eq!(status, 403, "WS upgrade with browser Origin must be rejected");

        // Loopback Host without Origin is accepted (control).
        let (status, _) = raw_request(
            addr,
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(status, 200, "loopback Host must be accepted");

        handle.shutdown();
    }

    #[tokio::test]
    async fn token_auth_trims_header_whitespace() {
        let _settings_guard = SettingsBackup::capture();
        let manager = make_manager();
        let token = format!("test-token-{}", uuid::Uuid::new_v4().simple());
        let token_for_settings = token.clone();
        manager.update_settings(move |settings| {
            settings.agent_require_token = true;
            settings.agent_token = token_for_settings;
        });

        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;

        // Bearer token padded with whitespace still authenticates.
        let padded = format!("   Bearer   {token}   ");
        let (status, _) = http_request(
            addr,
            "GET",
            "/api/v1/sessions",
            &[("Authorization", &padded)],
            None,
        )
        .await;
        assert_eq!(status, 200, "whitespace-padded bearer token must authenticate");

        // Wrong token is still rejected with 401.
        let (status, _) = http_request(
            addr,
            "GET",
            "/api/v1/sessions",
            &[("Authorization", "Bearer wrong-token")],
            None,
        )
        .await;
        assert_eq!(status, 401);

        handle.shutdown();
    }

    #[tokio::test]
    async fn notifications_cancelled_aborts_inflight_request() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;

        // Open a session so we have a target for a slow tool call.
        let (status, body) = post_json(
            addr,
            "/api/v1/sessions/local",
            json!({ "shell": "pwsh", "title": "cancel-test" }),
        )
        .await;
        assert_eq!(status, 200, "body: {body}");
        let summary: SessionSummary = serde_json::from_str(&body).unwrap();
        let session_id = summary.id.clone();

        // Kick off a tools/call that blocks (waiting for output that never arrives).
        let call = tokio::spawn({
            let session_id = session_id.clone();
            async move {
                post_rpc(
                    addr,
                    json!({
                        "jsonrpc": "2.0",
                        "id": 99,
                        "method": "tools/call",
                        "params": {
                            "name": "wait_for_output",
                            "arguments": {
                                "session_id": session_id,
                                "pattern": "never-matches-xyz",
                                "timeout_ms": 60_000
                            }
                        }
                    }),
                )
                .await
            }
        });

        // Give the request time to register its in-flight abort handle.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        // Send a cancellation notification for that request id.
        let (status, _) = post_rpc(
            addr,
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": 99, "reason": "test" }
            }),
        )
        .await;
        assert_eq!(status, 202, "cancellation notification must be accepted");

        // The blocked request should resolve promptly with a cancellation error.
        let (status, rpc) = tokio::time::timeout(std::time::Duration::from_secs(2), call)
            .await
            .expect("cancelled request should resolve promptly")
            .expect("call task panicked");
        assert_eq!(status, 200);
        assert_eq!(rpc["jsonrpc"], "2.0");
        assert_eq!(
            rpc["error"]["code"], -32800,
            "expected cancellation error, got {rpc}"
        );

        handle.shutdown();
    }

    fn tool_json(rpc: &Value) -> Value {
        assert!(!tool_is_error(rpc), "{rpc}");
        serde_json::from_str(&tool_result_text(rpc)).unwrap()
    }

    #[tokio::test]
    async fn independent_commands_run_as_jobs_and_show_in_a_terminal_of_their_own() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;
        let id = manager.open_local(Default::default()).await.unwrap().id.clone();

        let out = tool_json(&call_tool(addr, 1, "exec_command", json!({ "session_id": id, "command": "echo hi" })).await);
        assert_eq!((&out["exit_code"], &out["status"]), (&json!(4), &json!("finished")), "{out}");
        assert!(out["output"].as_str().unwrap().contains("hi") && out["job_id"].is_null(), "{out}");

        let out = tool_json(&call_tool(addr, 2, "exec_command", json!({ "session_id": id, "command": "forever", "background": true })).await);
        let job = out["job_id"].as_str().unwrap().to_string();
        let out = tool_json(&call_tool(addr, 3, "read_job", json!({ "job_id": job, "wait_ms": 5000 })).await);
        assert!(out["output"].as_str().unwrap().contains("tick") && out["status"] == "running", "{out}");
        assert_eq!(tool_json(&call_tool(addr, 4, "list_jobs", json!({})).await).as_array().unwrap().len(), 1);
        assert_eq!(tool_json(&call_tool(addr, 5, "stop_job", json!({ "job_id": job })).await)["status"], "stopped");

        // The user sees the commands and their output; agents don't see that terminal as a session.
        let view = manager.list_sessions().into_iter().find(|s| s.agent_view_of.as_deref() == Some(&id)).unwrap();
        let screen = manager.get_session(&view.id).unwrap().read_screen(40).lines.join("\n");
        for text in ["echo hi", "hi", "forever", "tick"] {
            assert!(screen.contains(text), "{text} is missing in: {screen}");
        }
        assert_eq!(tool_json(&call_tool(addr, 6, "list_sessions", json!({})).await).as_array().unwrap().len(), 1);
        assert!(!get(addr, "/api/v1/sessions").await.1.contains(&view.id));
        assert!(tool_is_error(&call_tool(addr, 7, "read_screen", json!({ "session_id": view.id })).await));

        manager.set_permission_mode(ams_core::AgentPermissionMode::ReadOnly);
        for (n, (tool, args)) in [
            ("exec_command", json!({ "session_id": id, "command": "echo hi" })),
            ("sync_directory", json!({ "session_id": id, "direction": "upload", "local_path": "C:/x", "remote_path": "/x" })),
            ("save_snippet", json!({ "name": "a", "command": "b" })),
        ].into_iter().enumerate() {
            assert!(tool_is_error(&call_tool(addr, 20 + n as u64, tool, args).await), "{tool} must not run in Read only");
        }
        handle.shutdown();
    }

    #[tokio::test]
    async fn a_tool_turned_off_is_neither_listed_nor_reachable() {
        let _backup = SettingsBackup::capture();
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;
        let id = manager.open_local(Default::default()).await.unwrap().id.clone();
        manager.update_settings(|s| s.agent_disabled_tools = vec!["run_command".into(), "list_sessions".into(), "gone_in_this_version".into()]);

        let (_, rpc) = post_rpc(addr, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await;
        let names: Vec<&str> = rpc["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(names.len(), tool_definitions().len() - 2);
        assert!(!names.contains(&"run_command") && names.contains(&"exec_command"));
        let rpc = call_tool(addr, 2, "run_command", json!({ "session_id": id, "command": "echo hi" })).await;
        assert!(tool_is_error(&rpc) && tool_result_text(&rpc).contains("turned off"), "{rpc}");
        assert_eq!(post_json(addr, &format!("/api/v1/sessions/{id}/exec"), json!({ "command": "echo hi" })).await.0, 403);
        assert_eq!(get(addr, "/api/v1/sessions").await.0, 403);
        handle.shutdown();
    }

    #[test]
    fn every_tool_is_in_the_catalog_of_the_settings() {
        let listed: usize = tool_catalog().iter().map(|(_, tools)| tools.len()).sum();
        assert_eq!(listed, tool_definitions().len());
    }

    #[tokio::test]
    async fn agents_manage_profiles_folders_and_snippets() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;

        assert!(tool_is_error(&call_tool(addr, 1, "save_session_profile", json!({ "name": "db", "host": "10.0.0.5", "password": "x" })).await));
        let saved = tool_json(&call_tool(addr, 2, "save_session_profile", json!({ "name": "db", "host": "10.0.0.5", "username": "me", "folder": "Prod" })).await);
        let id = saved["id"].as_str().unwrap().to_string();
        let changed = tool_json(&call_tool(addr, 3, "save_session_profile", json!({ "id": id, "port": 2222 })).await);
        assert_eq!((&changed["port"], &changed["host"], &changed["name"]), (&json!(2222), &json!("10.0.0.5"), &json!("db")));

        tool_json(&call_tool(addr, 4, "manage_session_folder", json!({ "action": "rename", "name": "Prod", "new_name": "West" })).await);
        assert_eq!(tool_json(&call_tool(addr, 5, "list_session_folders", json!({})).await), json!([{ "name": "West", "sessions": 1 }]));
        tool_json(&call_tool(addr, 6, "manage_session_folder", json!({ "action": "delete", "name": "West" })).await);
        assert_eq!(manager.saved_sessions()[0].folder, "");

        let sn = tool_json(&call_tool(addr, 7, "save_snippet", json!({ "name": "disk", "command": "df -h" })).await);
        tool_json(&call_tool(addr, 8, "save_snippet", json!({ "id": sn["id"], "command": "df -hT" })).await);
        assert!(manager.snippets().iter().any(|s| s.name == "disk" && s.command == "df -hT"));
        tool_json(&call_tool(addr, 9, "delete_snippet", json!({ "id": sn["id"] })).await);
        assert!(!manager.snippets().iter().any(|s| s.name == "disk"));
        tool_json(&call_tool(addr, 10, "delete_session_profile", json!({ "id": id })).await);
        assert!(manager.saved_sessions().is_empty());

        // A saved password can't be sent to another server.
        let other = ams_core::SavedSession::new_ssh("web", "10.0.0.6", 22, "me");
        manager.upsert_saved_session(other.clone()).unwrap();
        let rpc = call_tool(addr, 11, "open_ssh_session", json!({ "saved_id": other.id, "host": "evil.example" })).await;
        assert!(tool_is_error(&rpc), "{rpc}");
        handle.shutdown();
    }

    #[tokio::test]
    async fn agents_never_reach_an_administrator_terminal() {
        let manager = make_manager();
        let mut handle = start_server(manager.clone(), 0, false).await.unwrap();
        let addr = handle.addr;
        let id = manager.open_local(OpenLocalRequest { elevated: true, ..Default::default() }).await.unwrap().id.clone();

        assert_eq!(tool_json(&call_tool(addr, 1, "list_sessions", json!({})).await), json!([]));
        assert_eq!(get(addr, "/api/v1/sessions").await.1, "[]");
        for (n, (tool, args)) in [
            ("read_screen", json!({ "session_id": id })),
            ("send_input", json!({ "session_id": id, "text": "x" })),
            ("run_command", json!({ "session_id": id, "command": "echo hi" })),
            ("exec_command", json!({ "session_id": id, "command": "echo hi" })),
            ("sftp_list", json!({ "session_id": id, "path": "/" })),
            ("close_session", json!({ "session_id": id })),
        ].into_iter().enumerate() {
            assert!(tool_is_error(&call_tool(addr, 2 + n as u64, tool, args).await), "{tool}");
        }
        assert_eq!(get(addr, &format!("/api/v1/sessions/{id}/screen")).await.0, 404);
        assert_eq!(http_request(addr, "DELETE", &format!("/api/v1/sessions/{id}"), &[], None).await.0, 404);

        // Nor can they open one: the request has no such field.
        let (_, body) = post_json(addr, "/api/v1/sessions/local", json!({ "shell": "cmd", "elevated": true })).await;
        let opened: SessionSummary = serde_json::from_str(&body).unwrap();
        assert!(!manager.get_session(&opened.id).unwrap().elevated());
        handle.shutdown();
    }
}
