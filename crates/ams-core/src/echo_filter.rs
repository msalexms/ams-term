//! Keeps `run_command`'s sentinel wrapper out of the visible terminal.
//!
//! An agent's command is sent to the shell wrapped in begin/end marker `printf`s, so its output
//! and exit code can be cut out of the raw stream exactly. The raw stream (the output ring the
//! agent reads) keeps everything; this filter only changes what is painted. It hides the echoed
//! wrapper line and the two marker lines and shows the plain command instead, so the user sees
//! `user@host:~$ ls -la`, the output and the next prompt, as if it had been typed.
//!
//! Only used for streams that arrive in order (SSH). A ConPTY repaints its own screen with cursor
//! moves, and dropping bytes there would leave the painted screen out of step with it.

use std::time::{Duration, Instant};

/// Past this the wrapper echo is assumed lost (e.g. typed into a full-screen program) and the
/// held bytes are shown as they came.
const HIDE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_HELD: usize = 256 * 1024;

#[derive(Debug)]
enum Phase {
    /// Dropping the echoed wrapper until the begin marker's own line has gone by.
    Echo { held: Vec<u8>, since: Instant },
    /// Showing the command's output; watching for the end marker.
    Output { tail: Vec<u8> },
}

#[derive(Debug)]
pub struct EchoFilter {
    command: String,
    start: Vec<u8>,
    end: Vec<u8>,
    phase: Phase,
}

impl EchoFilter {
    pub fn new(command: &str, token: &str) -> Self {
        Self {
            command: command.trim_end_matches(['\r', '\n']).to_string(),
            start: format!("__AMS_S_{token}__").into_bytes(),
            end: format!("__AMS_E_{token}__:").into_bytes(),
            phase: Phase::Echo { held: Vec::new(), since: Instant::now() },
        }
    }

    /// Feeds raw bytes; returns what should be painted and whether the filter is done.
    pub fn feed(&mut self, bytes: &[u8]) -> (Vec<u8>, bool) {
        let mut out = Vec::new();
        let mut input = bytes.to_vec();
        loop {
            match &mut self.phase {
                Phase::Echo { held, since } => {
                    held.extend_from_slice(&input);
                    input.clear();
                    let Some(at) = find(held, &self.start) else {
                        if since.elapsed() > HIDE_TIMEOUT || held.len() > MAX_HELD {
                            out.append(held);
                            return (out, true);
                        }
                        return (out, false);
                    };
                    let after = at + self.start.len();
                    let Some(nl) = held[after..].iter().position(|&b| b == b'\n') else {
                        return (out, false);
                    };
                    let rest = held.split_off(after + nl + 1);
                    // Stand-in for the echo we dropped: the command as it would look typed.
                    out.extend_from_slice(self.command.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes());
                    out.extend_from_slice(b"\r\n");
                    self.phase = Phase::Output { tail: Vec::new() };
                    input = rest;
                }
                Phase::Output { tail } => {
                    tail.extend_from_slice(&input);
                    if let Some(at) = find(tail, &self.end) {
                        // The end printf starts with a newline of its own: drop it too.
                        let cut = strip_newline_before(tail, at);
                        out.extend_from_slice(&tail[..cut]);
                        let after = at + self.end.len();
                        return match tail[after..].iter().position(|&b| b == b'\n') {
                            Some(nl) => {
                                out.extend_from_slice(&tail[after + nl + 1..]);
                                (out, true)
                            }
                            None => {
                                // Rest of the marker line (the exit code) is still on its way.
                                let rest = tail.split_off(at);
                                *tail = rest;
                                (out, false)
                            }
                        };
                    }
                    // Hold back only what could be the start of the end marker.
                    let keep = held_suffix(tail, &self.end);
                    let flush = tail.len() - keep;
                    out.extend(tail.drain(..flush));
                    return (out, false);
                }
            }
        }
    }

    /// Bytes still held back, for when the command is given up on.
    pub fn finish(self) -> Vec<u8> {
        match self.phase {
            Phase::Echo { held, .. } => held,
            Phase::Output { tail } => tail,
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Start of a `\n`, `\r\n` or `\r` right before `at` (or `at` itself).
fn strip_newline_before(buf: &[u8], at: usize) -> usize {
    let mut cut = at;
    if cut > 0 && buf[cut - 1] == b'\n' {
        cut -= 1;
    }
    if cut > 0 && buf[cut - 1] == b'\r' {
        cut -= 1;
    }
    cut
}

/// How many trailing bytes of `buf` might begin the end marker (plus the newline before it).
fn held_suffix(buf: &[u8], needle: &[u8]) -> usize {
    let max = needle.len().min(buf.len());
    let mut k = 0;
    for n in (1..=max).rev() {
        if buf[buf.len() - n..] == needle[..n] {
            k = n;
            break;
        }
    }
    let before = buf.len() - k;
    k + (before - strip_newline_before(buf, before))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> (String, bool) {
        let mut f = EchoFilter::new("ls -la", "abc123");
        let mut shown = Vec::new();
        let mut done = false;
        for c in chunks {
            let (o, d) = f.feed(c);
            shown.extend(o);
            done = d;
            if done {
                break;
            }
        }
        (String::from_utf8(shown).unwrap(), done)
    }

    const STREAM: &[u8] = b" printf '\\n__AMS_S_%s__\\n' 'abc123'; ls -la; printf '\\n__AMS_E_%s__:%d\\n' 'abc123' $?\r\n\
\r\n__AMS_S_abc123__\r\nfile-a\r\nfile-b\r\n\r\n__AMS_E_abc123__:0\r\nuser@host:~$ ";

    #[test]
    fn hides_wrapper_and_markers() {
        let (shown, done) = run(&[STREAM]);
        assert!(done);
        assert_eq!(shown, "ls -la\r\nfile-a\r\nfile-b\r\nuser@host:~$ ");
    }

    #[test]
    fn same_result_byte_by_byte() {
        let chunks: Vec<&[u8]> = STREAM.chunks(1).collect();
        let (shown, done) = run(&chunks);
        assert!(done);
        assert_eq!(shown, "ls -la\r\nfile-a\r\nfile-b\r\n");
    }

    #[test]
    fn output_without_trailing_newline() {
        let s: &[u8] = b"echo\r\n\r\n__AMS_S_abc123__\r\nno-newline\r\n__AMS_E_abc123__:1\r\n$ ";
        let (shown, _) = run(&[s]);
        assert_eq!(shown, "ls -la\r\nno-newline$ ");
    }

    #[test]
    fn streams_output_while_running() {
        let mut f = EchoFilter::new("tail -f x", "abc123");
        let (o, _) = f.feed(b"wrapper\r\n\r\n__AMS_S_abc123__\r\nline one\r\nline t");
        assert_eq!(String::from_utf8(o).unwrap(), "tail -f x\r\nline one\r\nline t");
        let (o, _) = f.feed(b"wo\r\n");
        // The trailing newline might precede the end marker, so it waits for the next byte.
        assert_eq!(String::from_utf8(o).unwrap(), "wo");
        let (o, _) = f.feed(b"more");
        assert_eq!(String::from_utf8(o).unwrap(), "\r\nmore");
    }

    #[test]
    fn gives_up_when_no_marker() {
        let mut f = EchoFilter::new("x", "abc123");
        let (o, done) = f.feed(b"typed into vim");
        assert!(o.is_empty() && !done);
        assert_eq!(f.finish(), b"typed into vim");
    }
}
