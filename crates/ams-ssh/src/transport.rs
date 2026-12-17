//! SSH session transport, PTY bridge, and [`SessionSpawner`] implementation.

use std::sync::Arc;
use std::time::Duration;

use ams_core::{
    AuthMethod, OpenLocalRequest, OpenSshRequest, SessionHandle, SessionSpawner, SessionStatus,
    SessionTransport, TunnelController,
};
use async_trait::async_trait;
use russh::ChannelMsg;
use tokio::sync::mpsc;

use crate::auth::authenticate_handle;
use crate::handler::SshHandler;
use crate::sftp::SshSftpClient;
use crate::tunnel::SshTunnelManager;

enum SshCmd {
    Write(Vec<u8>),
    Resize(u16, u16),
    Close,
}

/// Spawner that handles SSH sessions. Local sessions are handled by the PTY crate.
pub struct SshSpawner;

#[async_trait]
impl SessionSpawner for SshSpawner {
    async fn spawn_local(
        &self,
        _req: &OpenLocalRequest,
        _session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>> {
        anyhow::bail!(
            "SshSpawner cannot spawn local sessions; use a local spawner for local shells"
        )
    }

    async fn spawn_ssh(
        &self,
        req: &OpenSshRequest,
        session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>> {
        spawn_ssh_session(req, session).await
    }
}

/// Live SSH transport backed by a single authenticated `russh` connection.
///
/// The same connection is shared with an [`SshSftpClient`] that opens the SFTP
/// subsystem lazily on first use.
pub struct SshTransport {
    handle: Arc<russh::client::Handle<SshHandler>>,
    cmd_tx: mpsc::UnboundedSender<SshCmd>,
    sftp: Arc<SshSftpClient>,
    tunnels: Arc<SshTunnelManager>,
}

impl SshTransport {
    fn send_cmd(&self, cmd: SshCmd) -> anyhow::Result<()> {
        self.cmd_tx
            .send(cmd)
            .map_err(|_| anyhow::anyhow!("SSH session channel is closed"))
    }
}

impl Drop for SshTransport {
    fn drop(&mut self) {
        // Make sure a dropped/replaced transport never leaks its SSH session or
        // channel task. Non-blocking: the channel task consumes the Close and
        // tears the connection down.
        self.tunnels.shutdown_all();
        let _ = self.cmd_tx.send(SshCmd::Close);
    }
}

#[async_trait]
impl SessionTransport for SshTransport {
    async fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        self.send_cmd(SshCmd::Write(data.to_vec()))
    }

    async fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        self.send_cmd(SshCmd::Resize(cols, rows))
    }

    async fn close(&self) -> anyhow::Result<()> {
        self.tunnels.shutdown_all();
        let _ = self.cmd_tx.send(SshCmd::Close);
        let _ = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        Ok(())
    }

    fn sftp(&self) -> Option<Arc<dyn ams_core::SftpClient>> {
        Some(self.sftp.clone())
    }

    fn tunnels(&self) -> Option<Arc<dyn TunnelController>> {
        Some(self.tunnels.clone())
    }
}

