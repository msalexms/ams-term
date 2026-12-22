use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast};
use uuid::Uuid;

use crate::ansi::strip_ansi;
use crate::jobs::{AgentView, ExecRequest, Job, JobKind, JobList};
use crate::output_ring::{OutputRing, OutputSlice};
use crate::sftp::SftpClient;
use crate::snippets::{SavedSnippet, SnippetStore};
use crate::storage::{AppSettings, AuthMethod, SavedProtocol, SavedSession, SessionStore};
use crate::terminal::{ScreenSnapshot, TerminalState, Wake, WakeupHook};
use crate::tunnel::TunnelController;

pub type SessionId = String;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellType {
    PowerShell,
    Pwsh,
    Cmd,
    Wsl(String),
    Bash,
    PosixSsh,
}

impl ShellType {
    pub fn display_name(&self) -> String {
        match self {
            Self::PowerShell => "Windows PowerShell".to_string(),
            Self::Pwsh => "PowerShell 7".to_string(),
            Self::Cmd => "Command Prompt".to_string(),
            Self::Wsl(distro) => format!("WSL ({distro})"),
            Self::Bash => "Git Bash".to_string(),
            Self::PosixSsh => "SSH".to_string(),
        }
    }

    /// The hint that [`Self::from_shell_hint`] turns back into this shell (for saving and
    /// reopening a terminal of the same kind).
    pub fn hint(&self) -> String {
        match self {
            Self::Cmd => "cmd".to_string(),
            Self::Pwsh => "pwsh".to_string(),
            Self::Bash => "bash".to_string(),
            Self::Wsl(d) if d.is_empty() || d.eq_ignore_ascii_case("default") => "wsl".to_string(),
            Self::Wsl(d) => format!("wsl:{d}"),
            Self::PowerShell | Self::PosixSsh => "powershell".to_string(),
        }
    }

