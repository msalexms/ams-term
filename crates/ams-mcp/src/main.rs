use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::Value;
use tracing_subscriber::EnvFilter;

use ams_mcp::http_client::{HttpClient, HttpError, HttpResponse};
use ams_mcp::mcp::{DEFAULT_BRIDGE_REQUEST_TIMEOUT, EndpointConfig, run_stdio_bridge};

#[derive(Parser, Debug)]
#[command(
    name = "ams-term-mcp",
    version = env!("CARGO_PKG_VERSION"),
    about = "MCP stdio bridge and CLI for ams-term"
)]
struct Cli {
    /// Override the ams-term HTTP port (otherwise read from runtime.json, falling back to 7878)
    #[arg(long, global = true)]
    port: Option<u16>,

    /// Override the Bearer token (otherwise read from runtime.json if present)
    #[arg(long, global = true)]
    token: Option<String>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Run the MCP stdio bridge (default when no subcommand is given)
    Stdio,
    /// Check whether ams-term is running and print its status
    Status,
    /// List active terminal sessions
    Sessions,
    /// Execute a command in an existing terminal session
    Exec {
        /// Target session ID (from `ams-term-mcp sessions`)
        session_id: String,
        /// Command and arguments to run
        #[arg(
            required = true,
            num_args = 1..,
            allow_hyphen_values = true,
            trailing_var_arg = true
        )]
        command: Vec<String>,
        /// Remote command timeout in milliseconds
        #[arg(long, default_value_t = 15_000)]
        timeout_ms: u64,
    },
}

#[tokio::main]
async fn main() {
    init_tracing();
    let cli = Cli::parse();
    let config = EndpointConfig {
        port_override: cli.port,
        token_override: cli.token,
    };

    let code = match run(cli.command.unwrap_or(Commands::Stdio), config).await {
        Ok(code) => code,
        Err(err) => {
            eprintln!("Error: {err:#}");
            1
        }
    };

    if code != 0 {
        std::process::exit(code);
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .with_ansi(false)
        .try_init();
}

async fn run(command: Commands, config: EndpointConfig) -> Result<i32> {
    match command {
        Commands::Stdio => cmd_stdio(config).await,
        Commands::Status => cmd_status(config).await,
        Commands::Sessions => cmd_sessions(config).await,
        Commands::Exec {
            session_id,
            command,
            timeout_ms,
        } => cmd_exec(config, session_id, command, timeout_ms).await,
    }
}

async fn cmd_stdio(config: EndpointConfig) -> Result<i32> {
    let client = HttpClient::new(DEFAULT_BRIDGE_REQUEST_TIMEOUT);
    tracing::info!("starting ams-term-mcp stdio bridge");
    run_stdio_bridge(tokio::io::stdin(), tokio::io::stdout(), config, client).await?;
    Ok(0)
}

fn auth_header(token: Option<&str>) -> Option<String> {
    token
        .filter(|t| !t.trim().is_empty())
        .map(|t| format!("Bearer {t}"))
}

fn report_unreachable(port: u16, err: &HttpError) -> i32 {
    eprintln!("ams-term is not running on http://127.0.0.1:{port}: {err}");
    eprintln!("Launch ams-term first so the CLI can connect to its terminal sessions.");
    1
}

fn response_error_detail(resp: &HttpResponse) -> String {
    let text = resp.body_text();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return format!("HTTP {} {}", resp.status, resp.reason);
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        let message = value
            .get("error")
            .and_then(|err| {
                err.get("message")
                    .and_then(Value::as_str)
                    .or_else(|| err.as_str())
            })
            .or_else(|| value.get("message").and_then(Value::as_str));
        if let Some(message) = message {
            return format!("HTTP {} {}: {}", resp.status, resp.reason, message);
        }
    }
    format!(
        "HTTP {} {}: {}",
        resp.status,
        resp.reason,
        truncate_text(trimmed, 500)
    )
}

fn truncate_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push_str("...");
        out
    }
}

async fn cmd_status(config: EndpointConfig) -> Result<i32> {
    let endpoint = config.resolve();
    let client = HttpClient::new(Duration::from_secs(10));
    let bearer = auth_header(endpoint.token.as_deref());
    let mut headers: Vec<(&str, &str)> = Vec::new();
    if let Some(bearer) = bearer.as_deref() {
        headers.push(("Authorization", bearer));
    }

    let resp = match client
        .send(endpoint.port, "GET", "/health", &headers, None)
        .await
    {
        Ok(resp) => resp,
        Err(err) if err.is_connection_error() => return Ok(report_unreachable(endpoint.port, &err)),
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "health check to ams-term at http://127.0.0.1:{} failed",
                    endpoint.port
                )
            });
        }
    };

    if !resp.is_success() {
        eprintln!(
            "ams-term health check failed: {}",
            response_error_detail(&resp)
        );
        return Ok(1);
    }

    let text = resp.body_text();
    println!("ams-term is running at http://127.0.0.1:{}", endpoint.port);
    match serde_json::from_str::<Value>(&text) {
        Ok(value) => {
            if let Some(summary) = status_summary(&value) {
                println!("{summary}");
            }
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
        Err(_) => {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                println!("{trimmed}");
            }
        }
    }
    Ok(0)
}

