//! Work agents run outside the terminals: commands in their own channel, log follows and
//! folder syncs. Each keeps its output in a bounded ring, so it can be read in pieces while
//! it runs and after it ends.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::watch;
use uuid::Uuid;

use crate::output_ring::{OutputRing, OutputSlice};
use crate::terminal::TerminalState;

/// Output kept per job; older bytes are dropped.
const JOB_RING_BYTES: usize = 1024 * 1024;
/// Finished jobs whose output can still be read.
const KEEP_FINISHED: usize = 20;
/// Jobs running at the same time, over all sessions.
const MAX_RUNNING: usize = 32;
/// A log nobody reads stops being followed after this long.
const FOLLOW_IDLE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Lines of a command's input shown in its terminal.
const SHOWN_INPUT_LINES: usize = 40;

/// The terminal where the user watches what agents run apart from the interactive shell.
/// Parallel jobs share it: each says its name when it writes after another.
pub struct AgentView {
    /// The session the commands run on.
    pub of: String,
    terminal: Arc<TerminalState>,
    /// Who wrote last, and whether it ended its line.
    last: Mutex<(String, bool)>,
    /// The user took control: a shell writes here now, and the jobs no longer do.
    released: AtomicBool,
}

impl AgentView {
    pub fn new(of: String, terminal: Arc<TerminalState>) -> Self {
        Self { of, terminal, last: Mutex::new((String::new(), true)), released: AtomicBool::new(false) }
    }

    pub(crate) fn set_released(&self, released: bool) {
        // Under the lock, so nothing is half written when the shell starts.
        let _last = self.last.lock();
        self.released.store(released, Ordering::Release);
    }

    pub(crate) fn is_released(&self) -> bool {
        self.released.load(Ordering::Acquire)
    }

