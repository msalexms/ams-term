//! Background work behind the remote-files panel: copy, move, delete, chmod, whole-folder
//! transfers and "open with the default app".

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use ams_core::sftp_tree;
use ams_core::SessionId;

use super::{AmsTermApp, BgMessage};
use crate::actions::SftpOp;

impl AmsTermApp {
    /// Uploads local files and folders (dropped on the window, or picked) to `remote_dir`.
    pub(super) fn upload_paths(&mut self, ctx: &egui::Context, session_id: SessionId, remote_dir: String, paths: Vec<String>) {
        let Some(sftp) = self.manager.get_session(&session_id).and_then(|s| s.sftp()) else {
            return;
        };
        let (tid, progress, total, cancel) =
            self.begin_transfer(format!("Uploading {} item(s)", paths.len()));
        total.store(
            paths.iter().map(|p| sftp_tree::local_size(std::path::Path::new(p))).sum(),
            Ordering::Relaxed,
        );
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        self.runtime.spawn(async move {
            let (mut done, mut failed, mut cancelled) = (0usize, None::<String>, false);
            for p in &paths {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let local = std::path::Path::new(p);
                let Some(name) = local.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                    continue;
                };
                if let Err(e) = sftp_tree::validate_entry_name(&name) {
                    failed = Some(format!("{name}: {e}"));
                    continue;
                }
                let remote = sftp_tree::join(&remote_dir, &name);
                match sftp_tree::upload_tree_cancellable(
                    sftp.as_ref(),
                    local,
                    &remote,
                    Some(progress.clone()),
                    Some(cancel.clone()),
                )
                .await
                {
                    Ok(_) => done += 1,
                    Err(e) if ams_core::is_cancelled_err(&e) => {
                        cancelled = true;
                        break;
                    }
                    Err(e) => failed = Some(format!("{name}: {e}")),
                }
            }
            let _ = tx.send(BgMessage::TransferFinished(tid));
            let _ = tx.send(if cancelled {
                BgMessage::InfoToast("Upload cancelled".to_string())
            } else {
                match failed {
                    Some(err) => BgMessage::ErrorToast(format!("Upload failed — {err}")),
                    None => BgMessage::InfoToast(format!("Uploaded {done} item(s) to {remote_dir}")),
                }
            });
            if let Ok(entries) = sftp.list_dir(&remote_dir).await {
                let _ = tx.send(BgMessage::SftpListed { session_id, path: remote_dir, entries, resolved_home: None });
            }
            ctx2.request_repaint();
        });
    }

    pub(super) fn run_sftp_op(&mut self, ctx: &egui::Context, session_id: SessionId, op: SftpOp) {
        let Some(sftp) = self.manager.get_session(&session_id).and_then(|s| s.sftp()) else {
            return;
        };
        let cur = self.sidebar.sftp.current_path.clone();
        let tx = self.bg_tx.clone();
        let ctx2 = ctx.clone();
        // Sends the refreshed listing of the folder being viewed.
        let relist = {
            let (sftp, tx, sid, cur) = (sftp.clone(), tx.clone(), session_id.clone(), cur.clone());
            move || {
                let (sftp, tx, sid, cur) = (sftp.clone(), tx.clone(), sid.clone(), cur.clone());
                async move {
                    if let Ok(entries) = sftp.list_dir(&cur).await {
                        let _ = tx.send(BgMessage::SftpListed { session_id: sid, path: cur, entries, resolved_home: None });
                    }
                }
            }
        };
        match op {
            SftpOp::NewFile { path } => {
                self.runtime.spawn(async move {
                    match sftp.write_file(&path, b"").await {
                        Ok(()) => relist().await,
                        Err(e) => {
                            let _ = tx.send(BgMessage::ErrorToast(format!("Could not create the file: {e}")));
                        }
                    }
                    ctx2.request_repaint();
                });
            }
            SftpOp::Move { items, to_dir } => {
                self.runtime.spawn(async move {
                    let (mut moved, mut failed) = (0usize, Vec::new());
                    let to_dir_norm = to_dir.trim_end_matches('/');
                    for from in &items {
                        let name = from.rsplit('/').next().unwrap_or("");
                        let to = sftp_tree::join(&to_dir, name);
                        let from_norm = from.trim_end_matches('/');
                        // Moving an item onto itself is a no-op, not an error.
                        if *from == to || from_norm == to_dir_norm {
                            moved += 1;
                            continue;
                        }
                        // `to_dir` may not be a folder inside `from`.
                        let inside_from = to_dir_norm.len() > from_norm.len()
                            && to_dir_norm.starts_with(from_norm)
                            && to_dir_norm.as_bytes()[from_norm.len()] == b'/';
                        if inside_from {
                            failed.push(format!("{name}: cannot move a folder into itself"));
                            continue;
                        }
                        match sftp.rename(from, &to).await {
                            Ok(()) => moved += 1,
                            Err(e) => failed.push(format!("{name}: {e}")),
                        }
                    }
                    relist().await;
                    let _ = tx.send(if failed.is_empty() {
                        BgMessage::InfoToast(format!("Moved {moved} item(s)"))
                    } else {
                        BgMessage::ErrorToast(format!("Move failed — {}", failed.join("; ")))
                    });
                    ctx2.request_repaint();
                });
            }
            SftpOp::Copy { items, to_dir } => {
                let (tid, progress, total, cancel) =
                    self.begin_transfer(format!("Copying {} item(s)", items.len()));
                self.runtime.spawn(async move {
                    let mut sum = 0u64;
                    for (p, d) in &items {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        sum += sftp_tree::tree_size(sftp.as_ref(), p, *d).await.unwrap_or(0);
                    }
                    total.store(sum, Ordering::Relaxed);
                    let mut taken: Vec<String> = sftp
                        .list_dir(&to_dir)
                        .await
                        .map(|v| v.into_iter().map(|e| e.name).collect())
                        .unwrap_or_default();
                    let (mut copied, mut failed, mut cancelled) = (0usize, Vec::new(), false);
                    for (from, is_dir) in &items {
                        if cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break;
                        }
                        let name = from.rsplit('/').next().unwrap_or("").to_string();
                        if let Err(e) = sftp_tree::validate_entry_name(&name) {
                            failed.push(format!("{name}: {e}"));
                            continue;
                        }
                        if *is_dir && (to_dir == *from || to_dir.starts_with(&format!("{from}/"))) {
                            failed.push(format!("{name}: cannot copy a folder into itself"));
                            continue;
                        }
                        let unique = sftp_tree::unique_name(&taken, &name);
                        let to = sftp_tree::join(&to_dir, &unique);
                        match sftp_tree::copy_tree_cancellable(
                            sftp.as_ref(),
                            from,
                            &to,
                            *is_dir,
                            Some(progress.clone()),
                            Some(cancel.clone()),
                        )
                        .await
                        {
                            Ok(()) => {
                                copied += 1;
                                taken.push(unique);
                            }
                            Err(e) if ams_core::is_cancelled_err(&e) => {
                                cancelled = true;
                                break;
                            }
                            Err(e) => failed.push(format!("{name}: {e}")),
                        }
                    }
                    let _ = tx.send(BgMessage::TransferFinished(tid));
                    relist().await;
                    let _ = tx.send(if cancelled {
                        BgMessage::InfoToast("Copy cancelled".to_string())
                    } else if failed.is_empty() {
                        BgMessage::InfoToast(format!("Copied {copied} item(s)"))
                    } else {
                        BgMessage::ErrorToast(format!("Copy failed — {}", failed.join("; ")))
                    });
                    ctx2.request_repaint();
                });
            }
            SftpOp::Delete { items } => {
                self.runtime.spawn(async move {
                    let mut failed = Vec::new();
                    for (path, is_dir) in &items {
                        if let Err(e) = sftp_tree::remove_tree(sftp.as_ref(), path, *is_dir).await {
                            failed.push(format!("{path}: {e}"));
                        }
                    }
                    relist().await;
                    if !failed.is_empty() {
                        let _ = tx.send(BgMessage::ErrorToast(format!("{} not deleted — {}", failed.len(), failed.join("; "))));
                    }
                    ctx2.request_repaint();
                });
            }
            SftpOp::Chmod { path, mode, recursive, is_dir } => {
                self.runtime.spawn(async move {
                    let mut res = sftp.set_permissions(&path, mode).await;
                    if res.is_ok() && recursive && is_dir {
                        let mut stack = vec![path.clone()];
                        'walk: while let Some(d) = stack.pop() {
                            let Ok(list) = sftp.list_dir(&d).await else { continue };
                            for e in list.into_iter().filter(|e| e.name != "." && e.name != "..") {
                                // Files keep their own execute bits out of a folder-style mode.
                                let m = if e.is_dir { mode } else { mode & !0o111 | (e.permissions.unwrap_or(0) & 0o111) };
                                if let Err(err) = sftp.set_permissions(&e.path, m).await {
                                    res = Err(err);
                                    break 'walk;
                                }
                                if e.is_dir && !e.is_symlink {
                                    stack.push(e.path);
                                }
                            }
                        }
                    }
                    relist().await;
                    let _ = tx.send(match res {
                        Ok(()) => BgMessage::InfoToast(format!("Permissions set to {:04o}", mode & 0o7777)),
                        Err(e) => BgMessage::ErrorToast(e.to_string()),
                    });
                    ctx2.request_repaint();
                });
            }
            SftpOp::Download { items } => {
                let Some(dir) = rfd::FileDialog::new().set_title("Download to folder").pick_folder() else {
                    return;
                };
                let (tid, progress, total, cancel) =
                    self.begin_transfer(format!("Downloading {} item(s)", items.len()));
                self.runtime.spawn(async move {
                    let mut sum = 0u64;
                    for (p, _, d) in &items {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        sum += sftp_tree::tree_size(sftp.as_ref(), p, *d).await.unwrap_or(0);
                    }
                    total.store(sum, Ordering::Relaxed);
                    let (mut ok, mut failed, mut cancelled) = (0usize, Vec::new(), false);
                    for (remote, name, is_dir) in &items {
                        if cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break;
                        }
                        if let Err(e) = sftp_tree::validate_entry_name(name) {
                            failed.push(format!("{name}: {e}"));
                            continue;
                        }
                        let local = dir.join(name);
                        match sftp_tree::download_tree_cancellable(
                            sftp.as_ref(),
                            remote,
                            *is_dir,
                            &local,
                            Some(progress.clone()),
                            Some(cancel.clone()),
                        )
                        .await
                        {
                            Ok(_) => ok += 1,
                            Err(e) if ams_core::is_cancelled_err(&e) => {
                                cancelled = true;
                                break;
                            }
                            Err(e) => failed.push(format!("{name}: {e}")),
                        }
                    }
                    let _ = tx.send(BgMessage::TransferFinished(tid));
                    let _ = tx.send(if cancelled {
                        BgMessage::InfoToast("Download cancelled".to_string())
                    } else if failed.is_empty() {
                        BgMessage::InfoToast(format!("Downloaded {ok} item(s) to {}", dir.display()))
                    } else {
                        BgMessage::ErrorToast(format!("Download failed — {}", failed.join("; ")))
                    });
                    ctx2.request_repaint();
                });
            }
            SftpOp::Upload { remote_dir, folder } => {
                let picked: Vec<PathBuf> = if folder {
                    rfd::FileDialog::new().pick_folder().into_iter().collect()
                } else {
                    rfd::FileDialog::new().pick_files().unwrap_or_default()
                };
                if !picked.is_empty() {
                    let paths = picked.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                    self.upload_paths(ctx, session_id, remote_dir, paths);
                }
            }
            SftpOp::OpenLocal { path, name } => {
                if let Err(e) = sftp_tree::validate_entry_name(&name) {
                    let _ = tx.send(BgMessage::ErrorToast(format!("Could not open {name}: {e}")));
                    return;
                }
                let dir = std::env::temp_dir().join("ams-term-open").join(uuid_short());
                let local = dir.join(&name);
                self.set_toast(format!("Opening {name}…"));
                self.runtime.spawn(async move {
                    if let Err(e) = sftp.download_file(&path, &local).await {
                        let _ = tx.send(BgMessage::ErrorToast(format!("Could not download {name}: {e}")));
                        return;
                    }
                    if let Err(e) = open_with_default_app(&local) {
                        let _ = tx.send(BgMessage::ErrorToast(format!("Could not open {name}: {e}")));
                        return;
                    }
                    // Upload again whenever the local copy is saved (for up to two hours).
                    let mut last = tokio::fs::metadata(&local).await.and_then(|m| m.modified()).ok();
                    for _ in 0..(2 * 60 * 60) {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        let now = tokio::fs::metadata(&local).await.and_then(|m| m.modified()).ok();
                        if now.is_some() && now != last {
                            last = now;
                            // Give the editor a moment to finish writing.
                            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                            let msg = match sftp.upload_file(&local, &path).await {
                                Ok(_) => BgMessage::InfoToast(format!("{name} saved to the server")),
                                Err(e) => BgMessage::ErrorToast(format!("Could not upload {name}: {e}")),
                            };
                            let _ = tx.send(msg);
                            ctx2.request_repaint();
                        }
                    }
                });
            }
        }
    }
}

fn uuid_short() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

/// Opens a file with whatever the OS associates with it.
fn open_with_default_app(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;

        // Launch the file through Win32 ShellExecuteW directly. This avoids
        // `cmd.exe /c start` entirely, so a path containing `&`, `|`, spaces or
        // other shell metacharacters cannot be parsed as a command.
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *const std::ffi::c_void,
                operation: *const u16,
                file: *const u16,
                parameters: *const u16,
                directory: *const u16,
                show_cmd: i32,
            ) -> isize;
        }

        const SW_SHOWNORMAL: i32 = 1;
        const SE_ERR_ACCESSDENIED: isize = 5;
        const SE_ERR_NOASSOC: isize = 31;

        let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        let mut file: Vec<u16> = path.as_os_str().encode_wide().collect();
        file.push(0);

        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if rc > 32 {
            Ok(())
        } else if rc == SE_ERR_ACCESSDENIED {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("ShellExecuteW could not open '{}' (access denied)", path.display()),
            ))
        } else if rc == SE_ERR_NOASSOC {
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("No application is associated with '{}'", path.display()),
            ))
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("ShellExecuteW failed to open '{}' (code {rc})", path.display()),
            ))
        }
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn().map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn().map(|_| ())
    }
}
