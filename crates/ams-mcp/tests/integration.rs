use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::time::{sleep, timeout};

use ams_mcp::http_client::{HttpClient, HttpError};
use ams_mcp::mcp::{EndpointConfig, OFFLINE_ERROR_MESSAGE, run_stdio_bridge};

async fn read_http_request(stream: &mut TcpStream) -> (String, Vec<u8>) {
    let mut buf = Vec::new();
    let mut temp = [0u8; 4096];

    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos;
        }
        let read = stream.read(&mut temp).await.unwrap();
        assert!(read > 0, "connection closed before request headers completed");
        buf.extend_from_slice(&temp[..read]);
    };

    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut body = buf[header_end + 4..].to_vec();
    let content_length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);

    while body.len() < content_length {
        let read = stream.read(&mut temp).await.unwrap();
        if read == 0 {
            break;
        }
        body.extend_from_slice(&temp[..read]);
    }
    body.truncate(content_length);
    (head, body)
}

#[tokio::test]
async fn parses_content_length_and_chunked_http_responses() {
    let client = HttpClient::with_timeouts(Duration::from_millis(500), Duration::from_secs(5));

    // Content-Length response.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let body = r#"{"status":"ok"}"#;
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (head, _) = read_http_request(&mut stream).await;
        assert!(head.starts_with("GET /health HTTP/1.1\r\n"));
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });

    let response = client.send(port, "GET", "/health", &[], None).await.unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.reason, "OK");
    assert_eq!(response.header("Content-Type"), Some("application/json"));
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.body_text(), body);
    server.await.unwrap();

    // Chunked response, written incrementally to exercise the decoder.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let chunked_body = r#"{"jsonrpc":"2.0","id":7,"result":{"chunks":3}}"#;
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (head, _) = read_http_request(&mut stream).await;
        assert!(head.starts_with("GET /chunked HTTP/1.1\r\n"));

        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();

        let chunks: Vec<&[u8]> = chunked_body.as_bytes().chunks(7).collect();
        for chunk in chunks {
            let size_line = format!("{:x};ext=1\r\n", chunk.len());
            stream.write_all(size_line.as_bytes()).await.unwrap();
            let split = chunk.len() / 2;
            stream.write_all(&chunk[..split]).await.unwrap();
            stream.flush().await.unwrap();
            sleep(Duration::from_millis(5)).await;
            stream.write_all(&chunk[split..]).await.unwrap();
            stream.write_all(b"\r\n").await.unwrap();
            stream.flush().await.unwrap();
            sleep(Duration::from_millis(5)).await;
        }
        stream.write_all(b"0\r\n\r\n").await.unwrap();
    });

    let response = client.send(port, "GET", "/chunked", &[], None).await.unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.header("transfer-encoding"), Some("chunked"));
    assert_eq!(response.body_text(), chunked_body);
    server.await.unwrap();
}

