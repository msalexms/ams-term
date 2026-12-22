//! SSH session transport, PTY bridge, and [`SessionSpawner`] implementation.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use ams_core::jobs::posix_command;
use ams_core::{
    AuthMethod, ExecRequest, Job, OpenLocalRequest, OpenSshRequest, SessionHandle, SessionSpawner, SessionStatus,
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
    jump_handles: Vec<Arc<russh::client::Handle<SshHandler>>>,
    cmd_tx: mpsc::UnboundedSender<SshCmd>,
    sftp: Arc<SshSftpClient>,
    tunnels: Arc<SshTunnelManager>,
    /// Another terminal's connection: closing this shell leaves it open.
    borrowed: bool,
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
        if self.borrowed {
            return Ok(());
        }
        let _ = self
            .handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        for jump in self.jump_handles.iter().rev() {
            let _ = jump
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
        }
        Ok(())
    }

    fn sftp(&self) -> Option<Arc<dyn ams_core::SftpClient>> {
        Some(self.sftp.clone())
    }

    fn tunnels(&self) -> Option<Arc<dyn TunnelController>> {
        Some(self.tunnels.clone())
    }

    async fn exec_command(&self, command: &str, timeout: Duration) -> anyhow::Result<String> {
        const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
        let handle = self.handle.clone();
        let command_bytes = command.as_bytes().to_vec();
        tokio::time::timeout(timeout, async move {
            let mut channel = handle
                .channel_open_session()
                .await
                .map_err(|err| anyhow::anyhow!("SSH exec channel open failed: {err}"))?;
            channel
                .exec(true, command_bytes)
                .await
                .map_err(|err| anyhow::anyhow!("SSH exec failed: {err}"))?;
            let mut out = Vec::new();
            while let Some(msg) = channel.wait().await {
                match msg {
                    ChannelMsg::Data { data } => {
                        let remaining = MAX_OUTPUT_BYTES.saturating_sub(out.len());
                        if remaining == 0 {
                            break;
                        }
                        let take = remaining.min(data.len());
                        out.extend_from_slice(&data[..take]);
                        if out.len() >= MAX_OUTPUT_BYTES {
                            break;
                        }
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => {}
                }
            }
            let _ = channel.close().await;
            Ok(String::from_utf8_lossy(&out).into_owned())
        })
        .await
        .map_err(|_| anyhow::anyhow!("Background SSH command timed out after {timeout:?}"))?
    }

    async fn open_shell(&self, session: Arc<SessionHandle>) -> anyhow::Result<Arc<dyn SessionTransport>> {
        let (cols, rows) = session.terminal.dimensions();
        let channel = self.handle.channel_open_session().await.map_err(|err| anyhow::anyhow!("The server refused another shell on this connection: {err}"))?;
        channel.request_pty(false, "xterm-256color", cols as u32, rows as u32, 0, 0, &[]).await?;
        channel.request_shell(true).await?;
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SshCmd>();
        answer_from_terminal(&session, &cmd_tx);
        let tunnels = Arc::new(SshTunnelManager::new(session.id.clone(), self.handle.clone()));
        tokio::spawn(async move { drive_shell(channel, cmd_rx, &session).await });
        Ok(Arc::new(SshTransport { handle: self.handle.clone(), jump_handles: Vec::new(), cmd_tx, sftp: self.sftp.clone(), tunnels, borrowed: true }))
    }

    async fn run_exec(&self, req: ExecRequest, job: Arc<Job>) -> anyhow::Result<Option<i32>> {
        let channel = self.handle.channel_open_session().await.map_err(|err| {
            anyhow::anyhow!("The server refused another channel on this connection ({err}). It may be at its MaxSessions limit: stop a job, or run this in the terminal")
        })?;
        channel.exec(true, posix_command(&req.command, req.cwd.as_deref())).await?;
        let (mut read, write) = channel.split();
        // Input goes out while output is read: a command that answers as it reads would block.
        let feed = async {
            if let Some(data) = req.stdin {
                write.data_bytes(data).await?;
            }
            write.eof().await
        };
        tokio::pin!(feed);
        let stopped = job.stopped();
        tokio::pin!(stopped);
        let (mut fed, mut exit_code) = (false, None);
        loop {
            tokio::select! {
                () = &mut stopped => {
                    let _ = write.signal(russh::Sig::TERM).await;
                    let _ = write.close().await;
                    return Ok(None);
                }
                // An error here only means that the command didn't read all its input.
                _ = &mut feed, if !fed => fed = true,
                msg = read.wait() => match msg {
                    Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => job.push(&data),
                    Some(ChannelMsg::ExitStatus { exit_status }) => exit_code = Some(exit_status as i32),
                    Some(ChannelMsg::ExitSignal { signal_name, .. }) => {
                        job.push_line(&format!("[ams-term] The command was ended by signal {signal_name:?}"));
                    }
                    Some(ChannelMsg::Failure) => anyhow::bail!("The server refused to run the command"),
                    Some(ChannelMsg::Close) | None if exit_code.is_none() && self.handle.is_closed() => anyhow::bail!("Connection lost"),
                    Some(ChannelMsg::Close) | None => return Ok(exit_code),
                    _ => {}
                },
            }
        }
    }
}

