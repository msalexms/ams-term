//! Whole-folder SFTP operations built on the plain per-file client calls, so they work with
//! any `SftpClient` (and can be tested against an in-memory one).

use std::collections::HashSet;
use std::path::{Component, Path};
use std::sync::atomic::Ordering;

use crate::sftp::{CANCELLED_MSG, CancelFlag, Progress, SftpClient, SftpEntry};

fn check_cancelled(cancel: Option<&CancelFlag>) -> anyhow::Result<()> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        anyhow::bail!("{CANCELLED_MSG}");
    }
    Ok(())
}

/// `dir` + `name` with exactly one `/` between them.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Parent folder of a remote path (`/` for top-level entries).
pub fn parent(path: &str) -> String {
    let t = path.trim_end_matches('/');
    match t.rsplit_once('/') {
        Some(("", _)) | None => "/".to_string(),
        Some((p, _)) => p.to_string(),
    }
}

/// Rejects entry names that could escape their folder when joined onto a path:
/// empty strings, `.`, `..`, any string containing `/`, `\` or NUL, and anything
/// that is not a single normal path component (Windows drive/device prefixes).
pub fn validate_entry_name(name: &str) -> anyhow::Result<&str> {
    if name.is_empty() || name == "." || name == ".." {
        anyhow::bail!("invalid entry name: {name:?}");
    }
    if name.contains(['/', '\\', '\0']) {
        anyhow::bail!("invalid entry name: {name:?}");
    }
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(name),
        _ => anyhow::bail!("invalid entry name: {name:?}"),
    }
}

/// A name that isn't in `taken`: `a.txt` → `a copy.txt` → `a copy 2.txt` …
pub fn unique_name(taken: &[String], name: &str) -> String {
    let taken: HashSet<&str> = taken.iter().map(|t| t.as_str()).collect();
    if !taken.contains(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let first = format!("{stem} copy{ext}");
    if !taken.contains(first.as_str()) {
        return first;
    }
    (2..)
        .map(|n| format!("{stem} copy {n}{ext}"))
        .find(|c| !taken.contains(c.as_str()))
        .unwrap_or(first)
}

fn children(entries: Vec<SftpEntry>) -> Vec<SftpEntry> {
    entries.into_iter().filter(|e| e.name != "." && e.name != "..").collect()
}

/// Deletes a file, or a folder with everything inside it.
pub async fn remove_tree(c: &dyn SftpClient, path: &str, is_dir: bool) -> anyhow::Result<()> {
    if !is_dir {
        return c.remove_file(path).await;
    }
    let mut stack = vec![(path.to_string(), false)];
    // Depth-first without recursion: a folder is removed after all its children were.
    while let Some((p, visited)) = stack.pop() {
        if visited {
            c.remove_dir(&p).await?;
            continue;
        }
        stack.push((p.clone(), true));
        for e in children(c.list_dir(&p).await?) {
            if e.is_dir && !e.is_symlink {
                stack.push((e.path, false));
            } else {
                c.remove_file(&e.path).await?;
            }
        }
    }
    Ok(())
}

/// Total bytes in a file or folder.
pub async fn tree_size(c: &dyn SftpClient, path: &str, is_dir: bool) -> anyhow::Result<u64> {
    if !is_dir {
        return Ok(c.stat(path).await.map(|e| e.size).unwrap_or(0));
    }
    let (mut total, mut stack) = (0u64, vec![path.to_string()]);
    while let Some(p) = stack.pop() {
        for e in children(c.list_dir(&p).await?) {
            if e.is_dir && !e.is_symlink {
                stack.push(e.path);
            } else {
                total += e.size;
            }
        }
    }
    Ok(total)
}

/// Copies a file or folder on the server (`dst` must not exist yet).
pub async fn copy_tree(
    c: &dyn SftpClient,
    src: &str,
    dst: &str,
    is_dir: bool,
    progress: Option<Progress>,
) -> anyhow::Result<()> {
    copy_tree_cancellable(c, src, dst, is_dir, progress, None).await
}

/// Copies a file or folder on the server, aborting if `cancel` becomes true.
pub async fn copy_tree_cancellable(
    c: &dyn SftpClient,
    src: &str,
    dst: &str,
    is_dir: bool,
    progress: Option<Progress>,
    cancel: Option<CancelFlag>,
) -> anyhow::Result<()> {
    check_cancelled(cancel.as_ref())?;
    if !is_dir {
        return c.copy_file_cancellable(src, dst, progress, cancel).await.map(|_| ());
    }
    let mut stack = vec![(src.to_string(), dst.to_string())];
    while let Some((s, d)) = stack.pop() {
        check_cancelled(cancel.as_ref())?;
        c.mkdir(&d).await?;
        for e in children(c.list_dir(&s).await?) {
            check_cancelled(cancel.as_ref())?;
            let target = join(&d, validate_entry_name(&e.name)?);
            if e.is_dir && !e.is_symlink {
                stack.push((e.path, target));
            } else {
                c.copy_file_cancellable(&e.path, &target, progress.clone(), cancel.clone())
                    .await?;
            }
        }
    }
    Ok(())
}

/// Downloads a file or folder to `local` (for a folder, `local` is the new folder's path).
pub async fn download_tree(
    c: &dyn SftpClient,
    remote: &str,
    is_dir: bool,
    local: &Path,
    progress: Option<Progress>,
) -> anyhow::Result<u64> {
    download_tree_cancellable(c, remote, is_dir, local, progress, None).await
}

/// Downloads a file or folder to `local`, aborting if `cancel` becomes true.
pub async fn download_tree_cancellable(
    c: &dyn SftpClient,
    remote: &str,
    is_dir: bool,
    local: &Path,
    progress: Option<Progress>,
    cancel: Option<CancelFlag>,
) -> anyhow::Result<u64> {
    check_cancelled(cancel.as_ref())?;
    if !is_dir {
        return c
            .download_file_cancellable(remote, local, progress, cancel)
            .await;
    }
    let (mut bytes, mut stack) = (0u64, vec![(remote.to_string(), local.to_path_buf())]);
    while let Some((r, l)) = stack.pop() {
        check_cancelled(cancel.as_ref())?;
        std::fs::create_dir_all(&l)?;
        for e in children(c.list_dir(&r).await?) {
            check_cancelled(cancel.as_ref())?;
            let target = l.join(validate_entry_name(&e.name)?);
            if e.is_dir && !e.is_symlink {
                stack.push((e.path, target));
            } else {
                bytes += c
                    .download_file_cancellable(&e.path, &target, progress.clone(), cancel.clone())
                    .await?;
            }
        }
    }
    Ok(bytes)
}

/// Total size of a local file or folder.
pub fn local_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    let file_type = meta.file_type();
    if file_type.is_symlink() || !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|rd| rd.flatten().map(|e| local_size(&e.path())).sum())
        .unwrap_or(0)
}

