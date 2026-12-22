//! Local shells that run as administrator inside a normal tab. Windows can't raise the rights
//! of a running program, so after its prompt (UAC) a second copy of `ams-term.exe` starts as
//! administrator, opens the shell there and passes its input and output through a named pipe.

use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::time::Duration;

use ams_core::{OpenLocalRequest, SessionHandle, SessionStatus, SessionTransport};
use async_trait::async_trait;
use portable_pty::PtySize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;

use crate::{OutputFeed, Pty, open_pty};

/// The argument that makes `ams-term.exe` serve one shell instead of opening its window.
pub const HELPER_ARG: &str = "--elevated-shell";
const PIPE_PREFIX: &str = r"\\.\pipe\ams-term-admin-";
const MAX_FRAME: usize = 1 << 20;

// What a frame carries: its kind, the length and the bytes.
const START: u8 = 0;
const READY: u8 = 1;
const FAILED: u8 = 2;
const DATA: u8 = 3;
const RESIZE: u8 = 4;
const EXITED: u8 = 5;
const CLOSE: u8 = 6;

type Frame = (u8, Vec<u8>);

async fn send(to: &mut (impl AsyncWrite + Unpin), (kind, data): &Frame) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(data.len() + 5);
    buf.push(*kind);
    buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
    buf.extend_from_slice(data);
    to.write_all(&buf).await
}

async fn receive(from: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Frame> {
    let kind = from.read_u8().await?;
    let len = from.read_u32_le().await? as usize;
    if len > MAX_FRAME {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; len];
    from.read_exact(&mut data).await?;
    Ok((kind, data))
}

fn size_bytes(cols: u16, rows: u16) -> Vec<u8> {
    [cols.to_le_bytes(), rows.to_le_bytes()].concat()
}

fn read_size(data: &[u8]) -> Option<(u16, u16)> {
    let [a, b, c, d] = *data.first_chunk::<4>()?;
    Some((u16::from_le_bytes([a, b]).max(2), u16::from_le_bytes([c, d]).max(2)))
}

/// Whether this process already runs as administrator.
pub fn is_elevated() -> bool {
    // SAFETY: it takes nothing and only reads the process token.
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// Starts the helper as administrator and returns its process id. Blocks while Windows asks.
fn launch_as_admin(pipe: &str) -> anyhow::Result<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError};
    use windows_sys::Win32::System::Threading::GetProcessId;
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};

    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let exe = std::env::current_exe()?;
    let (verb, file, args) = (wide("runas"), wide(&exe.to_string_lossy()), wide(&format!("{HELPER_ARG} {pipe}")));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: 0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call, and the handle it returns is closed once.
    unsafe {
        if ShellExecuteExW(&mut info) == 0 {
            let code = GetLastError();
            anyhow::ensure!(code != ERROR_CANCELLED, "Windows did not get permission to open it as administrator");
            return Err(std::io::Error::from_raw_os_error(code as i32).into());
        }
        let pid = GetProcessId(info.hProcess);
        CloseHandle(info.hProcess);
        anyhow::ensure!(pid != 0, "The administrator process did not start");
        Ok(pid)
    }
}

fn client_pid(pipe: &NamedPipeServer) -> Option<u32> {
    let mut pid = 0;
    // SAFETY: the handle is open for as long as `pipe` is borrowed.
    let ok = unsafe { windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId(pipe.as_raw_handle() as _, &mut pid) };
    (ok != 0).then_some(pid)
}

pub(crate) async fn spawn(req: &OpenLocalRequest, session: Arc<SessionHandle>) -> anyhow::Result<Arc<dyn SessionTransport>> {
    connect(req, session, launch_as_admin).await
}

