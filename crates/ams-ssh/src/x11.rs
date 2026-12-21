//! Trusted X11 forwarding (RFC 4254 §6.3). The SSH peer only sees a per-connection
//! substitute cookie. Authenticate the setup packet before contacting the local display.
use std::net::Ipv4Addr;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use ams_core::SessionHandle;
use anyhow::{Context, ensure};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

pub(crate) const PROTOCOL: &str = "MIT-MAGIC-COOKIE-1";
pub(crate) type Forwarding = Arc<OnceLock<Arc<Display>>>;

pub(crate) struct Display {
    port: u16,
    pub screen: u32,
    substitute: [u8; 16],
    local: Option<[u8; 16]>,
    session: Weak<SessionHandle>,
}

fn parse_display(value: &str) -> anyhow::Result<(u16, u32)> {
    let (host, suffix) = value.trim().split_once(':').context("Expected a local DISPLAY such as :0.0")?;
    ensure!(matches!(host, "" | "localhost" | "127.0.0.1"), "X11 requires a local DISPLAY, e.g. localhost:0.0");
    let (number, screen) = suffix.split_once('.').unwrap_or((suffix, "0"));
    let number: u16 = number.parse().context("Invalid X11 display number")?;
    ensure!(number <= u16::MAX - 6000, "X11 display number out of range");
    Ok((number, screen.parse().context("Invalid X11 screen number")?))
}

fn authority_cookie(mut data: &[u8], number: u16, hostname: &str) -> anyhow::Result<Option<[u8; 16]>> {
    fn word(data: &mut &[u8]) -> anyhow::Result<u16> {
        let bytes = data.split_off(..2).context("Truncated Xauthority record")?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }
    fn field<'a>(data: &mut &'a [u8]) -> anyhow::Result<&'a [u8]> {
        let len = word(data)? as usize;
        data.split_off(..len).context("Truncated Xauthority field")
    }
    let display = number.to_string();
    while !data.is_empty() {
        let family = word(&mut data)?;
        let address = field(&mut data)?;
        let id = field(&mut data)?;
        let name = field(&mut data)?;
        let cookie = field(&mut data)?;
        let local = match family {
            0 => address == Ipv4Addr::LOCALHOST.octets(),
            256 => address.is_empty() || address.eq_ignore_ascii_case(hostname.as_bytes()),
            65535 => true,
            _ => false,
        };
        if local && (id.is_empty() || id == display.as_bytes()) && name == PROTOCOL.as_bytes() {
            return Ok(Some(cookie.try_into().context("Invalid X11 cookie length")?));
        }
    }
    Ok(None)
}

