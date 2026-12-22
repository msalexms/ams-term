use russh::Channel;
use russh::client::{ChannelOpenHandle, Handler, Msg, Session};
use russh::keys::PublicKeyOrCertificate;

use crate::known_hosts::{HostKeyCheck, KnownHostsStore, host_key_verifier};

pub(crate) struct SshHandler {
    host: String,
    port: u16,
    strict_host_key: bool,
    agent_forwarding: bool,
    x11: crate::x11::Forwarding,
    known_hosts: KnownHostsStore,
}

impl SshHandler {
    pub(crate) fn new(
        host: String,
        port: u16,
        strict_host_key: bool,
        agent_forwarding: bool,
        x11: crate::x11::Forwarding,
    ) -> Self {
        Self {
            host,
            port,
            strict_host_key,
            agent_forwarding,
            x11,
            known_hosts: KnownHostsStore::load_default(),
        }
    }

    /// Accepts any server and leaves the user's known hosts alone.
    #[cfg(test)]
    pub(crate) fn for_tests() -> Self {
        Self { host: "test".into(), port: 22, strict_host_key: false, agent_forwarding: false, x11: Default::default(), known_hosts: KnownHostsStore::in_memory() }
    }
}

impl Handler for SshHandler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = server_public_key.public_key();
        if let Some(verifier) = host_key_verifier() {
            let check = self
                .known_hosts
                .check_host_key(&self.host, self.port, &key)?;
            match check {
                HostKeyCheck::Trusted => Ok(true),
                HostKeyCheck::Unknown(prompt) => {
                    if verifier(prompt).await {
                        if let Err(err) =
                            self.known_hosts.trust_host_key(&self.host, self.port, &key)
                        {
                            tracing::warn!(
                                "Failed to persist trusted host key for {}:{}: {err}",
                                self.host,
                                self.port
                            );
                        }
                        Ok(true)
                    } else {
                        anyhow::bail!(
                            "SSH host key rejected by user for {}:{}",
                            self.host,
                            self.port
                        );
                    }
                }
                HostKeyCheck::Mismatch(prompt) => {
                    if !self.strict_host_key {
                        tracing::warn!(
                            "SSH host key mismatch for {}:{} ({}); allowing because strict_host_key is disabled.",
                            self.host,
                            self.port,
                            prompt.fingerprint
                        );
                        return Ok(true);
                    }
                    if verifier(prompt).await {
                        self.known_hosts
                            .trust_host_key(&self.host, self.port, &key)?;
                        Ok(true)
                    } else {
                        anyhow::bail!(
                            "Host key verification failed for {}:{} (possible man-in-the-middle attack)",
                            self.host,
                            self.port
                        );
                    }
                }
            }
        } else {
            self.known_hosts
                .verify_host_key(&self.host, self.port, &key, self.strict_host_key)?;
            Ok(true)
        }
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: Channel<Msg>,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(display) = self.x11.get().cloned() else { return Ok(()) };
        reply.accept().await;
        tokio::spawn(async move {
            if let Err(err) = display.bridge(channel.into_stream()).await {
                tracing::debug!("X11 forwarding ended: {err}");
            }
        });
        Ok(())
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.agent_forwarding {
            // Dropping `reply` without accepting declines the agent forwarding channel.
            return Ok(());
        }
        reply.accept().await;
        tokio::spawn(bridge_agent_forward(channel));
        Ok(())
    }
}

async fn bridge_agent_forward(channel: Channel<Msg>) {
    #[cfg(windows)]
    {
        use std::time::Duration;
        use tokio::net::windows::named_pipe::ClientOptions;

        let pipe_name = r"\\.\pipe\openssh-ssh-agent";
        let mut pipe = None;
        for attempt in 0..5 {
            match ClientOptions::new().open(pipe_name) {
                Ok(client) => {
                    pipe = Some(client);
                    break;
                }
                Err(err) if err.raw_os_error() == Some(231) && attempt < 4 => {
                    // ERROR_PIPE_BUSY: wait briefly and retry.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(err) => {
                    tracing::warn!("SSH agent forwarding failed to open {pipe_name}: {err}");
                    return;
                }
            }
        }
        let Some(mut pipe) = pipe else {
            return;
        };
        let mut stream = channel.into_stream();
        if let Err(err) = tokio::io::copy_bidirectional(&mut stream, &mut pipe).await {
            tracing::debug!("SSH agent forwarding stream ended: {err}");
        }
    }

    #[cfg(unix)]
    {
        let Ok(sock) = std::env::var("SSH_AUTH_SOCK") else {
            tracing::warn!("SSH agent forwarding requested, but SSH_AUTH_SOCK is not set");
            return;
        };
        match tokio::net::UnixStream::connect(&sock).await {
            Ok(mut unix_stream) => {
                let mut stream = channel.into_stream();
                if let Err(err) = tokio::io::copy_bidirectional(&mut stream, &mut unix_stream).await
                {
                    tracing::debug!("SSH agent forwarding stream ended: {err}");
                }
            }
            Err(err) => {
                tracing::warn!("SSH agent forwarding failed to connect to {sock}: {err}");
            }
        }
    }
}
