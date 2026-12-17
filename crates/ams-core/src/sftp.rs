use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SftpEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified_unix: Option<u64>,
    pub permissions: Option<u32>,
}

/// Bytes moved so far; shared with the UI so it can draw a progress bar.
pub type Progress = Arc<AtomicU64>;

#[async_trait]
pub trait SftpClient: Send + Sync {
    async fn canonicalize(&self, path: &str) -> anyhow::Result<String>;
    async fn list_dir(&self, path: &str) -> anyhow::Result<Vec<SftpEntry>>;
    async fn read_file(&self, path: &str, max_bytes: usize) -> anyhow::Result<Vec<u8>>;
    async fn write_file(&self, path: &str, data: &[u8]) -> anyhow::Result<()>;
    async fn upload_file(&self, local_path: &Path, remote_path: &str) -> anyhow::Result<u64>;
    async fn download_file(&self, remote_path: &str, local_path: &Path) -> anyhow::Result<u64>;
    /// Reads up to `max_bytes` starting at `offset`, reporting bytes read through `progress`.
    async fn read_range(
        &self,
        path: &str,
        offset: u64,
        max_bytes: usize,
        progress: Option<Progress>,
    ) -> anyhow::Result<Vec<u8>> {
        let _ = progress;
        if offset != 0 {
            anyhow::bail!("This SFTP client cannot read from an offset");
        }
        self.read_file(path, max_bytes).await
    }
    async fn upload_file_progress(
        &self,
        local_path: &Path,
        remote_path: &str,
        progress: Option<Progress>,
    ) -> anyhow::Result<u64> {
        let _ = progress;
        self.upload_file(local_path, remote_path).await
    }
    async fn download_file_progress(
        &self,
        remote_path: &str,
        local_path: &Path,
        progress: Option<Progress>,
    ) -> anyhow::Result<u64> {
        let _ = progress;
        self.download_file(remote_path, local_path).await
    }
    async fn mkdir(&self, path: &str) -> anyhow::Result<()>;
    async fn remove_file(&self, path: &str) -> anyhow::Result<()>;
    async fn remove_dir(&self, path: &str) -> anyhow::Result<()>;
    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()>;
    async fn stat(&self, path: &str) -> anyhow::Result<SftpEntry>;
}
