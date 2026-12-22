//! Windows ConPTY backend and local shell detection for `ams-term`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ams_core::{
    DetectedShell, OpenLocalRequest, OpenSshRequest, SessionHandle, SessionSpawner, SessionStatus,
    SessionTransport, ShellType,
};
use async_trait::async_trait;
use parking_lot::Mutex;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

pub mod elevated;
mod exec;
mod windows_files;
mod wsl_files;

const WSL_LIST_TIMEOUT: Duration = Duration::from_secs(2);

/// Session spawner that opens local shells in a Windows ConPTY.
pub struct PtySpawner;

#[async_trait]
impl SessionSpawner for PtySpawner {
    async fn spawn_local(
        &self,
        req: &OpenLocalRequest,
        session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>> {
        spawn_local_pty(req, session).await
    }

    async fn spawn_ssh(
        &self,
        _req: &OpenSshRequest,
        _session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>> {
        anyhow::bail!(
            "PtySpawner only spawns local PTYs; SSH sessions require a dedicated SessionSpawner"
        )
    }

    fn detect_shells(&self) -> Vec<DetectedShell> {
        detect_local_shells()
    }
}

fn find_in_path(program: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(program);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_system_exe(name: &str) -> Option<PathBuf> {
    if let Some(found) = find_in_path(name) {
        return Some(found);
    }
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let candidate = root.join("System32").join(name);
    candidate.is_file().then_some(candidate)
}

/// Git Bash. `bash.exe` on the PATH is often Windows' WSL launcher (System32 or WindowsApps),
/// which would open the default WSL distro instead, so Git's own install comes first.
fn detect_bash_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    // `git.exe` lives in `<Git>\cmd` or `<Git>\bin`; bash is in `<Git>\bin`.
    if let Some(git) = find_in_path("git.exe")
        && let Some(root) = git.parent().and_then(Path::parent)
    {
        candidates.push(root.join("bin").join("bash.exe"));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Ok(dir) = std::env::var(var) {
            candidates.push(Path::new(&dir).join("Git").join("bin").join("bash.exe"));
        }
    }
    if let Ok(dir) = std::env::var("LOCALAPPDATA") {
        candidates.push(Path::new(&dir).join("Programs").join("Git").join("bin").join("bash.exe"));
    }
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    find_in_path("bash.exe").filter(|p| !is_wsl_launcher(p))
}

fn is_wsl_launcher(path: &Path) -> bool {
    let p = path.to_string_lossy().to_ascii_lowercase();
    p.contains("\\system32\\") || p.contains("\\windowsapps\\") || p.contains("\\sysnative\\")
}

fn find_wsl_path() -> Option<PathBuf> {
    find_system_exe("wsl.exe")
}

fn decode_wsl_output(bytes: &[u8]) -> String {
    // `wsl.exe -l -q` emits UTF-16LE on Windows, which is recognizable by its
    // interleaved NUL bytes for ASCII output. Fall back to UTF-8 otherwise.
    if bytes.len() >= 2 && bytes.contains(&0) {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let decoded = String::from_utf16_lossy(&units);
        if !decoded.contains('\u{FFFD}') {
            return decoded;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn parse_wsl_distros(bytes: &[u8]) -> Vec<String> {
    decode_wsl_output(bytes)
        .lines()
        .map(|line| {
            line.replace('\0', "")
                .trim_matches(|c: char| c == '\u{FEFF}' || c.is_whitespace())
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

fn list_wsl_distros(wsl: &Path) -> Vec<String> {
    let mut command = Command::new(wsl);
    command
        .arg("-l")
        .arg("-q")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let Ok(mut child) = command.spawn() else {
        return Vec::new();
    };

    let deadline = Instant::now() + WSL_LIST_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Vec::new();
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Vec::new();
            }
        }
    }

    let mut output = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_end(&mut output);
    }
    let _ = child.wait();
    parse_wsl_distros(&output)
}

/// Detects shells available on the local Windows machine.
pub fn detect_local_shells() -> Vec<DetectedShell> {
    let mut shells = detect_windows_shells();
    if let Some(wsl_path) = find_wsl_path() {
        for name in list_wsl_distros(&wsl_path) {
            let shell_type = ShellType::Wsl(name.clone());
            let label = shell_type.display_name();
            shells.push(DetectedShell {
                id: format!("wsl:{name}"),
                label,
                shell_type,
                command: "wsl.exe".to_string(),
                args: vec!["-d".to_string(), name],
            });
        }
    }
    shells
}

/// The shells found by looking at paths alone. Listing WSL distros runs `wsl.exe`, which takes
/// half a second and much longer when its service is asleep.
pub fn detect_windows_shells() -> Vec<DetectedShell> {
    let mut shells = Vec::new();

    if find_in_path("pwsh.exe").is_some() {
        let shell_type = ShellType::Pwsh;
        shells.push(DetectedShell {
            id: "pwsh".to_string(),
            label: shell_type.display_name(),
            shell_type,
            command: "pwsh.exe".to_string(),
            args: Vec::new(),
        });
    }

    if find_system_exe("powershell.exe").is_some() {
        let shell_type = ShellType::PowerShell;
        shells.push(DetectedShell {
            id: "powershell".to_string(),
            label: shell_type.display_name(),
            shell_type,
            command: "powershell.exe".to_string(),
            args: vec!["-NoLogo".to_string()],
        });
    }

    if find_system_exe("cmd.exe").is_some() {
        let shell_type = ShellType::Cmd;
        shells.push(DetectedShell {
            id: "cmd".to_string(),
            label: shell_type.display_name(),
            shell_type,
            command: "cmd.exe".to_string(),
            args: Vec::new(),
        });
    }

    if let Some(bash_path) = detect_bash_path() {
        let shell_type = ShellType::Bash;
        shells.push(DetectedShell {
            id: "bash".to_string(),
            label: shell_type.display_name(),
            shell_type,
            command: bash_path.to_string_lossy().into_owned(),
            args: vec!["--login".to_string(), "-i".to_string()],
        });
    }

    shells
}

fn with_default_args(defaults: Vec<String>, extra: &[String]) -> Vec<String> {
    let mut args = defaults;
    args.extend(extra.iter().cloned());
    args
}

/// The cwd of a WSL request when it is a Linux path rather than a Windows folder.
fn wsl_cwd(req: &OpenLocalRequest) -> Option<&str> {
    if req.command.as_deref().is_some_and(|c| !c.trim().is_empty()) {
        return None;
    }
    if !matches!(ShellType::from_shell_hint(req.shell.as_deref()), ShellType::Wsl(_)) {
        return None;
    }
    req.cwd.as_deref().map(str::trim).filter(|c| c.starts_with('/') || c.starts_with('~'))
}

fn resolve_command(req: &OpenLocalRequest) -> (String, Vec<String>) {
    if let Some(command) = req
        .command
        .as_deref()
        .map(str::trim)
        .filter(|command| !command.is_empty())
    {
        return (command.to_string(), req.args.clone());
    }

    match ShellType::from_shell_hint(req.shell.as_deref()) {
        ShellType::PowerShell => (
            "powershell.exe".to_string(),
            with_default_args(vec!["-NoLogo".to_string()], &req.args),
        ),
        ShellType::Pwsh => (
            "pwsh.exe".to_string(),
            with_default_args(vec!["-NoLogo".to_string()], &req.args),
        ),
        ShellType::Cmd => ("cmd.exe".to_string(), req.args.clone()),
        ShellType::Bash => {
            let command = detect_bash_path()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| "bash.exe".to_string());
            let args = with_default_args(
                vec!["--login".to_string(), "-i".to_string()],
                &req.args,
            );
            (command, args)
        }
        ShellType::Wsl(distro) => {
            let mut args = Vec::new();
            if !distro.is_empty() && !distro.eq_ignore_ascii_case("default") {
                args.push("-d".to_string());
                args.push(distro);
            }
            // A Linux folder (`~/src`, `/var/log`): WSL starts there, or in `/` if it is gone.
            if let Some(cwd) = wsl_cwd(req) {
                args.push("--cd".to_string());
                args.push(cwd.to_string());
            }
            args.extend(req.args.iter().cloned());
            ("wsl.exe".to_string(), args)
        }
        ShellType::PosixSsh => ("ssh.exe".to_string(), req.args.clone()),
    }
}

/// Transport for a child process running inside a local ConPTY.
pub struct PtyTransport {
    writer: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    session: Arc<SessionHandle>,
    /// The Files panel's view: the distro for WSL, the Windows drives for other local shells.
    files: Option<Arc<dyn ams_core::SftpClient>>,
}

#[async_trait]
impl SessionTransport for PtyTransport {
    fn sftp(&self) -> Option<Arc<dyn ams_core::SftpClient>> {
        self.files.clone()
    }

    async fn run_exec(&self, req: ams_core::ExecRequest, job: Arc<ams_core::Job>) -> anyhow::Result<Option<i32>> {
        let shell = self.session.shell_type.clone();
        let cwd = req.cwd.clone().or_else(|| self.session.detected_cwd());
        exec::run(&shell, cwd, req, &job).await
    }

    async fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let writer = self.writer.clone();
        let bytes = data.to_vec();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let mut guard = writer.lock();
            let writer = guard
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("PTY writer is closed"))?;
            writer.write_all(&bytes)?;
            writer.flush()?;
            Ok(())
        })
        .await
        .map_err(|err| anyhow::anyhow!("PTY write task failed: {err}"))??;
        Ok(())
    }

    async fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        let master = self.master.clone();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let guard = master.lock();
            let master = guard
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("PTY master is closed"))?;
            master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })?;
            Ok(())
        })
        .await
        .map_err(|err| anyhow::anyhow!("PTY resize task failed: {err}"))??;
        Ok(())
    }

    async fn close(&self) -> anyhow::Result<()> {
        // Detach the terminal reply hook first so no further writes race with shutdown.
        self.session.terminal.set_pty_writer(None);

        {
            let mut writer = self.writer.lock();
            let _ = writer.take();
        }

        {
            let mut child = self.child.lock();
            let _ = child.kill();
            for _ in 0..20 {
                match child.try_wait() {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        }

        {
            let mut master = self.master.lock();
            let _ = master.take();
        }

        Ok(())
    }
}

fn parse_csi_param(part: &[u8]) -> usize {
    if part.is_empty() {
        return 1;
    }
    std::str::from_utf8(part)
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1)
}

