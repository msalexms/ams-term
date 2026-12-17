//! JSON-RPC 2.0 stdio bridge that forwards MCP messages to a running
//! `ams-term` instance over `POST /mcp`.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, Semaphore};

use crate::http_client::{HttpClient, HttpError, HttpResponse};

pub const DEFAULT_PORT: u16 = 7878;
pub const DEFAULT_BRIDGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
pub const OFFLINE_ERROR_CODE: i64 = -32001;
pub const OFFLINE_ERROR_MESSAGE: &str =
    "ams-term GUI is not running. Launch ams-term first so AI agents can attach to its terminal sessions.";

#[derive(Debug, Clone, Default)]
pub struct EndpointConfig {
    pub port_override: Option<u16>,
    pub token_override: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEndpoint {
    pub port: u16,
    pub token: Option<String>,
}

impl EndpointConfig {
    /// Resolve the live endpoint, preferring explicit CLI overrides and
    /// otherwise reading `runtime.json`, falling back to port 7878.
    pub fn resolve(&self) -> ResolvedEndpoint {
        let info = ams_core::runtime_info::read_runtime_info();
        let port = self
            .port_override
            .or_else(|| info.as_ref().map(|i| i.port))
            .unwrap_or(DEFAULT_PORT);
        let token = self
            .token_override
            .clone()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| info.and_then(|i| i.token).filter(|t| !t.trim().is_empty()));
        ResolvedEndpoint { port, token }
    }
}

pub fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}

pub fn offline_error_response(id: Value) -> Value {
    error_response(id, OFFLINE_ERROR_CODE, OFFLINE_ERROR_MESSAGE)
}

/// Run the newline-delimited JSON-RPC bridge until `reader` reaches EOF.
///
/// `writer` must only ever receive compact JSON-RPC response lines; all
/// diagnostics are emitted through `tracing` (which is configured to stderr).
///
/// Requests are dispatched concurrently (bounded by a semaphore) so that
/// fast messages such as `notifications/cancelled` and `ping` are not blocked
/// behind a long-running request. Response lines are written atomically under a
/// shared writer lock, and the function drains all in-flight requests before
/// returning once the reader reaches EOF.
pub async fn run_stdio_bridge<R, W>(
    reader: R,
    writer: W,
    config: EndpointConfig,
    client: HttpClient,
) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    const MAX_CONCURRENT_REQUESTS: usize = 16;

    let writer = Arc::new(Mutex::new(writer));
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_REQUESTS));
    let mut lines = BufReader::new(reader).lines();
    let mut tasks = tokio::task::JoinSet::new();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let message: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(err) => {
                tracing::warn!("invalid JSON-RPC input: {err}");
                let response = error_response(Value::Null, -32700, "Parse error");
                write_json_line(&mut *writer.lock().await, &response).await?;
                continue;
            }
        };

        let body = match serde_json::to_vec(&message) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!("failed to serialize JSON-RPC message: {err}");
                if let Some(id) = message.get("id").cloned().filter(|v| !v.is_null()) {
                    let response =
                        error_response(id, -32603, format!("Failed to encode message: {err}"));
                    write_json_line(&mut *writer.lock().await, &response).await?;
                }
                continue;
            }
        };

        // A notification has no non-null `id` and produces no response.
        let id = message.get("id").cloned().filter(|v| !v.is_null());

        let client = client.clone();
        let config = config.clone();
        let writer = writer.clone();
        let semaphore = semaphore.clone();

        tasks.spawn(async move {
            match id {
                None => {
                    // JSON-RPC notification (including `notifications/cancelled`):
                    // never block behind the request concurrency semaphore so
                    // cancellations always reach the server immediately.
                    if let Err(err) = post_mcp(&client, &config, &body).await {
                        tracing::debug!("failed to forward JSON-RPC notification: {err}");
                    }
                }
                Some(id) => {
                    let _permit = semaphore
                        .acquire_owned()
                        .await
                        .expect("semaphore is never closed");
                    let response = match post_mcp(&client, &config, &body).await {
                        Ok(resp) => interpret_mcp_response(resp, &id),
                        Err(err) if err.is_connection_error() => offline_error_response(id),
                        Err(err) => error_response(
                            id,
                            -32002,
                            format!("Failed to reach ams-term: {err}"),
                        ),
                    };
                    let mut guard = writer.lock().await;
                    let _ = write_json_line(&mut *guard, &response).await;
                }
            }
        });

        // Reap any already-finished tasks so they don't accumulate unbounded.
        while tasks.try_join_next().is_some() {}
    }

    // Graceful drain: wait for every in-flight request to finish before exiting.
    while let Some(result) = tasks.join_next().await {
        if let Err(err) = result {
            tracing::warn!("stdio bridge task panicked: {err}");
        }
    }

    Ok(())
}

async fn post_mcp(
    client: &HttpClient,
    config: &EndpointConfig,
    body: &[u8],
) -> Result<HttpResponse, HttpError> {
    let mut endpoint = config.resolve();
    let mut retried = false;

    loop {
        let auth = endpoint
            .token
            .as_ref()
            .map(|token| format!("Bearer {token}"));
        let mut headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
        if let Some(auth) = auth.as_deref() {
            headers.push(("Authorization", auth));
        }

        match client
            .send(endpoint.port, "POST", "/mcp", &headers, Some(body))
            .await
        {
            Ok(resp) => return Ok(resp),
            Err(err) if err.is_connection_error() && !retried => {
                retried = true;
                tracing::debug!(
                    port = endpoint.port,
                    error = %err,
                    "connection to ams-term failed; re-resolving runtime info and retrying once"
                );
                endpoint = config.resolve();
            }
            Err(err) => return Err(err),
        }
    }
}

fn interpret_mcp_response(resp: HttpResponse, id: &Value) -> Value {
    let text = resp.body_text();
    let trimmed = text.trim();

    if resp.is_success() {
        if trimmed.is_empty() {
            return error_response(
                id.clone(),
                -32603,
                "ams-term returned an empty response",
            );
        }
        return match serde_json::from_str::<Value>(trimmed) {
            Ok(value) => value,
            Err(err) => error_response(
                id.clone(),
                -32603,
                format!("ams-term returned invalid JSON: {err}"),
            ),
        };
    }

    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        if value.get("jsonrpc").is_some() {
            return value;
        }
    }

    let detail = if trimmed.is_empty() {
        String::new()
    } else {
        format!(": {}", truncate(trimmed, 500))
    };
    let message = if resp.status == 401 {
        format!(
            "ams-term rejected the request (HTTP 401 Unauthorized). Check the --token option or runtime.json token{detail}"
        )
    } else {
        format!(
            "ams-term returned HTTP {} {}{detail}",
            resp.status, resp.reason
        )
    };
    error_response(id.clone(), -32002, message)
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push_str("...");
        out
    }
}

async fn write_json_line<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await?;
    Ok(())
}