async fn connect(req: &OpenLocalRequest, session: Arc<SessionHandle>, launch: impl FnOnce(&str) -> anyhow::Result<u32> + Send + 'static) -> anyhow::Result<Arc<dyn SessionTransport>> {
    let name = format!("{PIPE_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let mut pipe = ServerOptions::new().first_pipe_instance(true).max_instances(1).create(&name)?;
    let pid = tokio::task::spawn_blocking(move || launch(&name)).await??;
    tokio::time::timeout(Duration::from_secs(20), pipe.connect()).await.map_err(|_| anyhow::anyhow!("The administrator process did not answer"))??;
    // Another program of the user's could have got to the pipe first.
    anyhow::ensure!(client_pid(&pipe) == Some(pid), "Another program answered instead of the administrator process");

    let mut start = size_bytes(req.cols.unwrap_or(120), req.rows.unwrap_or(36));
    start.extend_from_slice(req.shell.as_deref().unwrap_or("powershell").as_bytes());
    start.push(0);
    start.extend_from_slice(req.cwd.as_deref().unwrap_or("").as_bytes());
    send(&mut pipe, &(START, start)).await?;
    match tokio::time::timeout(Duration::from_secs(30), receive(&mut pipe)).await?? {
        (READY, _) => {}
        (_, why) => anyhow::bail!("{}", String::from_utf8_lossy(&why)),
    }

    let (mut from, mut to) = tokio::io::split(pipe);
    let (tx, mut rx) = mpsc::unbounded_channel::<Frame>();
    tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if send(&mut to, &frame).await.is_err() {
                return;
            }
        }
        let _ = send(&mut to, &(CLOSE, Vec::new())).await;
    });
    let reply = tx.downgrade();
    session.terminal.set_pty_writer(Some(Arc::new(move |bytes: &[u8]| {
        if let Some(tx) = reply.upgrade() {
            let _ = tx.send((DATA, bytes.to_vec()));
        }
    })));
    let reading = session.clone();
    tokio::spawn(async move {
        let mut feed = OutputFeed::new(reading.clone());
        let mut code = None;
        while let Ok((kind, data)) = receive(&mut from).await {
            match kind {
                DATA => feed.push(&data),
                EXITED => {
                    code = data.first_chunk::<4>().map(|b| i32::from_le_bytes(*b));
                    break;
                }
                _ => {}
            }
        }
        feed.finish();
        reading.set_status(SessionStatus::Exited(code));
    });
    let files = crate::local_files(req, &session).await;
    Ok(Arc::new(ElevatedTransport { tx, session, files }))
}

struct ElevatedTransport {
    tx: mpsc::UnboundedSender<Frame>,
    session: Arc<SessionHandle>,
    files: Option<Arc<dyn ams_core::SftpClient>>,
}

impl ElevatedTransport {
    fn send(&self, kind: u8, data: Vec<u8>) -> anyhow::Result<()> {
        self.tx.send((kind, data)).map_err(|_| anyhow::anyhow!("The administrator shell is closed"))
    }
}

#[async_trait]
impl SessionTransport for ElevatedTransport {
    /// With the user's normal rights, not the administrator's.
    fn sftp(&self) -> Option<Arc<dyn ams_core::SftpClient>> {
        self.files.clone()
    }

    async fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        data.chunks(MAX_FRAME).try_for_each(|part| self.send(DATA, part.to_vec()))
    }

    async fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        self.send(RESIZE, size_bytes(cols, rows))
    }

    async fn close(&self) -> anyhow::Result<()> {
        self.session.terminal.set_pty_writer(None);
        let _ = self.send(CLOSE, Vec::new());
        Ok(())
    }
}

/// The administrator side: opens the shell the app asks for and serves it until either ends.
pub fn run_helper(pipe: &str) -> anyhow::Result<()> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(serve(pipe))
}