    fn begin(last: &mut (String, bool), out: &mut Vec<u8>, writer: &str) {
        if !last.1 {
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\x1b[0m");
        *last = (writer.to_string(), true);
    }

    /// Text without a terminal behind it: a new line has to go back to the first column too.
    fn add_text(out: &mut Vec<u8>, text: &[u8]) {
        for &b in text {
            if b == b'\n' && out.last() != Some(&b'\r') {
                out.push(b'\r');
            }
            out.push(b);
        }
    }

    fn command(&self, writer: &str, line: &str, input: Option<&[u8]>) {
        let mut last = self.last.lock();
        if self.is_released() {
            return;
        }
        let mut out = Vec::new();
        Self::begin(&mut last, &mut out, writer);
        let time = chrono::Local::now().format("%H:%M:%S");
        out.extend_from_slice(format!("\x1b[2m{time}\x1b[0m \x1b[1;36m\u{276f}\x1b[0m \x1b[1m").as_bytes());
        Self::add_text(&mut out, line.trim_end().as_bytes());
        out.extend_from_slice(b"\x1b[0m\r\n");
        if let Some(input) = input {
            let text = String::from_utf8_lossy(input);
            let count = text.lines().count();
            for l in text.lines().take(SHOWN_INPUT_LINES) {
                out.extend_from_slice(format!("\x1b[2m  \u{2502} {l}\x1b[0m\r\n").as_bytes());
            }
            if count > SHOWN_INPUT_LINES {
                out.extend_from_slice(format!("\x1b[2m  \u{2502} \u{2026} {} more lines\x1b[0m\r\n", count - SHOWN_INPUT_LINES).as_bytes());
            }
        }
        self.terminal.feed_bytes(&out);
    }

    fn output(&self, writer: &str, title: &str, bytes: &[u8]) {
        let mut last = self.last.lock();
        if self.is_released() {
            return;
        }
        let mut out = Vec::with_capacity(bytes.len() + 64);
        if last.0 != writer {
            Self::begin(&mut last, &mut out, writer);
            out.extend_from_slice(format!("\x1b[2m\u{2500}\u{2500} {title}\x1b[0m\r\n").as_bytes());
        }
        Self::add_text(&mut out, bytes);
        last.1 = bytes.last() == Some(&b'\n');
        self.terminal.feed_bytes(&out);
    }

    fn end(&self, writer: &str, title: &str, color: u8, text: &str) {
        let mut last = self.last.lock();
        if self.is_released() {
            return;
        }
        let mut out = Vec::new();
        let other = last.0 != writer;
        Self::begin(&mut last, &mut out, writer);
        let of = if other { format!(" \u{b7} {title}") } else { String::new() };
        out.extend_from_slice(format!("\x1b[{color}m\u{2514} {text}{of}\x1b[0m\r\n").as_bytes());
        self.terminal.feed_bytes(&out);
    }

    /// An action that isn't a command, such as an uploaded file.
    pub fn note(&self, text: &str) {
        self.command("", &format!("\x1b[0m\x1b[36m{text}"), None);
    }
}

/// A command for `SessionTransport::run_exec`.
#[derive(Debug, Clone, Default)]
pub struct ExecRequest {
    pub command: String,
    pub cwd: Option<String>,
    pub stdin: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Command,
    FollowLog,
    Sync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Running,
    /// Ended by itself; a command's result is in its exit code.
    Finished,
    /// Could not run, or lost its connection.
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobSummary {
    pub job_id: String,
    pub session_id: String,
    pub kind: JobKind,
    pub title: String,
    pub status: JobStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub elapsed_ms: u64,
    pub output_seq: u64,
}

struct JobState {
    status: JobStatus,
    exit_code: Option<i32>,
    error: Option<String>,
    elapsed: Option<Duration>,
}

pub struct Job {
    pub id: String,
    pub session_id: String,
    pub kind: JobKind,
    pub title: String,
    started: Instant,
    state: Mutex<JobState>,
    output: Mutex<OutputRing>,
    changed: watch::Sender<u64>,
    stop: watch::Sender<bool>,
    last_read: Mutex<Instant>,
    view: Option<Arc<AgentView>>,
}

impl Job {
    fn new(session_id: &str, kind: JobKind, title: String, view: Option<Arc<AgentView>>) -> Arc<Self> {
        Arc::new(Self {
            id: format!("job-{}", &Uuid::new_v4().simple().to_string()[..8]),
            session_id: session_id.to_string(),
            kind,
            title,
            started: Instant::now(),
            state: Mutex::new(JobState { status: JobStatus::Running, exit_code: None, error: None, elapsed: None }),
            output: Mutex::new(OutputRing::new(JOB_RING_BYTES)),
            changed: watch::Sender::new(0),
            stop: watch::Sender::new(false),
            last_read: Mutex::new(Instant::now()),
            view,
        })
    }

    pub fn push(&self, bytes: &[u8]) {
        if let Some(view) = &self.view {
            view.output(&self.id, &self.title, bytes);
        }
        self.output.lock().push(bytes);
        self.changed.send_modify(|v| *v += 1);
    }

    pub fn push_line(&self, line: &str) {
        self.push(format!("{line}\n").as_bytes());
    }

    pub fn is_running(&self) -> bool {
        self.state.lock().status == JobStatus::Running
    }

    /// Asks the job to end. What runs it finishes with `Stopped`.
    pub fn request_stop(&self) {
        self.stop.send_replace(true);
    }

    pub fn stop_requested(&self) -> bool {
        *self.stop.borrow()
    }

    /// Resolves once the job must end: somebody stopped it, or it follows a log nobody reads.
    pub async fn stopped(&self) {
        let mut stop = self.stop.subscribe();
        if self.kind != JobKind::FollowLog {
            let _ = stop.wait_for(|s| *s).await;
            return;
        }
        loop {
            let idle = self.last_read.lock().elapsed();
            let Some(left) = FOLLOW_IDLE_LIMIT.checked_sub(idle).filter(|d| !d.is_zero()) else {
                self.push_line("[ams-term] Stopped following: nobody read this log for 10 minutes");
                self.request_stop();
                return;
            };
            if tokio::time::timeout(left, stop.wait_for(|s| *s)).await.is_ok() {
                return;
            }
        }
    }

    /// Shows the command in the agents' terminal, before its output.
    pub fn announce(&self, line: &str, input: Option<&[u8]>) {
        if let Some(view) = &self.view {
            view.command(&self.id, line, input);
        }
    }

    fn finish(&self, result: anyhow::Result<Option<i32>>) {
        {
            let mut st = self.state.lock();
            if st.status != JobStatus::Running {
                return;
            }
            st.elapsed = Some(self.started.elapsed());
            match result {
                _ if self.stop_requested() => st.status = JobStatus::Stopped,
                Ok(code) => {
                    st.status = JobStatus::Finished;
                    st.exit_code = code;
                }
                Err(err) => {
                    st.status = JobStatus::Failed;
                    st.error = Some(err.to_string());
                }
            }
        }
        if let Some(view) = &self.view {
            let s = self.summary();
            let (color, what) = match (s.status, s.exit_code) {
                (JobStatus::Stopped, _) => (33, "stopped".to_string()),
                (JobStatus::Failed, _) => (31, s.error.unwrap_or_else(|| "failed".to_string())),
                (_, Some(code)) if code != 0 => (31, format!("exit {code}")),
                _ => (32, "done".to_string()),
            };
            view.end(&self.id, &self.title, color, &format!("{what} \u{b7} {:.1} s", s.elapsed_ms as f64 / 1000.0));
        }
        self.changed.send_modify(|v| *v += 1);
    }

    /// Waits up to `wait` until the job ends or, with `any_output`, has output after `since`.
    pub async fn wait(&self, since: u64, any_output: bool, wait: Duration) {
        let mut changed = self.changed.subscribe();
        let ready = async {
            while self.is_running() && !(any_output && self.output.lock().current_seq() > since) {
                if changed.changed().await.is_err() {
                    return;
                }
            }
            if self.is_running() {
                // Lines come in bursts: give the rest of this one a moment.
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let _ = tokio::time::timeout(wait, ready).await;
        *self.last_read.lock() = Instant::now();
    }

    pub fn read(&self, since: u64, max_bytes: usize) -> OutputSlice {
        *self.last_read.lock() = Instant::now();
        self.output.lock().read_since(since, max_bytes, true)
    }

    /// The end of the output, for the UI: it doesn't count as somebody reading the log.
    pub fn tail(&self, max_bytes: usize) -> String {
        let out = self.output.lock();
        let from = out.current_seq().saturating_sub(max_bytes as u64);
        out.read_since(from, max_bytes, true).text
    }

    pub fn summary(&self) -> JobSummary {
        let st = self.state.lock();
        JobSummary {
            job_id: self.id.clone(),
            session_id: self.session_id.clone(),
            kind: self.kind,
            title: self.title.clone(),
            status: st.status,
            exit_code: st.exit_code,
            error: st.error.clone(),
            elapsed_ms: st.elapsed.unwrap_or_else(|| self.started.elapsed()).as_millis() as u64,
            output_seq: self.output.lock().current_seq(),
        }
    }
}

#[derive(Default)]
pub struct JobList(Mutex<Vec<Arc<Job>>>);

impl JobList {
    /// Starts `work` as a job; `done` runs when it ends. Must be called inside the runtime.
    pub fn start<F>(&self, session_id: &str, kind: JobKind, title: String, view: Option<Arc<AgentView>>, work: impl FnOnce(Arc<Job>) -> F, done: impl FnOnce() + Send + 'static) -> anyhow::Result<Arc<Job>>
    where
        F: Future<Output = anyhow::Result<Option<i32>>> + Send + 'static,
    {
        let job = Job::new(session_id, kind, title, view);
        {
            let mut jobs = self.0.lock();
            if jobs.iter().filter(|j| j.is_running()).count() >= MAX_RUNNING {
                anyhow::bail!("{MAX_RUNNING} jobs are already running; stop one with stop_job first");
            }
            let mut extra = jobs.iter().filter(|j| !j.is_running()).count().saturating_sub(KEEP_FINISHED - 1);
            jobs.retain(|j| {
                let drop = extra > 0 && !j.is_running();
                extra -= usize::from(drop);
                !drop
            });
            jobs.push(job.clone());
        }
        let (work, job2) = (work(job.clone()), job.clone());
        tokio::spawn(async move {
            // In its own task so that a panic ends the job instead of leaving it running forever.
            let result = tokio::spawn(work).await.unwrap_or_else(|err| Err(anyhow::anyhow!("The job crashed: {err}")));
            job2.finish(result);
            done();
        });
        Ok(job)
    }

    pub fn all(&self) -> Vec<Arc<Job>> {
        self.0.lock().clone()
    }

    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        self.0.lock().iter().find(|j| j.id == id).cloned()
    }

    pub fn forget(&self, id: &str) {
        self.0.lock().retain(|j| j.id != id);
    }

    /// Stops the jobs of a session, or all of them.
    pub fn stop_all(&self, session_id: Option<&str>) {
        for j in self.0.lock().iter().filter(|j| session_id.is_none_or(|s| j.session_id == s)) {
            j.request_stop();
        }
    }
}

/// `text` as one POSIX shell word.
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// A path as one POSIX shell word, with a leading `~` still meaning the home folder.
pub fn sh_quote_path(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("\"$HOME\"/{}", sh_quote(rest)),
        None if path == "~" => "\"$HOME\"".to_string(),
        None => sh_quote(path),
    }
}

/// `command` run in `cwd` by a POSIX shell.
pub fn posix_command(command: &str, cwd: Option<&str>) -> String {
    match cwd {
        Some(dir) => format!("cd -- {} || exit 1\n{command}", sh_quote_path(dir)),
        None => command.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn output_is_read_in_pieces_and_a_stop_ends_the_job() {
        let list = JobList::default();
        let job = list
            .start("s1", JobKind::Command, "loop".into(), None, |job| async move {
                job.push_line("one");
                job.stopped().await;
                Ok(None)
            }, || {})
            .unwrap();
        job.wait(0, true, Duration::from_secs(5)).await;
        let first = job.read(0, 1000);
        assert_eq!(first.text, "one\n");
        assert!(job.is_running());
        job.request_stop();
        job.wait(first.next_seq, false, Duration::from_secs(5)).await;
        assert_eq!(job.summary().status, JobStatus::Stopped);
        assert_eq!(job.read(first.next_seq, 1000).text, "");
    }

    #[tokio::test]
    async fn a_crash_ends_the_job_and_old_finished_jobs_are_forgotten() {
        let list = JobList::default();
        let job = list.start("s1", JobKind::Command, "boom".into(), None, |_| async { panic!("boom") }, || {}).unwrap();
        job.wait(0, false, Duration::from_secs(5)).await;
        assert_eq!(job.summary().status, JobStatus::Failed);
        for _ in 0..KEEP_FINISHED + 5 {
            let j = list.start("s1", JobKind::Command, "ok".into(), None, |_| async { Ok(Some(0)) }, || {}).unwrap();
            j.wait(0, false, Duration::from_secs(5)).await;
        }
        assert_eq!(list.all().len(), KEEP_FINISHED);
        assert!(list.get(&job.id).is_none());
    }

    #[test]
    fn the_agents_terminal_tells_parallel_jobs_apart() {
        let view = Arc::new(AgentView::new("s1".into(), Arc::new(TerminalState::new(60, 20, 100))));
        let job = |t: &str| Job::new("s1", JobKind::Command, t.into(), Some(view.clone()));
        let (a, b) = (job("make"), job("df"));
        a.announce("make", None);
        a.push(b"one\ntwo");
        b.announce("df -h", Some(b"input"));
        b.push(b"disk\n");
        a.push(b"three\n");
        b.finish(Ok(Some(0)));
        a.finish(Ok(Some(2)));
        let screen = view.terminal.snapshot_text(0).lines.join("\n");
        let lines: Vec<&str> = screen.trim_end().lines().map(|l| l.trim_end()).collect();
        assert!(lines[0].ends_with("\u{276f} make") && lines[3].ends_with("\u{276f} df -h"), "{screen}");
        assert_eq!((lines[1], lines[2], lines[4], lines[5]), ("one", "two", "  \u{2502} input", "disk"), "{screen}");
        assert_eq!((lines[6], lines[7]), ("\u{2500}\u{2500} make", "three"), "{screen}");
        assert!(lines[8].starts_with("\u{2514} done") && lines[8].ends_with("df") && lines[9].starts_with("\u{2514} exit 2"), "{screen}");
    }

    #[test]
    fn shell_words_keep_their_text() {
        assert_eq!(sh_quote("it's $HOME"), r"'it'\''s $HOME'");
        assert_eq!(sh_quote_path("~/a b"), "\"$HOME\"/'a b'");
        assert_eq!(posix_command("ls", Some("/srv")), "cd -- '/srv' || exit 1\nls");
    }
}