/// Uploads a local file or folder to `remote` (for a folder, `remote` is the new folder).
pub async fn upload_tree(
    c: &dyn SftpClient,
    local: &Path,
    remote: &str,
    progress: Option<Progress>,
) -> anyhow::Result<u64> {
    upload_tree_cancellable(c, local, remote, progress, None).await
}

/// Uploads a local file or folder to `remote`, aborting if `cancel` becomes true.
pub async fn upload_tree_cancellable(
    c: &dyn SftpClient,
    local: &Path,
    remote: &str,
    progress: Option<Progress>,
    cancel: Option<CancelFlag>,
) -> anyhow::Result<u64> {
    check_cancelled(cancel.as_ref())?;
    if !local.is_dir() {
        return c
            .upload_file_cancellable(local, remote, progress, cancel)
            .await;
    }
    let (mut bytes, mut stack) = (0u64, vec![(local.to_path_buf(), remote.to_string())]);
    while let Some((l, r)) = stack.pop() {
        check_cancelled(cancel.as_ref())?;
        // The folder may already exist (merging into it): that is fine.
        if c.mkdir(&r).await.is_err() && c.stat(&r).await.map(|e| !e.is_dir).unwrap_or(true) {
            anyhow::bail!("Cannot create remote folder '{r}'");
        }
        let mut items: Vec<_> = std::fs::read_dir(&l)?.flatten().collect();
        items.sort_by_key(|e| e.file_name());
        for e in items {
            check_cancelled(cancel.as_ref())?;
            let name = e.file_name().to_string_lossy().to_string();
            let target = join(&r, validate_entry_name(&name)?);
            if e.file_type().map(|t| t.is_dir() && !t.is_symlink()).unwrap_or(false) {
                stack.push((e.path(), target));
            } else {
                bytes += c
                    .upload_file_cancellable(&e.path(), &target, progress.clone(), cancel.clone())
                    .await?;
            }
        }
    }
    if let Some(p) = &progress {
        let _ = p.load(Ordering::Relaxed);
    }
    Ok(bytes)
}

#[cfg(test)]
pub(crate) mod mem {
    //! A tiny in-memory SFTP server for tests.
    use super::*;
    use async_trait::async_trait;
    use parking_lot::Mutex;
    use std::collections::BTreeMap;

    #[derive(Clone)]
    pub enum Node {
        File(Vec<u8>),
        Dir,
    }

    #[derive(Default)]
    pub struct MemSftp {
        pub fs: Mutex<BTreeMap<String, Node>>,
    }

