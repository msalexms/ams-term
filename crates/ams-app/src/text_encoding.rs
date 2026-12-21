//! Text encodings in the editor: detected when a file opens, chosen by the user, kept on save.

use encoding_rs::Encoding;

/// How a file's bytes map to text. The byte order mark, if the file had one, is kept on save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8 { bom: bool },
    Utf16Le { bom: bool },
    Utf16Be { bom: bool },
    /// A single- or multi-byte legacy code page (Windows-1252, Shift_JIS…).
    Legacy(&'static Encoding),
}

impl Default for TextEncoding {
    fn default() -> Self {
        TextEncoding::Utf8 { bom: false }
    }
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// The encodings offered in the editor's menu, in the order shown.
pub fn choices() -> Vec<TextEncoding> {
    let mut v = vec![
        TextEncoding::Utf8 { bom: false },
        TextEncoding::Utf8 { bom: true },
        TextEncoding::Utf16Le { bom: true },
        TextEncoding::Utf16Be { bom: true },
    ];
    v.extend(
        [
            encoding_rs::WINDOWS_1252,
            encoding_rs::ISO_8859_15,
            encoding_rs::WINDOWS_1250,
            encoding_rs::ISO_8859_2,
            encoding_rs::WINDOWS_1251,
            encoding_rs::KOI8_R,
            encoding_rs::IBM866,
            encoding_rs::WINDOWS_1253,
            encoding_rs::WINDOWS_1254,
            encoding_rs::WINDOWS_1255,
            encoding_rs::WINDOWS_1256,
            encoding_rs::WINDOWS_1257,
            encoding_rs::WINDOWS_1258,
            encoding_rs::WINDOWS_874,
            encoding_rs::MACINTOSH,
            encoding_rs::SHIFT_JIS,
            encoding_rs::EUC_JP,
            encoding_rs::GBK,
            encoding_rs::GB18030,
            encoding_rs::BIG5,
            encoding_rs::EUC_KR,
        ]
        .map(TextEncoding::Legacy),
    );
    v
}

impl TextEncoding {
    /// Short name for the status bar.
    pub fn label(self) -> String {
        match self {
            TextEncoding::Utf8 { bom: false } => "UTF-8".into(),
            TextEncoding::Utf8 { bom: true } => "UTF-8 BOM".into(),
            TextEncoding::Utf16Le { .. } => "UTF-16 LE".into(),
            TextEncoding::Utf16Be { .. } => "UTF-16 BE".into(),
            TextEncoding::Legacy(e) => e.name().to_string(),
        }
    }

    /// Name and the languages it is for, for the menu.
    pub fn description(self) -> String {
        let what = match self {
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1252 => "Western",
            TextEncoding::Legacy(e) if e == encoding_rs::ISO_8859_15 => "Western",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1250 || e == encoding_rs::ISO_8859_2 => "Central European",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1251 || e == encoding_rs::KOI8_R || e == encoding_rs::IBM866 => "Cyrillic",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1253 => "Greek",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1254 => "Turkish",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1255 => "Hebrew",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1256 => "Arabic",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1257 => "Baltic",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_1258 => "Vietnamese",
            TextEncoding::Legacy(e) if e == encoding_rs::WINDOWS_874 => "Thai",
            TextEncoding::Legacy(e) if e == encoding_rs::MACINTOSH => "Mac Roman",
            TextEncoding::Legacy(e) if e == encoding_rs::SHIFT_JIS || e == encoding_rs::EUC_JP => "Japanese",
            TextEncoding::Legacy(e) if e == encoding_rs::GBK || e == encoding_rs::GB18030 => "Simplified Chinese",
            TextEncoding::Legacy(e) if e == encoding_rs::BIG5 => "Traditional Chinese",
            TextEncoding::Legacy(e) if e == encoding_rs::EUC_KR => "Korean",
            _ => "Unicode",
        };
        format!("{}  ·  {what}", self.label())
    }

    fn bom(self) -> &'static [u8] {
        match self {
            TextEncoding::Utf8 { bom: true } => UTF8_BOM,
            TextEncoding::Utf16Le { bom: true } => b"\xFF\xFE",
            TextEncoding::Utf16Be { bom: true } => b"\xFE\xFF",
            _ => b"",
        }
    }
}

/// What a file's bytes are, from its first bytes: a byte order mark, UTF-16 without one (a
/// zero in every other byte), valid UTF-8, or else Windows-1252, the usual legacy text on Windows.
pub fn detect(bytes: &[u8]) -> TextEncoding {
    if bytes.starts_with(UTF8_BOM) {
        return TextEncoding::Utf8 { bom: true };
    }
    if bytes.starts_with(b"\xFF\xFE") {
        return TextEncoding::Utf16Le { bom: true };
    }
    if bytes.starts_with(b"\xFE\xFF") {
        return TextEncoding::Utf16Be { bom: true };
    }
    if let Some(e) = utf16_without_bom(bytes) {
        return e;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => TextEncoding::Utf8 { bom: false },
        // A character cut by the end of the sample is still UTF-8.
        Err(e) if e.error_len().is_none() => TextEncoding::Utf8 { bom: false },
        Err(_) => TextEncoding::Legacy(encoding_rs::WINDOWS_1252),
    }
}

