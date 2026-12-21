//! Files panel for local WSL terminals: the distro's filesystem, reached through Windows'
//! `\\wsl.localhost\<distro>` share, behind the same interface as an SFTP connection.

use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use ams_core::sftp::{Progress, SftpClient, SftpEntry, splice_in_place};
use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

pub struct WslFiles {
    /// `\\wsl.localhost\<distro>` (or the older `\\wsl$\<distro>`).
    root: PathBuf,
    distro: String,
}

impl WslFiles {
    /// `distro` may be empty or "default" for the default distro.
    pub fn new(distro: &str) -> Option<Self> {
        let distro = if distro.is_empty() || distro.eq_ignore_ascii_case("default") {
            default_distro()?
        } else {
            distro.to_string()
        };
        for share in [r"\\wsl.localhost", r"\\wsl$"] {
            let root = PathBuf::from(format!(r"{share}\{distro}"));
            if root.is_dir() {
                return Some(Self { root, distro });
            }
        }
        // The share answers once the distro is running; the terminal is starting it right now.
        Some(Self { root: PathBuf::from(format!(r"\\wsl.localhost\{distro}")), distro })
    }

    fn local(&self, path: &str) -> PathBuf {
        let mut p = self.root.clone();
        for part in normalize(path).split('/').filter(|s| !s.is_empty()) {
            p.push(part);
        }
        p
    }
}

/// Runs a short `sh -c` script in WSL without flashing a console window; its trimmed stdout.
fn wsl_sh(distro: Option<&str>, script: &str) -> Option<String> {
    let mut cmd = Command::new("wsl.exe");
    if let Some(d) = distro {
        cmd.args(["-d", d]);
    }
    cmd.args(["-e", "sh", "-c", script]).stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn home_of(distro: &str) -> String {
    wsl_sh(Some(distro), "printf %s \"$HOME\"").filter(|h| h.starts_with('/')).unwrap_or_else(|| "/".to_string())
}

fn default_distro() -> Option<String> {
    wsl_sh(None, "printf %s \"$WSL_DISTRO_NAME\"")
}

/// Absolute POSIX path with `.` and `..` resolved.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

pub(crate) fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

pub(crate) fn entry(path: &str, local: &Path) -> std::io::Result<SftpEntry> {
    let link = std::fs::symlink_metadata(local)?;
    let is_symlink = link.file_type().is_symlink();
    // A link to a folder browses like a folder.
    let meta = if is_symlink { std::fs::metadata(local).unwrap_or(link) } else { link };
    let name = path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("/").to_string();
    Ok(SftpEntry {
        name,
        path: path.to_string(),
        is_dir: meta.is_dir(),
        is_symlink,
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified_unix: meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()),
        permissions: None,
        owner: None,
    })
}

