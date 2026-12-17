//! Finding a moment in a huge log without loading it: timestamps are read from the start of
//! lines and a binary search over the file offsets lands on the first line at or after a time.

use std::future::Future;

use chrono::{NaiveDate, NaiveDateTime};

fn num(b: &[u8]) -> Option<u32> {
    if b.is_empty() || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(b).ok()?.parse().ok()
}

/// A timestamp near the start of `line`: `dd/mm/yyyy hh:mm:ss`, `yyyy-mm-dd hh:mm:ss`,
/// `yyyy/mm/dd hh:mm:ss`, with ` ` or `T` between date and time, optionally inside `[...]`.
pub fn parse_log_time(line: &[u8]) -> Option<NaiveDateTime> {
    let head = &line[..line.len().min(48)];
    for start in 0..head.len().saturating_sub(18) {
        let s = &head[start..];
        if !s[0].is_ascii_digit() {
            continue;
        }
        let (d, m, y, rest) = if s.len() >= 19 && s[4] == b'-' || s.len() >= 19 && s[4] == b'/' {
            // yyyy-mm-dd
            (num(&s[8..10])?, num(&s[5..7])?, num(&s[0..4])?, &s[10..])
        } else if s.len() >= 19 && (s[2] == b'/' || s[2] == b'-') && s[5] == s[2] {
            // dd/mm/yyyy
            (num(&s[0..2])?, num(&s[3..5])?, num(&s[6..10])?, &s[10..])
        } else {
            continue;
        };
        if rest.len() < 9 || !(rest[0] == b' ' || rest[0] == b'T') || rest[3] != b':' || rest[6] != b':' {
            continue;
        }
        let (h, mi, se) = (num(&rest[1..3])?, num(&rest[4..6])?, num(&rest[7..9])?);
        let date = NaiveDate::from_ymd_opt(y as i32, m, d)?;
        return date.and_hms_opt(h, mi, se);
    }
    None
}

/// What the user typed in "go to": a full date and time, or just a time of day (`ref_date` is the
/// day the log is on). Seconds are optional.
pub fn parse_target(input: &str, ref_date: Option<NaiveDate>) -> Option<NaiveDateTime> {
    let t = input.trim();
    let (date_part, time_part) = match t.rsplit_once(|c: char| c == ' ' || c == 'T') {
        Some((d, tm)) if !d.trim().is_empty() => (Some(d.trim()), tm),
        _ => (None, t),
    };
    let mut it = time_part.split(':');
    let h: u32 = it.next()?.parse().ok()?;
    let mi: u32 = it.next()?.parse().ok()?;
    let se: u32 = it.next().map(|s| s.parse().ok()).unwrap_or(Some(0))?;
    if it.next().is_some() {
        return None;
    }
    let date = match date_part {
        Some(d) => {
            let p: Vec<&str> = d.split(['/', '-']).collect();
            if p.len() != 3 {
                return None;
            }
            let n: Vec<u32> = p.iter().map(|x| x.parse().ok()).collect::<Option<_>>()?;
            if p[0].len() == 4 {
                NaiveDate::from_ymd_opt(n[0] as i32, n[1], n[2])?
            } else {
                NaiveDate::from_ymd_opt(n[2] as i32, n[1], n[0])?
            }
        }
        None => ref_date?,
    };
    date.and_hms_opt(h, mi, se)
}

/// First timestamp found in a block of text (used to learn which day a log is on).
pub fn first_time(text: &[u8]) -> Option<NaiveDateTime> {
    text.split(|b| *b == b'\n').take(2000).find_map(parse_log_time)
}