#[tokio::test]
async fn forwards_jsonrpc_to_mock_http_server_and_returns_error_when_offline() {
    // --- Roundtrip forwarding through a mock `POST /mcp` server ---
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Arc::new(Mutex::new(Vec::new()));

    let captured_for_server = captured.clone();
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (head, body) = read_http_request(&mut stream).await;
            captured_for_server
                .lock()
                .unwrap()
                .push((head, body.clone()));

            let message: Value = serde_json::from_slice(&body).unwrap();
            let response = match message.get("id") {
                Some(id) if !id.is_null() => {
                    let method = message.get("method").cloned().unwrap_or(Value::Null);
                    let payload = serde_json::to_string(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "echo": method }
                    }))
                    .unwrap();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        payload.len(),
                        payload
                    )
                    .into_bytes()
                }
                _ => b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec(),
            };
            stream.write_all(&response).await.unwrap();
        }
    });

    let (mut to_bridge, bridge_reader) = tokio::io::duplex(16 * 1024);
    let (bridge_writer, from_bridge) = tokio::io::duplex(16 * 1024);
    let config = EndpointConfig {
        port_override: Some(port),
        token_override: Some("secret-token".to_string()),
    };
    let client = HttpClient::with_timeouts(Duration::from_millis(500), Duration::from_secs(5));
    let bridge = tokio::spawn(run_stdio_bridge(
        bridge_reader,
        bridge_writer,
        config,
        client,
    ));

    to_bridge
        .write_all(
            concat!(
                "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
                "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
                "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    drop(to_bridge);

    let mut reader = BufReader::new(from_bridge);
    let mut line1 = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut line1))
        .await
        .unwrap()
        .unwrap();
    assert!(read > 0);
    let mut line2 = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut line2))
        .await
        .unwrap()
        .unwrap();
    assert!(read > 0);

    // Responses may now arrive in any order (requests are dispatched
    // concurrently), so match them by id rather than by arrival order.
    let mut responses = vec![
        serde_json::from_str::<Value>(line1.trim()).unwrap(),
        serde_json::from_str::<Value>(line2.trim()).unwrap(),
    ];
    responses.sort_by_key(|r| r["id"].as_i64().unwrap_or(0));
    assert_eq!(responses[0]["jsonrpc"], "2.0");
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["echo"], "initialize");
    assert_eq!(responses[1]["jsonrpc"], "2.0");
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"]["echo"], "tools/list");
    assert_eq!(line1.trim_end().lines().count(), 1);
    assert_eq!(line2.trim_end().lines().count(), 1);

    let mut trailing = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut trailing))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read, 0, "notification must not produce stdout output");
    timeout(Duration::from_secs(5), bridge)
        .await
        .unwrap()
        .expect("bridge task panicked")
        .unwrap();
    server.await.unwrap();

    let captured = captured.lock().unwrap();
    assert_eq!(captured.len(), 3);
    for (head, _) in captured.iter() {
        let lower = head.to_ascii_lowercase();
        assert!(head.starts_with("POST /mcp HTTP/1.1\r\n"));
        assert!(lower.contains("content-type: application/json"));
        assert!(lower.contains("authorization: bearer secret-token"));
    }
    let mut methods: Vec<String> = captured
        .iter()
        .map(|(_, body)| {
            let value: Value = serde_json::from_slice(body).unwrap();
            value["method"].as_str().unwrap_or_default().to_string()
        })
        .collect();
    methods.sort();
    assert_eq!(methods, vec!["initialize", "notifications/initialized", "tools/list"]);
    drop(captured);

    // --- Offline ams-term yields a clean JSON-RPC error response ---
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);

    let (mut to_bridge, bridge_reader) = tokio::io::duplex(16 * 1024);
    let (bridge_writer, from_bridge) = tokio::io::duplex(16 * 1024);
    let config = EndpointConfig {
        port_override: Some(dead_port),
        token_override: None,
    };
    let client = HttpClient::with_timeouts(Duration::from_millis(300), Duration::from_secs(2));
    let bridge = tokio::spawn(run_stdio_bridge(
        bridge_reader,
        bridge_writer,
        config,
        client,
    ));

    to_bridge
        .write_all(
            concat!(
                "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
                "{\"jsonrpc\":\"2.0\",\"id\":42,\"method\":\"tools/list\"}\n",
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    drop(to_bridge);

    let mut reader = BufReader::new(from_bridge);
    let mut line = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert!(read > 0);
    let response: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], 42);
    assert_eq!(response["error"]["code"], -32001);
    assert_eq!(response["error"]["message"], OFFLINE_ERROR_MESSAGE);

    let mut trailing = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut trailing))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read, 0, "offline notification must not produce stdout output");
    timeout(Duration::from_secs(5), bridge)
        .await
        .unwrap()
        .expect("bridge task panicked")
        .unwrap();
}

fn json_http_response(body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .into_bytes()
}

#[tokio::test]
async fn cli_status_sessions_and_exec_work_against_mock_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        // 1. status -> GET /health
        let (mut stream, _) = listener.accept().await.unwrap();
        let (head, _) = read_http_request(&mut stream).await;
        assert!(head.starts_with("GET /health HTTP/1.1\r\n"));
        assert!(
            head.to_ascii_lowercase()
                .contains("authorization: bearer tok123")
        );
        let health = json!({
            "status": "ok",
            "pid": 123,
            "version": "0.1.0",
            "active_sessions": 1
        });
        stream
            .write_all(&json_http_response(&health.to_string()))
            .await
            .unwrap();

        // 2. sessions -> GET /api/v1/sessions
        let (mut stream, _) = listener.accept().await.unwrap();
        let (head, _) = read_http_request(&mut stream).await;
        assert!(head.starts_with("GET /api/v1/sessions HTTP/1.1\r\n"));
        let sessions = json!({
            "sessions": [{
                "id": "sess-1",
                "title": "PowerShell",
                "shell_type": "powershell",
                "status": {"state": "connected"},
                "cols": 120,
                "rows": 36
            }]
        });
        stream
            .write_all(&json_http_response(&sessions.to_string()))
            .await
            .unwrap();

        // 3. exec -> POST /api/v1/sessions/sess-1/exec
        let (mut stream, _) = listener.accept().await.unwrap();
        let (head, body) = read_http_request(&mut stream).await;
        assert!(head.starts_with("POST /api/v1/sessions/sess-1/exec HTTP/1.1\r\n"));
        assert!(
            head.to_ascii_lowercase()
                .contains("authorization: bearer tok123")
        );
        let request: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(request["command"], "echo hi");
        assert_eq!(request["timeout_ms"], 1234);
        let result = json!({
            "command": "echo hi",
            "output": "hi\r\n",
            "exit_code": 7,
            "timed_out": false,
            "truncated": false,
            "duration_ms": 3,
            "next_seq": 1
        });
        stream
            .write_all(&json_http_response(&result.to_string()))
            .await
            .unwrap();
    });

    let bin = env!("CARGO_BIN_EXE_ams-term-mcp");
    let port_arg = port.to_string();

    let status = Command::new(bin)
        .args(["--port", &port_arg, "--token", "tok123", "status"])
        .output()
        .await
        .unwrap();
    assert!(status.status.success());
    let status_stdout = String::from_utf8_lossy(&status.stdout);
    assert!(status_stdout.contains("ams-term is running"));
    assert!(status_stdout.contains("active sessions: 1"));

    let sessions = Command::new(bin)
        .args(["--port", &port_arg, "--token", "tok123", "sessions"])
        .output()
        .await
        .unwrap();
    assert!(sessions.status.success());
    let sessions_stdout = String::from_utf8_lossy(&sessions.stdout);
    assert!(sessions_stdout.contains("sess-1"));
    assert!(sessions_stdout.contains("PowerShell"));
    assert!(sessions_stdout.contains("connected"));
    assert!(sessions_stdout.contains("120x36"));

    let exec = Command::new(bin)
        .args([
            "--port",
            &port_arg,
            "--token",
            "tok123",
            "exec",
            "--timeout-ms",
            "1234",
            "sess-1",
            "echo",
            "hi",
        ])
        .output()
        .await
        .unwrap();
    assert_eq!(exec.status.code(), Some(7));
    let exec_stdout = String::from_utf8_lossy(&exec.stdout);
    assert!(exec_stdout.contains("hi"));

    server.await.unwrap();
}

