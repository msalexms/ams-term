//! The tools that work apart from the terminals: independent commands and jobs, folder sync,
//! and the user's saved profiles, folders, snippets and settings.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ams_core::jobs::{sh_quote, sh_quote_path};
use ams_core::sync::{SyncDirection, SyncOptions};
use ams_core::{CredentialVault, ExecRequest, Job, JobKind, JobStatus, JobSummary, SavedProtocol, SavedSession, SavedSnippet, SessionManager};
use serde_json::{Value, json};

use super::{
    DEFAULT_COMMAND_TIMEOUT_MS, DEFAULT_MAX_BYTES, ToolOutcome, arg_bool, arg_str, arg_u64, clamp_max_bytes_u64, get_session_and_id, json_text, req_str, req_str_array,
    summarize_command,
};

/// Below the 120 s after which `ams-term-mcp` and most clients give up on a call.
const MAX_WAIT_MS: u64 = 110_000;

/// Stops a job if the call that waits for it is cancelled.
struct StopOnDrop(Option<Arc<Job>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(job) = &self.0 {
            job.request_stop();
        }
    }
}

fn job_payload(job: &Job, since: u64, max_bytes: usize) -> (JobSummary, Value, bool) {
    // The state first: output written until then is in what is read next.
    let s = job.summary();
    let out = job.read(since, max_bytes);
    let running = s.status == JobStatus::Running;
    let mut v = json!({
        "job_id": s.job_id,
        "session_id": s.session_id,
        "status": s.status,
        "exit_code": s.exit_code,
        "elapsed_ms": s.elapsed_ms,
        "output": out.text,
        "next_seq": out.next_seq,
        "truncated": out.truncated,
    });
    if let Some(err) = &s.error {
        v["error"] = json!(err);
    }
    if out.dropped {
        v["dropped"] = json!(true);
    }
    if running {
        v["note"] = json!("Still running. Call read_job with this job_id and since_seq = next_seq, or stop_job to end it.");
    } else if out.truncated {
        v["note"] = json!("More output is kept. Call read_job with this job_id and since_seq = next_seq.");
    }
    (s, v, running || out.truncated)
}

/// Waits for a job the call started and answers with it. A job that ended and was read whole
/// leaves nothing behind.
async fn job_outcome(manager: &SessionManager, job: Arc<Job>, wait: Duration, any_output: bool, max_bytes: usize, what: &str) -> Result<ToolOutcome, String> {
    let mut guard = StopOnDrop(Some(job.clone()));
    if !wait.is_zero() {
        job.wait(0, any_output, wait).await;
    }
    guard.0 = None;
    let (s, mut v, keep) = job_payload(&job, 0, max_bytes);
    if !keep {
        manager.jobs().forget(&job.id);
        v.as_object_mut().expect("an object").remove("job_id");
    }
    if s.status == JobStatus::Failed && s.output_seq == 0 {
        manager.jobs().forget(&job.id);
        return Err(s.error.unwrap_or_else(|| "The job failed".to_string()));
    }
    let state = match (s.status, s.exit_code) {
        (JobStatus::Running, _) => format!("running as {}", s.job_id),
        (_, Some(code)) if code != 0 => format!("exit {code}"),
        (JobStatus::Finished, _) => "done".to_string(),
        (JobStatus::Failed, _) => "failed".to_string(),
        (JobStatus::Stopped, _) => "stopped".to_string(),
    };
    Ok(ToolOutcome { text: json_text(&v)?, session_id: Some(s.session_id), summary: format!("{what} ({state})") })
}

fn wait_ms(args: &Value, key: &str, default: u64) -> Duration {
    Duration::from_millis(arg_u64(args, key).unwrap_or(default).min(MAX_WAIT_MS))
}

fn max_bytes(args: &Value) -> usize {
    arg_u64(args, "max_bytes").map_or(DEFAULT_MAX_BYTES, clamp_max_bytes_u64)
}

fn done(value: &Value, summary: String) -> Result<ToolOutcome, String> {
    Ok(ToolOutcome { text: json_text(value)?, session_id: None, summary })
}

