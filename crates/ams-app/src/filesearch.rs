//! Searching a file that is too big to load: it is read in chunks and scanned for the query,
//! wrapping around at the end like the in-window Find does.

pub const CHUNK: u64 = 4 * 1024 * 1024;

/// Byte ranges to read, in scan order, so that a match of `n` bytes is never split across ranges.
/// Starts at `from` and wraps; `forward=false` walks towards the start of the file.
pub fn plan(total: u64, from: u64, n: u64, forward: bool, chunk: u64) -> Vec<(u64, u64)> {
    let from = from.min(total);
    let mut out = Vec::new();
    let push_forward = |a: u64, b: u64, out: &mut Vec<(u64, u64)>| {
        let mut pos = a;
        while pos < b {
            out.push((pos, (pos + chunk + n.saturating_sub(1)).min(total)));
            pos += chunk;
        }
    };
    let push_backward = |a: u64, b: u64, out: &mut Vec<(u64, u64)>| {
        let mut e = b;
        while e > a {
            let s = e.saturating_sub(chunk).max(a);
            out.push((s, (e + n.saturating_sub(1)).min(total)));
            e = s;
        }
    };
    if forward {
        push_forward(from, total, &mut out);
        push_forward(0, from, &mut out);
    } else {
        push_backward(0, from, &mut out);
        push_backward(from, total, &mut out);
    }
    out
}

/// Position of the first (or last) occurrence of `needle` in `hay`. With `ascii_ci`, `needle`
/// must already be ASCII-lowercased.
pub fn find_bytes(hay: &[u8], needle: &[u8], ascii_ci: bool, forward: bool) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let lowered;
    let hay = if ascii_ci {
        lowered = hay.to_ascii_lowercase();
        &lowered[..]
    } else {
        hay
    };
    if forward {
        memchr::memmem::find(hay, needle)
    } else {
        memchr::memmem::rfind(hay, needle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the plan over an in-memory "file", exactly like the async reader does.
    fn search(file: &[u8], q: &str, from: u64, forward: bool, chunk: u64) -> Option<u64> {
        let needle = q.to_ascii_lowercase().into_bytes();
        for (a, b) in plan(file.len() as u64, from, needle.len() as u64, forward, chunk) {
            if let Some(p) = find_bytes(&file[a as usize..b as usize], &needle, true, forward) {
                return Some(a + p as u64);
            }
        }
        None
    }

    #[test]
    fn finds_matches_across_chunk_edges_and_wraps() {
        let mut file = vec![b'x'; 10_000];
        file[4_998..5_005].copy_from_slice(b"NeEdLe!"); // straddles a 5000-byte boundary
        assert_eq!(search(&file, "needle", 0, true, 5_000), Some(4_998));
        assert_eq!(search(&file, "needle", 9_000, true, 5_000), Some(4_998), "wraps past the end");
        assert_eq!(search(&file, "needle", 9_999, false, 5_000), Some(4_998));
        assert_eq!(search(&file, "needle", 100, false, 5_000), Some(4_998), "wraps past the start");
        assert_eq!(search(&file, "absent", 0, true, 5_000), None);
    }

    #[test]
    fn plan_covers_every_byte_once_per_pass() {
        let p = plan(1_000, 400, 5, true, 300);
        assert_eq!(p[0].0, 400);
        assert!(p.iter().all(|(a, b)| a < b && *b <= 1_000));
        let b = plan(1_000, 400, 5, false, 300);
        assert_eq!(b[0].0, 100, "backward starts just before `from`");
    }
}

/// Collects the lines of a file that contain a text, reading it chunk by chunk (a line may be
/// split across two chunks). Line numbers start at 1.
pub struct LineFilter {
    /// Alternatives: a line matches if it contains any of them (`ERROR | WARN`).
    needles: Vec<Vec<u8>>,
    ci: bool,
    carry: Vec<u8>,
    line_no: u64,
    cap: usize,
    pub hits: Vec<(u64, Vec<u8>)>,
    pub capped: bool,
}

impl LineFilter {
    /// With `ci`, `needle` is matched ASCII-case-insensitively. ` | ` separates
    /// alternatives (`ERROR | WARN` keeps lines with either).
    pub fn new(needle: &str, ci: bool, cap: usize) -> Self {
        let needles = needle
            .split(" | ")
            .filter(|p| !p.is_empty())
            .map(|p| if ci { p.to_ascii_lowercase() } else { p.to_string() }.into_bytes())
            .collect();
        LineFilter { needles, ci, carry: Vec::new(), line_no: 0, cap, hits: Vec::new(), capped: false }
    }

    fn check(&mut self, line: &[u8]) {
        self.line_no += 1;
        if self.capped || !self.needles.iter().any(|n| find_bytes(line, n, self.ci, true).is_some()) {
            return;
        }
        if self.hits.len() >= self.cap {
            self.capped = true;
        } else {
            self.hits.push((self.line_no, line.to_vec()));
        }
    }

    pub fn push(&mut self, chunk: &[u8]) {
        let mut data = std::mem::take(&mut self.carry);
        data.extend_from_slice(chunk);
        let mut start = 0;
        while let Some(p) = memchr::memchr(b'\n', &data[start..]) {
            let mut line = &data[start..start + p];
            if line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            let line = line.to_vec();
            self.check(&line);
            start += p + 1;
        }
        self.carry = data[start..].to_vec();
    }

    /// Flushes the last line (a file that doesn't end with a newline).
    pub fn finish(&mut self) {
        if !self.carry.is_empty() {
            let line = std::mem::take(&mut self.carry);
            self.check(&line);
        }
    }

    /// The matches as text: `  line  content`.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for (n, l) in &self.hits {
            out.push_str(&format!("{n:>9}  {}\n", String::from_utf8_lossy(l)));
        }
        out
    }
}

#[cfg(test)]
mod line_filter_tests {
    use super::LineFilter;

    #[test]
    fn collects_matching_lines_across_chunk_edges() {
        let text = b"one\nERROR two\nthree\r\nwarn ERROR four\nfive ERR";
        for cut in 1..text.len() {
            let mut f = LineFilter::new("error", true, 100);
            f.push(&text[..cut]);
            f.push(&text[cut..]);
            f.finish();
            let got: Vec<(u64, String)> = f.hits.iter().map(|(n, l)| (*n, String::from_utf8_lossy(l).into_owned())).collect();
            assert_eq!(got, vec![(2, "ERROR two".to_string()), (4, "warn ERROR four".to_string())], "cut at {cut}");
        }
        let mut f = LineFilter::new("ERROR", false, 100);
        f.push(b"error\nERROR\n");
        f.finish();
        assert_eq!(f.hits.len(), 1);
        assert!(f.render().contains("        2  ERROR"));
    }

    #[test]
    fn alternatives_keep_lines_with_any_level() {
        let mut f = LineFilter::new("ERROR | WARN", false, 100);
        f.push(b"[INFO ] a\n[WARN ] b\n[DEBUG] c\n[ERROR] d\n");
        f.finish();
        let lines: Vec<u64> = f.hits.iter().map(|(n, _)| *n).collect();
        assert_eq!(lines, vec![2, 4]);
    }

    #[test]
    fn stops_collecting_at_the_cap() {
        let mut f = LineFilter::new("x", true, 3);
        f.push(&b"x\n".repeat(10));
        f.finish();
        assert_eq!(f.hits.len(), 3);
        assert!(f.capped);
    }
}
