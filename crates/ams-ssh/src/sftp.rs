//! Lazy SFTP subsystem client multiplexed over an authenticated SSH connection.

use std::path::Path;
use std::sync::Arc;

use ams_core::{CANCELLED_MSG, CancelFlag, Progress, SftpClient, SftpEntry, is_cancelled_err};
use async_trait::async_trait;
use russh::client::Handle;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use std::io::SeekFrom;
use std::sync::atomic::Ordering;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::OnceCell;

use crate::handler::SshHandler;

const TRANSFER_BUFFER_SIZE: usize = 64 * 1024;

pub struct SshSftpClient {
    handle: Arc<Handle<SshHandler>>,
    session: OnceCell<SftpSession>,
}

impl SshSftpClient {
    pub(crate) fn new(handle: Arc<Handle<SshHandler>>) -> Self {
        Self {
            handle,
            session: OnceCell::new(),
        }
    }

    async fn sftp(&self) -> anyhow::Result<&SftpSession> {
        self.session
            .get_or_try_init(|| async {
                let channel = self
                    .handle
                    .channel_open_session()
                    .await
                    .map_err(|err| anyhow::anyhow!("Failed to open SFTP channel: {err}"))?;
                channel
                    .request_subsystem(true, "sftp")
                    .await
                    .map_err(|err| anyhow::anyhow!("Failed to request SFTP subsystem: {err}"))?;
                let stream = channel.into_stream();
                SftpSession::new(stream)
                    .await
                    .map_err(|err| anyhow::anyhow!("Failed to initialize SFTP session: {err}"))
            })
            .await
    }
}

/// `user:group` from the attributes: names when sent, numeric ids otherwise.
fn owner_of(m: &FileAttributes) -> Option<String> {
    let user = m.user.clone().or_else(|| m.uid.map(|u| u.to_string()))?;
    let group = m.group.clone().or_else(|| m.gid.map(|g| g.to_string()));
    Some(match group {
        Some(g) => format!("{user}:{g}"),
        None => user,
    })
}

fn entry_from_metadata(path: &str, metadata: &FileAttributes) -> SftpEntry {
    let trimmed = path.trim_end_matches('/');
    let name = trimmed
        .rsplit('/')
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or(path)
        .to_string();
    SftpEntry {
        name,
        path: path.to_string(),
        is_dir: metadata.is_dir(),
        is_symlink: metadata.is_symlink(),
        size: metadata.size.unwrap_or(0),
        modified_unix: metadata.mtime.map(u64::from),
        permissions: metadata.permissions,
        owner: owner_of(metadata),
    }
}

