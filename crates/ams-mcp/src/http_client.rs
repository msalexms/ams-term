//! Minimal HTTP/1.1 client over `tokio::net::TcpStream`, built for talking to
//! `ams-term` on `127.0.0.1` without pulling in a full HTTP stack.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub reason: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Case-insensitive header lookup.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

#[derive(Debug)]
pub enum HttpError {
    Connect {
        port: u16,
        source: std::io::Error,
    },
    ConnectTimeout {
        port: u16,
        timeout: Duration,
    },
    RequestTimeout {
        port: u16,
        timeout: Duration,
    },
    Io {
        port: u16,
        source: std::io::Error,
    },
    Protocol {
        port: u16,
        message: String,
    },
}

impl HttpError {
    /// True when the failure means the peer could not be reached or the
    /// connection dropped before a complete response was received.
    pub fn is_connection_error(&self) -> bool {
        matches!(
            self,
            Self::Connect { .. } | Self::ConnectTimeout { .. } | Self::Io { .. }
        )
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect { port, source } => {
                write!(f, "could not connect to 127.0.0.1:{port}: {source}")
            }
            Self::ConnectTimeout { port, timeout } => write!(
                f,
                "timed out connecting to 127.0.0.1:{port} after {} ms",
                timeout.as_millis()
            ),
            Self::RequestTimeout { port, timeout } => write!(
                f,
                "request to 127.0.0.1:{port} timed out after {} ms",
                timeout.as_millis()
            ),
            Self::Io { port, source } => {
                write!(f, "connection to 127.0.0.1:{port} failed: {source}")
            }
            Self::Protocol { port, message } => {
                write!(f, "invalid HTTP response from 127.0.0.1:{port}: {message}")
            }
        }
    }
}

impl std::error::Error for HttpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Connect { source, .. } | Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpClient {
    connect_timeout: Duration,
    request_timeout: Duration,
}

impl HttpClient {
    pub fn new(request_timeout: Duration) -> Self {
        Self {
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout,
        }
    }

    pub fn with_timeouts(connect_timeout: Duration, request_timeout: Duration) -> Self {
        Self {
            connect_timeout,
            request_timeout,
        }
    }

    pub fn request_timeout(&self) -> Duration {
        self.request_timeout
    }

    pub async fn send(
        &self,
        port: u16,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<HttpResponse, HttpError> {
        let path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };

        let mut head = String::new();
        let _ = write!(
            head,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n"
        );
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("host")
                || name.eq_ignore_ascii_case("connection")
                || name.eq_ignore_ascii_case("content-length")
                || name.eq_ignore_ascii_case("transfer-encoding")
            {
                continue;
            }
            if name.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
                return Err(HttpError::Protocol {
                    port,
                    message: format!("invalid header '{name}'"),
                });
            }
            let _ = write!(head, "{name}: {value}\r\n");
        }
        if let Some(bytes) = body {
            let _ = write!(head, "Content-Length: {}\r\n", bytes.len());
        } else if method.eq_ignore_ascii_case("POST")
            || method.eq_ignore_ascii_case("PUT")
            || method.eq_ignore_ascii_case("PATCH")
        {
            head.push_str("Content-Length: 0\r\n");
        }
        head.push_str("\r\n");

        let mut request = head.into_bytes();
        if let Some(bytes) = body {
            request.extend_from_slice(bytes);
        }

        self.exchange(port, method, &request).await
    }

    async fn exchange(
        &self,
        port: u16,
        method: &str,
        request: &[u8],
    ) -> Result<HttpResponse, HttpError> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = match tokio::time::timeout(self.connect_timeout, TcpStream::connect(addr))
            .await
        {
            Ok(Ok(stream)) => stream,
            Ok(Err(source)) => return Err(HttpError::Connect { port, source }),
            Err(_) => {
                return Err(HttpError::ConnectTimeout {
                    port,
                    timeout: self.connect_timeout,
                });
            }
        };

        match tokio::time::timeout(
            self.request_timeout,
            Self::exchange_inner(&mut stream, port, method, request),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(HttpError::RequestTimeout {
                port,
                timeout: self.request_timeout,
            }),
        }
    }

    async fn exchange_inner(
        stream: &mut TcpStream,
        port: u16,
        method: &str,
        request: &[u8],
    ) -> Result<HttpResponse, HttpError> {
        stream
            .write_all(request)
            .await
            .map_err(|source| HttpError::Io { port, source })?;
        stream
            .flush()
            .await
            .map_err(|source| HttpError::Io { port, source })?;

        let mut buffer = Vec::new();
        let mut temp = [0u8; 8192];

        let header_end = loop {
            if let Some(pos) = find_subslice(&buffer, b"\r\n\r\n") {
                break pos;
            }
            let read = stream
                .read(&mut temp)
                .await
                .map_err(|source| HttpError::Io { port, source })?;
            if read == 0 {
                return Err(HttpError::Protocol {
                    port,
                    message: "connection closed before response headers completed".to_string(),
                });
            }
            buffer.extend_from_slice(&temp[..read]);
            if buffer.len() > 1024 * 1024 {
                return Err(HttpError::Protocol {
                    port,
                    message: "response headers exceeded 1 MiB".to_string(),
                });
            }
        };

        let (status, reason, headers) = parse_response_head(&buffer[..header_end], port)?;
        let mut rest = buffer[header_end + 4..].to_vec();

        let body_is_empty = method.eq_ignore_ascii_case("HEAD")
            || status == 204
            || status == 304
            || (100..200).contains(&status);

        let body = if body_is_empty {
            Vec::new()
        } else if is_chunked(&headers) {
            loop {
                match decode_chunked(&rest) {
                    Ok(Some((body, _consumed))) => break body,
                    Ok(None) => {
                        let read = stream
                            .read(&mut temp)
                            .await
                            .map_err(|source| HttpError::Io { port, source })?;
                        if read == 0 {
                            return Err(HttpError::Protocol {
                                port,
                                message: "unexpected EOF in chunked response body".to_string(),
                            });
                        }
                        rest.extend_from_slice(&temp[..read]);
                    }
                    Err(message) => return Err(HttpError::Protocol { port, message }),
                }
            }
        } else if let Some(length) = parse_content_length(&headers, port)? {
            while rest.len() < length {
                let read = stream
                    .read(&mut temp)
                    .await
                    .map_err(|source| HttpError::Io { port, source })?;
                if read == 0 {
                    return Err(HttpError::Protocol {
                        port,
                        message: format!(
                            "unexpected EOF: expected {length} body bytes, received {}",
                            rest.len()
                        ),
                    });
                }
                rest.extend_from_slice(&temp[..read]);
            }
            rest.truncate(length);
            rest
        } else {
            loop {
                let read = stream
                    .read(&mut temp)
                    .await
                    .map_err(|source| HttpError::Io { port, source })?;
                if read == 0 {
                    break;
                }
                rest.extend_from_slice(&temp[..read]);
            }
            rest
        };

        Ok(HttpResponse {
            status,
            reason,
            headers,
            body,
        })
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn parse_response_head(
    head: &[u8],
    port: u16,
) -> Result<(u16, String, HashMap<String, String>), HttpError> {
    let text = std::str::from_utf8(head).map_err(|err| HttpError::Protocol {
        port,
        message: format!("response headers are not valid UTF-8: {err}"),
    })?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().ok_or_else(|| HttpError::Protocol {
        port,
        message: "missing HTTP status line".to_string(),
    })?;
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/") {
        return Err(HttpError::Protocol {
            port,
            message: format!("invalid HTTP status line '{status_line}'"),
        });
    }
    let code = parts.next().ok_or_else(|| HttpError::Protocol {
        port,
        message: format!("missing status code in '{status_line}'"),
    })?;
    let status = code.parse::<u16>().map_err(|_| HttpError::Protocol {
        port,
        message: format!("invalid status code '{code}'"),
    })?;
    let reason = parts.next().unwrap_or("").to_string();

    let mut headers: HashMap<String, String> = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        let value = value.trim().to_string();
        headers
            .entry(key)
            .and_modify(|existing| {
                existing.push_str(", ");
                existing.push_str(&value);
            })
            .or_insert(value);
    }
    Ok((status, reason, headers))
}

