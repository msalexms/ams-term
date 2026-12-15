//! Pure-Rust SSH and SFTP transport for `ams-term`, built on `russh` and `russh-sftp`.

mod auth;
mod handler;
mod known_hosts;
mod sftp;
mod transport;
mod tunnel;

pub use known_hosts::KnownHostsStore;
pub use sftp::SshSftpClient;
pub use transport::{SshSpawner, SshTransport, spawn_ssh_session};
pub use tunnel::SshTunnelManager;