#[async_trait]
impl SftpClient for SshSftpClient {
    async fn canonicalize(&self, path: &str) -> anyhow::Result<String> {
        let sftp = self.sftp().await?;
        sftp.canonicalize(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP canonicalize '{path}' failed: {err}"))
    }

    async fn list_dir(&self, path: &str) -> anyhow::Result<Vec<SftpEntry>> {
        let sftp = self.sftp().await?;
        let read_dir = sftp
            .read_dir(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP list_dir '{path}' failed: {err}"))?;
        let mut entries = Vec::new();
        for entry in read_dir {
            let metadata = entry.metadata();
            let file_type = entry.file_type();
            entries.push(SftpEntry {
                name: entry.file_name().to_string(),
                path: entry.path().to_string(),
                is_dir: file_type.is_dir(),
                is_symlink: file_type.is_symlink(),
                size: metadata.size.unwrap_or(0),
                modified_unix: metadata.mtime.map(u64::from),
                permissions: metadata.permissions,
                owner: owner_of(&metadata),
            });
        }
        Ok(entries)
    }

    async fn read_file(&self, path: &str, max_bytes: usize) -> anyhow::Result<Vec<u8>> {
        let sftp = self.sftp().await?;
        let mut file = sftp
            .open(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP open '{path}' failed: {err}"))?;
        let mut data = Vec::with_capacity(max_bytes.min(8 * 1024 * 1024));
        let read_result = {
            let mut limited = (&mut file).take(max_bytes as u64);
            limited.read_to_end(&mut data).await
        };
        let close_result = file.close().await;
        read_result.map_err(|err| anyhow::anyhow!("SFTP read_file '{path}' failed: {err}"))?;
        close_result.map_err(|err| anyhow::anyhow!("SFTP close '{path}' failed: {err}"))?;
        Ok(data)
    }

    async fn read_range(
        &self,
        path: &str,
        offset: u64,
        max_bytes: usize,
        progress: Option<Progress>,
    ) -> anyhow::Result<Vec<u8>> {
        let sftp = self.sftp().await?;
        let mut file = sftp
            .open(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP open '{path}' failed: {err}"))?;
        let read_result: std::io::Result<Vec<u8>> = async {
            if offset > 0 {
                file.seek(SeekFrom::Start(offset)).await?;
            }
            let mut data = Vec::with_capacity(max_bytes.min(8 * 1024 * 1024));
            let mut buf = vec![0u8; TRANSFER_BUFFER_SIZE];
            while data.len() < max_bytes {
                let want = TRANSFER_BUFFER_SIZE.min(max_bytes - data.len());
                let n = file.read(&mut buf[..want]).await?;
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if let Some(p) = &progress {
                    p.store(data.len() as u64, Ordering::Relaxed);
                }
            }
            Ok(data)
        }
        .await;
        let _ = file.close().await;
        read_result.map_err(|err| anyhow::anyhow!("SFTP read '{path}' failed: {err}"))
    }

    async fn splice_range(
        &self,
        path: &str,
        start: u64,
        old_len: u64,
        data: &[u8],
    ) -> anyhow::Result<u64> {
        let sftp = self.sftp().await?;
        let total = sftp
            .metadata(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP stat '{path}' failed: {err}"))?
            .size
            .unwrap_or(0);
        let mut file = sftp
            .open_with_flags(path.to_string(), OpenFlags::READ | OpenFlags::WRITE)
            .await
            .map_err(|err| anyhow::anyhow!("SFTP open '{path}' for writing failed: {err}"))?;
        let result: anyhow::Result<u64> = async {
            let new_total = ams_core::splice_in_place(&mut file, total, start, old_len, data).await?;
            if new_total < total {
                let mut attrs = FileAttributes::empty();
                attrs.size = Some(new_total);
                file.set_metadata(attrs).await?;
            }
            Ok(new_total)
        }
        .await;
        let new_total = result.map_err(|err| anyhow::anyhow!("SFTP edit '{path}' failed: {err}"))?;
        file.close()
            .await
            .map_err(|err| anyhow::anyhow!("SFTP close '{path}' failed: {err}"))?;
        Ok(new_total)
    }

    async fn write_file(&self, path: &str, data: &[u8]) -> anyhow::Result<()> {
        let sftp = self.sftp().await?;
        sftp.write(path.to_string(), data)
            .await
            .map_err(|err| anyhow::anyhow!("SFTP write_file '{path}' failed: {err}"))
    }

    async fn upload_file(&self, local_path: &Path, remote_path: &str) -> anyhow::Result<u64> {
        self.upload_file_progress(local_path, remote_path, None).await
    }

    async fn download_file(&self, remote_path: &str, local_path: &Path) -> anyhow::Result<u64> {
        self.download_file_progress(remote_path, local_path, None).await
    }

    async fn upload_file_progress(
        &self,
        local_path: &Path,
        remote_path: &str,
        progress: Option<Progress>,
    ) -> anyhow::Result<u64> {
        self.upload_file_cancellable(local_path, remote_path, progress, None)
            .await
    }

    async fn download_file_progress(
        &self,
        remote_path: &str,
        local_path: &Path,
        progress: Option<Progress>,
    ) -> anyhow::Result<u64> {
        self.download_file_cancellable(remote_path, local_path, progress, None)
            .await
    }

    async fn copy_file(&self, src: &str, dst: &str, progress: Option<Progress>) -> anyhow::Result<u64> {
        self.copy_file_cancellable(src, dst, progress, None).await
    }

    async fn upload_file_cancellable(
        &self,
        local_path: &Path,
        remote_path: &str,
        progress: Option<Progress>,
        cancel: Option<CancelFlag>,
    ) -> anyhow::Result<u64> {
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            anyhow::bail!("{CANCELLED_MSG}");
        }
        let mut local = tokio::fs::File::open(local_path).await.map_err(|err| {
            anyhow::anyhow!(
                "Failed to open local file '{}' for upload: {err}",
                local_path.display()
            )
        })?;
        let sftp = self.sftp().await?;
        let mut remote = sftp
            .create(remote_path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP create '{remote_path}' failed: {err}"))?;
        let mut buffer = vec![0u8; TRANSFER_BUFFER_SIZE];
        let mut total = 0u64;
        let result: anyhow::Result<u64> = async {
            loop {
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    anyhow::bail!("{CANCELLED_MSG}");
                }
                let read = local.read(&mut buffer).await.map_err(|err| {
                    anyhow::anyhow!(
                        "Failed to read local file '{}' during upload: {err}",
                        local_path.display()
                    )
                })?;
                if read == 0 {
                    break;
                }
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    anyhow::bail!("{CANCELLED_MSG}");
                }
                remote
                    .write_all(&buffer[..read])
                    .await
                    .map_err(|err| anyhow::anyhow!("SFTP write to '{remote_path}' failed: {err}"))?;
                total += read as u64;
                if let Some(p) = &progress {
                    p.fetch_add(read as u64, Ordering::Relaxed);
                }
            }
            remote
                .close()
                .await
                .map_err(|err| anyhow::anyhow!("SFTP close '{remote_path}' failed: {err}"))?;
            Ok(total)
        }
        .await;
        match result {
            Ok(total) => Ok(total),
            Err(err) => {
                // Don't leave a truncated file behind on the server.
                let _ = sftp.remove_file(remote_path.to_string()).await;
                Err(err)
            }
        }
    }

    async fn download_file_cancellable(
        &self,
        remote_path: &str,
        local_path: &Path,
        progress: Option<Progress>,
        cancel: Option<CancelFlag>,
    ) -> anyhow::Result<u64> {
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            anyhow::bail!("{CANCELLED_MSG}");
        }
        if let Some(parent) = local_path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await.map_err(|err| {
                anyhow::anyhow!(
                    "Failed to create local directory '{}': {err}",
                    parent.display()
                )
            })?;
        }
        let sftp = self.sftp().await?;
        let mut remote = sftp
            .open(remote_path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP open '{remote_path}' failed: {err}"))?;
        let mut buffer = vec![0u8; TRANSFER_BUFFER_SIZE];
        let mut total = 0u64;
        // Keep `local` inside the async block so it is always dropped (and closed on Windows)
        // before cleanup calls `remove_file` on failure/cancellation.
        let result: anyhow::Result<u64> = async {
            let mut local = tokio::fs::File::create(local_path).await.map_err(|err| {
                anyhow::anyhow!(
                    "Failed to create local file '{}': {err}",
                    local_path.display()
                )
            })?;
            loop {
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    anyhow::bail!("{CANCELLED_MSG}");
                }
                let read = remote
                    .read(&mut buffer)
                    .await
                    .map_err(|err| anyhow::anyhow!("SFTP read from '{remote_path}' failed: {err}"))?;
                if read == 0 {
                    break;
                }
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    anyhow::bail!("{CANCELLED_MSG}");
                }
                local.write_all(&buffer[..read]).await.map_err(|err| {
                    anyhow::anyhow!(
                        "Failed to write local file '{}' during download: {err}",
                        local_path.display()
                    )
                })?;
                total += read as u64;
                if let Some(p) = &progress {
                    p.fetch_add(read as u64, Ordering::Relaxed);
                }
            }
            local.flush().await.map_err(|err| {
                anyhow::anyhow!(
                    "Failed to flush local file '{}': {err}",
                    local_path.display()
                )
            })?;
            drop(local);
            remote
                .close()
                .await
                .map_err(|err| anyhow::anyhow!("SFTP close '{remote_path}' failed: {err}"))?;
            Ok(total)
        }
        .await;
        match result {
            Ok(total) => Ok(total),
            Err(err) => {
                // Don't leave a truncated file behind on disk.
                let _ = tokio::fs::remove_file(local_path).await;
                Err(err)
            }
        }
    }

