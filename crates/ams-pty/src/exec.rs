//! Commands run by a local shell without a terminal, for the agents' `exec_command`.

use std::path::Path;
use std::process::Stdio;

use ams_core::jobs::posix_command;
use ams_core::{ExecRequest, Job, ShellType};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// PowerShell writes UTF-8, and leaves with the exit code of the last program when it failed.
/// The explicit `Out-Default` ends before `exit`, which would drop a table still being measured.
fn powershell_script(command: &str) -> String {
    format!(
        "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false; $ProgressPreference = 'SilentlyContinue'\n\
         $__ams_ec = 1\n\
         . {{ {command}\n\
         $__ams_ec = if ($?) {{ 0 }} elseif ($LASTEXITCODE) {{ $LASTEXITCODE }} else {{ 1 }} }} | Out-Default\n\
         exit $__ams_ec"
    )
}

fn build(shell: &ShellType, cwd: Option<&str>, command: &str) -> Command {
    let mut cmd = match shell {
        ShellType::Cmd => {
            let mut c = Command::new("cmd.exe");
            // cmd has its own quoting: with /S it takes what is between the outer quotes as is.
            c.raw_arg(format!("/D /S /C \"chcp 65001>nul & {command}\""));
            c
        }
        ShellType::Bash => {
            let mut c = Command::new(crate::detect_bash_path().unwrap_or_else(|| "bash.exe".into()));
            c.args(["--login", "-c", command]);
            c
        }
        ShellType::Wsl(distro) => {
            let mut c = Command::new("wsl.exe");
            if !distro.is_empty() && !distro.eq_ignore_ascii_case("default") {
                c.args(["-d", distro]);
            }
            // The script travels as an argument, not through a second shell.
            c.args(["-e", "sh", "-c", &posix_command(command, cwd)]);
            c
        }
        ShellType::PowerShell | ShellType::Pwsh | ShellType::PosixSsh => {
            let mut c = Command::new(if *shell == ShellType::Pwsh { "pwsh.exe" } else { "powershell.exe" });
            c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &powershell_script(command)]);
            c
        }
    };
    if let Some(dir) = cwd.filter(|_| !matches!(shell, ShellType::Wsl(_))) {
        cmd.current_dir(dir);
    }
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub async fn run(shell: &ShellType, cwd: Option<String>, req: ExecRequest, job: &Job) -> anyhow::Result<Option<i32>> {
    let cwd = match cwd {
        // A folder the caller asked for must exist; the terminal's last one may be gone.
        Some(dir) if matches!(shell, ShellType::Wsl(_)) || Path::new(&dir).is_dir() => Some(dir),
        Some(dir) if req.cwd.is_some() => anyhow::bail!("The folder '{dir}' does not exist"),
        _ => None,
    };
    let mut child = build(shell, cwd.as_deref(), &req.command)
        .stdin(if req.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let (mut out, mut err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let stdin = child.stdin.take();
    let feed = async {
        if let (Some(mut to), Some(data)) = (stdin, req.stdin) {
            let _ = to.write_all(&data).await;
            let _ = to.shutdown().await;
        }
    };
    let (mut a, mut b) = (vec![0u8; 16 * 1024], vec![0u8; 4 * 1024]);
    let (mut out_open, mut err_open, mut fed) = (true, true, false);
    tokio::pin!(feed);
    let stopped = job.stopped();
    tokio::pin!(stopped);
    while out_open || err_open {
        tokio::select! {
            () = &mut stopped => {
                // The shell's children too: they would keep running without it.
                if let Some(pid) = child.id() {
                    let _ = Command::new("taskkill.exe").args(["/T", "/F", "/PID", &pid.to_string()]).creation_flags(CREATE_NO_WINDOW)
                        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().await;
                }
                let _ = child.kill().await;
                return Ok(None);
            }
            () = &mut feed, if !fed => fed = true,
            n = out.read(&mut a), if out_open => match n {
                Ok(n) if n > 0 => job.push(&a[..n]),
                _ => out_open = false,
            },
            n = err.read(&mut b), if err_open => match n {
                Ok(n) if n > 0 => job.push(&b[..n]),
                _ => err_open = false,
            },
        }
    }
    Ok(child.wait().await?.code())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ams_core::jobs::JobList;
    use ams_core::{JobKind, JobStatus, JobSummary};
    use std::time::{Duration, Instant};

    async fn exec(shell: ShellType, cwd: Option<&str>, command: &str, stdin: Option<&str>) -> (JobSummary, String) {
        let req = ExecRequest { command: command.into(), cwd: cwd.map(Into::into), stdin: stdin.map(|s| s.as_bytes().to_vec()) };
        let cwd = req.cwd.clone();
        let job = JobList::default().start("s", JobKind::Command, "t".into(), None, |job| async move { run(&shell, cwd, req, &job).await }, || {}).unwrap();
        job.wait(0, false, Duration::from_secs(60)).await;
        (job.summary(), job.read(0, 1 << 20).text)
    }

    #[tokio::test]
    async fn powershell_keeps_quotes_accents_and_exit_codes() {
        let (s, out) = exec(ShellType::PowerShell, Some("C:\\"), "Write-Output \"a 'b' ñ\"; (Get-Location).Path; cmd /c exit 3", None).await;
        assert_eq!((s.exit_code, out.replace('\r', "").as_str()), (Some(3), "a 'b' ñ\nC:\\\n"));
        let (_, out) = exec(ShellType::PowerShell, None, "Get-Item C:\\Windows | Select-Object Name, Mode # a table", None).await;
        assert!(out.contains("Windows"), "{out:?}");
        let (s, _) = exec(ShellType::PowerShell, None, "Get-Item C:\\nope-nope", None).await;
        assert_eq!(s.exit_code, Some(1));
    }

    #[tokio::test]
    async fn cmd_takes_quotes_and_input() {
        let (s, out) = exec(ShellType::Cmd, None, "echo \"a b\" & sort", Some("z\r\ny\r\n")).await;
        assert_eq!((s.exit_code, out.replace(['\r', ' '], "").as_str()), (Some(0), "\"ab\"\ny\nz\n"));
    }

    #[tokio::test]
    async fn stopping_ends_the_programs_the_shell_started() {
        let req = ExecRequest { command: "ping -n 60 127.0.0.1".into(), ..Default::default() };
        let job = JobList::default().start("s", JobKind::Command, "t".into(), None, |job| async move { run(&ShellType::Cmd, None, req, &job).await }, || {}).unwrap();
        job.wait(0, true, Duration::from_secs(20)).await;
        let t = Instant::now();
        job.request_stop();
        job.wait(0, false, Duration::from_secs(20)).await;
        assert_eq!(job.summary().status, JobStatus::Stopped);
        assert!(t.elapsed() < Duration::from_secs(10));
    }
}
