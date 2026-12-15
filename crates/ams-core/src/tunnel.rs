//! Local port-forwarding tunnel abstraction shared between the UI and transport crates.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::session::SessionId;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TunnelInfo {
    pub id: String,
    pub session_id: SessionId,
    pub local_bind: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    pub active_connections: usize,
    pub bytes_transferred: u64,
}

#[async_trait]
pub trait TunnelController: Send + Sync {
    async fn start_local_forward(
        &self,
        local_bind: &str,
        local_port: u16,
        remote_host: &str,
        remote_port: u16,
    ) -> anyhow::Result<TunnelInfo>;
    async fn stop_tunnel(&self, tunnel_id: &str) -> anyhow::Result<bool>;
    fn list_tunnels(&self) -> Vec<TunnelInfo>;
}
