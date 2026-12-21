//! Files panel for local Windows shells (PowerShell, cmd, Git Bash). The panel speaks POSIX
//! paths, so Windows paths use the form OpenSSH for Windows gives its SFTP clients:
//! `/C:/Users/me`. The root `/` lists the drives.

use std::path::{Path, PathBuf};

use ams_core::sftp::{Progress, SftpClient, SftpEntry};
use async_trait::async_trait;

use crate::wsl_files::{add, entry, join, read_range_at, splice_at};

pub struct WindowsFiles {
    /// Where the shell starts: the Files panel opens here.
    start: PathBuf,
}

impl WindowsFiles {
    /// `cwd` is the folder the shell was asked to start in; without one the shell starts
    /// in this process' folder, like ConPTY does.
    pub fn new(cwd: Option<&Path>) -> Self {
        let start = cwd
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(r"C:\"));
        Self { start }
    }
}

fn drive_letter(part: &str) -> Option<char> {
    match part.as_bytes() {
        [c] | [c, b':'] if c.is_ascii_alphabetic() => Some(c.to_ascii_uppercase() as char),
        _ => None,
    }
}

/// `C:\a\..\b`, `C:/b`, `/c/b` (Git Bash) and `/C:/b` all become `/C:/b`.
fn normalize(path: &str) -> String {
    let path = path.trim();
    let path = path.strip_prefix(r"\\?\").unwrap_or(path).replace('\\', "/");
    // Each part keeps the position it had, so only the path's own first part can be a drive:
    // in `/C:/../x`, `x` is not drive X.
    let mut parts: Vec<(usize, String)> = Vec::new();
    for (i, part) in path.split('/').filter(|p| !p.is_empty()).enumerate() {
        match part {
            "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push((i, p.to_string())),
        }
    }
    if let Some((0, first)) = parts.first_mut()
        && let Some(d) = drive_letter(first)
    {
        *first = format!("{d}:");
    }
    let parts: Vec<String> = parts.into_iter().map(|(_, p)| p).collect();
    format!("/{}", parts.join("/"))
}

/// The Windows path of a normalized panel path; `None` for the list of drives.
fn local(path: &str) -> anyhow::Result<Option<PathBuf>> {
    let abs = normalize(path);
    let mut parts = abs.split('/').filter(|s| !s.is_empty());
    let Some(drive) = parts.next() else { return Ok(None) };
    let Some(d) = drive_letter(drive).filter(|_| drive.ends_with(':')) else {
        anyhow::bail!("No such folder: {abs}. Windows paths start with a drive, such as /C:/");
    };
    let mut p = PathBuf::from(format!(r"{d}:\"));
    for part in parts {
        p.push(part);
    }
    Ok(Some(p))
}

fn file(path: &str) -> anyhow::Result<PathBuf> {
    local(path)?.ok_or_else(|| anyhow::anyhow!("The list of drives is not a folder you can change"))
}

fn root_entry() -> SftpEntry {
    SftpEntry { name: "/".into(), path: "/".into(), is_dir: true, is_symlink: false, size: 0, modified_unix: None, permissions: None, owner: None }
}

fn drives() -> Vec<SftpEntry> {
    (b'A'..=b'Z')
        .filter_map(|d| {
            let letter = d as char;
            Path::new(&format!(r"{letter}:\")).is_dir().then(|| SftpEntry {
                name: format!("{letter}:"),
                path: format!("/{letter}:"),
                ..root_entry()
            })
        })
        .collect()
}

#[async_trait]
impl SftpClient for WindowsFiles {
    async fn canonicalize(&self, path: &str) -> anyhow::Result<String> {
        let p = path.trim();
        if p.is_empty() || p == "." {
            return Ok(normalize(&self.start.to_string_lossy()));
        }
        if p == "~" {
            let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| self.start.clone());
            return Ok(normalize(&home.to_string_lossy()));
        }
        let abs = normalize(p);
        if let Some(l) = local(&abs)?
            && !l.exists()
        {
            anyhow::bail!("No such file or folder: {abs}");
        }
        Ok(abs)
    }

    async fn list_dir(&self, path: &str) -> anyhow::Result<Vec<SftpEntry>> {
        let dir = normalize(path);
        let Some(local_dir) = local(&dir)? else {
            return Ok(tokio::task::spawn_blocking(drives).await?);
        };
        let mut rd = tokio::fs::read_dir(local_dir).await?;
        let mut out = Vec::new();
        while let Some(e) = rd.next_entry().await? {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Ok(en) = entry(&join(&dir, &name), &e.path()) {
                out.push(en);
            }
        }
        Ok(out)
    }

    async fn read_file(&self, path: &str, max_bytes: usize) -> anyhow::Result<Vec<u8>> {
        self.read_range(path, 0, max_bytes, None).await
    }

    async fn read_range(&self, path: &str, offset: u64, max_bytes: usize, progress: Option<Progress>) -> anyhow::Result<Vec<u8>> {
        read_range_at(&file(path)?, offset, max_bytes, progress).await
    }

    async fn splice_range(&self, path: &str, start: u64, old_len: u64, data: &[u8]) -> anyhow::Result<u64> {
        splice_at(&file(path)?, start, old_len, data).await
    }

    async fn write_file(&self, path: &str, data: &[u8]) -> anyhow::Result<()> {
        tokio::fs::write(file(path)?, data).await?;
        Ok(())
    }

    async fn upload_file(&self, local_path: &Path, remote_path: &str) -> anyhow::Result<u64> {
        Ok(tokio::fs::copy(local_path, file(remote_path)?).await?)
    }

    async fn download_file(&self, remote_path: &str, local_path: &Path) -> anyhow::Result<u64> {
        Ok(tokio::fs::copy(file(remote_path)?, local_path).await?)
    }

    async fn upload_file_progress(&self, local_path: &Path, remote_path: &str, progress: Option<Progress>) -> anyhow::Result<u64> {
        let n = self.upload_file(local_path, remote_path).await?;
        add(&progress, n);
        Ok(n)
    }

    async fn download_file_progress(&self, remote_path: &str, local_path: &Path, progress: Option<Progress>) -> anyhow::Result<u64> {
        let n = self.download_file(remote_path, local_path).await?;
        add(&progress, n);
        Ok(n)
    }

    async fn copy_file(&self, src: &str, dst: &str, progress: Option<Progress>) -> anyhow::Result<u64> {
        let n = tokio::fs::copy(file(src)?, file(dst)?).await?;
        add(&progress, n);
        Ok(n)
    }

    async fn mkdir(&self, path: &str) -> anyhow::Result<()> {
        tokio::fs::create_dir(file(path)?).await?;
        Ok(())
    }

    async fn remove_file(&self, path: &str) -> anyhow::Result<()> {
        tokio::fs::remove_file(file(path)?).await?;
        Ok(())
    }

    async fn remove_dir(&self, path: &str) -> anyhow::Result<()> {
        tokio::fs::remove_dir(file(path)?).await?;
        Ok(())
    }

    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()> {
        tokio::fs::rename(file(old_path)?, file(new_path)?).await?;
        Ok(())
    }

    async fn stat(&self, path: &str) -> anyhow::Result<SftpEntry> {
        let abs = normalize(path);
        let Some(l) = local(&abs)? else { return Ok(root_entry()) };
        Ok(tokio::task::spawn_blocking(move || entry(&abs, &l)).await??)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_use_the_openssh_form() {
        for (input, want) in [
            (r"C:\Users\me", "/C:/Users/me"),
            ("c:/Users/me/../you/", "/C:/Users/you"),
            ("/c/Program Files", "/C:/Program Files"),
            ("/D:/", "/D:"),
            (r"\\?\C:\Windows", "/C:/Windows"),
            ("/C:/..", "/"),
            ("/C:/../x", "/x"),
            ("", "/"),
        ] {
            assert_eq!(normalize(input), want, "{input}");
        }
        assert_eq!(local("/C:/Users/me").unwrap(), Some(PathBuf::from(r"C:\Users\me")));
        assert_eq!(local("/c:").unwrap(), Some(PathBuf::from(r"C:\")));
        assert_eq!(local("/").unwrap(), None);
        assert!(local("/home/me").is_err());
        assert!(file("/").is_err());
    }

    #[tokio::test]
    async fn browses_drives_and_folders_and_edits_files() {
        let dir = std::env::temp_dir().join(format!("ams-windows-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let files = WindowsFiles::new(Some(&dir));
        let start = files.canonicalize(".").await.unwrap();
        assert_eq!(start, normalize(&dir.to_string_lossy()));
        let drive = &start[..3];
        assert!(files.list_dir("/").await.unwrap().iter().any(|e| e.path == drive && e.is_dir));
        assert_eq!(files.stat(drive).await.unwrap().name, &drive[1..]);
        let path = format!("{start}/note.txt");
        files.write_file(&path, b"hello world").await.unwrap();
        assert_eq!(files.splice_range(&path, 6, 5, b"local").await.unwrap(), 11);
        assert_eq!(files.read_file(&path, 100).await.unwrap(), b"hello local");
        let listed = files.list_dir(&start).await.unwrap();
        assert!(listed.iter().any(|e| e.name == "sub" && e.is_dir && e.path == format!("{start}/sub")));
        assert!(listed.iter().any(|e| e.name == "note.txt" && e.size == 11));
        files.rename(&path, &format!("{start}/sub/note.txt")).await.unwrap();
        files.remove_file(&format!("{start}/sub/note.txt")).await.unwrap();
        files.remove_dir(&format!("{start}/sub")).await.unwrap();
        assert!(files.canonicalize(&format!("{start}/sub")).await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