/// Offset of the first line whose timestamp is `>= target`, searching a file of `total` bytes
/// whose lines are in time order. `read(offset, len)` returns up to `len` bytes at `offset`.
/// Lines without a timestamp (stack traces) are skipped over.
pub async fn seek_time<F, Fut>(total: u64, target: NaiveDateTime, mut read: F) -> Option<u64>
where
    F: FnMut(u64, usize) -> Fut,
    Fut: Future<Output = Vec<u8>>,
{
    const PROBE: usize = 16 * 1024;
    // Time of the first timestamped line starting at or after `at`, with that line's offset.
    async fn line_at<F, Fut>(read: &mut F, at: u64, total: u64) -> Option<(u64, NaiveDateTime)>
    where
        F: FnMut(u64, usize) -> Fut,
        Fut: Future<Output = Vec<u8>>,
    {
        let buf = read(at, PROBE).await;
        let mut pos = 0usize;
        if at > 0 {
            // Skip the (probably partial) line we landed in.
            pos = buf.iter().position(|b| *b == b'\n')? + 1;
        }
        while pos < buf.len() {
            let end = buf[pos..].iter().position(|b| *b == b'\n').map_or(buf.len(), |e| pos + e);
            if let Some(t) = parse_log_time(&buf[pos..end]) {
                let off = at + pos as u64;
                return (off < total).then_some((off, t));
            }
            pos = end + 1;
        }
        None
    }

    let (mut lo, mut hi) = (0u64, total);
    // Invariant: everything before `lo` is earlier than the target; the answer is at or before `hi`.
    while hi - lo > PROBE as u64 * 2 {
        let mid = lo + (hi - lo) / 2;
        match line_at(&mut read, mid, total).await {
            Some((_, t)) if t < target => lo = mid,
            // A line at or after the target, or no timestamp at all: look earlier.
            _ => hi = mid,
        }
    }
    // Finish with a linear look at the small remaining stretch.
    let span = (hi - lo) as usize + PROBE * 2;
    let buf = read(lo, span).await;
    let mut pos = 0usize;
    if lo > 0 {
        pos = buf.iter().position(|b| *b == b'\n').map_or(0, |p| p + 1);
    }
    while pos < buf.len() {
        let end = buf[pos..].iter().position(|b| *b == b'\n').map_or(buf.len(), |e| pos + e);
        if let Some(t) = parse_log_time(&buf[pos..end])
            && t >= target
        {
            return Some(lo + pos as u64);
        }
        pos = end + 1;
    }
    // Every line is earlier: the end of the file is the nearest place.
    Some(total.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn reads_common_timestamps() {
        assert_eq!(parse_log_time(b"[17/12/2026 00:47:39][DEBUG] x"), Some(dt("2026-12-17 00:47:39")));
        assert_eq!(parse_log_time(b"2026-12-17 06:55:37,123 INFO x"), Some(dt("2026-12-17 06:55:37")));
        assert_eq!(parse_log_time(b"2026-12-17T06:55:37Z x"), Some(dt("2026-12-17 06:55:37")));
        assert_eq!(parse_log_time(b"2026/12/17 06:55:37 x"), Some(dt("2026-12-17 06:55:37")));
        assert_eq!(parse_log_time(b"    at org.snmp4j.Thread.run(Thread.java:1583)"), None);
        assert_eq!(parse_log_time(b""), None);
        assert_eq!(parse_log_time(b"[31/02/2026 00:00:00] bad date"), None);
    }

    #[test]
    fn reads_what_the_user_types() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 17);
        assert_eq!(parse_target("17/12/2026 06:55", None), Some(dt("2026-12-17 06:55:00")));
        assert_eq!(parse_target("2026-12-17 06:55:37", None), Some(dt("2026-12-17 06:55:37")));
        assert_eq!(parse_target("06:55", day), Some(dt("2026-12-17 06:55:00")));
        assert_eq!(parse_target("06:55", None), None);
        assert_eq!(parse_target("hello", day), None);
        assert_eq!(parse_target("25:00", day), None);
        assert_eq!(first_time(b"junk\n[17/12/2026 00:47:39] x\n").map(|t| t.date()), day);
    }

    fn make_log(lines: usize) -> (Vec<u8>, Vec<u64>) {
        // One line every 3 seconds, with a stack trace line after every 7th line.
        let (mut out, mut offs) = (Vec::new(), Vec::new());
        let base = dt("2026-12-17 00:00:00");
        for i in 0..lines {
            offs.push(out.len() as u64);
            let t = base + chrono::Duration::seconds(3 * i as i64);
            out.extend_from_slice(format!("[{}][DEBUG] line number {i} with some padding text\n", t.format("%d/%m/%Y %H:%M:%S")).as_bytes());
            if i % 7 == 0 {
                out.extend_from_slice(b"    at some.stack.Trace(Trace.java:1)\n");
            }
        }
        (out, offs)
    }

    fn reader(data: &[u8]) -> impl FnMut(u64, usize) -> std::future::Ready<Vec<u8>> + '_ {
        move |at, len| {
            let a = (at as usize).min(data.len());
            std::future::ready(data[a..(a + len).min(data.len())].to_vec())
        }
    }

    #[tokio::test]
    async fn finds_the_first_line_at_or_after_a_time() {
        let (data, offs) = make_log(20_000);
        let total = data.len() as u64;
        for i in [0usize, 1, 7, 999, 10_000, 19_999] {
            // Exactly a line's time, and one second before it: both land on that line.
            let t = dt("2026-12-17 00:00:00") + chrono::Duration::seconds(3 * i as i64);
            for target in [t, t - chrono::Duration::seconds(1)] {
                if i == 0 && target < t {
                    continue;
                }
                let at = seek_time(total, target, reader(&data)).await.unwrap();
                assert_eq!(at, offs[i], "line {i} target {target}");
            }
        }
        // Past the end: the end of the file.
        let late = dt("2027-01-01 00:00:00");
        assert!(seek_time(total, late, reader(&data)).await.unwrap() >= total - 1);
    }
}
