use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::ansi::strip_ansi;

const DEFAULT_RING_CAPACITY: usize = 2 * 1024 * 1024; // 2 MiB per session

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputSlice {
    pub from_seq: u64,
    pub next_seq: u64,
    pub dropped: bool,
    pub truncated: bool,
    pub text: String,
    pub raw_len: usize,
}

/// Thread-safe bounded byte ring with monotonic sequence offsets for AI agent incremental reads.
#[derive(Debug)]
pub struct OutputRing {
    buf: VecDeque<u8>,
    capacity: usize,
    base_seq: u64,
    total_seq: u64,
}

impl Default for OutputRing {
    fn default() -> Self {
        Self::new(DEFAULT_RING_CAPACITY)
    }
}

impl OutputRing {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1024);
        Self {
            buf: VecDeque::with_capacity(cap.min(64 * 1024)),
            capacity: cap,
            base_seq: 0,
            total_seq: 0,
        }
    }

    #[inline]
    pub fn base_seq(&self) -> u64 {
        self.base_seq
    }

    #[inline]
    pub fn current_seq(&self) -> u64 {
        self.total_seq
    }

    pub fn push(&mut self, bytes: &[u8]) -> u64 {
        if bytes.is_empty() {
            return self.total_seq;
        }

        if bytes.len() >= self.capacity {
            let skip = bytes.len() - self.capacity;
            self.buf.clear();
            self.buf.extend(&bytes[skip..]);
            self.total_seq += bytes.len() as u64;
            self.base_seq = self.total_seq - self.capacity as u64;
            return self.total_seq;
        }

        let new_len = self.buf.len() + bytes.len();
        if new_len > self.capacity {
            let overflow = new_len - self.capacity;
            self.buf.drain(..overflow);
            self.base_seq += overflow as u64;
        }

        self.buf.extend(bytes);
        self.total_seq += bytes.len() as u64;
        self.total_seq
    }

    /// Reads bytes starting at `since_seq` (clamping up to `base_seq` if dropped),
    /// up to `max_bytes`. Adjusts cut boundary so multi-byte UTF-8 sequences are not split unnecessarily.
    pub fn read_since(&self, since_seq: u64, max_bytes: usize, strip: bool) -> OutputSlice {
        let max_bytes = max_bytes.max(1);

        if since_seq >= self.total_seq {
            return OutputSlice {
                from_seq: self.total_seq,
                next_seq: self.total_seq,
                dropped: false,
                truncated: false,
                text: String::new(),
                raw_len: 0,
            };
        }

        let dropped = since_seq < self.base_seq;
        let effective_from = since_seq.max(self.base_seq);
        let start_idx = (effective_from - self.base_seq) as usize;
        let avail = self.buf.len().saturating_sub(start_idx);
        let take = avail.min(max_bytes);
        let truncated = avail > take;

        let mut raw = Vec::with_capacity(take);
        for i in start_idx..(start_idx + take) {
            if let Some(&b) = self.buf.get(i) {
                raw.push(b);
            }
        }

        // Avoid splitting a multi-byte UTF-8 sequence at the end when truncated
        let mut actual_take = raw.len();
        if truncated && actual_take > 0 {
            let back = utf8_char_boundary_back(&raw);
            if back > 0 {
                actual_take = back;
                raw.truncate(actual_take);
            }
        }

        let raw_str = String::from_utf8_lossy(&raw);
        let text = if strip {
            strip_ansi(&raw_str)
        } else {
            raw_str.into_owned()
        };

        OutputSlice {
            from_seq: effective_from,
            next_seq: effective_from + actual_take as u64,
            dropped,
            truncated,
            text,
            raw_len: actual_take,
        }
    }

    pub fn tail_text(&self, max_bytes: usize, strip: bool) -> String {
        let start_seq = self.total_seq.saturating_sub(max_bytes as u64);
        self.read_since(start_seq, max_bytes, strip).text
    }
}

fn utf8_char_boundary_back(bytes: &[u8]) -> usize {
    let len = bytes.len();
    // Look back at most 3 bytes for a UTF-8 continuation byte sequence
    let check_from = len.saturating_sub(4);
    for i in (check_from..len).rev() {
        let b = bytes[i];
        if b & 0b1000_0000 == 0 {
            return len; // Last byte is ASCII
        }
        if b & 0b1100_0000 == 0b1100_0000 {
            let expected_len = if b & 0b1111_0000 == 0b1111_0000 {
                4
            } else if b & 0b1110_0000 == 0b1110_0000 {
                3
            } else {
                2
            };
            if i + expected_len <= len {
                return len;
            } else {
                return i;
            }
        }
    }
    len
}

#[cfg(test)]
mod tests {
    use super::OutputRing;

    #[test]
    fn incremental_reads_and_wrap() {
        let mut ring = OutputRing::new(1024);
        assert_eq!(ring.current_seq(), 0);
        let s1 = ring.push(b"\x1b[32mhello\x1b[0m ");
        let s2 = ring.push(b"world");
        assert!(s2 > s1);

        let r1 = ring.read_since(0, 64, true);
        assert_eq!(r1.text, "hello world");
        assert_eq!(r1.next_seq, s2);
        assert!(!r1.dropped);
        assert!(!r1.truncated);

        let r2 = ring.read_since(s2, 64, true);
        assert_eq!(r2.text, "");
        assert_eq!(r2.next_seq, s2);
    }

    #[test]
    fn tracks_dropped_when_capacity_exceeded() {
        let mut ring = OutputRing::new(1024);
        let chunk = vec![b'a'; 800];
        ring.push(&chunk);
        ring.push(&chunk); // total 1600, capacity 1024 -> base_seq = 576
        assert_eq!(ring.base_seq(), 576);
        let slice = ring.read_since(0, 2048, false);
        assert!(slice.dropped);
        assert_eq!(slice.from_seq, 576);
        assert_eq!(slice.raw_len, 1024);
        assert_eq!(slice.next_seq, 1600);
    }
}