fn parse_cup_params(params: &[u8]) -> Option<(usize, usize)> {
    if params
        .iter()
        .any(|byte| *byte != b';' && !byte.is_ascii_digit())
    {
        return None;
    }
    let mut parts = params.split(|byte| *byte == b';');
    let row = parse_csi_param(parts.next().unwrap_or(&[]));
    let col = parse_csi_param(parts.next().unwrap_or(&[]));
    Some((row, col))
}

fn parse_first_param(params: &[u8]) -> Option<usize> {
    if params
        .iter()
        .any(|byte| *byte != b';' && !byte.is_ascii_digit())
    {
        return None;
    }
    Some(parse_csi_param(
        params.split(|byte| *byte == b';').next().unwrap_or(&[]),
    ))
}

/// Normalizes ConPTY cursor-positioning when jumping to a later row/column 1.
///
/// ConPTY's VT screen diffing often represents a plain line advance as
/// `CSI <row>;1 H`, which `strip_ansi` would erase without leaving a newline.
/// When such a move only advances the cursor (no scroll), rewriting it to
/// equivalent CRLF bytes keeps the rendered screen identical while preserving
/// line boundaries in the plain-text output ring.
fn normalize_pty_output(
    input: &[u8],
    start_row: usize,
    start_col: usize,
    cols: usize,
    rows: usize,
) -> (Vec<u8>, Vec<u8>) {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let mut out = Vec::with_capacity(input.len() + 16);
    let mut row = start_row.min(rows - 1);
    let mut col = start_col.min(cols - 1);
    let mut i = 0;

    while i < input.len() {
        let byte = input[i];
        if byte == 0x1b {
            let Some(&next) = input.get(i + 1) else {
                return (out, input[i..].to_vec());
            };
            match next {
                b'[' => {
                    let mut j = i + 2;
                    while j < input.len() && !(0x40..=0x7e).contains(&input[j]) {
                        j += 1;
                    }
                    if j >= input.len() {
                        return (out, input[i..].to_vec());
                    }
                    let sequence = &input[i..=j];
                    let params = &input[i + 2..j];
                    let final_byte = input[j];
                    if final_byte == b'H' || final_byte == b'f' {
                        if let Some((param_row, param_col)) = parse_cup_params(params) {
                            let target_row = param_row.saturating_sub(1);
                            let target_col = param_col.saturating_sub(1).min(cols - 1);
                            if target_col == 0 && target_row > row && target_row < rows {
                                for _ in row..target_row {
                                    out.extend_from_slice(b"\r\n");
                                }
                                row = target_row;
                                col = 0;
                            } else {
                                out.extend_from_slice(sequence);
                                row = target_row.min(rows - 1);
                                col = target_col;
                            }
                        } else {
                            out.extend_from_slice(sequence);
                        }
                    } else {
                        out.extend_from_slice(sequence);
                        match final_byte {
                            b'A' => {
                                if let Some(n) = parse_first_param(params) {
                                    row = row.saturating_sub(n.max(1));
                                }
                            }
                            b'B' => {
                                if let Some(n) = parse_first_param(params) {
                                    row = (row + n.max(1)).min(rows - 1);
                                }
                            }
                            b'E' => {
                                if let Some(n) = parse_first_param(params) {
                                    row = (row + n.max(1)).min(rows - 1);
                                    col = 0;
                                }
                            }
                            b'F' => {
                                if let Some(n) = parse_first_param(params) {
                                    row = row.saturating_sub(n.max(1));
                                    col = 0;
                                }
                            }
                            b'G' => {
                                if let Some(n) = parse_first_param(params) {
                                    col = n.saturating_sub(1).min(cols - 1);
                                }
                            }
                            _ => {}
                        }
                    }
                    i = j + 1;
                }
                b']' => {
                    let mut j = i + 2;
                    let mut end = None;
                    while j < input.len() {
                        if input[j] == 0x07 {
                            end = Some(j + 1);
                            break;
                        }
                        if input[j] == 0x1b && j + 1 < input.len() && input[j + 1] == b'\\' {
                            end = Some(j + 2);
                            break;
                        }
                        j += 1;
                    }
                    let Some(end) = end else {
                        return (out, input[i..].to_vec());
                    };
                    out.extend_from_slice(&input[i..end]);
                    i = end;
                }
                b'P' | b'X' | b'^' | b'_' => {
                    let mut j = i + 2;
                    let mut end = None;
                    while j + 1 < input.len() {
                        if input[j] == 0x1b && input[j + 1] == b'\\' {
                            end = Some(j + 2);
                            break;
                        }
                        j += 1;
                    }
                    let Some(end) = end else {
                        return (out, input[i..].to_vec());
                    };
                    out.extend_from_slice(&input[i..end]);
                    i = end;
                }
                _ => {
                    let mut len = 2;
                    if matches!(
                        next,
                        b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' | b'#' | b'%' | b' '
                    ) {
                        if i + 2 < input.len() {
                            len = 3;
                        } else {
                            return (out, input[i..].to_vec());
                        }
                    }
                    out.extend_from_slice(&input[i..i + len]);
                    i += len;
                }
            }
        } else {
            match byte {
                b'\n' => {
                    row = (row + 1).min(rows - 1);
                    out.push(byte);
                    i += 1;
                }
                b'\r' => {
                    col = 0;
                    out.push(byte);
                    i += 1;
                }
                0x08 => {
                    col = col.saturating_sub(1);
                    out.push(byte);
                    i += 1;
                }
                b'\t' => {
                    col = ((col / 8 + 1) * 8).min(cols - 1);
                    out.push(byte);
                    i += 1;
                }
                0x20..=0x7e => {
                    out.push(byte);
                    if col + 1 >= cols {
                        col = 0;
                        row = (row + 1).min(rows - 1);
                    } else {
                        col += 1;
                    }
                    i += 1;
                }
                0x80..=0xff => {
                    out.push(byte);
                    if (byte & 0xc0) != 0x80 {
                        if col + 1 >= cols {
                            col = 0;
                            row = (row + 1).min(rows - 1);
                        } else {
                            col += 1;
                        }
                    }
                    i += 1;
                }
                _ => {
                    out.push(byte);
                    i += 1;
                }
            }
        }
    }

    (out, Vec::new())
}