fn is_chunked(headers: &HashMap<String, String>) -> bool {
    headers
        .get("transfer-encoding")
        .map(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("chunked"))
        })
        .unwrap_or(false)
}

fn parse_content_length(
    headers: &HashMap<String, String>,
    port: u16,
) -> Result<Option<usize>, HttpError> {
    match headers.get("content-length") {
        None => Ok(None),
        Some(value) => value
            .trim()
            .parse::<usize>()
            .map(Some)
            .map_err(|_| HttpError::Protocol {
                port,
                message: format!("invalid Content-Length header '{value}'"),
            }),
    }
}

/// Decode a chunked transfer-encoded body. Returns `Ok(None)` when more bytes
/// are needed to finish decoding.
pub fn decode_chunked(data: &[u8]) -> Result<Option<(Vec<u8>, usize)>, String> {
    let mut pos = 0usize;
    let mut out = Vec::new();

    loop {
        let Some(rel_end) = find_subslice(&data[pos..], b"\r\n") else {
            return Ok(None);
        };
        let line_end = pos + rel_end;
        let line = std::str::from_utf8(&data[pos..line_end])
            .map_err(|_| "invalid UTF-8 in chunk size line".to_string())?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        if size_text.is_empty() {
            return Err("empty chunk size".to_string());
        }
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| format!("invalid chunk size '{size_text}'"))?;
        pos = line_end + 2;

        if size == 0 {
            // Consume optional trailers up to the terminating empty line.
            loop {
                match find_subslice(&data[pos..], b"\r\n") {
                    None => return Ok(None),
                    Some(0) => return Ok(Some((out, pos + 2))),
                    Some(rel) => pos += rel + 2,
                }
            }
        }

        let chunk_end = pos
            .checked_add(size)
            .ok_or_else(|| "chunk size overflow".to_string())?;
        if data.len() < chunk_end.saturating_add(2) {
            return Ok(None);
        }
        out.extend_from_slice(&data[pos..chunk_end]);
        if &data[chunk_end..chunk_end + 2] != b"\r\n" {
            return Err("missing CRLF after chunk data".to_string());
        }
        pos = chunk_end + 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_decoder_handles_partial_input_and_extensions() {
        let encoded = b"5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(decode_chunked(&encoded[..3]).unwrap(), None);
        assert_eq!(decode_chunked(&encoded[..8]).unwrap(), None);
        let (body, consumed) = decode_chunked(encoded).unwrap().unwrap();
        assert_eq!(body, b"hello world");
        assert_eq!(consumed, encoded.len());
    }

    #[test]
    fn parse_response_head_is_case_insensitive() {
        let head = b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nX-Test: a\r\nx-test: b";
        let (status, reason, headers) = parse_response_head(head, 7878).unwrap();
        assert_eq!(status, 201);
        assert_eq!(reason, "Created");
        assert_eq!(headers.get("content-type").map(String::as_str), Some("application/json"));
        assert_eq!(headers.get("x-test").map(String::as_str), Some("a, b"));
    }
}