#[tokio::test]
async fn stdio_bridge_dispatches_ping_while_slow_request_in_flight() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    // Mock server: `run_command` responses are delayed 800ms, everything else
    // (e.g. `ping`) responds immediately. Each connection is handled in its own
    // task so a slow request does not block the mock from answering others.
    let server = tokio::spawn(async move {
        loop {
            let (mut stream, _) = match listener.accept().await {
                Ok(pair) => pair,
                Err(_) => break,
            };
            tokio::spawn(async move {
                let (head, body) = read_http_request(&mut stream).await;
                assert!(head.starts_with("POST /mcp HTTP/1.1\r\n"));
                let message: Value = serde_json::from_slice(&body).unwrap();
                let method = message["method"].as_str().unwrap_or_default().to_string();
                if method == "run_command" {
                    sleep(Duration::from_millis(800)).await;
                }
                let id = message.get("id").cloned().unwrap_or(Value::Null);
                let payload = serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "echo": method }
                }))
                .unwrap();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            });
        }
    });

    let (mut to_bridge, bridge_reader) = tokio::io::duplex(16 * 1024);
    let (bridge_writer, from_bridge) = tokio::io::duplex(16 * 1024);
    let config = EndpointConfig {
        port_override: Some(port),
        token_override: None,
    };
    let client = HttpClient::with_timeouts(Duration::from_millis(500), Duration::from_secs(5));
    let bridge = tokio::spawn(run_stdio_bridge(bridge_reader, bridge_writer, config, client));

    // Slow request first, then a fast `ping`.
    to_bridge
        .write_all(
            concat!(
                "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"run_command\"}\n",
                "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    drop(to_bridge);

    let mut reader = BufReader::new(from_bridge);

    // The `ping` response must arrive while `run_command` is still in flight.
    let started = std::time::Instant::now();
    let mut line = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert!(read > 0);
    let first: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(
        first["id"], 2,
        "ping must be answered while run_command is still in flight"
    );
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "ping was blocked behind the slow request"
    );

    // The slow response arrives afterwards.
    let mut line2 = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut line2))
        .await
        .unwrap()
        .unwrap();
    assert!(read > 0);
    let second: Value = serde_json::from_str(line2.trim()).unwrap();
    assert_eq!(second["id"], 1);

    // EOF drains cleanly with no extra output.
    let mut trailing = String::new();
    let read = timeout(Duration::from_secs(5), reader.read_line(&mut trailing))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read, 0);
    timeout(Duration::from_secs(5), bridge)
        .await
        .unwrap()
        .expect("bridge task panicked")
        .unwrap();
    server.abort();
}

#[tokio::test]
async fn rejects_oversized_content_length() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let (head, _) = read_http_request(&mut stream).await;
        assert!(head.starts_with("GET /big HTTP/1.1\r\n"));
        // Advertise a Content-Length far beyond the client's body cap.
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
    });

    let client = HttpClient::with_timeouts(Duration::from_millis(500), Duration::from_secs(5));
    let err = client.send(port, "GET", "/big", &[], None).await.unwrap_err();
    assert!(matches!(err, HttpError::Protocol { .. }));
    server.await.unwrap();
}