pub(crate) fn add(progress: &Option<Progress>, n: u64) {
    if let Some(p) = progress {
        p.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) async fn read_range_at(local: &Path, offset: u64, max_bytes: usize, progress: Option<Progress>) -> anyhow::Result<Vec<u8>> {
    let mut f = tokio::fs::File::open(local).await?;
    f.seek(SeekFrom::Start(offset)).await?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    while out.len() < max_bytes {
        let want = buf.len().min(max_bytes - out.len());
        let n = f.read(&mut buf[..want]).await?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        add(&progress, n as u64);
    }
    Ok(out)
}

pub(crate) async fn splice_at(local: &Path, start: u64, old_len: u64, data: &[u8]) -> anyhow::Result<u64> {
    let mut f = tokio::fs::OpenOptions::new().read(true).write(true).open(local).await?;
    let total = f.metadata().await?.len();
    let new_total = splice_in_place(&mut f, total, start, old_len, data).await?;
    if new_total < total {
        f.set_len(new_total).await?;
    }
    Ok(new_total)
}

#[async_trait]
impl SftpClient for WslFiles {
    async fn canonicalize(&self, path: &str) -> anyhow::Result<String> {
        let p = path.trim();
        if p.is_empty() || p == "." || p == "~" {
            let distro = self.distro.clone();
            return Ok(tokio::task::spawn_blocking(move || home_of(&distro)).await?);
        }
        let abs = normalize(p);
        if !self.local(&abs).exists() {
            anyhow::bail!("No such file or folder: {abs}");
        }
        Ok(abs)
    }

    async fn list_dir(&self, path: &str) -> anyhow::Result<Vec<SftpEntry>> {
        let dir = normalize(path);
        let mut rd = tokio::fs::read_dir(self.local(&dir)).await?;
        let mut out = Vec::new();
        while let Some(e) = rd.next_entry().await? {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = join(&dir, &name);
            if let Ok(en) = entry(&p, &e.path()) {
                out.push(en);
            }
        }
        Ok(out)
    }

    async fn read_file(&self, path: &str, max_bytes: usize) -> anyhow::Result<Vec<u8>> {
        self.read_range(path, 0, max_bytes, None).await
    }

    async fn read_range(&self, path: &str, offset: u64, max_bytes: usize, progress: Option<Progress>) -> anyhow::Result<Vec<u8>> {
        read_range_at(&self.local(path), offset, max_bytes, progress).await
    }

    async fn splice_range(&self, path: &str, start: u64, old_len: u64, data: &[u8]) -> anyhow::Result<u64> {
        splice_at(&self.local(path), start, old_len, data).await
    }

    async fn write_file(&self, path: &str, data: &[u8]) -> anyhow::Result<()> {
        tokio::fs::write(self.local(path), data).await?;
        Ok(())
    }

    async fn upload_file(&self, local_path: &Path, remote_path: &str) -> anyhow::Result<u64> {
        Ok(tokio::fs::copy(local_path, self.local(remote_path)).await?)
    }

    async fn download_file(&self, remote_path: &str, local_path: &Path) -> anyhow::Result<u64> {
        Ok(tokio::fs::copy(self.local(remote_path), local_path).await?)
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
        let n = tokio::fs::copy(self.local(src), self.local(dst)).await?;
        add(&progress, n);
        Ok(n)
    }

    async fn mkdir(&self, path: &str) -> anyhow::Result<()> {
        tokio::fs::create_dir(self.local(path)).await?;
        Ok(())
    }

    async fn remove_file(&self, path: &str) -> anyhow::Result<()> {
        tokio::fs::remove_file(self.local(path)).await?;
        Ok(())
    }

    async fn remove_dir(&self, path: &str) -> anyhow::Result<()> {
        tokio::fs::remove_dir(self.local(path)).await?;
        Ok(())
    }

    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()> {
        tokio::fs::rename(self.local(old_path), self.local(new_path)).await?;
        Ok(())
    }

    async fn stat(&self, path: &str) -> anyhow::Result<SftpEntry> {
        let abs = normalize(path);
        let local = self.local(&abs);
        Ok(tokio::task::spawn_blocking(move || entry(&abs, &local)).await??)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_posix_paths() {
        assert_eq!(normalize("/home/me/../me/./src/"), "/home/me/src");
        assert_eq!(normalize("/.."), "/");
        assert_eq!(normalize("/mnt/c/Users"), "/mnt/c/Users");
    }

    #[test]
    fn maps_to_the_wsl_share() {
        let f = WslFiles { root: PathBuf::from(r"\\wsl.localhost\Ubuntu"), distro: "Ubuntu".into() };
        assert_eq!(f.local("/home/me/a.txt"), PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\a.txt"));
        assert_eq!(f.local("/"), PathBuf::from(r"\\wsl.localhost\Ubuntu"));
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    /// Needs a WSL distro: `cargo test -p ams-pty -- --ignored wsl_files_live`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn wsl_files_live() {
        let f = WslFiles::new("default").expect("a WSL distro");
        let home = f.canonicalize(".").await.unwrap();
        assert!(home.starts_with('/'), "{home}");
        let list = f.list_dir("/").await.unwrap();
        assert!(list.iter().any(|e| e.name == "etc" && e.is_dir), "{list:?}");
        let hosts = f.read_file("/etc/hostname", 4096).await.unwrap();
        assert!(!hosts.is_empty());
        let tmp = format!("{home}/.ams-wsl-files-test");
        f.write_file(&tmp, b"hello world").await.unwrap();
        assert_eq!(f.splice_range(&tmp, 6, 5, b"wsl").await.unwrap(), 9);
        assert_eq!(f.read_range(&tmp, 6, 100, None).await.unwrap(), b"wsl");
        assert_eq!(f.stat(&tmp).await.unwrap().size, 9);
        f.remove_file(&tmp).await.unwrap();
        println!("distro root {:?}, home {home}", f.root);
    }
}