/// Connects to an SSH server, authenticates, opens an interactive PTY shell,
/// and returns a live [`SshTransport`].
pub async fn spawn_ssh_session(
    req: &OpenSshRequest,
    session: Arc<SessionHandle>,
) -> anyhow::Result<Arc<dyn SessionTransport>> {
    let host = req
        .host
        .as_deref()
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .ok_or_else(|| anyhow::anyhow!("SSH host is required"))?
        .to_string();
    let port = req.port.unwrap_or(22);
    let username = req
        .username
        .as_deref()
        .map(str::trim)
        .filter(|username| !username.is_empty())
        .unwrap_or("root")
        .to_string();
    let cols = req.cols.unwrap_or(120).max(2);
    let rows = req.rows.unwrap_or(36).max(2);
    let auth_method = req.auth_method.unwrap_or(AuthMethod::Auto);
    // Host key mismatches are rejected unless the caller explicitly opted out.
    let strict_host_key = req.strict_host_key != Some(false);

    let config = Arc::new(russh::client::Config {
        keepalive_interval: Some(Duration::from_secs(20)),
        keepalive_max: 3,
        ..Default::default()
    });
    let handler = SshHandler::new(host.clone(), port, strict_host_key);
    let mut handle = russh::client::connect(config, (host.as_str(), port), handler)
        .await
        .map_err(|err| {
            anyhow::anyhow!("Failed to connect to SSH server {username}@{host}:{port}: {err}")
        })?;

    if let Err(err) =
        authenticate_handle(&mut handle, &username, &host, port, req, auth_method).await
    {
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        return Err(err);
    }

    let channel = handle.channel_open_session().await.map_err(|err| {
        anyhow::anyhow!("SSH channel open failed for {username}@{host}:{port}: {err}")
    })?;
    channel
        .request_pty(false, "xterm-256color", cols as u32, rows as u32, 0, 0, &[])
        .await
        .map_err(|err| anyhow::anyhow!("SSH PTY request failed: {err}"))?;
    channel
        .request_shell(true)
        .await
        .map_err(|err| anyhow::anyhow!("SSH shell request failed: {err}"))?;

    let handle = Arc::new(handle);
    let sftp = Arc::new(SshSftpClient::new(handle.clone()));
    let tunnels = Arc::new(SshTunnelManager::new(session.id.clone(), handle.clone()));
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SshCmd>();
    let (mut read_half, write_half) = channel.split();

    let session_for_task = session.clone();
    let handle_for_task = handle.clone();
    tokio::spawn(async move {
        let mut cmd_rx = cmd_rx;
        let mut exit_code: Option<i32> = None;
        loop {
            tokio::select! {
                msg = read_half.wait() => {
                    match msg {
                        Some(ChannelMsg::Data { data }) => {
                            session_for_task.feed_output(&data);
                        }
                        Some(ChannelMsg::ExtendedData { data, .. }) => {
                            session_for_task.feed_output(&data);
                        }
                        Some(ChannelMsg::ExitStatus { exit_status }) => {
                            let code = exit_status as i32;
                            exit_code = Some(code);
                            session_for_task.set_status(SessionStatus::Exited(Some(code)));
                        }
                        Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                            session_for_task.set_status(SessionStatus::Exited(exit_code));
                            break;
                        }
                        _ => {}
                    }
                }
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(SshCmd::Write(data)) => {
                            if let Err(err) = write_half.data_bytes(data).await {
                                tracing::warn!("Failed to write to SSH channel: {err}");
                            }
                        }
                        Some(SshCmd::Resize(cols, rows)) => {
                            if let Err(err) = write_half
                                .window_change(cols as u32, rows as u32, 0, 0)
                                .await
                            {
                                tracing::warn!("Failed to resize SSH PTY: {err}");
                            }
                        }
                        Some(SshCmd::Close) => {
                            let _ = write_half.eof().await;
                            let _ = write_half.close().await;
                            session_for_task.set_status(SessionStatus::Exited(exit_code));
                            break;
                        }
                        None => {
                            let _ = write_half.close().await;
                            break;
                        }
                    }
                }
            }
        }
        session_for_task.terminal.set_pty_writer(None);
        let _ = handle_for_task
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
    });

    // Terminal DSR/DA replies and other terminal-generated input go through the
    // same PTY command channel so they reach the remote shell.
    let pty_tx = cmd_tx.clone();
    session
        .terminal
        .set_pty_writer(Some(Arc::new(move |bytes: &[u8]| {
            let _ = pty_tx.send(SshCmd::Write(bytes.to_vec()));
        })));

    Ok(Arc::new(SshTransport {
        handle,
        cmd_tx,
        sftp,
        tunnels,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ams_core::{SessionKind, ShellType};

    fn dummy_session() -> Arc<SessionHandle> {
        SessionHandle::new(
            "ssh-test".to_string(),
            "test".to_string(),
            SessionKind::Ssh {
                host: "localhost".to_string(),
                port: 22,
                username: "root".to_string(),
                saved_id: None,
            },
            ShellType::PosixSsh,
            80,
            24,
            100,
            None,
        )
    }

    fn base_request() -> OpenSshRequest {
        OpenSshRequest {
            saved_id: None,
            host: Some("localhost".to_string()),
            port: Some(22),
            username: Some("root".to_string()),
            password: None,
            key_path: None,
            passphrase: None,
            auth_method: Some(AuthMethod::Auto),
            cols: Some(80),
            rows: Some(24),
            title: None,
            strict_host_key: None,
        }
    }

    #[tokio::test]
    async fn ssh_spawner_rejects_local_sessions() {
        let spawner = SshSpawner;
        let err = spawner
            .spawn_local(&OpenLocalRequest::default(), dummy_session())
            .await
            .err()
            .expect("local spawn must fail");
        let msg = err.to_string();
        assert!(msg.contains("local"), "error: {msg}");
    }

    #[tokio::test]
    async fn spawn_ssh_requires_a_host() {
        let mut req = base_request();
        req.host = Some("   ".to_string());
        let err = spawn_ssh_session(&req, dummy_session())
            .await
            .err()
            .expect("missing host must fail");
        assert!(err.to_string().contains("SSH host is required"));
    }
}
