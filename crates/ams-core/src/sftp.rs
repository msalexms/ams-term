use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};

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
    /// `user:group` (names when the server sends them, else numeric ids).
    #[serde(default)]
    pub owner: Option<String>,
}

/// Bytes moved so far; shared with the UI so it can draw a progress bar.
pub type Progress = Arc<AtomicU64>;

/// Shared cancellation flag checked between SFTP transfer chunks and files.
pub type CancelFlag = Arc<AtomicBool>;

/// Canonical error message emitted when a user cancels an SFTP transfer.
pub const CANCELLED_MSG: &str = "Transfer cancelled";

/// Returns `true` when `err` represents a user-initiated transfer cancellation.
pub fn is_cancelled_err(err: &anyhow::Error) -> bool {
    err.to_string().contains(CANCELLED_MSG)
}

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
    /// Replaces `old_len` bytes at `start` with `data` inside the file, moving only the
    /// bytes that follow when the length changes. Returns the new file size.
    async fn splice_range(
        &self,
        path: &str,
        start: u64,
        old_len: u64,
        data: &[u8],
    ) -> anyhow::Result<u64> {
        let _ = (path, start, old_len, data);
        anyhow::bail!("This SFTP client cannot edit part of a file")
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
    /// Copies a file on the server. The default goes through memory; clients should override it
    /// with a streaming copy.
    async fn copy_file(&self, src: &str, dst: &str, progress: Option<Progress>) -> anyhow::Result<u64> {
        let data = self.read_file(src, usize::MAX).await?;
        self.write_file(dst, &data).await?;
        if let Some(p) = progress {
            p.fetch_add(data.len() as u64, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(data.len() as u64)
    }
    async fn upload_file_cancellable(
        &self,
        local_path: &Path,
        remote_path: &str,
        progress: Option<Progress>,
        cancel: Option<CancelFlag>,
    ) -> anyhow::Result<u64> {
        if cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            anyhow::bail!("{CANCELLED_MSG}");
        }
        self.upload_file_progress(local_path, remote_path, progress).await
    }
    async fn download_file_cancellable(
        &self,
        remote_path: &str,
        local_path: &Path,
        progress: Option<Progress>,
        cancel: Option<CancelFlag>,
    ) -> anyhow::Result<u64> {
        if cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            anyhow::bail!("{CANCELLED_MSG}");
        }
        self.download_file_progress(remote_path, local_path, progress).await
    }
    async fn copy_file_cancellable(
        &self,
        src: &str,
        dst: &str,
        progress: Option<Progress>,
        cancel: Option<CancelFlag>,
    ) -> anyhow::Result<u64> {
        if cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
        {
            anyhow::bail!("{CANCELLED_MSG}");
        }
        self.copy_file(src, dst, progress).await
    }
    /// Sets the permission bits (`chmod`) of a file or folder.
    async fn set_permissions(&self, path: &str, mode: u32) -> anyhow::Result<()> {
        let _ = (path, mode);
        anyhow::bail!("This SFTP client cannot change permissions")
    }
    async fn mkdir(&self, path: &str) -> anyhow::Result<()>;
    async fn remove_file(&self, path: &str) -> anyhow::Result<()>;
    async fn remove_dir(&self, path: &str) -> anyhow::Result<()>;
    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()>;
    async fn stat(&self, path: &str) -> anyhow::Result<SftpEntry>;
}

/// Rewrites `[start, start + old_len)` of an open file with `data`, shifting the tail by the
/// difference in chunks so memory stays bounded. `total` is the current file size; the new
/// size is returned and the caller truncates the file when it shrank.
pub async fn splice_in_place<F>(
    file: &mut F,
    total: u64,
    start: u64,
    old_len: u64,
    data: &[u8],
) -> std::io::Result<u64>
where
    F: tokio::io::AsyncRead + tokio::io::AsyncWrite + tokio::io::AsyncSeek + Unpin,
{
    use std::io::SeekFrom;
    use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
    const CHUNK: u64 = 1024 * 1024;
    if start > total {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "splice start is beyond the end of the file",
        ));
    }
    let old_end = start.saturating_add(old_len).min(total);
    let new_len = data.len() as u64;
    let tail = total - old_end;
    let new_end = start.saturating_add(new_len);
    let new_total = new_end.saturating_add(tail);
    if tail > 0 && new_end != old_end {
        let mut buf = vec![0u8; CHUNK as usize];
        if new_end < old_end {
            // Shrinking: slide the tail towards the start, front to back.
            let mut done = 0;
            while done < tail {
                let n = CHUNK.min(tail - done) as usize;
                file.seek(SeekFrom::Start(old_end + done)).await?;
                file.read_exact(&mut buf[..n]).await?;
                file.seek(SeekFrom::Start(new_end + done)).await?;
                file.write_all(&buf[..n]).await?;
                done += n as u64;
            }
        } else {
            // Growing: slide the tail towards the end, back to front.
            let mut left = tail;
            while left > 0 {
                let n = CHUNK.min(left) as usize;
                left -= n as u64;
                file.seek(SeekFrom::Start(old_end + left)).await?;
                file.read_exact(&mut buf[..n]).await?;
                file.seek(SeekFrom::Start(new_end + left)).await?;
                file.write_all(&buf[..n]).await?;
            }
        }
    }
    file.seek(SeekFrom::Start(start)).await?;
    file.write_all(data).await?;
    file.flush().await?;
    Ok(new_total)
}

#[cfg(test)]
mod splice_tests {
    use super::splice_in_place;
    use std::io::Cursor;

    async fn run(orig: &[u8], start: u64, old: u64, data: &[u8]) -> Vec<u8> {
        let mut c = Cursor::new(orig.to_vec());
        let total = orig.len() as u64;
        let n = splice_in_place(&mut c, total, start, old, data).await.unwrap();
        let mut v = c.into_inner();
        v.truncate(n as usize);
        v
    }

    #[tokio::test]
    async fn splice_matches_a_plain_vec_splice() {
        let orig: Vec<u8> = (0..5_000_000u32).map(|i| (i % 251) as u8).collect();
        for (start, old, data) in [
            (10u64, 100u64, vec![7u8; 100]),
            (10, 100, vec![7u8; 5000]),
            (10, 4_000_000, vec![9u8; 3]),
            (4_999_000, 1000, vec![1u8; 2000]),
            (0, 0, vec![5u8; 1_500_000]),
            (100, 50, vec![]),
        ] {
            let mut want = orig.clone();
            want.splice(start as usize..(start + old) as usize, data.iter().copied());
            assert_eq!(run(&orig, start, old, &data).await, want, "start={start} old={old} new={}", data.len());
        }
    }

    #[tokio::test]
    async fn splice_start_beyond_end_errors() {
        let mut c = Cursor::new(vec![1u8, 2, 3]);
        let err = splice_in_place(&mut c, 3, 4, 0, &[]).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn splice_does_not_overflow_u64() {
        // `start + old_len` and `start + new_len` must saturate instead of wrapping/panicking.
        let mut c = Cursor::new(Vec::<u8>::new());
        let n = splice_in_place(&mut c, u64::MAX, u64::MAX, 5, &[]).await.unwrap();
        assert_eq!(n, u64::MAX);
    }
}
