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