async fn serve(pipe: &str) -> anyhow::Result<()> {
    anyhow::ensure!(pipe.starts_with(PIPE_PREFIX), "Not a pipe of ams-term");
    let mut pipe = ClientOptions::new().open(pipe)?;
    let (START, start) = receive(&mut pipe).await? else { anyhow::bail!("Unexpected request") };
    let (cols, rows) = read_size(&start).ok_or_else(|| anyhow::anyhow!("Unexpected request"))?;
    let text = String::from_utf8_lossy(&start[4..]).into_owned();
    let (shell, cwd) = text.split_once('\0').unwrap_or((&text, ""));
    let req = OpenLocalRequest { shell: Some(shell.into()), cwd: Some(cwd.into()), cols: Some(cols), rows: Some(rows), ..Default::default() };
    let pty = match open_pty(&req) {
        Ok(pty) => pty,
        Err(err) => return Ok(send(&mut pipe, &(FAILED, err.to_string().into_bytes())).await?),
    };
    send(&mut pipe, &(READY, Vec::new())).await?;

    // The PTY blocks, so each direction has its thread, and so has waiting for the shell.
    let Pty { mut child, mut reader, mut writer, master } = pty;
    let mut killer = child.clone_killer();
    let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<i32>();
    std::thread::spawn(move || {
        let _ = exit_tx.send(child.wait().map_or(1, |status| status.exit_code() as i32));
    });
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(16);
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || out_tx.blocking_send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        while let Ok(data) = in_rx.recv() {
            if writer.write_all(&data).and_then(|()| writer.flush()).is_err() {
                break;
            }
        }
    });

    let (mut from, mut to) = tokio::io::split(pipe);
    let master = std::cell::RefCell::new(Some(master));
    let commands = async {
        while let Ok((kind, data)) = receive(&mut from).await {
            match kind {
                DATA => drop(in_tx.send(data)),
                RESIZE => {
                    if let (Some((cols, rows)), Some(master)) = (read_size(&data), &*master.borrow()) {
                        let _ = master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
                    }
                }
                _ => break,
            }
        }
    };
    let output = async {
        while let Some(data) = out_rx.recv().await {
            if send(&mut to, &(DATA, data)).await.is_err() {
                return;
            }
        }
    };
    let ended = async {
        let code = exit_rx.await.unwrap_or(1);
        // The output of a ConPTY only ends when it is closed, which can block until it is read.
        let console = master.take();
        std::thread::spawn(move || drop(console));
        code
    };
    let exit_code = tokio::select! {
        () = commands => None,
        (code, ()) = async { tokio::join!(ended, output) } => Some(code),
    };
    if let Some(code) = exit_code {
        let _ = send(&mut to, &(EXITED, code.to_le_bytes().to_vec())).await;
    }
    // Nothing may keep running as administrator once its tab is gone.
    let _ = killer.kill();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ams_core::{SessionKind, ShellType};

    fn session() -> Arc<SessionHandle> {
        let kind = SessionKind::Local { shell: ShellType::Cmd, command: "cmd".into(), cwd: None };
        SessionHandle::new("loc-admin".into(), "t".into(), kind, ShellType::Cmd, 80, 24, 100, None)
    }

    /// The helper in this process, without Windows asking anything.
    fn here(pipe: &str) -> anyhow::Result<u32> {
        let pipe = pipe.to_string();
        std::thread::spawn(move || run_helper(&pipe));
        Ok(std::process::id())
    }

    async fn until(what: &str, ok: impl Fn() -> bool) {
        for _ in 0..1000 {
            if ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out: {what}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_shell_works_through_the_pipe() {
        let s = session();
        let req = OpenLocalRequest { shell: Some("cmd".into()), cwd: Some("C:\\Windows".into()), cols: Some(80), rows: Some(24), ..Default::default() };
        let t = connect(&req, s.clone(), here).await.unwrap();
        let shows = |text: &str| s.read_screen(50).lines.iter().any(|l| l.contains(text));
        until("the prompt", || shows("C:\\Windows>")).await;
        t.resize(100, 30).await.unwrap();
        t.write(b"echo a%OS%b\r").await.unwrap();
        until("the output", || shows("aWindows_NTb")).await;
        t.write(b"exit 7\r").await.unwrap();
        until("the exit code", || s.status() == SessionStatus::Exited(Some(7))).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_the_tab_ends_the_shell_and_strangers_are_refused() {
        let s = session();
        let req = OpenLocalRequest { shell: Some("cmd".into()), ..Default::default() };
        let t = connect(&req, s.clone(), here).await.unwrap();
        t.close().await.unwrap();
        until("the shell ends", || matches!(s.status(), SessionStatus::Exited(_))).await;

        let stranger = |pipe: &str| here(pipe).map(|pid| pid + 1);
        assert!(connect(&req, session(), stranger).await.is_err_and(|e| e.to_string().contains("Another program")));
        let refused = |_: &str| anyhow::bail!("no permission");
        assert!(connect(&req, session(), refused).await.is_err_and(|e| e.to_string() == "no permission"));
    }
}