fn connect_authenticated<'a>(
    req: &'a OpenSshRequest,
    depth: u8,
    x11: crate::x11::Forwarding,
) -> Pin<
    Box<
        dyn Future<
                Output = anyhow::Result<(
                    russh::client::Handle<SshHandler>,
                    Vec<Arc<russh::client::Handle<SshHandler>>>,
                )>,
            > + Send
            + 'a,
    >,
> {
    Box::pin(async move {
        if depth > 3 {
            anyhow::bail!("SSH ProxyJump chain exceeds maximum depth (3)");
        }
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
        let auth_method = req.auth_method.unwrap_or(AuthMethod::Auto);
        let strict_host_key = req.strict_host_key != Some(false);

        let config = Arc::new(russh::client::Config {
            keepalive_interval: Some(Duration::from_secs(20)),
            keepalive_max: 3,
            ..Default::default()
        });
        let handler = SshHandler::new(host.clone(), port, strict_host_key, req.agent_forwarding, x11);

        let (mut handle, mut ancestors) = if let Some(jump_req) = req.jump_resolved.as_deref() {
            let (jump_handle, ancestors) = connect_authenticated(jump_req, depth + 1, Default::default()).await?;
            let jump_arc = Arc::new(jump_handle);
            let channel = match jump_arc
                .channel_open_direct_tcpip(host.clone(), port as u32, "127.0.0.1".to_string(), 0)
                .await
            {
                Ok(ch) => ch,
                Err(err) => {
                    let _ = jump_arc
                        .disconnect(russh::Disconnect::ByApplication, "", "en")
                        .await;
                    for anc in ancestors.iter().rev() {
                        let _ = anc
                            .disconnect(russh::Disconnect::ByApplication, "", "en")
                            .await;
                    }
                    return Err(anyhow::anyhow!(
                        "Failed to open ProxyJump channel to {host}:{port}: {err}"
                    ));
                }
            };
            let handle = match russh::client::connect_stream(config, channel.into_stream(), handler).await
            {
                Ok(h) => h,
                Err(err) => {
                    let _ = jump_arc
                        .disconnect(russh::Disconnect::ByApplication, "", "en")
                        .await;
                    for anc in ancestors.iter().rev() {
                        let _ = anc
                            .disconnect(russh::Disconnect::ByApplication, "", "en")
                            .await;
                    }
                    return Err(anyhow::anyhow!(
                        "Failed to connect to SSH server {username}@{host}:{port} via jump host: {err}"
                    ));
                }
            };
            let mut all_jumps = ancestors;
            all_jumps.push(jump_arc);
            (handle, all_jumps)
        } else {
            let handle = russh::client::connect(config, (host.as_str(), port), handler)
                .await
                .map_err(|err| {
                    anyhow::anyhow!(
                        "Failed to connect to SSH server {username}@{host}:{port}: {err}"
                    )
                })?;
            (handle, Vec::new())
        };

        if let Err(err) =
            authenticate_handle(&mut handle, &username, &host, port, req, auth_method).await
        {
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
            for anc in ancestors.drain(..).rev() {
                let _ = anc
                    .disconnect(russh::Disconnect::ByApplication, "", "en")
                    .await;
            }
            return Err(err);
        }

        Ok((handle, ancestors))
    })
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

    let x11 = crate::x11::Forwarding::default();
    let (handle, jump_handles) = connect_authenticated(req, 0, x11.clone()).await?;

    let mut channel = handle.channel_open_session().await.map_err(|err| {
        anyhow::anyhow!("SSH channel open failed for {username}@{host}:{port}: {err}")
    })?;
    channel
        .request_pty(false, "xterm-256color", cols as u32, rows as u32, 0, 0, &[])
        .await
        .map_err(|err| anyhow::anyhow!("SSH PTY request failed: {err}"))?;
    if req.x11_forwarding {
        // No other request asks for a reply before this one. Wait for its result
        // before starting the shell, so a refused request never enables the bridge.
        match crate::x11::Display::local(&session).await {
            Ok(display) => {
                channel.request_x11(true, false, crate::x11::PROTOCOL, display.request_cookie(), display.screen).await?;
                let accepted = tokio::time::timeout(Duration::from_secs(10), async {
                    loop {
                        match channel.wait().await {
                            Some(ChannelMsg::Success) => break true,
                            Some(ChannelMsg::Failure | ChannelMsg::Eof | ChannelMsg::Close) | None => break false,
                            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => session.feed_output(&data),
                            _ => {}
                        }
                    }
                }).await.unwrap_or(false);
                if accepted {
                    let _ = x11.set(Arc::new(display));
                } else {
                    session.feed_output(b"[ams-term] X11 forwarding unavailable. Check X11Forwarding and xauth on the server.\r\n");
                }
            }
            Err(err) => session.feed_output(format!("[ams-term] X11 disabled: {err}\r\n").as_bytes()),
        }
    }
    if req.agent_forwarding
        && let Err(err) = channel.agent_forward(false).await
    {
        tracing::warn!("SSH agent forwarding request failed: {err}");
    }
    channel
        .request_shell(true)
        .await
        .map_err(|err| anyhow::anyhow!("SSH shell request failed: {err}"))?;

    let handle = Arc::new(handle);
    let sftp = Arc::new(SshSftpClient::new(handle.clone()));
    let tunnels = Arc::new(SshTunnelManager::new(session.id.clone(), handle.clone()));
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SshCmd>();

    let session_for_task = session.clone();
    let handle_for_task = handle.clone();
    let jumps_for_task = jump_handles.clone();
    tokio::spawn(async move {
        drive_shell(channel, cmd_rx, &session_for_task).await;
        let _ = handle_for_task
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        for jump in jumps_for_task.iter().rev() {
            let _ = jump
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
        }
    });

    answer_from_terminal(&session, &cmd_tx);

    Ok(Arc::new(SshTransport {
        handle,
        jump_handles,
        cmd_tx,
        sftp,
        tunnels,
        borrowed: false,
    }))
}