/// A saved password goes only to the server the user saved it for.
pub fn check_saved_target(manager: &SessionManager, saved_id: Option<&str>, host: Option<&str>, port: Option<u16>, username: Option<&str>) -> Result<(), String> {
    let Some(saved) = saved_id.and_then(|id| manager.get_saved_session(id)) else { return Ok(()) };
    let same = host.is_none_or(|h| h == saved.host) && port.is_none_or(|p| p == saved.port) && username.is_none_or(|u| u == saved.username || saved.username.trim().is_empty());
    if same { Ok(()) } else { Err("host, port and username must match the profile in saved_id; leave them out, or connect without saved_id".to_string()) }
}

pub async fn run(manager: &SessionManager, name: &str, args: &Value) -> Result<ToolOutcome, String> {
    match name {
        "exec_command" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let command = req_str(args, "command")?;
            if command.trim().is_empty() {
                return Err("'command' is empty".to_string());
            }
            let title = summarize_command(&command);
            let req = ExecRequest {
                command,
                cwd: arg_str(args, "cwd").filter(|c| !c.trim().is_empty()),
                stdin: arg_str(args, "stdin").map(String::into_bytes),
            };
            let job = manager.start_exec(&session, JobKind::Command, title.clone(), req).map_err(|e| e.to_string())?;
            let wait = if arg_bool(args, "background").unwrap_or(false) { Duration::ZERO } else { wait_ms(args, "timeout_ms", DEFAULT_COMMAND_TIMEOUT_MS) };
            job_outcome(manager, job, wait, false, max_bytes(args), &format!("exec on {session_id}: {title}")).await
        }
        "follow_log" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            // Read only mode allows this tool, so it reaches the files `sftp_read` does and no more.
            if session.agent_sftp().is_none() {
                return Err("follow_log needs an SSH or WSL session. In a local Windows shell use exec_command with background and Get-Content -Wait".to_string());
            }
            let path = req_str(args, "path")?;
            let lines = arg_u64(args, "lines").unwrap_or(50).min(5000);
            let mut command = format!("tail -n {lines} -F -- {}", sh_quote_path(&path));
            if let Some(filter) = arg_str(args, "filter").filter(|f| !f.is_empty()) {
                command.push_str(&format!(" | grep --line-buffered -E -e {}", sh_quote(&filter)));
            }
            let title = format!("Following {path}");
            let job = manager.start_exec(&session, JobKind::FollowLog, title, ExecRequest { command, ..Default::default() }).map_err(|e| e.to_string())?;
            job_outcome(manager, job, Duration::from_secs(2), true, DEFAULT_MAX_BYTES, &format!("following {path} on {session_id}")).await
        }
        "read_job" => {
            let job = find_job(manager, args)?;
            let since = arg_u64(args, "since_seq").unwrap_or(0);
            let wait = wait_ms(args, "wait_ms", 0);
            if !wait.is_zero() {
                job.wait(since, !arg_bool(args, "until_done").unwrap_or(false), wait).await;
            }
            let (s, v, _) = job_payload(&job, since, max_bytes(args));
            Ok(ToolOutcome { text: json_text(&v)?, session_id: Some(s.session_id), summary: format!("read {}: {}", s.job_id, s.title) })
        }
        "list_jobs" => {
            let only = arg_str(args, "session_id");
            let jobs: Vec<JobSummary> = manager.jobs().all().iter().map(|j| j.summary()).filter(|j| only.as_ref().is_none_or(|s| *s == j.session_id)).collect();
            done(&json!(jobs), format!("listed {} job(s)", jobs.len()))
        }
        "stop_job" => {
            let job = find_job(manager, args)?;
            job.request_stop();
            job.wait(0, false, Duration::from_secs(5)).await;
            let s = job.summary();
            Ok(ToolOutcome { text: json_text(&s)?, session_id: Some(s.session_id), summary: format!("stopped {}: {}", s.job_id, s.title) })
        }
        "sync_directory" => {
            let (session_id, session) = get_session_and_id(manager, args)?;
            let sftp = session.agent_sftp().ok_or_else(|| format!("Session '{session_id}' does not have SFTP available"))?;
            let direction = match req_str(args, "direction")?.as_str() {
                "upload" => SyncDirection::Upload,
                "download" => SyncDirection::Download,
                _ => return Err("'direction' must be upload or download".to_string()),
            };
            let opts = SyncOptions {
                direction,
                local: PathBuf::from(req_str(args, "local_path")?),
                remote: req_str(args, "remote_path")?,
                dry_run: arg_bool(args, "dry_run").unwrap_or(true),
                delete: arg_bool(args, "delete").unwrap_or(false),
                compare_content: arg_bool(args, "compare_content").unwrap_or(false),
                exclude: if args["exclude"].is_null() { Vec::new() } else { req_str_array(args, "exclude")? },
            };
            let (from, to) = match direction {
                SyncDirection::Upload => (opts.local.display().to_string(), opts.remote.clone()),
                SyncDirection::Download => (opts.remote.clone(), opts.local.display().to_string()),
            };
            let title = format!("{} {from} → {to}", if opts.dry_run { "Compare" } else { "Sync" });
            let job = manager.start_job(&session, JobKind::Sync, title.clone(), |job| {
                job.announce(&title, None);
                ams_core::sync::run(sftp, opts, job)
            }).map_err(|e| e.to_string())?;
            job_outcome(manager, job, wait_ms(args, "timeout_ms", 60_000), false, max_bytes(args), &title).await
        }
        "save_session_profile" => save_profile(manager, args),
        "delete_session_profile" => {
            let id = req_str(args, "id")?;
            let saved = manager.get_saved_session(&id).ok_or_else(|| format!("Saved session '{id}' not found"))?;
            manager.delete_saved_session(&id).map_err(|e| format!("Could not save: {e}"))?;
            let _ = CredentialVault::delete_secret(&id);
            done(&json!({ "deleted": saved }), format!("deleted profile {}", saved.name))
        }
        "list_session_folders" => {
            let folders: Vec<Value> = manager.session_folders().into_iter().map(|(name, sessions)| json!({ "name": name, "sessions": sessions })).collect();
            done(&json!(folders), format!("listed {} folder(s)", folders.len()))
        }
        "manage_session_folder" => {
            let folder = req_str(args, "name")?;
            let fail = |e: anyhow::Error| e.to_string();
            match req_str(args, "action")?.as_str() {
                "create" => {
                    manager.create_session_folder(&folder).map_err(fail)?;
                    manager.wakeup_ui();
                    done(&json!({ "ok": true, "name": folder.trim() }), format!("created folder {folder}"))
                }
                "rename" => {
                    let to = arg_str(args, "new_name").filter(|n| !n.trim().is_empty()).ok_or("'new_name' is required to rename")?;
                    let moved = manager.rename_session_folder(&folder, &to).map_err(fail)?;
                    done(&json!({ "ok": true, "name": to.trim(), "sessions": moved }), format!("renamed folder {folder} to {to}"))
                }
                "delete" => {
                    let moved = manager.rename_session_folder(&folder, "").map_err(fail)?;
                    done(&json!({ "ok": true, "sessions_ungrouped": moved }), format!("deleted folder {folder}"))
                }
                _ => Err("'action' must be create, rename or delete".to_string()),
            }
        }
        "list_snippets" => {
            let list = manager.snippets();
            done(&json!(list), format!("listed {} snippet(s)", list.len()))
        }
        "save_snippet" => {
            let mut sn = match arg_str(args, "id") {
                Some(id) => find_snippet(manager, &id)?,
                None => SavedSnippet {
                    id: format!("snip-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
                    name: String::new(),
                    category: "Custom".to_string(),
                    command: String::new(),
                    send_enter: true,
                    description: String::new(),
                },
            };
            for (key, field) in [("name", &mut sn.name), ("command", &mut sn.command), ("category", &mut sn.category), ("description", &mut sn.description)] {
                if let Some(v) = arg_str(args, key) {
                    *field = v;
                }
            }
            sn.send_enter = arg_bool(args, "send_enter").unwrap_or(sn.send_enter);
            if sn.name.trim().is_empty() || sn.command.trim().is_empty() {
                return Err("A snippet needs 'name' and 'command'".to_string());
            }
            manager.upsert_snippet(sn.clone()).map_err(|e| format!("Could not save: {e}"))?;
            done(&json!(sn), format!("saved snippet {}", sn.name))
        }
        "delete_snippet" => {
            let sn = find_snippet(manager, &req_str(args, "id")?)?;
            manager.delete_snippet(&sn.id).map_err(|e| format!("Could not save: {e}"))?;
            done(&json!({ "deleted": sn }), format!("deleted snippet {}", sn.name))
        }
        "reload_config" => {
            let report = manager.reload_config().map_err(|e| e.to_string())?;
            done(&json!(report), "reloaded settings, sessions and snippets".to_string())
        }
        other => Err(format!("Unknown tool: {other}")),
    }
}

