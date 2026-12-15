//! Local port-forwarding (`ssh -L`) tunnels multiplexed over an authenticated SSH handle.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use ams_core::{SessionId, TunnelController, TunnelInfo};
use async_trait::async_trait;
use parking_lot::Mutex;
use russh::client::Handle;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::handler::SshHandler;

struct TunnelEntry {
    local_bind: String,
    local_port: u16,
    remote_host: String,
    remote_port: u16,
    active_connections: Arc<AtomicUsize>,
    bytes_transferred: Arc<AtomicU64>,
    accept_task: JoinHandle<()>,
}

impl TunnelEntry {
    fn info(&self, id: &str, session_id: &str) -> TunnelInfo {
        TunnelInfo {
            id: id.to_string(),
            session_id: session_id.to_string(),
            local_bind: self.local_bind.clone(),
            local_port: self.local_port,
            remote_host: self.remote_host.clone(),
            remote_port: self.remote_port,
            active_connections: self.active_connections.load(Ordering::Relaxed),
            bytes_transferred: self.bytes_transferred.load(Ordering::Relaxed),
        }
    }
}

pub struct SshTunnelManager {
    session_id: SessionId,
    handle: Arc<Handle<SshHandler>>,
    tunnels: Mutex<HashMap<String, TunnelEntry>>,
    next_id: AtomicU64,
}

impl SshTunnelManager {
    pub(crate) fn new(session_id: SessionId, handle: Arc<Handle<SshHandler>>) -> Self {
        Self {
            session_id,
            handle,
            tunnels: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Aborts every active local listener. Existing per-connection tasks wind down on their own.
    pub fn shutdown_all(&self) {
        let entries: Vec<TunnelEntry> = self.tunnels.lock().drain().map(|(_, e)| e).collect();
        for entry in entries {
            entry.accept_task.abort();
        }
    }
}

#[async_trait]
impl TunnelController for SshTunnelManager {
    async fn start_local_forward(
        &self,
        local_bind: &str,
        local_port: u16,
        remote_host: &str,
        remote_port: u16,
    ) -> anyhow::Result<TunnelInfo> {
        let listener = TcpListener::bind((local_bind, local_port))
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "Failed to bind local tunnel listener on {local_bind}:{local_port}: {err}"
                )
            })?;
        let actual_port = listener
            .local_addr()
            .map_err(|err| anyhow::anyhow!("Failed to resolve local tunnel address: {err}"))?
            .port();

        let id = format!(
            "tunnel-{}-{}",
            self.session_id,
            self.next_id.fetch_add(1, Ordering::Relaxed)
        );
        let active_connections = Arc::new(AtomicUsize::new(0));
        let bytes_transferred = Arc::new(AtomicU64::new(0));

        let handle = self.handle.clone();
        let remote_host_owned = remote_host.to_string();
        let active_for_task = active_connections.clone();
        let bytes_for_task = bytes_transferred.clone();
        let id_for_task = id.clone();
        let local_bind_for_task = local_bind.to_string();

        let accept_task = tokio::spawn(async move {
            loop {
                let (mut tcp_stream, peer_addr) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(err) => {
                        tracing::warn!(
                            "Tunnel {id_for_task} accept failed on {local_bind_for_task}:{actual_port}: {err}"
                        );
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                };

                let handle = handle.clone();
                let remote_host = remote_host_owned.clone();
                let active = active_for_task.clone();
                let bytes = bytes_for_task.clone();
                tokio::spawn(async move {
                    active.fetch_add(1, Ordering::Relaxed);
                    let result = async {
                        let channel = handle
                            .channel_open_direct_tcpip(
                                &remote_host,
                                remote_port as u32,
                                peer_addr.ip().to_string(),
                                peer_addr.port() as u32,
                            )
                            .await
                            .map_err(|err| {
                                anyhow::anyhow!(
                                    "Failed to open direct-tcpip channel to {remote_host}:{remote_port}: {err}"
                                )
                            })?;
                        let mut ssh_stream = channel.into_stream();
                        tokio::io::copy_bidirectional(&mut tcp_stream, &mut ssh_stream)
                            .await
                            .map_err(|err| {
                                anyhow::anyhow!(
                                    "Tunnel copy to {remote_host}:{remote_port} failed: {err}"
                                )
                            })
                    }
                    .await;

                    match result {
                        Ok((tx, rx)) => {
                            bytes.fetch_add(tx + rx, Ordering::Relaxed);
                        }
                        Err(err) => {
                            tracing::warn!("Tunnel connection error: {err}");
                        }
                    }
                    active.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });

        let entry = TunnelEntry {
            local_bind: local_bind.to_string(),
            local_port: actual_port,
            remote_host: remote_host.to_string(),
            remote_port,
            active_connections,
            bytes_transferred,
            accept_task,
        };
        let info = entry.info(&id, &self.session_id);
        self.tunnels.lock().insert(id, entry);
        Ok(info)
    }

    async fn stop_tunnel(&self, tunnel_id: &str) -> anyhow::Result<bool> {
        let entry = self.tunnels.lock().remove(tunnel_id);
        if let Some(entry) = entry {
            entry.accept_task.abort();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn list_tunnels(&self) -> Vec<TunnelInfo> {
        let tunnels = self.tunnels.lock();
        let mut list: Vec<TunnelInfo> = tunnels
            .iter()
            .map(|(id, entry)| entry.info(id, &self.session_id))
            .collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        list
    }
}
