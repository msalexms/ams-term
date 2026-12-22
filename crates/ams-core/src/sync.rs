//! One-way folder sync over SFTP, in the spirit of `rsync`: only what differs is copied.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use tokio::task::JoinSet;

use crate::jobs::Job;
use crate::sftp::SftpClient;
use crate::sftp_tree::{join, validate_entry_name};

/// Requests in flight at once: most of the time on small files is waiting for the server.
const PARALLEL: usize = 6;
const COMPARE_CHUNK: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub direction: SyncDirection,
    pub local: PathBuf,
    pub remote: String,
    pub dry_run: bool,
    /// Remove what the destination has and the source doesn't.
    pub delete: bool,
    /// Compare the contents of files of the same size, instead of their dates.
    pub compare_content: bool,
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Item {
    is_dir: bool,
    size: u64,
    modified: u64,
}

/// Relative path (`a/b.txt`) → what is there. Parents sort before their children.
type Tree = BTreeMap<String, Item>;

/// `*` and `?` as in a shell; `*` stays inside a folder.
fn wildcard(pattern: &[char], text: &[char]) -> bool {
    match (pattern.first(), text.first()) {
        (None, None) => true,
        (Some('*'), _) => wildcard(&pattern[1..], text) || text.first().is_some_and(|c| *c != '/') && wildcard(pattern, &text[1..]),
        (Some('?'), Some(c)) if *c != '/' => wildcard(&pattern[1..], &text[1..]),
        (Some(p), Some(c)) if p == c => wildcard(&pattern[1..], &text[1..]),
        _ => false,
    }
}

/// A pattern without `/` matches a name at any depth; with one, the path from the root.
fn excluded(rel: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| {
        let p = p.trim().trim_end_matches('/');
        let subject = if p.contains('/') { rel } else { rel.rsplit('/').next().unwrap_or(rel) };
        let p = p.trim_start_matches("./").trim_start_matches('/');
        !p.is_empty() && wildcard(&p.chars().collect::<Vec<_>>(), &subject.chars().collect::<Vec<_>>())
    })
}

fn scan_local(root: &Path, exclude: &[String], skipped: &mut Vec<String>) -> anyhow::Result<Tree> {
    let mut tree = Tree::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| anyhow::anyhow!("Cannot read '{}': {e}", dir.display()))?;
        for e in entries {
            let e = e?;
            let rel = format!("{prefix}{}", e.file_name().to_string_lossy());
            if excluded(&rel, exclude) {
                continue;
            }
            let meta = e.metadata()?;
            if meta.file_type().is_symlink() {
                skipped.push(rel);
                continue;
            }
            let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            if meta.is_dir() {
                stack.push((e.path(), format!("{rel}/")));
            }
            tree.insert(rel, Item { is_dir: meta.is_dir(), size: meta.len(), modified });
        }
    }
    Ok(tree)
}

async fn scan_remote(c: &Arc<dyn SftpClient>, root: &str, exclude: &[String], skipped: &mut Vec<String>, job: &Job) -> anyhow::Result<Tree> {
    let mut tree = Tree::new();
    let mut waiting = vec![String::new()];
    let mut running = JoinSet::new();
    loop {
        while running.len() < PARALLEL && let Some(rel) = waiting.pop() {
            let (c, dir) = (c.clone(), if rel.is_empty() { root.to_string() } else { join(root, &rel) });
            running.spawn(async move { c.list_dir(&dir).await.map(|list| (rel, list)) });
        }
        let Some(done) = running.join_next().await else { return Ok(tree) };
        if job.stop_requested() {
            anyhow::bail!("Stopped");
        }
        let (prefix, list) = done??;
        for e in list.into_iter().filter(|e| e.name != "." && e.name != "..") {
            let name = validate_entry_name(&e.name)?;
            let rel = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
            if excluded(&rel, exclude) {
                continue;
            }
            if e.is_symlink {
                skipped.push(rel);
                continue;
            }
            if e.is_dir {
                waiting.push(rel.clone());
            }
            tree.insert(rel, Item { is_dir: e.is_dir, size: e.size, modified: e.modified_unix.unwrap_or(0) });
        }
    }
}

fn local_path(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part))
}

async fn same_content(c: &dyn SftpClient, local: &Path, remote: &str, size: u64) -> anyhow::Result<bool> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(local).await?;
    let mut at = 0u64;
    while at < size {
        let theirs = c.read_range(remote, at, COMPARE_CHUNK, None).await?;
        let mut ours = vec![0u8; theirs.len()];
        if theirs.is_empty() || file.read_exact(&mut ours).await.is_err() || ours != theirs {
            return Ok(false);
        }
        at += theirs.len() as u64;
    }
    Ok(true)
}

