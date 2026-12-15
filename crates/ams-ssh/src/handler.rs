use anyhow::Result;
use russh::client::Handler;
use russh::keys::PublicKeyOrCertificate;

use crate::known_hosts::KnownHostsStore;

pub(crate) struct SshHandler {
    host: String,
    port: u16,
    strict_host_key: bool,
    known_hosts: KnownHostsStore,
}

impl SshHandler {
    pub(crate) fn new(host: String, port: u16, strict_host_key: bool) -> Self {
        Self {
            host,
            port,
            strict_host_key,
            known_hosts: KnownHostsStore::load_default(),
        }
    }
}

impl Handler for SshHandler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = server_public_key.public_key();
        self.known_hosts
            .verify_host_key(&self.host, self.port, &key, self.strict_host_key)?;
        Ok(true)
    }
}