/// UTF-16 text without a byte order mark: mostly ASCII, so a zero in nearly every high byte.
fn utf16_without_bom(bytes: &[u8]) -> Option<TextEncoding> {
    let sample = &bytes[..bytes.len().min(4096) & !1];
    if sample.len() < 8 {
        return None;
    }
    let pairs = sample.len() / 2;
    let zeros = |hi: usize| sample.chunks_exact(2).filter(|p| p[hi] == 0 && p[1 - hi] != 0).count();
    let (le, be) = (zeros(1), zeros(0));
    if le * 10 >= pairs * 7 && be == 0 {
        Some(TextEncoding::Utf16Le { bom: false })
    } else if be * 10 >= pairs * 7 && le == 0 {
        Some(TextEncoding::Utf16Be { bom: false })
    } else {
        None
    }
}

/// Whether the bytes are not text: a zero byte early on, unless they are UTF-16.
pub fn looks_binary(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8192)];
    if !head.contains(&0) {
        return false;
    }
    !matches!(detect(head), TextEncoding::Utf16Le { .. } | TextEncoding::Utf16Be { .. })
}

/// The text of `bytes` in `enc` (its byte order mark dropped), and whether some bytes didn't
/// decode (shown as `U+FFFD`).
pub fn decode(bytes: &[u8], enc: TextEncoding) -> (String, bool) {
    let body = bytes.strip_prefix(enc.bom()).unwrap_or(bytes);
    let (text, errors) = match enc {
        TextEncoding::Utf8 { .. } => {
            let t = String::from_utf8_lossy(body);
            let bad = matches!(t, std::borrow::Cow::Owned(_));
            (t.into_owned(), bad)
        }
        TextEncoding::Utf16Le { .. } => {
            let (t, bad) = encoding_rs::UTF_16LE.decode_without_bom_handling(body);
            (t.into_owned(), bad)
        }
        TextEncoding::Utf16Be { .. } => {
            let (t, bad) = encoding_rs::UTF_16BE.decode_without_bom_handling(body);
            (t.into_owned(), bad)
        }
        TextEncoding::Legacy(e) => {
            let (t, bad) = e.decode_without_bom_handling(body);
            (t.into_owned(), bad)
        }
    };
    (text, errors)
}

/// The bytes of `text` in `enc`, byte order mark included when `with_bom`. Errs with the
/// first characters `enc` can't hold, instead of writing them as `&#NNNN;` the way
/// `encoding_rs` would.
pub fn encode(text: &str, enc: TextEncoding, with_bom: bool) -> Result<Vec<u8>, String> {
    let mut out = if with_bom { enc.bom().to_vec() } else { Vec::new() };
    match enc {
        TextEncoding::Utf8 { .. } => out.extend_from_slice(text.as_bytes()),
        TextEncoding::Utf16Le { .. } => text.encode_utf16().for_each(|u| out.extend_from_slice(&u.to_le_bytes())),
        TextEncoding::Utf16Be { .. } => text.encode_utf16().for_each(|u| out.extend_from_slice(&u.to_be_bytes())),
        TextEncoding::Legacy(e) => {
            let (bytes, _, unmappable) = e.encode(text);
            if unmappable {
                let missing: String = text
                    .chars()
                    .filter(|c| e.encode(c.encode_utf8(&mut [0; 4])).2)
                    .take(5)
                    .collect();
                return Err(format!("{} can't hold {missing:?}: save it as UTF-8, or remove those characters", e.name()));
            }
            out.extend_from_slice(&bytes);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_round_trips_each_encoding() {
        let text = "Año café — ½\nline 2\n";
        for enc in choices() {
            let Ok(bytes) = encode(text, enc, true) else {
                // Code pages without these letters refuse instead of mangling them.
                assert!(matches!(enc, TextEncoding::Legacy(_)), "{enc:?}");
                continue;
            };
            assert_eq!(decode(&bytes, enc), (text.to_string(), false), "{enc:?}");
        }
        assert_eq!(detect("plain ascii".as_bytes()), TextEncoding::Utf8 { bom: false });
        assert_eq!(detect(&encode(text, TextEncoding::Utf8 { bom: true }, true).unwrap()), TextEncoding::Utf8 { bom: true });
        assert_eq!(detect(&encode(text, TextEncoding::Utf16Le { bom: true }, true).unwrap()), TextEncoding::Utf16Le { bom: true });
        assert_eq!(detect(&encode(text, TextEncoding::Utf16Be { bom: true }, true).unwrap()), TextEncoding::Utf16Be { bom: true });
        assert_eq!(detect(&encode("hello world", TextEncoding::Utf16Le { bom: false }, false).unwrap()), TextEncoding::Utf16Le { bom: false });
        let latin1 = encode(text, TextEncoding::Legacy(encoding_rs::WINDOWS_1252), false).unwrap();
        assert_eq!(detect(&latin1), TextEncoding::Legacy(encoding_rs::WINDOWS_1252), "invalid UTF-8 is legacy text");
        assert_eq!(decode(&latin1, detect(&latin1)).0, text);
        // A sample that ends in the middle of a character is still UTF-8.
        let cut = &text.as_bytes()[..2];
        assert_eq!(detect(cut), TextEncoding::Utf8 { bom: false });
    }

    #[test]
    fn binary_is_told_from_utf16_text() {
        assert!(looks_binary(b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0"));
        assert!(!looks_binary(&encode("plain text, long enough", TextEncoding::Utf16Le { bom: false }, false).unwrap()));
        assert!(!looks_binary(b"just text"));
    }

    #[test]
    fn saving_refuses_characters_the_code_page_lacks() {
        let err = encode("price: 5 €, π", TextEncoding::Legacy(encoding_rs::ISO_8859_2), false).unwrap_err();
        assert!(err.contains('π'), "{err}");
        assert_eq!(encode("€", TextEncoding::Legacy(encoding_rs::WINDOWS_1252), false).unwrap(), b"\x80");
    }
}