/// Runs a sync, writing each change (or, in a dry run, each one it would make) to the job.
pub async fn run(c: Arc<dyn SftpClient>, opts: SyncOptions, job: Arc<Job>) -> anyhow::Result<Option<i32>> {
    let upload = opts.direction == SyncDirection::Upload;
    let remote = match opts.remote.trim() {
        "" => anyhow::bail!("remote_path is empty"),
        // SFTP has no `~`, but relative paths start at the home folder.
        "~" => c.canonicalize(".").await?,
        p => {
            let p = p.strip_prefix("~/").unwrap_or(p);
            c.canonicalize(p).await.unwrap_or_else(|_| p.to_string())
        }
    };
    if !opts.local.is_absolute() {
        anyhow::bail!("local_path must be an absolute path");
    }
    if opts.delete && (if upload { remote.trim_matches('/').is_empty() } else { opts.local.parent().is_none() }) {
        anyhow::bail!("delete is not allowed on a whole drive or file system");
    }

    // The source must be there; a missing destination is created.
    let mut skipped = Vec::new();
    let local_there = opts.local.is_dir();
    let remote_there = match c.list_dir(&remote).await {
        Ok(_) => true,
        // Only a path that isn't there counts as empty: a folder that can't be read must not
        // look like one to fill in or, with `delete`, to empty.
        Err(err) if c.stat(&remote).await.is_ok() => return Err(err),
        Err(_) => false,
    };
    if upload && !local_there {
        anyhow::bail!("'{}' is not a folder on this PC", opts.local.display());
    }
    if !upload && !remote_there {
        anyhow::bail!("'{remote}' is not a folder on the server");
    }
    if !local_there && opts.local.exists() {
        anyhow::bail!("'{}' exists and is not a folder", opts.local.display());
    }
    let locals = if local_there {
        let (root, ex) = (opts.local.clone(), opts.exclude.clone());
        let (tree, links) = tokio::task::spawn_blocking(move || {
            let mut links = Vec::new();
            scan_local(&root, &ex, &mut links).map(|t| (t, links))
        })
        .await??;
        skipped.extend(links);
        tree
    } else {
        Tree::new()
    };
    let remotes = if remote_there { scan_remote(&c, &remote, &opts.exclude, &mut skipped, &job).await? } else { Tree::new() };
    let (source, dest) = if upload { (&locals, &remotes) } else { (&remotes, &locals) };

    let mut dirs = Vec::new();
    let mut copies = Vec::new();
    let mut same = 0usize;
    let mut problems = 0i32;
    let mut to_compare = Vec::new();
    let skipped_set: HashSet<&str> = skipped.iter().map(String::as_str).collect();
    for (rel, item) in source {
        if skipped_set.contains(rel.as_str()) {
            continue;
        }
        match dest.get(rel) {
            Some(d) if d.is_dir != item.is_dir => {
                problems += 1;
                job.push_line(&format!("error {rel}: a file on one side and a folder on the other"));
            }
            Some(_) if item.is_dir => {}
            None if item.is_dir => dirs.push(rel.clone()),
            None => copies.push((rel.clone(), item.size, "new")),
            Some(d) if d.size != item.size => copies.push((rel.clone(), item.size, "size differs")),
            Some(_) if opts.compare_content => to_compare.push((rel.clone(), item.size)),
            Some(d) if item.modified > d.modified => copies.push((rel.clone(), item.size, "newer")),
            Some(_) => same += 1,
        }
    }
    let mut running = JoinSet::new();
    let mut to_compare = to_compare.into_iter();
    loop {
        while running.len() < PARALLEL && !job.stop_requested() && let Some((rel, size)) = to_compare.next() {
            let (c, l, r) = (c.clone(), local_path(&opts.local, &rel), join(&remote, &rel));
            running.spawn(async move { same_content(c.as_ref(), &l, &r, size).await.map(|eq| (rel, size, eq)) });
        }
        let Some(done) = running.join_next().await else { break };
        let (rel, size, eq) = done??;
        if eq { same += 1 } else { copies.push((rel, size, "content differs")) }
    }
    if job.stop_requested() {
        anyhow::bail!("Stopped");
    }

    // Children sort after their parents, so the reverse order empties folders before removing them.
    // What was skipped (links) or excluded is never listed here, and its folders are kept.
    let extra: Vec<(String, bool)> = if opts.delete {
        if source.values().all(|i| i.is_dir) {
            anyhow::bail!("The source has no files: refusing to delete everything on the other side");
        }
        dest.iter().rev().filter(|(rel, _)| !source.contains_key(*rel) && !skipped_set.contains(rel.as_str())).map(|(rel, i)| (rel.clone(), i.is_dir)).collect()
    } else {
        Vec::new()
    };

    let would = if opts.dry_run { "would " } else { "" };
    let verb = if upload { "upload" } else { "download" };
    let total: u64 = copies.iter().map(|(_, s, _)| s).sum();
    let count = (copies.len(), extra.len());
    if opts.dry_run {
        for rel in &dirs {
            job.push_line(&format!("would create folder {rel}/"));
        }
        for (rel, size, why) in &copies {
            job.push_line(&format!("would {verb} {rel} ({size} bytes, {why})"));
        }
        for (rel, is_dir) in &extra {
            job.push_line(&format!("would delete {rel}{}", if *is_dir { "/" } else { "" }));
        }
    } else {
        if upload && !remote_there {
            let mut at = if remote.starts_with('/') { "/".to_string() } else { String::new() };
            for part in remote.split('/').filter(|p| !p.is_empty()) {
                at = if at.is_empty() { part.to_string() } else { join(&at, part) };
                if c.stat(&at).await.is_err() {
                    c.mkdir(&at).await?;
                }
            }
        } else if !upload {
            std::fs::create_dir_all(&opts.local)?;
        }
        for rel in &dirs {
            if upload {
                c.mkdir(&join(&remote, rel)).await?;
            } else {
                std::fs::create_dir_all(local_path(&opts.local, rel))?;
            }
        }
        // A stop waits for the files being copied: cutting one leaves neither the old nor the new.
        let mut running = JoinSet::new();
        let mut copies = copies.into_iter();
        loop {
            while running.len() < PARALLEL && !job.stop_requested() && let Some((rel, _, why)) = copies.next() {
                let (c, l, r) = (c.clone(), local_path(&opts.local, &rel), join(&remote, &rel));
                running.spawn(async move {
                    let res = if upload { c.upload_file(&l, &r).await } else { c.download_file(&r, &l).await };
                    (rel, why, res)
                });
            }
            let Some(done) = running.join_next().await else { break };
            let (rel, why, res) = done?;
            match res {
                Ok(bytes) => job.push_line(&format!("{verb} {rel} ({bytes} bytes, {why})")),
                Err(err) => {
                    problems += 1;
                    job.push_line(&format!("error {rel}: {err}"));
                }
            }
        }
        if job.stop_requested() {
            anyhow::bail!("Stopped");
        }
        if problems > 0 && !extra.is_empty() {
            job.push_line("Nothing was deleted, because some files could not be copied");
        } else {
            for (rel, is_dir) in &extra {
                if job.stop_requested() {
                    anyhow::bail!("Stopped");
                }
                let res = match (upload, is_dir) {
                    (true, true) => c.remove_dir(&join(&remote, rel)).await,
                    (true, false) => c.remove_file(&join(&remote, rel)).await,
                    (false, true) => std::fs::remove_dir(local_path(&opts.local, rel)).map_err(Into::into),
                    (false, false) => std::fs::remove_file(local_path(&opts.local, rel)).map_err(Into::into),
                };
                match res {
                    Ok(()) => job.push_line(&format!("delete {rel}{}", if *is_dir { "/" } else { "" })),
                    // It holds something excluded or a link.
                    Err(_) if *is_dir => job.push_line(&format!("kept {rel}/ (not empty)")),
                    Err(err) => {
                        problems += 1;
                        job.push_line(&format!("error {rel}: {err}"));
                    }
                }
            }
        }
    }
    if !skipped.is_empty() {
        job.push_line(&format!("skipped {} symbolic link(s): {}", skipped.len(), skipped.iter().take(20).cloned().collect::<Vec<_>>().join(", ")));
    }
    job.push_line(&format!("Done: {would}{verb} {} file(s), {total} bytes; {would}delete {}; {same} already the same; {problems} problem(s)", count.0, count.1));
    Ok(Some(i32::from(problems > 0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{JobKind, JobList, JobStatus};
    use crate::sftp_tree::mem::MemSftp;
    use std::time::Duration;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(files: &[(&str, &str)]) -> Self {
            let dir = std::env::temp_dir().join(format!("ams-sync-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).unwrap();
            for (p, text) in files {
                let p = local_path(&dir, p);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn sync(c: &Arc<MemSftp>, opts: SyncOptions) -> (JobStatus, String) {
        let client: Arc<dyn SftpClient> = c.clone();
        let job = JobList::default().start("s", JobKind::Sync, "sync".into(), None, |job| run(client, opts, job), || {}).unwrap();
        job.wait(0, false, Duration::from_secs(10)).await;
        let s = job.summary();
        (s.status, format!("{}{}", job.read(0, 1 << 20).text, s.error.unwrap_or_default()))
    }

    fn upload(local: &TempDir) -> SyncOptions {
        SyncOptions { direction: SyncDirection::Upload, local: local.0.clone(), remote: "/srv/app".into(), dry_run: false, delete: false, compare_content: false, exclude: vec!["node_modules".into(), "*.log".into()] }
    }

    #[tokio::test]
    async fn upload_copies_what_differs_and_a_dry_run_changes_nothing() {
        let local = TempDir::new(&[("a.txt", "hello"), ("sub/b.txt", "b"), ("x.log", "no"), ("node_modules/m.js", "no")]);
        let c = Arc::new(MemSftp::with(&[("/srv", None), ("/srv/app", None), ("/srv/app/a.txt", Some("old")), ("/srv/app/gone.txt", Some("x")), ("/srv/app/keep.log", Some("x"))]));
        let before = c.paths();
        let (_, text) = sync(&c, SyncOptions { dry_run: true, delete: true, ..upload(&local) }).await;
        assert_eq!(c.paths(), before, "{text}");
        assert!(text.contains("would upload a.txt (5 bytes, size differs)") && text.contains("would delete gone.txt"), "{text}");
        assert!(!text.contains(".log") && !text.contains("node_modules"), "{text}");

        let (status, text) = sync(&c, SyncOptions { delete: true, ..upload(&local) }).await;
        assert_eq!(status, JobStatus::Finished, "{text}");
        assert_eq!(c.paths(), ["/", "/srv", "/srv/app", "/srv/app/a.txt", "/srv/app/keep.log", "/srv/app/sub", "/srv/app/sub/b.txt"], "{text}");
        assert_eq!(c.read_file("/srv/app/a.txt", 100).await.unwrap(), b"hello");
    }

    #[tokio::test]
    async fn content_comparison_finds_a_change_of_the_same_size() {
        let local = TempDir::new(&[("a.txt", "new"), ("b.txt", "same")]);
        let c = Arc::new(MemSftp::with(&[("/srv", None), ("/srv/app", None), ("/srv/app/a.txt", Some("old")), ("/srv/app/b.txt", Some("same"))]));
        let (_, text) = sync(&c, SyncOptions { compare_content: true, ..upload(&local) }).await;
        assert!(text.contains("upload a.txt (3 bytes, content differs)") && text.contains("1 already the same"), "{text}");
    }

    #[tokio::test]
    async fn a_missing_or_empty_source_never_empties_the_destination() {
        let local = TempDir::new(&[]);
        let c = Arc::new(MemSftp::with(&[("/srv", None), ("/srv/app", None), ("/srv/app/a.txt", Some("x"))]));
        let (status, text) = sync(&c, SyncOptions { delete: true, ..upload(&local) }).await;
        assert_eq!(status, JobStatus::Failed, "{text}");
        let (status, _) = sync(&c, SyncOptions { delete: true, local: local.0.join("nope"), ..upload(&local) }).await;
        assert_eq!(status, JobStatus::Failed);
        assert!(c.paths().contains(&"/srv/app/a.txt".to_string()));
    }

    #[tokio::test]
    async fn download_creates_the_folder_and_its_files() {
        let local = TempDir::new(&[]);
        let c = Arc::new(MemSftp::with(&[("/srv", None), ("/srv/app", None), ("/srv/app/d", None), ("/srv/app/d/a.txt", Some("x"))]));
        let to = local.0.join("copy");
        let (status, text) = sync(&c, SyncOptions { direction: SyncDirection::Download, local: to.clone(), ..upload(&local) }).await;
        assert_eq!(status, JobStatus::Finished, "{text}");
        assert_eq!(std::fs::read_to_string(to.join("d").join("a.txt")).unwrap(), "x");
    }

    #[test]
    fn exclude_patterns() {
        let ex = |rel: &str, p: &str| excluded(rel, &[p.to_string()]);
        assert!(ex("a/b/.git", ".git") && ex("a/x.pyc", "*.pyc") && ex("build/out", "build/*") && ex("dist", "dist/"));
        assert!(!ex("a/build/out", "build/*") && !ex("src/main.py", "*.pyc") && !ex("a", ""));
    }
}