fn status_summary(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    let mut parts = Vec::new();
    if let Some(status) = object.get("status").and_then(Value::as_str) {
        parts.push(format!("status: {status}"));
    }
    if let Some(version) = object.get("version").and_then(Value::as_str) {
        parts.push(format!("version: {version}"));
    }
    if let Some(pid) = object.get("pid").and_then(Value::as_u64) {
        parts.push(format!("pid: {pid}"));
    }
    if let Some(sessions) = object
        .get("active_sessions")
        .or_else(|| object.get("sessions"))
        .and_then(Value::as_u64)
    {
        parts.push(format!("active sessions: {sessions}"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

async fn cmd_sessions(config: EndpointConfig) -> Result<i32> {
    let endpoint = config.resolve();
    let client = HttpClient::new(Duration::from_secs(10));
    let bearer = auth_header(endpoint.token.as_deref());
    let mut headers: Vec<(&str, &str)> = Vec::new();
    if let Some(bearer) = bearer.as_deref() {
        headers.push(("Authorization", bearer));
    }

    let resp = match client
        .send(endpoint.port, "GET", "/api/v1/sessions", &headers, None)
        .await
    {
        Ok(resp) => resp,
        Err(err) if err.is_connection_error() => return Ok(report_unreachable(endpoint.port, &err)),
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "listing sessions from ams-term at http://127.0.0.1:{} failed",
                    endpoint.port
                )
            });
        }
    };

    if !resp.is_success() {
        eprintln!(
            "failed to list sessions: {}",
            response_error_detail(&resp)
        );
        return Ok(1);
    }

    let value: Value = match serde_json::from_slice(&resp.body) {
        Ok(value) => value,
        Err(err) => {
            let text = resp.body_text();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                bail!("ams-term returned an empty response for /api/v1/sessions");
            }
            eprintln!("warning: could not parse sessions JSON ({err}); showing raw response");
            println!("{trimmed}");
            return Ok(0);
        }
    };

    let sessions: Vec<&Value> = match &value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(map) => match map.get("sessions").or_else(|| map.get("data")) {
            Some(Value::Array(items)) => items.iter().collect(),
            _ => {
                println!("{}", serde_json::to_string_pretty(&value)?);
                return Ok(0);
            }
        },
        _ => {
            println!("{}", serde_json::to_string_pretty(&value)?);
            return Ok(0);
        }
    };

    if sessions.is_empty() {
        println!("No active terminal sessions.");
        return Ok(0);
    }

    let headers = ["ID", "TITLE", "SHELL", "STATUS", "SIZE"];
    let rows: Vec<Vec<String>> = sessions
        .iter()
        .map(|session| {
            let size = match (
                session.get("cols").and_then(Value::as_u64),
                session.get("rows").and_then(Value::as_u64),
            ) {
                (Some(cols), Some(rows)) => format!("{cols}x{rows}"),
                _ => "-".to_string(),
            };
            vec![
                session
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("-")
                    .to_string(),
                session
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("-")
                    .to_string(),
                display_shell(session),
                display_status(session.get("status")),
                size,
            ]
        })
        .collect();

    print_table(&headers, &rows);
    Ok(0)
}

fn display_shell(session: &Value) -> String {
    if let Some(shell) = session.get("shell_type").and_then(Value::as_str) {
        return shell.to_string();
    }
    match session.get("kind") {
        Some(Value::Object(kind)) => {
            let kind_type = kind.get("type").and_then(Value::as_str).unwrap_or("session");
            if let Some(shell) = kind.get("shell").and_then(Value::as_str) {
                format!("{kind_type}:{shell}")
            } else if let Some(host) = kind.get("host").and_then(Value::as_str) {
                format!("{kind_type}:{host}")
            } else {
                kind_type.to_string()
            }
        }
        Some(Value::String(kind)) => kind.clone(),
        _ => "-".to_string(),
    }
}

fn display_status(status: Option<&Value>) -> String {
    match status {
        Some(Value::String(status)) => status.clone(),
        Some(Value::Object(map)) => {
            let state = map
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            match map.get("detail") {
                Some(Value::String(detail)) if !detail.is_empty() => format!("{state} ({detail})"),
                Some(Value::Number(detail)) => format!("{state} ({detail})"),
                _ => state.to_string(),
            }
        }
        Some(other) => other.to_string(),
        None => "-".to_string(),
    }
}

fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    let widths: Vec<usize> = headers
        .iter()
        .enumerate()
        .map(|(index, header)| {
            rows.iter()
                .filter_map(|row| row.get(index))
                .map(|cell| cell.chars().count())
                .fold(header.chars().count(), usize::max)
        })
        .collect();

    let header_cells: Vec<String> = headers.iter().map(|h| h.to_string()).collect();
    print_row(&header_cells, &widths);
    let separator: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    print_row(&separator, &widths);
    for row in rows {
        print_row(row, &widths);
    }
}

fn print_row(cells: &[String], widths: &[usize]) {
    let mut line = String::new();
    for (index, width) in widths.iter().enumerate() {
        if index > 0 {
            line.push_str("  ");
        }
        let cell = cells.get(index).map(String::as_str).unwrap_or("");
        line.push_str(cell);
        let padding = width.saturating_sub(cell.chars().count());
        for _ in 0..padding {
            line.push(' ');
        }
    }
    println!("{}", line.trim_end());
}

async fn cmd_exec(
    config: EndpointConfig,
    session_id: String,
    command: Vec<String>,
    timeout_ms: u64,
) -> Result<i32> {
    let command_text = command.join(" ");
    if command_text.trim().is_empty() {
        bail!("command must not be empty");
    }

    let endpoint = config.resolve();
    let client = HttpClient::new(Duration::from_millis(timeout_ms.saturating_add(5_000)));
    let bearer = auth_header(endpoint.token.as_deref());
    let mut headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
    if let Some(bearer) = bearer.as_deref() {
        headers.push(("Authorization", bearer));
    }

    let path = format!(
        "/api/v1/sessions/{}/exec",
        encode_path_segment(&session_id)
    );
    let body = serde_json::json!({
        "command": command_text,
        "timeout_ms": timeout_ms,
    });
    let body_bytes = serde_json::to_vec(&body)?;

    let resp = match client
        .send(
            endpoint.port,
            "POST",
            &path,
            &headers,
            Some(&body_bytes),
        )
        .await
    {
        Ok(resp) => resp,
        Err(err) if err.is_connection_error() => return Ok(report_unreachable(endpoint.port, &err)),
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "exec request to ams-term at http://127.0.0.1:{} failed",
                    endpoint.port
                )
            });
        }
    };

    if !resp.is_success() {
        eprintln!("exec failed: {}", response_error_detail(&resp));
        return Ok(1);
    }

    let value: Value = serde_json::from_slice(&resp.body)
        .with_context(|| "ams-term returned invalid JSON for exec response")?;
    let result = if value.get("output").is_some() {
        &value
    } else {
        value
            .get("result")
            .or_else(|| value.get("data"))
            .unwrap_or(&value)
    };

    let output = result.get("output").and_then(Value::as_str).unwrap_or("");
    if !output.is_empty() {
        print!("{output}");
        if !output.ends_with('\n') {
            println!();
        }
        let _ = std::io::stdout().flush();
    }

    let timed_out = result
        .get("timed_out")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let truncated = result
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if timed_out {
        eprintln!("warning: command timed out after {timeout_ms} ms");
    }
    if truncated {
        eprintln!("warning: output was truncated");
    }

    let code = match result.get("exit_code").and_then(Value::as_i64) {
        Some(code) => code as i32,
        None => {
            if timed_out {
                1
            } else {
                0
            }
        }
    };
    Ok(code)
}

fn encode_path_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_stdio_subcommand() {
        let cli = Cli::try_parse_from(["ams-term-mcp"]).unwrap();
        assert!(matches!(cli.command.unwrap_or(Commands::Stdio), Commands::Stdio));
        assert_eq!(cli.port, None);
        assert_eq!(cli.token, None);
    }

    #[test]
    fn parses_global_options_and_exec_args() {
        let cli = Cli::try_parse_from([
            "ams-term-mcp",
            "--port",
            "9999",
            "--token",
            "abc",
            "exec",
            "session-1",
            "echo",
            "-n",
            "hi",
        ])
        .unwrap();
        assert_eq!(cli.port, Some(9999));
        assert_eq!(cli.token.as_deref(), Some("abc"));
        match cli.command.unwrap() {
            Commands::Exec {
                session_id,
                command,
                timeout_ms,
            } => {
                assert_eq!(session_id, "session-1");
                assert_eq!(command, vec!["echo", "-n", "hi"]);
                assert_eq!(timeout_ms, 15_000);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_exec_timeout_option() {
        let cli = Cli::try_parse_from([
            "ams-term-mcp",
            "exec",
            "--timeout-ms",
            "2500",
            "session-1",
            "ls",
            "-la",
        ])
        .unwrap();
        match cli.command.unwrap() {
            Commands::Exec {
                command,
                timeout_ms,
                ..
            } => {
                assert_eq!(command, vec!["ls", "-la"]);
                assert_eq!(timeout_ms, 2500);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn encodes_path_segments() {
        assert_eq!(encode_path_segment("abc-123_x.y~"), "abc-123_x.y~");
        assert_eq!(encode_path_segment("a b/c"), "a%20b%2Fc");
    }
}
