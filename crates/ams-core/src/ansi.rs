/// Fast UTF-8-safe ANSI / VT escape sequence stripper.
///
/// Strips CSI (`ESC [ ...`), OSC (`ESC ] ... BEL/ST`), DCS/SOS/PM/APC (`ESC P/X/^/_ ... ST`),
/// single-character ESC sequences (`ESC <byte>`), and control characters except `\n`, `\t`.
/// Normalizes `\r\n` to `\n` and processes standalone `\r` cleanly.
pub fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b == 0x1B {
            // ESC
            i += 1;
            if i >= bytes.len() {
                break;
            }
            match bytes[i] {
                b'[' => {
                    // CSI: ESC [ ... final byte 0x40..=0x7E
                    i += 1;
                    while i < bytes.len() {
                        let c = bytes[i];
                        i += 1;
                        if (0x40..=0x7E).contains(&c) {
                            break;
                        }
                    }
                }
                b']' => {
                    // OSC: ESC ] ... (BEL 0x07 or ST ESC \)
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        }
                        if bytes[i] == 0x1B && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                b'P' | b'X' | b'^' | b'_' => {
                    // DCS / SOS / PM / APC: terminated by ST (ESC \)
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x1B && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' | b'#' | b'%' | b' ' => {
                    // 3-byte designator sequences
                    i = (i + 2).min(bytes.len());
                }
                _ => {
                    // 2-byte ESC sequence
                    i += 1;
                }
            }
        } else if b == b'\r' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                out.push('\n');
                i += 2;
            } else {
                i += 1;
            }
        } else if b == b'\n' || b == b'\t' {
            out.push(b as char);
            i += 1;
        } else if b < 0x20 || b == 0x7F {
            if b == 0x08 {
                // Backspace: pop last char on current line if not newline
                if let Some(last) = out.chars().last()
                    && last != '\n'
                {
                    out.pop();
                }
            }
            i += 1;
        } else if b < 0x80 {
            out.push(b as char);
            i += 1;
        } else {
            // Valid UTF-8 char slice from &input[i..]
            if let Some(ch) = input[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                i += 1;
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::strip_ansi;

    #[test]
    fn strips_colors_osc_and_normalizes_crlf() {
        let raw = "\x1b]0;PowerShell\x07\x1b[32;1mhello\x1b[0m \x1b[2Kworld\r\nline2\x1b[?2004l";
        assert_eq!(strip_ansi(raw), "hello world\nline2");
    }

    #[test]
    fn preserves_utf8_and_handles_backspace() {
        let raw = "café\x1b[31m!\x1b[0m\nábcd\x08e";
        assert_eq!(strip_ansi(raw), "café!\nábce");
    }

    #[test]
    fn strips_st_terminated_osc_and_dcs() {
        let raw = "\x1b]133;A\x1b\\\x1bPtmux;\x1b\\\x1b[1mPS>\x1b[0m ls";
        assert_eq!(strip_ansi(raw), "PS> ls");
    }
}