/// A shell just started in its ConPTY.
struct Pty {
    child: Box<dyn Child + Send + Sync>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
}

fn open_pty(req: &OpenLocalRequest) -> anyhow::Result<Pty> {
    let (program, args) = resolve_command(req);

    let mut command = CommandBuilder::new(&program);
    command.args(&args);
    if let Some(cwd) = req
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty() && wsl_cwd(req).is_none())
    {
        let path = Path::new(cwd);
        if path.exists() {
            command.cwd(path);
        }
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");

    let pair = native_pty_system().openpty(PtySize {
        rows: req.rows.unwrap_or(36),
        cols: req.cols.unwrap_or(120),
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    Ok(Pty { child, reader, writer, master: pair.master })
}

/// Passes a ConPTY's output to the terminal, keeping sequences cut between reads together.
struct OutputFeed {
    session: Arc<SessionHandle>,
    pending: Vec<u8>,
}

impl OutputFeed {
    fn new(session: Arc<SessionHandle>) -> Self {
        Self { session, pending: Vec::new() }
    }

    fn push(&mut self, chunk: &[u8]) {
        let mut combined = std::mem::take(&mut self.pending);
        combined.extend_from_slice(chunk);
        let terminal = &self.session.terminal;
        if terminal.is_alt_screen() {
            self.session.feed_output(&combined);
            return;
        }
        let (row, col) = terminal.cursor_position();
        let (cols, rows) = terminal.dimensions();
        let (normalized, carry) = normalize_pty_output(&combined, row, col, cols as usize, rows as usize);
        self.pending = carry;
        if !normalized.is_empty() {
            self.session.feed_output(&normalized);
        }
    }

    fn finish(&mut self) {
        if !self.pending.is_empty() {
            self.session.feed_output(&std::mem::take(&mut self.pending));
        }
    }
}

/// What the Files panel shows for a local shell.
async fn local_files(req: &OpenLocalRequest, session: &SessionHandle) -> Option<Arc<dyn ams_core::SftpClient>> {
    match &session.shell_type {
        ShellType::Wsl(distro) => {
            let distro = distro.clone();
            tokio::task::spawn_blocking(move || wsl_files::WslFiles::new(&distro))
                .await
                .ok()
                .flatten()
                .map(|f| Arc::new(f) as Arc<dyn ams_core::SftpClient>)
        }
        // `ssh.exe` reaches another machine: its files aren't these.
        ShellType::PosixSsh => None,
        _ => {
            let cwd = req.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()).map(PathBuf::from);
            Some(Arc::new(windows_files::WindowsFiles::new(cwd.as_deref())) as Arc<dyn ams_core::SftpClient>)
        }
    }
}

/// Spawns a local shell or command in a ConPTY and wires it to `session`.
pub async fn spawn_local_pty(
    req: &OpenLocalRequest,
    session: Arc<SessionHandle>,
) -> anyhow::Result<Arc<dyn SessionTransport>> {
    if req.elevated && !elevated::is_elevated() {
        return elevated::spawn(req, session).await;
    }
    let Pty { child, reader, writer: raw_writer, master } = open_pty(req)?;

    let writer = Arc::new(Mutex::new(Some(raw_writer)));
    let child = Arc::new(Mutex::new(child));
    let master = Arc::new(Mutex::new(Some(master)));

    // Terminal reply writes are drained by a dedicated thread through a bounded channel so the
    // callback (invoked while `TerminalState::feed_bytes` holds the processor/term locks) never
    // does blocking I/O. `try_send` drops on a full channel (backpressure) instead of blocking.
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
    let writer_for_thread = writer.clone();
    let writer_thread_name = format!("ams-pty-writer-{}", session.id);
    std::thread::Builder::new()
        .name(writer_thread_name)
        .spawn(move || {
            while let Ok(bytes) = reply_rx.recv() {
                let mut guard = writer_for_thread.lock();
                let Some(writer) = guard.as_mut() else {
                    break;
                };
                if let Err(err) = writer.write_all(&bytes).and_then(|()| writer.flush()) {
                    tracing::debug!("failed to write terminal reply to ConPTY: {err}");
                }
            }
        })
        .map_err(|err| {
            let _ = child.lock().kill();
            let _ = writer.lock().take();
            let _ = master.lock().take();
            anyhow::anyhow!("failed to spawn PTY writer thread: {err}")
        })?;

    let reply_tx_for_terminal = reply_tx.clone();
    session.terminal.set_pty_writer(Some(Arc::new(move |bytes| {
        if bytes.is_empty() {
            return;
        }
        // Never blocks under terminal locks; a full channel drops the reply.
        let _ = reply_tx_for_terminal.try_send(bytes.to_vec());
    })));

    let session_for_reader = session.clone();
    let child_for_reader = child.clone();
    let thread_name = format!("ams-pty-read-{}", session.id);
    std::thread::Builder::new()
        .name(thread_name)
        .spawn(move || {
            let mut reader = reader;
            let mut buffer = [0u8; 16 * 1024];
            let mut feed = OutputFeed::new(session_for_reader.clone());
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => feed.push(&buffer[..n]),
                    Err(ref err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            feed.finish();

            let exit_code = {
                let mut child = child_for_reader.lock();
                let mut code = None;
                for attempt in 0..20 {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            code = Some(status.exit_code() as i32);
                            break;
                        }
                        Ok(None) => {
                            if attempt + 1 < 20 {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                        }
                        Err(_) => break,
                    }
                }
                code
            };
            session_for_reader.set_status(SessionStatus::Exited(exit_code));
        })
        .map_err(|err| {
            let _ = child.lock().kill();
            let _ = writer.lock().take();
            let _ = master.lock().take();
            anyhow::anyhow!("failed to spawn PTY reader thread: {err}")
        })?;

    let files = local_files(req, &session).await;

    Ok(Arc::new(PtyTransport {
        writer,
        master,
        child,
        session,
        files,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_launchers_are_not_git_bash() {
        assert!(is_wsl_launcher(Path::new(r"C:\Windows\System32\bash.exe")));
        assert!(is_wsl_launcher(Path::new(r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\bash.exe")));
        assert!(!is_wsl_launcher(Path::new(r"D:\Tools\Git\bin\bash.exe")));
        if let Some(found) = detect_bash_path() {
            assert!(!is_wsl_launcher(&found), "{found:?}");
            println!("git bash: {found:?}");
        }
    }
    use ams_core::{AppSettings, SessionManager, SessionStore};

    #[test]
    fn detect_shells_finds_powershell_and_cmd() {
        let shells = detect_local_shells();

        let powershell = shells
            .iter()
            .find(|shell| shell.id == "powershell")
            .expect("expected Windows PowerShell to be detected");
        assert!(matches!(powershell.shell_type, ShellType::PowerShell));
        assert_eq!(powershell.command, "powershell.exe");
        assert_eq!(powershell.args, vec!["-NoLogo".to_string()]);

        let cmd = shells
            .iter()
            .find(|shell| shell.id == "cmd")
            .expect("expected Command Prompt to be detected");
        assert!(matches!(cmd.shell_type, ShellType::Cmd));
        assert_eq!(cmd.command, "cmd.exe");
    }

    #[test]
    fn decodes_utf16le_wsl_output() {
        let mut bytes = Vec::new();
        for ch in "Ubuntu-24.04\r\nDebian\r\n".encode_utf16() {
            bytes.extend_from_slice(&ch.to_le_bytes());
        }
        assert_eq!(
            parse_wsl_distros(&bytes),
            vec!["Ubuntu-24.04".to_string(), "Debian".to_string()]
        );
        assert_eq!(
            parse_wsl_distros(b"Ubuntu\n"),
            vec!["Ubuntu".to_string()]
        );
    }

    #[test]
    fn resolves_explicit_command_and_shell_args() {
        let req = OpenLocalRequest {
            shell: Some("cmd".to_string()),
            command: Some("echo".to_string()),
            args: vec!["hi".to_string()],
            ..Default::default()
        };
        let (program, args) = resolve_command(&req);
        assert_eq!(program, "echo");
        assert_eq!(args, vec!["hi".to_string()]);

        let req = OpenLocalRequest {
            shell: Some("wsl:default".to_string()),
            ..Default::default()
        };
        let (program, args) = resolve_command(&req);
        assert_eq!(program, "wsl.exe");
        assert!(args.is_empty());

        let req = OpenLocalRequest {
            shell: Some("wsl:Ubuntu".to_string()),
            ..Default::default()
        };
        let (program, args) = resolve_command(&req);
        assert_eq!(program, "wsl.exe");
        assert_eq!(args, vec!["-d".to_string(), "Ubuntu".to_string()]);

        // A restored WSL tab starts in its Linux folder; a Windows folder stays the process cwd.
        let req = OpenLocalRequest {
            shell: Some("wsl:Ubuntu".to_string()),
            cwd: Some("~/src".to_string()),
            ..Default::default()
        };
        assert_eq!(resolve_command(&req).1, ["-d", "Ubuntu", "--cd", "~/src"]);
        let req = OpenLocalRequest { cwd: Some(r"C:\src".to_string()), ..req };
        assert_eq!(resolve_command(&req).1, ["-d", "Ubuntu"]);
        let req = OpenLocalRequest { shell: Some("powershell".to_string()), cwd: Some("/tmp".to_string()), ..req };
        assert!(wsl_cwd(&req).is_none());
    }

    #[tokio::test]
    async fn pty_spawns_cmd_and_runs_marked_command() {
        let manager = SessionManager::new(SessionStore::default(), AppSettings::default());
        manager.set_spawner(Arc::new(PtySpawner));

        let session = manager
            .open_local(OpenLocalRequest {
                shell: Some("cmd".to_string()),
                ..Default::default()
            })
            .await
            .expect("cmd.exe session should open");

        let result = session
            .run_command("echo HELLO_AMS_PTY", 8000, 16384)
            .await
            .expect("marked command should complete");

        assert!(
            result.output.contains("HELLO_AMS_PTY"),
            "unexpected output: {:?}",
            result.output
        );
        assert_eq!(result.exit_code, Some(0));

        let closed = manager
            .close_session(&session.id)
            .await
            .expect("closing session should succeed");
        assert!(closed);
    }
}