    async fn copy_file_cancellable(
        &self,
        src: &str,
        dst: &str,
        progress: Option<Progress>,
        cancel: Option<CancelFlag>,
    ) -> anyhow::Result<u64> {
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            anyhow::bail!("{CANCELLED_MSG}");
        }
        let sftp = self.sftp().await?;
        let mut from = sftp
            .open(src.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP open '{src}' failed: {err}"))?;
        let mut to = sftp
            .create(dst.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP create '{dst}' failed: {err}"))?;
        let mut buffer = vec![0u8; TRANSFER_BUFFER_SIZE];
        let mut total = 0u64;
        let result: anyhow::Result<u64> = async {
            loop {
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    anyhow::bail!("{CANCELLED_MSG}");
                }
                let n = from.read(&mut buffer).await?;
                if n == 0 {
                    break;
                }
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    anyhow::bail!("{CANCELLED_MSG}");
                }
                to.write_all(&buffer[..n]).await?;
                total += n as u64;
                if let Some(p) = &progress {
                    p.fetch_add(n as u64, Ordering::Relaxed);
                }
            }
            to.flush().await?;
            Ok(total)
        }
        .await;
        let _ = to.close().await;
        let _ = from.close().await;
        match result {
            Ok(total) => Ok(total),
            Err(err) => {
                // Clean up the partial destination copy on failure.
                let _ = sftp.remove_file(dst.to_string()).await;
                if is_cancelled_err(&err) {
                    Err(err)
                } else {
                    Err(anyhow::anyhow!("SFTP copy '{src}' -> '{dst}' failed: {err}"))
                }
            }
        }
    }

    async fn set_permissions(&self, path: &str, mode: u32) -> anyhow::Result<()> {
        let sftp = self.sftp().await?;
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(mode & 0o7777);
        sftp.set_metadata(path.to_string(), attrs)
            .await
            .map_err(|err| anyhow::anyhow!("SFTP chmod '{path}' failed: {err}"))
    }

    async fn mkdir(&self, path: &str) -> anyhow::Result<()> {
        let sftp = self.sftp().await?;
        sftp.create_dir(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP mkdir '{path}' failed: {err}"))
    }

    async fn remove_file(&self, path: &str) -> anyhow::Result<()> {
        let sftp = self.sftp().await?;
        sftp.remove_file(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP remove_file '{path}' failed: {err}"))
    }

    async fn remove_dir(&self, path: &str) -> anyhow::Result<()> {
        let sftp = self.sftp().await?;
        sftp.remove_dir(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP remove_dir '{path}' failed: {err}"))
    }

    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()> {
        let sftp = self.sftp().await?;
        sftp.rename(old_path.to_string(), new_path.to_string())
            .await
            .map_err(|err| {
                anyhow::anyhow!("SFTP rename '{old_path}' -> '{new_path}' failed: {err}")
            })
    }

    async fn stat(&self, path: &str) -> anyhow::Result<SftpEntry> {
        let sftp = self.sftp().await?;
        let metadata = sftp
            .symlink_metadata(path.to_string())
            .await
            .map_err(|err| anyhow::anyhow!("SFTP stat '{path}' failed: {err}"))?;
        Ok(entry_from_metadata(path, &metadata))
    }
}