    impl MemSftp {
        pub fn with(files: &[(&str, Option<&str>)]) -> Self {
            let m = MemSftp::default();
            m.fs.lock().insert("/".into(), Node::Dir);
            for (p, content) in files {
                m.fs.lock().insert(p.to_string(), match content {
                    Some(c) => Node::File(c.as_bytes().to_vec()),
                    None => Node::Dir,
                });
            }
            m
        }
        pub fn paths(&self) -> Vec<String> {
            self.fs.lock().keys().cloned().collect()
        }
        fn entry(&self, path: &str, n: &Node) -> SftpEntry {
            SftpEntry {
                name: path.rsplit('/').next().unwrap_or("").to_string(),
                path: path.to_string(),
                is_dir: matches!(n, Node::Dir),
                is_symlink: false,
                size: match n { Node::File(d) => d.len() as u64, Node::Dir => 0 },
                modified_unix: None,
                permissions: None,
                owner: None,
            }
        }
    }

    #[async_trait]
    impl SftpClient for MemSftp {
        async fn canonicalize(&self, path: &str) -> anyhow::Result<String> {
            Ok(path.to_string())
        }
        async fn list_dir(&self, path: &str) -> anyhow::Result<Vec<SftpEntry>> {
            let fs = self.fs.lock();
            if !matches!(fs.get(path), Some(Node::Dir)) {
                anyhow::bail!("not a directory: {path}");
            }
            let dir = if path == "/" { "/".to_string() } else { path.trim_end_matches('/').to_string() };
            Ok(fs
                .iter()
                .filter(|(p, _)| p.as_str() != "/" && **p != dir && parent(p) == dir)
                .map(|(p, n)| self.entry(p, n))
                .collect())
        }
        async fn read_file(&self, path: &str, _max: usize) -> anyhow::Result<Vec<u8>> {
            match self.fs.lock().get(path) {
                Some(Node::File(d)) => Ok(d.clone()),
                _ => anyhow::bail!("no such file: {path}"),
            }
        }
        async fn write_file(&self, path: &str, data: &[u8]) -> anyhow::Result<()> {
            self.fs.lock().insert(path.to_string(), Node::File(data.to_vec()));
            Ok(())
        }
        async fn upload_file(&self, local: &Path, remote: &str) -> anyhow::Result<u64> {
            let d = std::fs::read(local)?;
            let n = d.len() as u64;
            self.write_file(remote, &d).await?;
            Ok(n)
        }
        async fn download_file(&self, remote: &str, local: &Path) -> anyhow::Result<u64> {
            let d = self.read_file(remote, usize::MAX).await?;
            if let Some(p) = local.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::write(local, &d)?;
            Ok(d.len() as u64)
        }
        async fn mkdir(&self, path: &str) -> anyhow::Result<()> {
            let mut fs = self.fs.lock();
            if fs.contains_key(path) {
                anyhow::bail!("exists: {path}");
            }
            fs.insert(path.to_string(), Node::Dir);
            Ok(())
        }
        async fn remove_file(&self, path: &str) -> anyhow::Result<()> {
            match self.fs.lock().remove(path) {
                Some(Node::File(_)) => Ok(()),
                _ => anyhow::bail!("no such file: {path}"),
            }
        }
        async fn remove_dir(&self, path: &str) -> anyhow::Result<()> {
            let mut fs = self.fs.lock();
            let prefix = format!("{}/", path.trim_end_matches('/'));
            if fs.keys().any(|k| k.starts_with(&prefix)) {
                anyhow::bail!("directory not empty: {path}");
            }
            fs.remove(path);
            Ok(())
        }
        async fn rename(&self, old: &str, new: &str) -> anyhow::Result<()> {
            let mut fs = self.fs.lock();
            let n = fs.remove(old).ok_or_else(|| anyhow::anyhow!("no such path"))?;
            fs.insert(new.to_string(), n);
            Ok(())
        }
        async fn stat(&self, path: &str) -> anyhow::Result<SftpEntry> {
            let fs = self.fs.lock();
            fs.get(path).map(|n| self.entry(path, n)).ok_or_else(|| anyhow::anyhow!("no such path: {path}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mem::MemSftp;
    use super::*;

    fn sample() -> MemSftp {
        MemSftp::with(&[
            ("/a", None),
            ("/a/one.txt", Some("1")),
            ("/a/sub", None),
            ("/a/sub/two.txt", Some("22")),
            ("/a/sub/deep", None),
            ("/a/sub/deep/three.txt", Some("333")),
            ("/b.txt", Some("bb")),
        ])
    }

    #[test]
    fn joins_and_parents() {
        assert_eq!(join("/a", "b"), "/a/b");
        assert_eq!(join("/", "b"), "/b");
        assert_eq!(parent("/a/b/c.txt"), "/a/b");
        assert_eq!(parent("/a"), "/");
        assert_eq!(parent("/"), "/");
    }

    #[test]
    fn validates_entry_names() {
        // Valid names pass through unchanged.
        for ok in ["a.txt", "README", ".env", "résumé-ü.txt", "file with spaces"] {
            assert_eq!(validate_entry_name(ok).unwrap(), ok, "should accept {ok:?}");
        }
        // Names that could escape their folder are rejected everywhere.
        for bad in ["", ".", "..", "a/b", "a\\b", "a\0b", "/etc"] {
            assert!(validate_entry_name(bad).is_err(), "should reject {bad:?}");
        }
        // Windows drive/device prefixes and separators are rejected on Windows.
        #[cfg(windows)]
        for bad in ["C:foo", "C:\\x", "..\\secret"] {
            assert!(validate_entry_name(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn unique_names_never_collide() {
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(unique_name(&t(&["x"]), "a.txt"), "a.txt");
        assert_eq!(unique_name(&t(&["a.txt"]), "a.txt"), "a copy.txt");
        assert_eq!(unique_name(&t(&["a.txt", "a copy.txt"]), "a.txt"), "a copy 2.txt");
        assert_eq!(unique_name(&t(&["README"]), "README"), "README copy");
        assert_eq!(unique_name(&t(&[".env"]), ".env"), ".env copy");
    }

    #[cfg(unix)]
    #[test]
    fn local_size_ignores_symlink_cycles() {
        let tmp = std::env::temp_dir().join(format!("ams-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("real.txt"), b"1234").unwrap();
        // A symlink that points at its own directory must not recurse forever.
        let _ = std::os::unix::fs::symlink(&tmp, tmp.join("loop"));
        assert_eq!(local_size(&tmp), 4);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn removes_a_whole_folder() {
        let s = sample();
        remove_tree(&s, "/a", true).await.unwrap();
        assert_eq!(s.paths(), vec!["/", "/b.txt"]);
        remove_tree(&s, "/b.txt", false).await.unwrap();
        assert_eq!(s.paths(), vec!["/"]);
    }

    #[tokio::test]
    async fn sizes_a_folder() {
        let s = sample();
        assert_eq!(tree_size(&s, "/a", true).await.unwrap(), 6);
        assert_eq!(tree_size(&s, "/b.txt", false).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn copies_a_folder_on_the_server() {
        let s = sample();
        copy_tree(&s, "/a", "/a copy", true, None).await.unwrap();
        let p = s.paths();
        for want in ["/a copy", "/a copy/one.txt", "/a copy/sub/two.txt", "/a copy/sub/deep/three.txt"] {
            assert!(p.iter().any(|x| x == want), "missing {want} in {p:?}");
        }
        assert_eq!(s.read_file("/a copy/sub/deep/three.txt", 0).await.unwrap(), b"333");
        assert_eq!(s.read_file("/a/sub/deep/three.txt", 0).await.unwrap(), b"333", "source is untouched");
    }

    #[tokio::test]
    async fn downloads_and_uploads_a_folder() {
        let s = sample();
        let tmp = std::env::temp_dir().join(format!("ams-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let bytes = download_tree(&s, "/a", true, &tmp.join("a"), None).await.unwrap();
        assert_eq!(bytes, 6);
        assert_eq!(std::fs::read(tmp.join("a/sub/deep/three.txt")).unwrap(), b"333");
        assert_eq!(local_size(&tmp.join("a")), 6);
        // Upload it back under a new name, merging into a folder that exists.
        let t = MemSftp::with(&[("/dest", None)]);
        let up = upload_tree(&t, &tmp.join("a"), "/dest/a", None).await.unwrap();
        assert_eq!(up, 6);
        assert_eq!(t.read_file("/dest/a/sub/two.txt", 0).await.unwrap(), b"22");
        upload_tree(&t, &tmp.join("a"), "/dest/a", None).await.unwrap();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn cancellable_tree_aborts_before_moving_files() {
        let s = sample();
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let tmp = std::env::temp_dir().join(format!("ams-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let err = download_tree_cancellable(&s, "/a", true, &tmp.join("a"), None, Some(flag.clone()))
            .await
            .unwrap_err();
        assert!(crate::sftp::is_cancelled_err(&err), "unexpected error: {err}");
        assert!(!tmp.join("a").exists());

        let err2 = copy_tree_cancellable(&s, "/a", "/a copy", true, None, Some(flag))
            .await
            .unwrap_err();
        assert!(crate::sftp::is_cancelled_err(&err2));
    }
}