fn find_job(manager: &SessionManager, args: &Value) -> Result<Arc<Job>, String> {
    let id = req_str(args, "job_id")?;
    manager.jobs().get(&id).ok_or_else(|| format!("Job '{id}' not found: it was read to its end or it is too old"))
}

fn find_snippet(manager: &SessionManager, id: &str) -> Result<SavedSnippet, String> {
    manager.snippets().into_iter().find(|s| s.id == id).ok_or_else(|| format!("Snippet '{id}' not found"))
}

fn save_profile(manager: &SessionManager, args: &Value) -> Result<ToolOutcome, String> {
    if ["password", "passphrase"].iter().any(|k| !args[*k].is_null()) {
        return Err("Passwords can't be set from here: the user types them in the app".to_string());
    }
    let before = match arg_str(args, "id") {
        Some(id) => Some(manager.get_saved_session(&id).ok_or_else(|| format!("Saved session '{id}' not found"))?),
        None => None,
    };
    let mut s = match &before {
        Some(s) => s.clone(),
        None if arg_str(args, "protocol").as_deref() == Some("local") => SavedSession::new_local("", "powershell"),
        None => SavedSession::new_ssh("", "", 22, ""),
    };
    for (key, field) in [("name", &mut s.name), ("host", &mut s.host), ("username", &mut s.username), ("folder", &mut s.folder)] {
        if let Some(v) = arg_str(args, key) {
            *field = v.trim().to_string();
        }
    }
    for (key, field) in [("key_path", &mut s.key_path), ("jump_host", &mut s.jump_host), ("startup_command", &mut s.startup_command), ("shell", &mut s.shell), ("cwd", &mut s.cwd)] {
        if let Some(v) = arg_str(args, key) {
            *field = Some(v.trim().to_string()).filter(|v| !v.is_empty());
        }
    }
    if !args["port"].is_null() {
        s.port = arg_u64(args, "port").and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).ok_or("'port' must be between 1 and 65535")?;
    }
    if !args["color"].is_null() {
        s.color = arg_u64(args, "color").filter(|c| *c <= 6).ok_or("'color' must be between 0 and 6")? as u8;
    }
    s.favorite = arg_bool(args, "favorite").unwrap_or(s.favorite);
    if s.name.is_empty() {
        return Err("A profile needs a 'name'".to_string());
    }
    if s.protocol == SavedProtocol::Ssh && s.host.is_empty() {
        return Err("An SSH profile needs a 'host'".to_string());
    }
    if let Some(old) = &before
        && (&old.host, old.port, &old.username) != (&s.host, s.port, &s.username)
        && CredentialVault::get_secret(&s.id).is_some()
    {
        return Err("This profile has a saved password, which would be sent to the new address. The user can change host, port or username in the app, or you can create another profile".to_string());
    }
    manager.upsert_saved_session(s.clone()).map_err(|e| format!("Could not save: {e}"))?;
    manager.wakeup_ui();
    done(&json!(s), format!("{} profile {}", if before.is_some() { "changed" } else { "created" }, s.name))
}