    pub fn from_shell_hint(hint: Option<&str>) -> Self {
        let Some(h) = hint else {
            return Self::PowerShell;
        };
        let lower = h.trim().to_ascii_lowercase();
        if lower == "cmd" || lower.ends_with("cmd.exe") {
            Self::Cmd
        } else if lower == "pwsh" || lower.ends_with("pwsh.exe") {
            Self::Pwsh
        } else if lower == "bash" || lower.contains("git") {
            Self::Bash
        } else if lower.starts_with("wsl:") {
            // Keep the distro name as written (`Ubuntu-24.04`, not `ubuntu-24.04`).
            Self::Wsl(h.trim()[4..].trim().to_string())
        } else if lower == "wsl" {
            Self::Wsl("default".to_string())
        } else {
            Self::PowerShell
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedShell {
    pub id: String,
    pub label: String,
    pub shell_type: ShellType,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionKind {
    Local {
        shell: ShellType,
        command: String,
        cwd: Option<String>,
    },
    Ssh {
        host: String,
        port: u16,
        username: String,
        saved_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum SessionStatus {
    Connecting,
    Connected,
    Exited(Option<i32>),
    Error(String),
}

impl SessionStatus {
    pub fn is_alive(&self) -> bool {
        matches!(self, Self::Connecting | Self::Connected)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: SessionId,
    pub title: String,
    pub kind: SessionKind,
    pub shell_type: ShellType,
    pub status: SessionStatus,
    pub cols: u16,
    pub rows: u16,
    pub output_seq: u64,
    pub has_sftp: bool,
    pub ai_active_recently: bool,
    /// The session whose agent commands this one shows. Not a session agents can use.
    #[serde(skip)]
    pub agent_view_of: Option<SessionId>,
    /// Runs as administrator.
    #[serde(skip)]
    pub elevated: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenLocalRequest {
    pub shell: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub title: Option<String>,
    /// Run as administrator, after Windows asks the user. Only the app's own menus set it:
    /// it is not read from requests.
    #[serde(skip)]
    pub elevated: bool,
}

impl Default for OpenLocalRequest {
    fn default() -> Self {
        Self {
            shell: None,
            command: None,
            args: Vec::new(),
            cwd: None,
            cols: Some(120),
            rows: Some(36),
            title: None,
            elevated: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpenSshRequest {
    pub saved_id: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub key_path: Option<String>,
    pub passphrase: Option<String>,
    pub auth_method: Option<AuthMethod>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    pub title: Option<String>,
    pub strict_host_key: Option<bool>,
    #[serde(default)]
    pub jump_host: Option<String>,
    #[serde(skip)]
    pub jump_resolved: Option<Box<OpenSshRequest>>,
    #[serde(default)]
    pub agent_forwarding: bool,
    /// Only the desktop can opt into sharing its display, never an API payload.
    #[serde(skip)]
    pub x11_forwarding: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandResult {
    pub command: String,
    pub output: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub truncated: bool,
    pub duration_ms: u64,
    pub next_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitResult {
    pub matched: bool,
    pub timed_out: bool,
    pub text: String,
    pub next_seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentPermissionMode {
    #[default]
    FullAccess,
    ReadOnly,
    Paused,
}

impl AgentPermissionMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::FullAccess => "Full Access",
            Self::ReadOnly => "Read Only",
            Self::Paused => "Paused",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentEvent {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub source: String,
    pub tool: String,
    pub session_id: Option<String>,
    pub summary: String,
    pub allowed: bool,
    /// The call ran but returned an error.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// The tool's arguments as pretty JSON, secrets masked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// What the agent got back, cut to `AGENT_DETAIL_MAX` bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

/// Request and response of one agent call, for the activity log.
#[derive(Debug, Clone, Default)]
pub struct AgentCallDetail {
    pub failed: bool,
    pub request: Option<String>,
    pub response: Option<String>,
    pub duration_ms: Option<u64>,
}

/// Keeps 200 logged calls from holding whole screens and files.
pub const AGENT_DETAIL_MAX: usize = 64 * 1024;

fn cut_detail(mut text: String) -> String {
    if text.len() > AGENT_DETAIL_MAX {
        let total = text.len();
        let mut end = AGENT_DETAIL_MAX;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(&format!("\n… {} more bytes not kept", total - end));
    }
    text
}

#[async_trait]
pub trait SessionTransport: Send + Sync {
    async fn write(&self, data: &[u8]) -> anyhow::Result<()>;
    async fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()>;
    async fn close(&self) -> anyhow::Result<()>;
    fn sftp(&self) -> Option<Arc<dyn SftpClient>> {
        None
    }
    fn tunnels(&self) -> Option<Arc<dyn TunnelController>> {
        None
    }
    async fn exec_command(&self, _command: &str, _timeout: Duration) -> anyhow::Result<String> {
        anyhow::bail!("Background command execution is not supported by this session")
    }
    /// Opens another interactive shell on the same connection, writing to `session`.
    async fn open_shell(&self, _session: Arc<SessionHandle>) -> anyhow::Result<Arc<dyn SessionTransport>> {
        anyhow::bail!("This session cannot open another shell")
    }
    /// Runs a command outside the interactive shell, writing its output to `job` until it ends
    /// or `job.stopped()` resolves. Returns its exit code, when there is one.
    async fn run_exec(&self, _req: ExecRequest, _job: Arc<Job>) -> anyhow::Result<Option<i32>> {
        anyhow::bail!("This session cannot run commands outside its terminal")
    }
}

#[async_trait]
pub trait SessionSpawner: Send + Sync {
    async fn spawn_local(
        &self,
        req: &OpenLocalRequest,
        session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>>;

    async fn spawn_ssh(
        &self,
        req: &OpenSshRequest,
        session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>>;

    fn detect_shells(&self) -> Vec<DetectedShell> {
        Vec::new()
    }
}

pub struct SessionHandle {
    pub id: SessionId,
    title: RwLock<String>,
    pub kind: SessionKind,
    pub shell_type: ShellType,
    status: RwLock<SessionStatus>,
    pub terminal: Arc<TerminalState>,
    output_ring: Mutex<OutputRing>,
    /// Hides an agent command's sentinel wrapper from the painted terminal (SSH only).
    echo_filter: Mutex<Option<crate::echo_filter::EchoFilter>>,
    output_notify: Arc<Notify>,
    transport: RwLock<Option<Arc<dyn SessionTransport>>>,
    last_ai_activity: RwLock<Option<Instant>>,
    pub created_at: DateTime<Utc>,
    agent_view: OnceLock<Arc<AgentView>>,
    /// Opened by an agent and not taken over: what the user types isn't sent.
    agent_only: AtomicBool,
    elevated: AtomicBool,
}

impl SessionHandle {
    pub fn new(
        id: SessionId,
        title: String,
        kind: SessionKind,
        shell_type: ShellType,
        cols: u16,
        rows: u16,
        scrollback_lines: usize,
        wakeup_hook: Option<WakeupHook>,
    ) -> Arc<Self> {
        let terminal = Arc::new(TerminalState::new(cols, rows, scrollback_lines));
        terminal.set_wakeup_hook(wakeup_hook);
        Arc::new(Self {
            id,
            title: RwLock::new(title),
            kind,
            shell_type,
            status: RwLock::new(SessionStatus::Connecting),
            terminal,
            output_ring: Mutex::new(OutputRing::default()),
            echo_filter: Mutex::new(None),
            output_notify: Arc::new(Notify::new()),
            transport: RwLock::new(None),
            last_ai_activity: RwLock::new(None),
            created_at: Utc::now(),
            agent_view: OnceLock::new(),
            agent_only: AtomicBool::new(false),
            elevated: AtomicBool::new(false),
        })
    }

    /// Set when this terminal only shows what agents run on another session.
    pub fn agent_view(&self) -> Option<&Arc<AgentView>> {
        self.agent_view.get().filter(|v| !v.is_released())
    }

    /// Runs as administrator. Agents never get these terminals.
    pub fn elevated(&self) -> bool {
        self.elevated.load(Ordering::Relaxed)
    }

    /// Whether agents may see and use this terminal.
    pub fn open_to_agents(&self) -> bool {
        self.agent_view().is_none() && !self.elevated()
    }

    pub fn agent_only(&self) -> bool {
        self.agent_only.load(Ordering::Relaxed)
    }

    pub fn set_agent_only(&self, on: bool) {
        self.agent_only.store(on, Ordering::Relaxed);
    }

    /// Input from the user: dropped while the terminal is the agent's.
    pub async fn send_user_bytes(&self, bytes: &[u8]) -> anyhow::Result<()> {
        if self.agent_only() {
            return Ok(());
        }
        self.send_bytes(bytes).await
    }

    pub fn set_transport(&self, transport: Arc<dyn SessionTransport>) {
        *self.transport.write() = Some(transport);
        *self.status.write() = SessionStatus::Connected;
        self.terminal.bump_dirty();
    }

    /// True once the connection came up, even if it has dropped since.
    pub fn was_connected(&self) -> bool {
        self.transport.read().is_some()
    }

    pub fn set_status(&self, status: SessionStatus) {
        *self.status.write() = status;
        self.terminal.bump_dirty();
        self.output_notify.notify_waiters();
    }

    pub fn status(&self) -> SessionStatus {
        self.status.read().clone()
    }

    pub fn set_title(&self, title: impl Into<String>) {
        *self.title.write() = title.into();
    }

    pub fn display_title(&self) -> String {
        if self.elevated() {
            return format!("Admin \u{b7} {}", self.base_title());
        }
        let term_title = self.terminal.title();
        if !term_title.trim().is_empty() {
            return term_title;
        }
        self.title.read().clone()
    }

    pub fn base_title(&self) -> String {
        self.title.read().clone()
    }

    pub fn detected_cwd(&self) -> Option<String> {
        self.terminal.detected_cwd()
    }

    pub fn feed_output(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        {
            let mut ring = self.output_ring.lock();
            ring.push(bytes);
        }
        let mut filter = self.echo_filter.lock();
        if let Some(f) = filter.as_mut() {
            let (shown, done) = f.feed(bytes);
            if done {
                *filter = None;
            }
            drop(filter);
            if !shown.is_empty() {
                self.terminal.feed_bytes(&shown);
            }
        } else {
            drop(filter);
            self.terminal.feed_bytes(bytes);
        }
        self.output_notify.notify_waiters();
    }

    pub fn current_seq(&self) -> u64 {
        self.output_ring.lock().current_seq()
    }

    pub fn read_output_since(&self, since_seq: u64, max_bytes: usize, strip: bool) -> OutputSlice {
        self.output_ring.lock().read_since(since_seq, max_bytes, strip)
    }

    pub fn read_screen(&self, tail_scrollback: usize) -> ScreenSnapshot {
        self.terminal.snapshot_text(tail_scrollback)
    }

    pub fn sftp(&self) -> Option<Arc<dyn SftpClient>> {
        self.transport.read().as_ref().and_then(|t| t.sftp())
    }

    /// Files the agent `sftp_*` tools may use. A local Windows shell's panel spans every drive;
    /// agents reach those files only through commands, which Read only mode blocks.
    pub fn agent_sftp(&self) -> Option<Arc<dyn SftpClient>> {
        match &self.kind {
            SessionKind::Local { shell, .. } if !matches!(shell, ShellType::Wsl(_)) => None,
            _ => self.sftp(),
        }
    }

    pub fn tunnels(&self) -> Option<Arc<dyn TunnelController>> {
        self.transport.read().as_ref().and_then(|t| t.tunnels())
    }

    pub fn ssh_target(&self) -> Option<(&str, u16, &str)> {
        match &self.kind {
            SessionKind::Ssh { host, port, username, .. } => {
                Some((host.as_str(), *port, username.as_str()))
            }
            SessionKind::Local { .. } => None,
        }
    }

    pub async fn exec_background(&self, command: &str, timeout: Duration) -> anyhow::Result<String> {
        let transport = self
            .transport
            .read()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Session transport is not connected"))?;
        transport.exec_command(command, timeout).await
    }

    fn connected_transport(&self) -> anyhow::Result<Arc<dyn SessionTransport>> {
        self.transport.read().clone().ok_or_else(|| anyhow::anyhow!("Session transport is not connected"))
    }

    pub fn touch_ai_activity(&self) {
        *self.last_ai_activity.write() = Some(Instant::now());
        self.terminal.bump_dirty();
    }

    pub fn is_ai_active_recently(&self) -> bool {
        self.last_ai_activity
            .read()
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
    }

    pub fn summary(&self) -> SessionSummary {
        let (cols, rows) = self.terminal.dimensions();
        SessionSummary {
            id: self.id.clone(),
            title: self.display_title(),
            kind: self.kind.clone(),
            shell_type: self.shell_type.clone(),
            status: self.status(),
            cols,
            rows,
            output_seq: self.current_seq(),
            // What the `sftp_*` tools can use, which is what agents read this for.
            has_sftp: self.agent_sftp().is_some(),
            ai_active_recently: self.is_ai_active_recently(),
            agent_view_of: self.agent_view().map(|v| v.of.clone()),
            elevated: self.elevated(),
            created_at: self.created_at,
        }
    }

    pub async fn send_bytes(&self, bytes: &[u8]) -> anyhow::Result<()> {
        let transport = self
            .transport
            .read()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Session transport is not connected"))?;
        transport.write(bytes).await
    }

    pub async fn send_input(&self, text: &str) -> anyhow::Result<()> {
        self.send_bytes(text.as_bytes()).await
    }

    pub async fn send_keys(&self, keys: &[String]) -> anyhow::Result<()> {
        let bytes = encode_keys(keys);
        if !bytes.is_empty() {
            self.send_bytes(&bytes).await?;
        }
        Ok(())
    }

    pub async fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        self.terminal.resize(cols, rows);
        let transport = self.transport.read().clone();
        if let Some(t) = transport {
            t.resize(cols, rows).await?;
        }
        Ok(())
    }

    pub async fn close(&self) -> anyhow::Result<()> {
        let transport = self.transport.write().take();
        if let Some(t) = transport {
            t.close().await?;
        }
        self.set_status(SessionStatus::Exited(None));
        Ok(())
    }

    /// Executes `command` inside the live interactive shell using non-echoing begin/end sentinel
    /// wrappers so command output and exit code are extracted deterministically.
    pub async fn run_command(
        &self,
        command: &str,
        timeout_ms: u64,
        max_bytes: usize,
    ) -> anyhow::Result<CommandResult> {
        let started = Instant::now();
        let start_seq = self.current_seq();
        let token = Uuid::new_v4().simple().to_string()[..12].to_string();
        let start_marker = format!("__AMS_S_{token}__");
        let end_prefix = format!("__AMS_E_{token}__:");
        // Headroom so the begin/end markers and the exit-code line survive trimming.
        let reserve = start_marker.len() + end_prefix.len() + 512;

        let wrapped = build_wrapped_command(&self.shell_type, command, &token);
        if self.shell_type == ShellType::PosixSsh {
            self.release_echo_filter();
            *self.echo_filter.lock() = Some(crate::echo_filter::EchoFilter::new(command, &token));
        }
        let result = self.run_wrapped(command, &wrapped, started, start_seq, &start_marker, &end_prefix, reserve, timeout_ms, max_bytes).await;
        // Whatever the filter still holds (timeout, error) is shown as it came.
        self.release_echo_filter();
        result
    }

    fn release_echo_filter(&self) {
        let held = self.echo_filter.lock().take().map(|f| f.finish());
        if let Some(bytes) = held.filter(|b| !b.is_empty()) {
            self.terminal.feed_bytes(&bytes);
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_wrapped(
        &self,
        command: &str,
        wrapped: &str,
        started: Instant,
        start_seq: u64,
        start_marker: &str,
        end_prefix: &str,
        reserve: usize,
        timeout_ms: u64,
        max_bytes: usize,
    ) -> anyhow::Result<CommandResult> {
        self.send_bytes(wrapped.as_bytes()).await?;

        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms.max(200));
        let mut cursor_seq = start_seq;
        let mut collected = String::new();
        let mut timed_out = false;
        let mut truncated = false;

        loop {
            let slice = self.read_output_since(cursor_seq, 256 * 1024, true);
            cursor_seq = slice.next_seq;
            if !slice.text.is_empty() {
                collected.push_str(&slice.text);
                if bound_collected(&mut collected, max_bytes, start_marker, reserve) {
                    truncated = true;
                }
                if let Some((output, exit_code)) =
                    extract_marked_output(&collected, start_marker, end_prefix)
                {
                    let (final_out, out_truncated) = truncate_utf8_bytes(output, max_bytes);
                    return Ok(CommandResult {
                        command: command.to_string(),
                        output: final_out,
                        exit_code,
                        timed_out: false,
                        truncated: truncated || out_truncated,
                        duration_ms: started.elapsed().as_millis() as u64,
                        next_seq: cursor_seq,
                    });
                }
            }

            if !self.status().is_alive() {
                break;
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                timed_out = true;
                break;
            }

            let remaining = deadline - now;
            let _ = tokio::time::timeout(remaining.min(Duration::from_millis(250)), self.output_notify.notified()).await;
        }

        // Drain anything remaining up to current seq
        let tail_slice = self.read_output_since(cursor_seq, 256 * 1024, true);
        cursor_seq = tail_slice.next_seq;
        collected.push_str(&tail_slice.text);
        if bound_collected(&mut collected, max_bytes, start_marker, reserve) {
            truncated = true;
        }

        let (output, exit_code) = extract_marked_output(&collected, start_marker, end_prefix)
            .unwrap_or_else(|| (collected.trim().to_string(), None));
        let (final_out, out_truncated) = truncate_utf8_bytes(output, max_bytes);

        Ok(CommandResult {
            command: command.to_string(),
            output: final_out,
            exit_code,
            timed_out,
            truncated: truncated || out_truncated,
            duration_ms: started.elapsed().as_millis() as u64,
            next_seq: cursor_seq,
        })
    }

    pub async fn wait_for_output(
        &self,
        pattern: Option<&str>,
        is_regex: bool,
        idle_ms: Option<u64>,
        timeout_ms: u64,
        since_seq: Option<u64>,
    ) -> anyhow::Result<WaitResult> {
        let compiled_regex = if is_regex {
            if let Some(p) = pattern {
                Some(Regex::new(p)?)
            } else {
                None
            }
        } else {
            None
        };

        let mut cursor_seq = since_seq.unwrap_or_else(|| self.current_seq());
        let mut accumulated = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        let mut last_change = tokio::time::Instant::now();

        loop {
            let slice = self.read_output_since(cursor_seq, 256 * 1024, true);
            cursor_seq = slice.next_seq;
            if !slice.text.is_empty() {
                accumulated.push_str(&slice.text);
                last_change = tokio::time::Instant::now();
            }

            if let Some(ref re) = compiled_regex {
                if re.is_match(&accumulated) {
                    return Ok(WaitResult {
                        matched: true,
                        timed_out: false,
                        text: accumulated,
                        next_seq: cursor_seq,
                    });
                }
            } else if let Some(pat) = pattern {
                if !pat.is_empty() && accumulated.contains(pat) {
                    return Ok(WaitResult {
                        matched: true,
                        timed_out: false,
                        text: accumulated,
                        next_seq: cursor_seq,
                    });
                }
            } else if let Some(idle) = idle_ms
                && !accumulated.is_empty()
                && last_change.elapsed() >= Duration::from_millis(idle)
            {
                return Ok(WaitResult {
                    matched: true,
                    timed_out: false,
                    text: accumulated,
                    next_seq: cursor_seq,
                });
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Ok(WaitResult {
                    matched: false,
                    timed_out: true,
                    text: accumulated,
                    next_seq: cursor_seq,
                });
            }

            let mut step = (deadline - now).min(Duration::from_millis(150));
            if let Some(idle) = idle_ms {
                step = step.min(Duration::from_millis(idle.max(20)));
            }
            let _ = tokio::time::timeout(step, self.output_notify.notified()).await;
        }
    }
}

pub fn build_wrapped_command(shell: &ShellType, command: &str, token: &str) -> String {
    let cmd = command.trim_end_matches(['\r', '\n']);
    match shell {
        ShellType::PowerShell | ShellType::Pwsh => {
            format!(
                "Write-Output ('__AMS_S_' + '{token}__'); $global:LASTEXITCODE = 0; $__ams_ec = 0; try {{ {cmd}; if ($null -ne $LASTEXITCODE -and $LASTEXITCODE -ne 0) {{ $__ams_ec = [int]$LASTEXITCODE }} elseif (-not $?) {{ $__ams_ec = 1 }} }} catch {{ Write-Error $_; $__ams_ec = 1 }}; Write-Output ('__AMS_E_' + '{token}__:' + $__ams_ec)\r\n"
            )
        }
        ShellType::Cmd => {
            // `^` escapes the token in the echoed command line so the echo line never matches the rendered marker,
            // while `call echo ...:%errorlevel%` expands `%errorlevel%` after the command runs.
            format!(
                "echo __AMS_^S_{token}__ & ({cmd}) & call echo __AMS_^E_{token}__:%errorlevel%\r\n"
            )
        }
        ShellType::Wsl(_) | ShellType::Bash | ShellType::PosixSsh => {
            format!(
                " printf '\\n__AMS_S_%s__\\n' '{token}'; {cmd}; printf '\\n__AMS_E_%s__:%d\\n' '{token}' $?\n"
            )
        }
    }
}

pub fn extract_marked_output(
    raw_clean: &str,
    start_marker: &str,
    end_prefix: &str,
) -> Option<(String, Option<i32>)> {
    let lines: Vec<&str> = raw_clean.lines().collect();
    let mut start_line_idx = None;
    for (i, line) in lines.iter().enumerate() {
        if line.trim() == start_marker {
            start_line_idx = Some(i);
            break;
        }
    }
    let start_idx = start_line_idx?;

    let mut end_line_idx = None;
    let mut exit_code = None;
    for (j, line) in lines.iter().enumerate().skip(start_idx + 1) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(end_prefix) {
            end_line_idx = Some(j);
            exit_code = rest.trim().parse::<i32>().ok();
            break;
        }
    }
    let end_idx = end_line_idx?;

    let mut body = lines[(start_idx + 1)..end_idx].join("\n");
    body = body.trim().to_string();
    Some((body, exit_code))
}

fn truncate_utf8_bytes(s: String, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s, false);
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    (s[..cut].to_string(), true)
}

/// Trims the middle of `buf` once it outgrows `max_bytes` (plus `reserve`), keeping the
/// begin-marker line (head, plus up to `max_bytes` of body) and the trailing end-marker/exit-code
/// line (tail). `extract_marked_output` keeps working and the returned `bool` flags that output
/// was dropped. Trimming happens on UTF-8 char boundaries.
fn bound_collected(buf: &mut String, max_bytes: usize, start_marker: &str, reserve: usize) -> bool {
    let limit = max_bytes.saturating_add(reserve);
    if buf.len() <= limit {
        return false;
    }
    let marker_end = start_marker_line_end(buf, start_marker).unwrap_or(0);
    let head_end = floor_char_boundary(buf, marker_end.saturating_add(max_bytes));
    let cut_end = floor_char_boundary(buf, buf.len().saturating_sub(reserve));
    if cut_end <= head_end {
        return false;
    }
    buf.replace_range(head_end..cut_end, "");
    true
}

/// Byte index just past the line whose trimmed text equals `start_marker`, if present.
fn start_marker_line_end(buf: &str, start_marker: &str) -> Option<usize> {
    let mut offset = 0;
    for line in buf.split_inclusive('\n') {
        if line.trim() == start_marker {
            return Some(offset + line.len());
        }
        offset += line.len();
    }
    None
}

fn floor_char_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub fn encode_keys(keys: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for key in keys {
        let lower = key.trim().to_ascii_lowercase();
        match lower.as_str() {
            "enter" | "return" | "cr" => out.push(b'\r'),
            "lf" => out.push(b'\n'),
            "tab" => out.push(b'\t'),
            "shift+tab" | "backtab" => out.extend_from_slice(b"\x1b[Z"),
            "esc" | "escape" => out.push(0x1B),
            "backspace" | "bs" => out.push(0x7F),
            "space" => out.push(b' '),
            "up" => out.extend_from_slice(b"\x1b[A"),
            "down" => out.extend_from_slice(b"\x1b[B"),
            "right" => out.extend_from_slice(b"\x1b[C"),
            "left" => out.extend_from_slice(b"\x1b[D"),
            "home" => out.extend_from_slice(b"\x1b[H"),
            "end" => out.extend_from_slice(b"\x1b[F"),
            "insert" => out.extend_from_slice(b"\x1b[2~"),
            "delete" | "del" => out.extend_from_slice(b"\x1b[3~"),
            "pgup" | "pageup" => out.extend_from_slice(b"\x1b[5~"),
            "pgdn" | "pagedown" => out.extend_from_slice(b"\x1b[6~"),
            "f1" => out.extend_from_slice(b"\x1bOP"),
            "f2" => out.extend_from_slice(b"\x1bOQ"),
            "f3" => out.extend_from_slice(b"\x1bOR"),
            "f4" => out.extend_from_slice(b"\x1bOS"),
            "f5" => out.extend_from_slice(b"\x1b[15~"),
            "f6" => out.extend_from_slice(b"\x1b[17~"),
            "f7" => out.extend_from_slice(b"\x1b[18~"),
            "f8" => out.extend_from_slice(b"\x1b[19~"),
            "f9" => out.extend_from_slice(b"\x1b[20~"),
            "f10" => out.extend_from_slice(b"\x1b[21~"),
            "f11" => out.extend_from_slice(b"\x1b[23~"),
            "f12" => out.extend_from_slice(b"\x1b[24~"),
            _ if lower.starts_with("ctrl+") || lower.starts_with("c-") => {
                let rest = lower
                    .strip_prefix("ctrl+")
                    .or_else(|| lower.strip_prefix("c-"))
                    .unwrap_or("");
                if let Some(ch) = rest.chars().next() {
                    let b = ch.to_ascii_lowercase() as u8;
                    if b.is_ascii_lowercase() {
                        out.push(b - b'a' + 1);
                    } else if b == b'[' {
                        out.push(0x1B);
                    } else if b == b'\\' {
                        out.push(0x1C);
                    } else if b == b']' {
                        out.push(0x1D);
                    }
                }
            }
            _ if lower.starts_with("alt+") || lower.starts_with("m-") => {
                let rest = key
                    .trim()
                    .get(4..)
                    .or_else(|| key.trim().get(2..))
                    .unwrap_or("");
                out.push(0x1B);
                out.extend_from_slice(rest.as_bytes());
            }
            _ => {
                out.extend_from_slice(key.as_bytes());
            }
        }
    }
    out
}

/// Behind an agent view there is no program: nothing is sent anywhere. Its files and server
/// facts are those of the session it belongs to.
struct ViewTransport {
    of: Weak<SessionHandle>,
}

#[async_trait]
impl SessionTransport for ViewTransport {
    fn sftp(&self) -> Option<Arc<dyn SftpClient>> {
        self.of.upgrade().and_then(|s| s.sftp())
    }
    async fn exec_command(&self, command: &str, timeout: Duration) -> anyhow::Result<String> {
        self.of.upgrade().ok_or_else(|| anyhow::anyhow!("The session is closed"))?.exec_background(command, timeout).await
    }
    async fn write(&self, _data: &[u8]) -> anyhow::Result<()> {
        Ok(())
    }
    async fn resize(&self, _cols: u16, _rows: u16) -> anyhow::Result<()> {
        Ok(())
    }
    async fn close(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

/// What `SessionManager::reload_config` read.
#[derive(Debug, Clone, Serialize)]
pub struct ReloadReport {
    pub saved_sessions: usize,
    pub snippets: usize,
    /// Files with values this version couldn't read (kept as they were, or skipped).
    pub partly_read: Vec<String>,
}

pub struct SessionManager {
    sessions: RwLock<Vec<Arc<SessionHandle>>>,
    saved_store: RwLock<SessionStore>,
    snippet_store: RwLock<SnippetStore>,
    settings: RwLock<Arc<AppSettings>>,
    settings_writer: crate::storage::SettingsWriter,
    spawner: RwLock<Option<Arc<dyn SessionSpawner>>>,
    permission_mode: RwLock<AgentPermissionMode>,
    /// Shared, not copied: the Agent panel reads the list every frame and a call can hold 128 KB.
    agent_events: RwLock<VecDeque<Arc<AgentEvent>>>,
    event_tx: broadcast::Sender<Arc<AgentEvent>>,
    ui_wakeup: RwLock<Option<WakeupHook>>,
    active_session_id: RwLock<Option<SessionId>>,
    jobs: JobList,
    #[cfg(test)]
    saved_store_path: RwLock<Option<std::path::PathBuf>>,
}

impl SessionManager {
    pub fn new(saved_store: SessionStore, settings: AppSettings) -> Arc<Self> {
        let (event_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            sessions: RwLock::new(Vec::new()),
            saved_store: RwLock::new(saved_store),
            snippet_store: RwLock::new(SnippetStore::default_seeded()),
            settings: RwLock::new(Arc::new(settings)),
            settings_writer: crate::storage::SettingsWriter::new(
                None,
                Duration::from_millis(150),
            ),
            spawner: RwLock::new(None),
            permission_mode: RwLock::new(AgentPermissionMode::FullAccess),
            agent_events: RwLock::new(VecDeque::with_capacity(200)),
            event_tx,
            ui_wakeup: RwLock::new(None),
            active_session_id: RwLock::new(None),
            jobs: JobList::default(),
            #[cfg(test)]
            saved_store_path: RwLock::new(None),
        })
    }

    pub fn load_default() -> Arc<Self> {
        let manager = Self::new(SessionStore::load_default(), AppSettings::load_default());
        *manager.snippet_store.write() = SnippetStore::load_default();
        manager
    }

    fn persist_saved_store(&self, store: &SessionStore) -> anyhow::Result<()> {
        #[cfg(test)]
        if let Some(path) = self.saved_store_path.read().as_ref() {
            return store.save_to_path(path);
        }
        store.save_default()
    }

    pub fn set_spawner(&self, spawner: Arc<dyn SessionSpawner>) {
        *self.spawner.write() = Some(spawner);
    }

    pub fn set_ui_wakeup(&self, hook: WakeupHook) {
        *self.ui_wakeup.write() = Some(hook.clone());
        for s in self.sessions.read().iter() {
            s.terminal.set_wakeup_hook(Some(hook.clone()));
        }
    }

    pub fn wakeup_ui(&self) {
        if let Some(hook) = self.ui_wakeup.read().as_ref() {
            hook(Wake::State);
        }
    }

    pub fn detect_shells(&self) -> Vec<DetectedShell> {
        self.spawner
            .read()
            .as_ref()
            .map(|s| s.detect_shells())
            .unwrap_or_default()
    }

    pub fn list_sessions(&self) -> Vec<SessionSummary> {
        self.sessions.read().iter().map(|s| s.summary()).collect()
    }

    /// Ids of live sessions, without building a full summary for each (per-frame safe).
    pub fn session_ids(&self) -> Vec<SessionId> {
        self.sessions.read().iter().map(|s| s.id.clone()).collect()
    }

    /// True when any session saw AI activity recently (drives the activity repaint tick).
    pub fn any_ai_active(&self) -> bool {
        self.sessions.read().iter().any(|s| s.is_ai_active_recently())
    }

    pub fn get_session(&self, id: &str) -> Option<Arc<SessionHandle>> {
        self.sessions.read().iter().find(|s| s.id == id).cloned()
    }

    pub fn active_session_id(&self) -> Option<SessionId> {
        self.active_session_id.read().clone()
    }

    pub fn set_active_session_id(&self, id: Option<SessionId>) {
        *self.active_session_id.write() = id;
    }

    pub fn saved_sessions(&self) -> Vec<SavedSession> {
        self.saved_store.read().sessions.clone()
    }

    pub fn get_saved_session(&self, id: &str) -> Option<SavedSession> {
        self.saved_store
            .read()
            .sessions
            .iter()
            .find(|s| s.id == id)
            .cloned()
    }

    pub fn upsert_saved_session(&self, session: SavedSession) -> anyhow::Result<()> {
        let mut store = self.saved_store.write();
        store.upsert(session);
        self.persist_saved_store(&store)
    }

    pub fn delete_saved_session(&self, id: &str) -> anyhow::Result<bool> {
        let mut store = self.saved_store.write();
        let removed = store.remove(id);
        if removed {
            self.persist_saved_store(&store)?;
        }
        Ok(removed)
    }

    pub fn mark_saved_used(&self, id: &str) {
        let mut store = self.saved_store.write();
        store.mark_used(id);
        let _ = self.persist_saved_store(&store);
    }

    pub fn toggle_saved_favorite(&self, id: &str) -> anyhow::Result<bool> {
        let mut store = self.saved_store.write();
        let favorite = store.toggle_favorite(id)?;
        self.persist_saved_store(&store)?;
        Ok(favorite)
    }

    pub fn merge_imported_saved(&self, imported: Vec<SavedSession>) -> anyhow::Result<usize> {
        let mut store = self.saved_store.write();
        let added = store.merge_imported(imported);
        if added > 0 {
            store.save_default()?;
        }
        Ok(added)
    }

    /// Folders of saved sessions with how many sessions each has, empty ones included.
    pub fn session_folders(&self) -> BTreeMap<String, usize> {
        let store = self.saved_store.read();
        let mut out: BTreeMap<String, usize> = store.folders.iter().map(|f| (f.clone(), 0)).collect();
        for s in store.sessions.iter().filter(|s| !s.folder.trim().is_empty()) {
            *out.entry(s.folder.trim().to_string()).or_default() += 1;
        }
        out
    }

    pub fn create_session_folder(&self, name: &str) -> anyhow::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            anyhow::bail!("A folder needs a name");
        }
        if self.session_folders().contains_key(name) {
            anyhow::bail!("There is already a folder named '{name}'");
        }
        let mut store = self.saved_store.write();
        store.folders.push(name.to_string());
        self.persist_saved_store(&store)
    }

    /// Renames a folder, or with `to` empty removes it leaving its sessions ungrouped. Returns
    /// how many sessions moved.
    pub fn rename_session_folder(&self, from: &str, to: &str) -> anyhow::Result<usize> {
        let (from, to) = (from.trim(), to.trim());
        let folders = self.session_folders();
        if from.is_empty() || !folders.contains_key(from) {
            anyhow::bail!("There is no folder named '{from}'");
        }
        if folders.contains_key(to) {
            anyhow::bail!("There is already a folder named '{to}'");
        }
        let mut store = self.saved_store.write();
        store.folders.retain(|f| f != from);
        let mut moved = 0;
        for s in store.sessions.iter_mut().filter(|s| s.folder.trim() == from) {
            s.folder = to.to_string();
            moved += 1;
        }
        if moved == 0 && !to.is_empty() {
            store.folders.push(to.to_string());
        }
        self.persist_saved_store(&store)?;
        Ok(moved)
    }

    /// Reads settings, saved sessions and snippets from disk again and applies them. Nothing
    /// changes if one of the files can't be read. The agent server's own settings (port, token,
    /// allowed tools) keep their value: an agent that can write files can call this.
    pub fn reload_config(&self) -> anyhow::Result<ReloadReport> {
        use crate::storage::{parse_lenient, preserve_unreadable, sessions_file_path, settings_file_path, snippets_file_path};
        fn read<T: Serialize + serde::de::DeserializeOwned>(path: Option<std::path::PathBuf>, base: T, lossy: &mut Vec<String>) -> anyhow::Result<Option<T>> {
            let path = path.ok_or_else(|| anyhow::anyhow!("Could not resolve configuration directory"))?;
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(err) => anyhow::bail!("Cannot read {}: {err}", path.display()),
            };
            let (value, dropped) = parse_lenient(&text, base).ok_or_else(|| anyhow::anyhow!("{} is not valid TOML; nothing was reloaded", path.display()))?;
            if dropped {
                preserve_unreadable(&path);
                lossy.push(path.file_name().unwrap_or_default().to_string_lossy().into_owned());
            }
            Ok(Some(value))
        }
        let mut partly_read = Vec::new();
        let current = self.settings();
        let settings = read(settings_file_path(), (*current).clone(), &mut partly_read)?;
        let sessions = read(sessions_file_path(), SessionStore::default(), &mut partly_read)?;
        let snippets = read(snippets_file_path(), SnippetStore::default(), &mut partly_read)?;
        if let Some(mut s) = settings {
            s.agent_port = current.agent_port;
            s.agent_enabled = current.agent_enabled;
            s.agent_require_token = current.agent_require_token;
            s.agent_token = current.agent_token.clone();
            s.agent_disabled_tools = current.agent_disabled_tools.clone();
            *self.settings.write() = Arc::new(s);
        }
        if let Some(s) = sessions {
            *self.saved_store.write() = s;
        }
        if let Some(s) = snippets {
            *self.snippet_store.write() = s;
        }
        self.wakeup_ui();
        Ok(ReloadReport {
            saved_sessions: self.saved_store.read().sessions.len(),
            snippets: self.snippet_store.read().snippets.len(),
            partly_read,
        })
    }

    /// Runs a command in its own channel of a session, apart from its terminal.
    pub fn start_exec(&self, session: &Arc<SessionHandle>, kind: JobKind, title: String, req: ExecRequest) -> anyhow::Result<Arc<Job>> {
        let transport = session.connected_transport()?;
        self.start_job(session, kind, title, |job| {
            job.announce(&req.command, req.stdin.as_deref());
            async move { transport.run_exec(req, job).await }
        })
    }

    /// The terminal that shows what agents run on `session` apart from its shell. The UI gives
    /// it a tab like to any new session; closing it only hides what was printed.
    pub fn agent_view_for(&self, session: &Arc<SessionHandle>) -> Arc<AgentView> {
        let mut sessions = self.sessions.write();
        if let Some(view) = sessions.iter().filter_map(|s| s.agent_view()).find(|v| v.of == session.id) {
            return view.clone();
        }
        let handle = SessionHandle::new(
            format!("agt-{}", &Uuid::new_v4().simple().to_string()[..6]),
            format!("Agent \u{b7} {}", session.base_title()),
            session.kind.clone(),
            session.shell_type.clone(),
            120,
            36,
            self.settings.read().scrollback_lines,
            self.ui_wakeup.read().clone(),
        );
        handle.set_transport(Arc::new(ViewTransport { of: Arc::downgrade(session) }));
        handle.set_agent_only(true);
        let view = Arc::new(AgentView::new(session.id.clone(), handle.terminal.clone()));
        let _ = handle.agent_view.set(view.clone());
        sessions.push(handle);
        view
    }

    /// Gives the user control of a terminal an agent opened. One that only showed the agent's
    /// commands gets a shell of its own, on the same connection.
    pub async fn take_control(&self, id: &str) -> anyhow::Result<()> {
        let session = self.get_session(id).ok_or_else(|| anyhow::anyhow!("This terminal is closed"))?;
        if !session.agent_only.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        let Some(view) = session.agent_view().cloned() else {
            self.wakeup_ui();
            return Ok(());
        };
        view.note("Taken over by the user. What the agent runs next opens another tab");
        view.set_released(true);
        let shell = match &session.kind {
            SessionKind::Ssh { .. } => match self.get_session(&view.of).and_then(|s| s.connected_transport().ok()) {
                Some(connection) => connection.open_shell(session.clone()).await,
                None => Err(anyhow::anyhow!("The connection this terminal showed is closed")),
            },
            SessionKind::Local { shell, .. } => {
                let (cols, rows) = session.terminal.dimensions();
                let cwd = self.get_session(&view.of).and_then(|s| s.detected_cwd());
                let req = OpenLocalRequest { shell: Some(shell.hint()), cwd, cols: Some(cols), rows: Some(rows), ..Default::default() };
                let spawner = self.spawner.read().clone();
                match spawner {
                    Some(s) => s.spawn_local(&req, session.clone()).await,
                    None => Err(anyhow::anyhow!("No SessionSpawner registered")),
                }
            }
        };
        match shell {
            Ok(transport) => session.set_transport(transport),
            Err(err) => {
                view.set_released(false);
                session.set_agent_only(true);
                self.wakeup_ui();
                return Err(err);
            }
        }
        self.wakeup_ui();
        Ok(())
    }

    pub fn start_job<F>(&self, session: &Arc<SessionHandle>, kind: JobKind, title: String, work: impl FnOnce(Arc<Job>) -> F) -> anyhow::Result<Arc<Job>>
    where
        F: Future<Output = anyhow::Result<Option<i32>>> + Send + 'static,
    {
        let hook = self.ui_wakeup.read().clone();
        let wake = move || {
            if let Some(hook) = &hook {
                hook(Wake::State);
            }
        };
        let job = self.jobs.start(&session.id, kind, title, Some(self.agent_view_for(session)), work, wake)?;
        self.wakeup_ui();
        Ok(job)
    }

    pub fn jobs(&self) -> &JobList {
        &self.jobs
    }

    pub fn snippets(&self) -> Vec<SavedSnippet> {
        self.snippet_store.read().snippets.clone()
    }

    pub fn upsert_snippet(&self, snippet: SavedSnippet) -> anyhow::Result<()> {
        let mut store = self.snippet_store.write();
        store.upsert(snippet);
        store.save_default()
    }

    pub fn delete_snippet(&self, id: &str) -> anyhow::Result<bool> {
        let mut store = self.snippet_store.write();
        let removed = store.remove(id);
        if removed {
            store.save_default()?;
        }
        Ok(removed)
    }

    /// Cheap shared snapshot (a pointer bump, not a deep clone) — safe to call every frame.
    pub fn settings(&self) -> Arc<AppSettings> {
        self.settings.read().clone()
    }

    pub fn update_settings<F: FnOnce(&mut AppSettings)>(&self, f: F) {
        let snapshot = {
            let mut s = self.settings.write();
            f(Arc::make_mut(&mut s));
            s.clone()
        };
        self.settings_writer.submit(snapshot);
        self.wakeup_ui();
    }

    /// Writes the current settings immediately. Call on shutdown so nothing queued is lost.
    pub fn flush_settings(&self) {
        // Queue the latest in-memory settings, then wait for the writer to drain them to disk
        // (instead of racing a detached debounced thread with a direct `save_default`).
        self.settings_writer.submit(self.settings.read().clone());
        self.settings_writer.flush();
    }

    pub fn permission_mode(&self) -> AgentPermissionMode {
        *self.permission_mode.read()
    }

    pub fn set_permission_mode(&self, mode: AgentPermissionMode) {
        *self.permission_mode.write() = mode;
        self.wakeup_ui();
    }

    pub fn check_agent_permission(&self, is_write: bool) -> Result<(), String> {
        match *self.permission_mode.read() {
            AgentPermissionMode::FullAccess => Ok(()),
            AgentPermissionMode::ReadOnly => {
                if is_write {
                    Err("AI permission mode is set to Read Only (write/exec blocked)".to_string())
                } else {
                    Ok(())
                }
            }
            AgentPermissionMode::Paused => Err("AI agent access is Paused by the user".to_string()),
        }
    }

    pub fn record_agent_event(
        &self,
        source: impl Into<String>,
        tool: impl Into<String>,
        session_id: Option<String>,
        summary: impl Into<String>,
        allowed: bool,
    ) -> Arc<AgentEvent> {
        self.record_agent_call(source, tool, session_id, summary, allowed, AgentCallDetail::default())
    }

    /// `record_agent_event` with the request and response, shown when the user opens the call.
    pub fn record_agent_call(
        &self,
        source: impl Into<String>,
        tool: impl Into<String>,
        session_id: Option<String>,
        summary: impl Into<String>,
        allowed: bool,
        detail: AgentCallDetail,
    ) -> Arc<AgentEvent> {
        let ev = Arc::new(AgentEvent {
            id: Uuid::new_v4().simple().to_string()[..10].to_string(),
            timestamp: Utc::now(),
            source: source.into(),
            tool: tool.into(),
            session_id: session_id.clone(),
            summary: summary.into(),
            allowed,
            failed: detail.failed,
            request: detail.request.map(cut_detail),
            response: detail.response.map(cut_detail),
            duration_ms: detail.duration_ms,
        });
        if let Some(ref sid) = session_id
            && let Some(sess) = self.get_session(sid)
        {
            sess.touch_ai_activity();
        }
        {
            let mut log = self.agent_events.write();
            if log.len() >= 200 {
                log.pop_front();
            }
            log.push_back(ev.clone());
        }
        let _ = self.event_tx.send(ev.clone());
        self.wakeup_ui();
        ev
    }

    pub fn recent_agent_events(&self) -> Vec<Arc<AgentEvent>> {
        self.agent_events.read().iter().cloned().collect()
    }

    pub fn clear_agent_events(&self) {
        self.agent_events.write().clear();
        self.wakeup_ui();
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Arc<AgentEvent>> {
        self.event_tx.subscribe()
    }

    pub async fn open_local(&self, req: OpenLocalRequest) -> anyhow::Result<Arc<SessionHandle>> {
        let spawner = self
            .spawner
            .read()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No SessionSpawner registered"))?;

        let cols = req.cols.unwrap_or(120);
        let rows = req.rows.unwrap_or(36);
        let scrollback = self.settings.read().scrollback_lines;
        let shell_type = ShellType::from_shell_hint(req.shell.as_deref());
        let title = req
            .title
            .clone()
            .unwrap_or_else(|| shell_type.display_name());
        let cmd_desc = req
            .command
            .clone()
            .or_else(|| req.shell.clone())
            .unwrap_or_else(|| "powershell.exe".to_string());

        let id = format!("loc-{}", &Uuid::new_v4().simple().to_string()[..6]);
        let handle = SessionHandle::new(
            id.clone(),
            title,
            SessionKind::Local {
                shell: shell_type.clone(),
                command: cmd_desc,
                cwd: req.cwd.clone(),
            },
            shell_type,
            cols,
            rows,
            scrollback,
            self.ui_wakeup.read().clone(),
        );
        handle.elevated.store(req.elevated, Ordering::Relaxed);

        self.sessions.write().push(handle.clone());
        if self.active_session_id.read().is_none() {
            *self.active_session_id.write() = Some(id.clone());
        }

        match spawner.spawn_local(&req, handle.clone()).await {
            Ok(transport) => {
                handle.set_transport(transport);
                self.wakeup_ui();
                Ok(handle)
            }
            Err(e) => {
                handle.set_status(SessionStatus::Error(e.to_string()));
                self.sessions.write().retain(|s| s.id != id);
                {
                    let mut active = self.active_session_id.write();
                    if active.as_deref() == Some(id.as_str()) {
                        *active = self.sessions.read().first().map(|s| s.id.clone());
                    }
                }
                self.wakeup_ui();
                Err(e)
            }
        }
    }

    fn resolve_jump_chain(
        &self,
        jump_spec: &str,
        fallback_user: &str,
        depth: u8,
        visited: &mut HashSet<String>,
    ) -> anyhow::Result<Box<OpenSshRequest>> {
        if depth > 3 {
            anyhow::bail!("SSH ProxyJump chain exceeds maximum depth (3)");
        }
        let spec = jump_spec.trim();
        if spec.is_empty() {
            anyhow::bail!("Jump host cannot be empty");
        }
        let saved = {
            let store = self.saved_store.read();
            store
                .sessions
                .iter()
                .find(|s| {
                    s.protocol == SavedProtocol::Ssh
                        && (s.id == spec || s.name.eq_ignore_ascii_case(spec))
                })
                .cloned()
        };
        if let Some(saved) = saved {
            let key = format!("id:{}", saved.id);
            if !visited.insert(key) {
                anyhow::bail!("Circular SSH ProxyJump reference detected ('{}')", saved.name);
            }
            let password = crate::storage::CredentialVault::get_secret(&saved.id);
            let passphrase = if saved.key_path.is_some() {
                password.clone()
            } else {
                None
            };
            let mut jump_req = OpenSshRequest {
                saved_id: Some(saved.id.clone()),
                host: Some(saved.host.clone()),
                port: Some(saved.port),
                username: Some(saved.username.clone()),
                password,
                key_path: saved.key_path.clone(),
                passphrase,
                auth_method: Some(saved.auth_method),
                cols: None,
                rows: None,
                title: Some(saved.name.clone()),
                strict_host_key: None,
                jump_host: saved.jump_host.clone(),
                jump_resolved: None,
                agent_forwarding: saved.agent_forwarding,
                x11_forwarding: false,
            };
            if let Some(ref next_jump) = saved.jump_host
                && !next_jump.trim().is_empty()
            {
                jump_req.jump_resolved = Some(self.resolve_jump_chain(
                    next_jump,
                    &saved.username,
                    depth + 1,
                    visited,
                )?);
            }
            return Ok(Box::new(jump_req));
        }

        // Parse raw `[user@]host[:port]` (also `[ipv6]:port`).
        let (user, host_port) = if let Some((u, rest)) = spec.split_once('@') {
            let u = u.trim();
            (
                if u.is_empty() { fallback_user } else { u },
                rest.trim(),
            )
        } else {
            (fallback_user, spec)
        };
        let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
            if let Some((addr, after)) = rest.split_once(']') {
                let p = after
                    .strip_prefix(':')
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(22);
                (addr.trim().to_string(), p)
            } else {
                (host_port.to_string(), 22)
            }
        } else if let Some((h, p)) = host_port.rsplit_once(':')
            && !h.contains(':')
            && let Ok(port_num) = p.parse::<u16>()
        {
            (h.trim().to_string(), port_num)
        } else {
            (host_port.to_string(), 22)
        };
        if host.is_empty() {
            anyhow::bail!("Invalid SSH jump host specification: '{spec}'");
        }
        let raw_key = format!("raw:{}@{}:{}", user, host.to_ascii_lowercase(), port);
        if !visited.insert(raw_key) {
            anyhow::bail!("Circular SSH ProxyJump reference detected ('{spec}')");
        }
        Ok(Box::new(OpenSshRequest {
            host: Some(host),
            port: Some(port),
            username: Some(user.to_string()),
            auth_method: Some(AuthMethod::Auto),
            ..Default::default()
        }))
    }

    fn resolve_ssh_request(&self, req: &mut OpenSshRequest) -> anyhow::Result<Option<String>> {
        let mut startup_command = None;
        if let Some(ref saved_id) = req.saved_id {
            let saved = self
                .get_saved_session(saved_id)
                .ok_or_else(|| anyhow::anyhow!("Saved session '{saved_id}' not found"))?;
            if saved.protocol != SavedProtocol::Ssh {
                anyhow::bail!("Saved session '{saved_id}' is not an SSH profile");
            }
            if req.host.is_none() {
                req.host = Some(saved.host.clone());
            }
            if req.port.is_none() {
                req.port = Some(saved.port);
            }
            if req.username.is_none() {
                req.username = Some(saved.username.clone());
            }
            if req.auth_method.is_none() {
                req.auth_method = Some(saved.auth_method);
            }
            if req.key_path.is_none() {
                req.key_path = saved.key_path.clone();
            }
            if req.title.is_none() {
                req.title = Some(saved.name.clone());
            }
            if req.jump_host.is_none() {
                req.jump_host = saved.jump_host.clone();
            }
            if !req.agent_forwarding {
                req.agent_forwarding = saved.agent_forwarding;
            }
            // A split or reconnect can still point at the old target of an edited profile.
            req.x11_forwarding &= saved.x11_forwarding && req.host.as_ref() == Some(&saved.host)
                && req.port == Some(saved.port) && req.username.as_ref() == Some(&saved.username);
            if req.username.as_deref().is_none_or(|u| u.trim().is_empty()) {
                anyhow::bail!("Enter a username in the saved SSH profile before connecting");
            }
            if req.password.is_none() {
                req.password = crate::storage::CredentialVault::get_secret(&saved.id);
            }
            startup_command = saved.startup_command.clone();
            // For key auth the stored secret is the key's passphrase.
            if req.passphrase.is_none() && req.key_path.is_some() {
                req.passphrase = req.password.clone();
            }
        }
        if req.jump_resolved.is_none()
            && let Some(ref jump_spec) = req.jump_host
            && !jump_spec.trim().is_empty()
        {
            let mut visited = HashSet::new();
            if let Some(ref id) = req.saved_id {
                visited.insert(format!("id:{id}"));
            }
            let fallback_user = req
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("root");
            if let Some(ref h) = req.host
                && !h.trim().is_empty()
            {
                visited.insert(format!(
                    "raw:{}@{}:{}",
                    fallback_user,
                    h.trim().to_ascii_lowercase(),
                    req.port.unwrap_or(22)
                ));
            }
            req.jump_resolved = Some(self.resolve_jump_chain(
                jump_spec,
                fallback_user,
                1,
                &mut visited,
            )?);
        }
        Ok(startup_command)
    }

    /// Connects and authenticates once, then hangs up — a "Test connection" that never
    /// creates a session, so nothing appears in the tab list.
    pub async fn test_ssh(&self, mut req: OpenSshRequest) -> anyhow::Result<()> {
        let _ = self.resolve_ssh_request(&mut req)?;
        let spawner = self
            .spawner
            .read()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No SessionSpawner registered"))?;
        let host = req
            .host
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("SSH host is required"))?;
        let username = req
            .username
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "root".to_string());
        let handle = SessionHandle::new(
            format!("test-{}", &Uuid::new_v4().simple().to_string()[..6]),
            format!("{username}@{host}"),
            SessionKind::Ssh {
                host,
                port: req.port.unwrap_or(22),
                username,
                saved_id: None,
            },
            ShellType::PosixSsh,
            80,
            24,
            100,
            None,
        );
        let transport = spawner.spawn_ssh(&req, handle.clone()).await?;
        handle.set_transport(transport);
        let _ = handle.close().await;
        Ok(())
    }

    pub async fn open_ssh(&self, req: OpenSshRequest) -> anyhow::Result<Arc<SessionHandle>> {
        self.open_ssh_inner(req, None).await
    }

    /// Attach an interactive tab before authentication so it can display progress and failures.
    /// API callers and retries already have a destination for errors and use `open_ssh`.
    pub async fn open_ssh_tab(&self, req: OpenSshRequest, attach: impl FnOnce(Arc<SessionHandle>) + Send) -> anyhow::Result<()> {
        self.open_ssh_inner(req, Some(Box::new(attach))).await.map(|_| ())
    }

    async fn open_ssh_inner(
        &self,
        mut req: OpenSshRequest,
        attach: Option<Box<dyn FnOnce(Arc<SessionHandle>) + Send + '_>>,
    ) -> anyhow::Result<Arc<SessionHandle>> {
        let spawner = self
            .spawner
            .read()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No SessionSpawner registered"))?;

        let resolved = match self.resolve_ssh_request(&mut req) {
            Err(e) if attach.is_none() || req.host.is_none() => return Err(e),
            result => result,
        };

        let host = req
            .host
            .clone()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("SSH host is required"))?;
        let port = req.port.unwrap_or(22);
        let username = req
            .username
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "root".to_string());
        let title = req
            .title
            .clone()
            .unwrap_or_else(|| format!("{username}@{host}"));

        let cols = req.cols.unwrap_or(120);
        let rows = req.rows.unwrap_or(36);
        let scrollback = self.settings.read().scrollback_lines;
        let id = format!("ssh-{}", &Uuid::new_v4().simple().to_string()[..6]);

        let handle = SessionHandle::new(
            id.clone(),
            title,
            SessionKind::Ssh {
                host,
                port,
                username,
                saved_id: req.saved_id.clone(),
            },
            ShellType::PosixSsh,
            cols,
            rows,
            scrollback,
            self.ui_wakeup.read().clone(),
        );

        self.sessions.write().push(handle.clone());
        if self.active_session_id.read().is_none() {
            *self.active_session_id.write() = Some(id.clone());
        }

        let keep_failed = attach.is_some();
        if let Some(attach) = attach {
            attach(handle.clone());
        }
        let result = match resolved {
            Ok(command) => spawner.spawn_ssh(&req, handle.clone()).await.map(|transport| (transport, command)),
            Err(e) => Err(e),
        };
        match result {
            Ok((transport, startup_command)) => {
                if self.get_session(&id).is_none() {
                    // The user closed the tab while SSH was connecting.
                    let _ = transport.close().await;
                    return Ok(handle);
                }
                handle.set_transport(transport);
                if let Some(cmd) = startup_command
                    && !cmd.trim().is_empty()
                {
                    let line = format!("{cmd}\n");
                    let _ = handle.send_input(&line).await;
                }
                self.wakeup_ui();
                Ok(handle)
            }
            Err(e) => {
                handle.set_status(SessionStatus::Error(e.to_string()));
                if keep_failed {
                    self.wakeup_ui();
                    return Ok(handle);
                }
                self.sessions.write().retain(|s| s.id != id);
                {
                    let mut active = self.active_session_id.write();
                    if active.as_deref() == Some(id.as_str()) {
                        *active = self.sessions.read().first().map(|s| s.id.clone());
                    }
                }
                self.wakeup_ui();
                Err(e)
            }
        }
    }

    pub async fn close_session(&self, id: &str) -> anyhow::Result<bool> {
        let removed = {
            let mut list = self.sessions.write();
            if let Some(pos) = list.iter().position(|s| s.id == id) {
                Some(list.remove(pos))
            } else {
                None
            }
        };
        if let Some(sess) = removed {
            self.jobs.stop_all(Some(id));
            let _ = sess.close().await;
            let mut active = self.active_session_id.write();
            if active.as_deref() == Some(id) {
                *active = self.sessions.read().first().map(|s| s.id.clone());
            }
            drop(active);
            self.wakeup_ui();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub async fn close_all_sessions(&self) {
        self.jobs.stop_all(None);
        let list = {
            let mut guard = self.sessions.write();
            std::mem::take(&mut *guard)
        };
        for sess in list {
            let _ = sess.close().await;
        }
        // Local commands are ended by their jobs: leave none behind when the app closes.
        for job in self.jobs.all() {
            job.wait(0, false, Duration::from_millis(500)).await;
        }
    }
}

pub fn strip_ansi_clean(s: &str) -> String {
    strip_ansi(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn failed_interactive_ssh_stays_in_its_tab_but_api_failures_are_removed() {
        struct Offline;
        #[async_trait]
        impl SessionSpawner for Offline {
            async fn spawn_local(&self, _: &OpenLocalRequest, _: Arc<SessionHandle>) -> anyhow::Result<Arc<dyn SessionTransport>> {
                unreachable!()
            }
            async fn spawn_ssh(&self, _: &OpenSshRequest, _: Arc<SessionHandle>) -> anyhow::Result<Arc<dyn SessionTransport>> {
                anyhow::bail!("SSH authentication failed for alice@example.org:22. Attempted: none.")
            }
        }
        let mgr = SessionManager::new(SessionStore::default(), AppSettings::default());
        mgr.set_spawner(Arc::new(Offline));
        let req = OpenSshRequest { host: Some("example.org".into()), username: Some("alice".into()), ..Default::default() };
        let mut tab = None;
        mgr.open_ssh_tab(req.clone(), |handle| {
            assert_eq!(handle.status(), SessionStatus::Connecting);
            tab = Some(handle);
        }).await.unwrap();
        let tab = tab.unwrap();
        assert!(matches!(tab.status(), SessionStatus::Error(e) if e.contains("authentication failed")));
        assert!(!tab.was_connected(), "a failed sign-in must read as a failed connection, not a lost one");
        assert!(mgr.open_ssh(req).await.is_err());
        assert_eq!(mgr.session_ids(), vec![tab.id.clone()]);
        assert!(mgr.close_session(&tab.id).await.unwrap());
        assert!(mgr.session_ids().is_empty());
    }

    #[test]
    fn session_folders_can_be_empty_renamed_and_removed() {
        let path = std::env::temp_dir().join(format!("ams-folders-{}.toml", Uuid::new_v4().simple()));
        let mut store = SessionStore::default();
        let mut s = SavedSession::new_ssh("db", "10.0.0.5", 22, "me");
        s.folder = "Prod".into();
        store.upsert(s);
        let mgr = SessionManager::new(store, AppSettings::default());
        *mgr.saved_store_path.write() = Some(path.clone());

        mgr.create_session_folder(" Lab ").unwrap();
        assert!(mgr.create_session_folder("Prod").is_err());
        assert_eq!(mgr.rename_session_folder("Prod", "West").unwrap(), 1);
        assert_eq!(mgr.rename_session_folder("Lab", "Test").unwrap(), 0);
        assert!(mgr.rename_session_folder("West", "Test").is_err());
        let on_disk = SessionStore::load_from_path(&path).unwrap();
        assert_eq!((on_disk.folders, on_disk.sessions[0].folder.as_str()), (vec!["Test".to_string()], "West"));

        assert_eq!(mgr.rename_session_folder("West", "").unwrap(), 1);
        assert_eq!(mgr.session_folders(), BTreeMap::from([("Test".to_string(), 0)]));
        assert_eq!(mgr.saved_sessions().len(), 1);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn shell_hints_round_trip() {
        for sh in [ShellType::Cmd, ShellType::Pwsh, ShellType::Bash, ShellType::PowerShell, ShellType::Wsl("Ubuntu-24.04".into())] {
            assert_eq!(ShellType::from_shell_hint(Some(&sh.hint())), sh);
        }
    }

    #[test]
    fn encodes_special_keys_and_ctrl_combos() {
        let keys = vec![
            "Ctrl+C".to_string(),
            "Enter".to_string(),
            "Up".to_string(),
            "Alt+x".to_string(),
        ];
        assert_eq!(encode_keys(&keys), b"\x03\r\x1b[A\x1bx");
    }

    #[test]
    fn extracts_marked_output_cleanly_ignoring_echo() {
        let token = "abc123def456";
        let start = format!("__AMS_S_{token}__");
        let end_pref = format!("__AMS_E_{token}__:");

        // Simulated PowerShell echoed line followed by real markers
        let simulated = format!(
            "PS C:\\> Write-Output ('__AMS_S_' + '{token}__'); echo hi; Write-Output ('__AMS_E_' + '{token}__:' + 0)\n\
             __AMS_S_{token}__\n\
             hi\n\
             line2\n\
             __AMS_E_{token}__:0\n\
             PS C:\\> "
        );
        let (out, code) = extract_marked_output(&simulated, &start, &end_pref).unwrap();
        assert_eq!(out, "hi\nline2");
        assert_eq!(code, Some(0));
    }

    #[test]
    fn bound_collected_caps_memory_and_keeps_markers() {
        let token = "abc123def456";
        let start_marker = format!("__AMS_S_{token}__");
        let end_prefix = format!("__AMS_E_{token}__:");
        let reserve = start_marker.len() + end_prefix.len() + 512;
        let max_bytes = 16 * 1024;

        let mut collected = format!("PS C:\\> run\n{start_marker}\n");
        let body_line = "x".repeat(1000);
        for _ in 0..2000 {
            collected.push_str(&body_line);
            collected.push('\n');
        }
        collected.push_str(&format!("{end_prefix}0\nPS C:\\> "));
        let original_len = collected.len();

        assert!(bound_collected(
            &mut collected,
            max_bytes,
            &start_marker,
            reserve
        ));
        assert!(
            collected.len() < original_len,
            "huge body must be trimmed"
        );
        assert!(
            collected.len() <= max_bytes + reserve + 256,
            "collected stays bounded: {}",
            collected.len()
        );

        let (output, code) =
            extract_marked_output(&collected, &start_marker, &end_prefix).unwrap();
        assert_eq!(code, Some(0));
        assert!(!output.is_empty());
        // The final output is still capped by `max_bytes`.
        let (final_out, out_truncated) = truncate_utf8_bytes(output, max_bytes);
        assert!(final_out.len() <= max_bytes);
        assert!(out_truncated);
    }

    #[test]
    fn bound_collected_leaves_small_output_untouched() {
        let token = "abc123def456";
        let start_marker = format!("__AMS_S_{token}__");
        let reserve = start_marker.len() + 64;
        let mut small = format!("{start_marker}\nhi\n");
        assert!(!bound_collected(&mut small, 16 * 1024, &start_marker, reserve));
        assert_eq!(small, format!("{start_marker}\nhi\n"));
    }

    #[test]
    fn permission_mode_blocks_writes_when_readonly_or_paused() {
        let mgr = SessionManager::new(SessionStore::default(), AppSettings::default());
        assert!(mgr.check_agent_permission(true).is_ok());
        mgr.set_permission_mode(AgentPermissionMode::ReadOnly);
        assert!(mgr.check_agent_permission(false).is_ok());
        assert!(mgr.check_agent_permission(true).is_err());
        mgr.set_permission_mode(AgentPermissionMode::Paused);
        assert!(mgr.check_agent_permission(false).is_err());
    }

    #[test]
    fn new_session_manager_is_seeded_with_default_snippets() {
        let mgr = SessionManager::new(SessionStore::default(), AppSettings::default());
        let snippets = mgr.snippets();
        assert_eq!(snippets.len(), 10);
        assert!(snippets.iter().any(|s| s.name == "Docker Logs Tail"));
    }

    #[test]
    fn toggle_saved_favorite_flips_and_persists() {
        let dir = std::env::temp_dir().join(format!(
            "ams_core_fav_{}",
            Uuid::new_v4().simple()
        ));
        let path = dir.join("sessions.toml");

        let mut saved = SessionStore::default();
        let session = SavedSession::new_ssh("Prod", "10.0.0.5", 22, "deploy");
        let id = session.id.clone();
        assert!(!session.favorite);
        saved.upsert(session);

        let mgr = SessionManager::new(saved, AppSettings::default());
        *mgr.saved_store_path.write() = Some(path.clone());

        assert!(mgr.toggle_saved_favorite(&id).unwrap());
        assert!(mgr.get_saved_session(&id).unwrap().favorite);
        let reloaded = SessionStore::load_from_path(&path).unwrap();
        assert!(
            reloaded
                .sessions
                .iter()
                .find(|s| s.id == id)
                .unwrap()
                .favorite
        );

        assert!(!mgr.toggle_saved_favorite(&id).unwrap());
        let reloaded = SessionStore::load_from_path(&path).unwrap();
        assert!(
            !reloaded
                .sessions
                .iter()
                .find(|s| s.id == id)
                .unwrap()
                .favorite
        );

        assert!(mgr.toggle_saved_favorite("missing-id").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn x11_requires_desktop_opt_in_and_the_same_saved_target() {
        let mut store = SessionStore::default();
        let mut target = SavedSession::new_ssh("example", "example.org", 22, "alice");
        target.x11_forwarding = true;
        let id = target.id.clone();
        store.upsert(target);
        let mgr = SessionManager::new(store, AppSettings::default());
        let mut req: OpenSshRequest = serde_json::from_value(serde_json::json!({"saved_id":id, "x11_forwarding":true})).unwrap();
        mgr.resolve_ssh_request(&mut req).unwrap();
        assert!(!req.x11_forwarding);
        req.x11_forwarding = true;
        mgr.resolve_ssh_request(&mut req).unwrap();
        assert!(req.x11_forwarding);
        req.host = Some("other.example.org".into());
        mgr.resolve_ssh_request(&mut req).unwrap();
        assert!(!req.x11_forwarding);
    }

    #[test]
    fn resolve_ssh_request_resolves_saved_jump_chain_and_detects_cycles() {
        let mut store = SessionStore::default();
        let bastion = SavedSession::new_ssh("bastion", "10.0.0.10", 2222, "jump");
        let mut target = SavedSession::new_ssh("prod", "10.0.1.50", 22, "deploy");
        target.jump_host = Some("bastion".to_string());
        target.agent_forwarding = true;
        let target_id = target.id.clone();

        store.upsert(bastion);
        store.upsert(target);

        let mgr = SessionManager::new(store, AppSettings::default());
        let mut req = OpenSshRequest {
            saved_id: Some(target_id.clone()),
            ..Default::default()
        };
        mgr.resolve_ssh_request(&mut req).unwrap();
        assert!(req.agent_forwarding);
        let resolved = req.jump_resolved.expect("bastion resolved");
        assert_eq!(resolved.host.as_deref(), Some("10.0.0.10"));
        assert_eq!(resolved.port, Some(2222));
        assert_eq!(resolved.username.as_deref(), Some("jump"));

        // Raw user@host:port syntax also resolves cleanly.
        let mut raw_req = OpenSshRequest {
            host: Some("10.0.2.5".to_string()),
            username: Some("app".to_string()),
            jump_host: Some("ops@jump.internal:2200".to_string()),
            ..Default::default()
        };
        mgr.resolve_ssh_request(&mut raw_req).unwrap();
        let raw_jump = raw_req.jump_resolved.expect("raw jump resolved");
        assert_eq!(raw_jump.host.as_deref(), Some("jump.internal"));
        assert_eq!(raw_jump.port, Some(2200));
        assert_eq!(raw_jump.username.as_deref(), Some("ops"));

        // Self-cycle is rejected.
        let mut cycle_req = OpenSshRequest {
            saved_id: Some(target_id.clone()),
            jump_host: Some(target_id),
            ..Default::default()
        };
        let err = mgr.resolve_ssh_request(&mut cycle_req).unwrap_err();
        assert!(err.to_string().contains("Circular"), "unexpected error: {err}");
    }
}