/// Moves bytes between a shell's channel and its terminal until either ends.
async fn drive_shell(channel: russh::Channel<russh::client::Msg>, mut cmd_rx: mpsc::UnboundedReceiver<SshCmd>, session: &SessionHandle) {
    let (mut read_half, write_half) = channel.split();
    let mut exit_code: Option<i32> = None;
    loop {
        tokio::select! {
            msg = read_half.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) => {
                        session.feed_output(&data);
                    }
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        session.feed_output(&data);
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        let code = exit_status as i32;
                        exit_code = Some(code);
                        session.set_status(SessionStatus::Exited(Some(code)));
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) => {
                        session.set_status(SessionStatus::Exited(exit_code));
                        break;
                    }
                    None => {
                        if let Some(code) = exit_code {
                            session.set_status(SessionStatus::Exited(Some(code)));
                        } else {
                            session
                                .set_status(SessionStatus::Error("Connection lost".to_string()));
                        }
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
                            session.set_status(SessionStatus::Error(format!(
                                "Connection lost: {err}"
                            )));
                            break;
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
                        session.set_status(SessionStatus::Exited(exit_code));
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
    session.terminal.set_pty_writer(None);
}

/// Terminal DSR/DA replies and other terminal-generated input go through the same channel as
/// the keys, so they reach the remote shell.
fn answer_from_terminal(session: &SessionHandle, cmd_tx: &mpsc::UnboundedSender<SshCmd>) {
    let pty_tx = cmd_tx.clone();
    session.terminal.set_pty_writer(Some(Arc::new(move |bytes: &[u8]| {
        let _ = pty_tx.send(SshCmd::Write(bytes.to_vec()));
    })));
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
            jump_host: None,
            jump_resolved: None,
            agent_forwarding: false,
            x11_forwarding: false,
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

    /// A server whose commands are `cat` (answers with its input and exits with 3), `quick`, and
    /// `forever`. Its shells repeat what is typed.
    #[derive(Default)]
    struct TestServer {
        input: std::collections::HashMap<russh::ChannelId, Vec<u8>>,
        shells: Vec<russh::ChannelId>,
        closed: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl russh::server::Handler for TestServer {
        type Error = russh::Error;

        async fn auth_none(&mut self, _: &str) -> Result<russh::server::Auth, Self::Error> {
            Ok(russh::server::Auth::Accept)
        }
        async fn channel_open_session(&mut self, _: russh::Channel<russh::server::Msg>, reply: russh::server::ChannelOpenHandle, _: &mut russh::server::Session) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }
        async fn exec_request(&mut self, ch: russh::ChannelId, data: &[u8], s: &mut russh::server::Session) -> Result<(), Self::Error> {
            s.channel_success(ch)?;
            match data {
                b"cat" => drop(self.input.insert(ch, Vec::new())),
                b"forever" => s.data(ch, "tick\n".as_bytes().to_vec())?,
                _ => {
                    s.data(ch, [b"ran ", data].concat())?;
                    s.exit_status_request(ch, 0)?;
                    s.close(ch)?;
                }
            }
            Ok(())
        }
        async fn shell_request(&mut self, ch: russh::ChannelId, s: &mut russh::server::Session) -> Result<(), Self::Error> {
            self.shells.push(ch);
            s.channel_success(ch)?;
            s.data(ch, b"welcome$ ".to_vec())
        }
        async fn data(&mut self, ch: russh::ChannelId, data: &[u8], s: &mut russh::server::Session) -> Result<(), Self::Error> {
            if self.shells.contains(&ch) {
                return s.data(ch, data.to_vec());
            }
            self.input.entry(ch).or_default().extend_from_slice(data);
            Ok(())
        }
        async fn channel_eof(&mut self, ch: russh::ChannelId, s: &mut russh::server::Session) -> Result<(), Self::Error> {
            if let Some(input) = self.input.remove(&ch) {
                s.data(ch, input)?;
                s.exit_status_request(ch, 3)?;
                s.close(ch)?;
            }
            Ok(())
        }
        async fn channel_close(&mut self, _: russh::ChannelId, _: &mut russh::server::Session) -> Result<(), Self::Error> {
            self.closed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    struct TestSpawner(Arc<std::sync::atomic::AtomicUsize>);

    #[async_trait]
    impl SessionSpawner for TestSpawner {
        async fn spawn_local(&self, _: &OpenLocalRequest, _: Arc<SessionHandle>) -> anyhow::Result<Arc<dyn SessionTransport>> {
            unreachable!()
        }
        async fn spawn_ssh(&self, _: &OpenSshRequest, session: Arc<SessionHandle>) -> anyhow::Result<Arc<dyn SessionTransport>> {
            let (ours, theirs) = tokio::io::duplex(1 << 16);
            let key = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[7; 32]);
            let config = russh::server::Config { keys: vec![key.into()], ..Default::default() };
            let server = TestServer { closed: self.0.clone(), ..Default::default() };
            tokio::spawn(async move { russh::server::run_stream(Arc::new(config), theirs, server).await.unwrap().await });
            let mut handle = russh::client::connect_stream(Default::default(), ours, SshHandler::for_tests()).await?;
            assert!(handle.authenticate_none("me").await?.success());
            let handle = Arc::new(handle);
            let (cmd_tx, _) = mpsc::unbounded_channel();
            Ok(Arc::new(SshTransport {
                sftp: Arc::new(SshSftpClient::new(handle.clone())),
                tunnels: Arc::new(SshTunnelManager::new(session.id.clone(), handle.clone())),
                handle,
                jump_handles: Vec::new(),
                cmd_tx,
                borrowed: false,
            }))
        }
    }

    async fn until(what: &str, ok: impl Fn() -> bool) {
        for _ in 0..500 {
            if ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out: {what}");
    }

    #[tokio::test]
    async fn commands_run_in_their_own_channels_and_the_user_can_take_their_terminal() {
        let closed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mgr = ams_core::SessionManager::new(Default::default(), Default::default());
        mgr.set_spawner(Arc::new(TestSpawner(closed.clone())));
        let id = mgr.open_ssh(base_request()).await.unwrap().id.clone();
        let session = mgr.get_session(&id).unwrap();
        let exec = |command: &str, stdin: Option<&str>| {
            let req = ExecRequest { command: command.into(), cwd: None, stdin: stdin.map(|s| s.as_bytes().to_vec()) };
            mgr.start_exec(&session, ams_core::JobKind::Command, command.into(), req).unwrap()
        };
        let secs = Duration::from_secs(5);

        // One that never ends holds up neither the others nor their exit codes. The input is
        // larger than a channel's window.
        let forever = exec("forever", None);
        let big = "0123456789abcdef\n".repeat(20_000);
        let (cat, quick) = (exec("cat", Some(&big)), exec("quick", None));
        cat.wait(0, false, secs).await;
        quick.wait(0, false, secs).await;
        assert_eq!((cat.summary().exit_code, cat.summary().output_seq as usize), (Some(3), big.len()));
        assert_eq!((quick.summary().exit_code, quick.read(0, 1024).text.as_str()), (Some(0), "ran quick"));
        forever.wait(0, true, secs).await;
        assert!(forever.is_running());

        // Stopping it ends its channel, not the connection.
        let before = closed.load(std::sync::atomic::Ordering::SeqCst);
        forever.request_stop();
        forever.wait(0, false, secs).await;
        assert_eq!(forever.summary().status, ams_core::JobStatus::Stopped);
        until("the server sees the channel close", || closed.load(std::sync::atomic::Ordering::SeqCst) > before).await;

        // The terminal that showed them becomes a shell, and the next command opens another.
        let view = mgr.session_ids().into_iter().filter_map(|i| mgr.get_session(&i)).find(|s| s.agent_view().is_some()).unwrap();
        assert!(view.agent_only());
        mgr.take_control(&view.id).await.unwrap();
        assert!(!view.agent_only() && view.agent_view().is_none());
        view.send_user_bytes(b"typed by hand").await.unwrap();
        until("the shell answers", || view.read_screen(40).lines.iter().any(|l| l.contains("welcome$ typed by hand"))).await;
        exec("quick", None).wait(0, false, secs).await;
        assert!(!view.read_screen(40).lines.iter().rev().take(2).any(|l| l.contains("ran quick")));
        assert_eq!(mgr.session_ids().len(), 3);

        // Closing that shell leaves the connection open.
        mgr.close_session(&view.id).await.unwrap();
        let after = exec("quick", None);
        after.wait(0, false, secs).await;
        assert_eq!(after.summary().exit_code, Some(0));
    }
}