impl Display {
    pub async fn local(session: &Arc<SessionHandle>) -> anyhow::Result<Self> {
        let (number, screen) = parse_display(&std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into()))?;
        let explicit = std::env::var_os("XAUTHORITY");
        let path = explicit.as_ref().map(std::path::PathBuf::from)
            .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().join(".Xauthority")));
        let local = if let Some(path) = path {
            match tokio::fs::read(path).await {
                Ok(data) => authority_cookie(&data, number, &std::env::var("COMPUTERNAME").unwrap_or_default())?,
                Err(e) if explicit.is_none() && e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e).context("Cannot read the local Xauthority file"),
            }
        } else { None };
        ensure!(explicit.is_none() || local.is_some(), "No matching X11 cookie in XAUTHORITY");
        let mut substitute = [0; 16];
        getrandom::fill(&mut substitute).map_err(|_| anyhow::anyhow!("Cannot create X11 session cookie"))?;
        Ok(Self { port: 6000 + number, screen, substitute, local, session: Arc::downgrade(session) })
    }

    pub fn request_cookie(&self) -> String {
        format!("{:032x}", u128::from_be_bytes(self.substitute))
    }

    async fn setup(&self, remote: &mut (impl AsyncRead + Unpin)) -> anyhow::Result<Vec<u8>> {
        let mut packet = vec![0; 48];
        remote.read_exact(&mut packet[..12]).await?;
        let decode = match packet[0] {
            b'l' => u16::from_le_bytes,
            b'B' => u16::from_be_bytes,
            _ => anyhow::bail!("Invalid X11 byte order"),
        };
        let word = |i: usize| decode([packet[i], packet[i + 1]]);
        ensure!(word(2) == 11 && word(4) == 0 && word(6) == 18 && word(8) == 16, "Invalid X11 setup header");
        // The 18-byte protocol name is padded to a four-byte boundary.
        remote.read_exact(&mut packet[12..]).await?;
        ensure!(&packet[12..30] == PROTOCOL.as_bytes() && bool::from(packet[32..].ct_eq(&self.substitute)), "Invalid X11 authorization");
        if let Some(cookie) = self.local {
            packet[32..].copy_from_slice(&cookie);
        } else {
            // A Windows X server can authorize local connections by host instead.
            packet[6..10].fill(0);
            packet.truncate(12);
        }
        Ok(packet)
    }

    pub async fn bridge(&self, mut remote: impl AsyncRead + AsyncWrite + Unpin) -> anyhow::Result<()> {
        let setup = timeout(Duration::from_secs(10), self.setup(&mut remote)).await??;
        let mut local = match timeout(Duration::from_secs(5), TcpStream::connect((Ipv4Addr::LOCALHOST, self.port))).await {
            Ok(Ok(stream)) => stream,
            _ => {
                if let Some(session) = self.session.upgrade() {
                    session.feed_output(format!("\r\n[ams-term] X11: start a local X server on 127.0.0.1:{} or check DISPLAY.\r\n", self.port).as_bytes());
                }
                anyhow::bail!("Local X server is unavailable");
            }
        };
        local.set_nodelay(true)?;
        local.write_all(&setup).await?;
        tokio::io::copy_bidirectional(&mut remote, &mut local).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_stays_local() {
        assert_eq!(parse_display(":0").unwrap(), (0, 0));
        assert_eq!(parse_display("localhost:2.1").unwrap(), (2, 1));
        assert!(parse_display("example.com:0").is_err());
        assert!(parse_display(":65535").is_err());
    }

    #[test]
    fn authority_matches_the_local_display_only() {
        let mut record = vec![1, 0];
        for field in [b"my-pc".as_slice(), b"2", PROTOCOL.as_bytes(), &[5; 16]] {
            record.extend((field.len() as u16).to_be_bytes());
            record.extend(field);
        }
        assert_eq!(authority_cookie(&record, 2, "MY-PC").unwrap(), Some([5; 16]));
        assert_eq!(authority_cookie(&record, 0, "MY-PC").unwrap(), None);
        assert_eq!(authority_cookie(&record, 2, "other").unwrap(), None);
        record.pop();
        assert!(authority_cookie(&record, 2, "MY-PC").is_err());
    }

    #[tokio::test]
    async fn forwards_fragmented_setup_and_traffic_in_both_directions() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let display = Display {
            port: listener.local_addr().unwrap().port(), screen: 0, substitute: [1; 16],
            local: Some([2; 16]), session: Weak::new(),
        };
        assert_eq!(display.request_cookie(), "01".repeat(16));
        let (mut app, remote) = tokio::io::duplex(8);
        let bridge = async { display.bridge(remote).await.unwrap() };
        let client = async {
            app.write_all(&[b'l', 0, 11, 0, 0, 0, 18, 0, 16, 0, 0, 0]).await.unwrap();
            app.write_all(PROTOCOL.as_bytes()).await.unwrap();
            app.write_all(&[0, 0]).await.unwrap();
            app.write_all(&[1; 16]).await.unwrap();
            app.write_all(b"ping").await.unwrap();
            let mut reply = [0; 4];
            app.read_exact(&mut reply).await.unwrap();
            assert_eq!(&reply, b"pong");
            app.shutdown().await.unwrap();
        };
        let server = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut data = [0; 52];
            socket.read_exact(&mut data).await.unwrap();
            assert_eq!(&data[32..48], &[2; 16]);
            assert_eq!(&data[48..], b"ping");
            socket.write_all(b"pong").await.unwrap();
            socket.shutdown().await.unwrap();
        };
        timeout(Duration::from_secs(5), async { tokio::join!(bridge, client, server) }).await.unwrap();
    }

    #[tokio::test]
    async fn setup_checks_cookie_rewrites_authorization_and_preserves_following_messages() {
        for order in [b'l', b'B'] {
            let mut display = Display { port: 6000, screen: 0, substitute: [1; 16], local: Some([2; 16]), session: Weak::new() };
            let mut packet = vec![order, 0];
            for n in [11u16, 0, 18, 16, 0] {
                packet.extend(if order == b'l' { n.to_le_bytes() } else { n.to_be_bytes() });
            }
            packet.extend(PROTOCOL.as_bytes());
            packet.extend([0, 0]);
            packet.extend([1; 16]);
            packet.extend(b"next");
            let mut input = packet.as_slice();
            let out = display.setup(&mut input).await.unwrap();
            assert_eq!(&out[32..], &[2; 16]);
            assert_eq!(input, b"next");
            display.local = None;
            let out = display.setup(&mut packet.as_slice()).await.unwrap();
            assert_eq!(out.len(), 12);
            assert_eq!(&out[6..10], &[0; 4]);
            packet[47] = 3;
            assert!(display.setup(&mut packet.as_slice()).await.is_err());
            packet[6] = 255;
            assert!(display.setup(&mut packet.as_slice()).await.is_err());
        }
    }
}
