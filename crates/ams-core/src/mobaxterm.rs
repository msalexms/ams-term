//! Read only the SSH bookmark fields from MobaXterm exports and portable INI files.
use crate::SavedSession;

pub fn import_bookmarks(bytes: &[u8]) -> anyhow::Result<(Vec<SavedSession>, usize)> {
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        anyhow::ensure!(bytes.len().is_multiple_of(2), "Truncated UTF-16 bookmarks file");
        let words = bytes[2..].chunks_exact(2).map(|b| {
            if bytes[0] == 0xff { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) }
        });
        String::from_utf16(&words.collect::<Vec<_>>())?
    } else {
        String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| {
            // Older Western Windows exports use the ANSI code page (Windows-1252).
            const SPECIAL: &str = "€�‚ƒ„…†‡ˆ‰Š‹Œ�Ž��‘’“”•–—˜™š›œ�žŸ";
            bytes.iter().map(|&b| match b {
                0x80..=0x9f => SPECIAL.chars().nth((b - 0x80) as usize).unwrap_or('�'),
                _ => char::from(b),
            }).collect()
        })
    };
    let mut sessions = Vec::new();
    let mut skipped = 0;
    let mut bookmarks = false;
    let mut folder = String::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let section = section.to_ascii_lowercase();
            bookmarks = section == "bookmarks" || section.strip_prefix("bookmarks_")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            folder.clear();
            continue;
        }
        if !bookmarks || line.starts_with(';') { continue; }
        let Some((name, value)) = line.split_once('=') else { continue };
        let (name, value) = (name.trim(), value.trim());
        if name.eq_ignore_ascii_case("SubRep") {
            folder = value.trim_matches(['\\', '/']).replace('\\', "/");
            continue;
        }
        if name.eq_ignore_ascii_case("ImgNum") || value.is_empty() { continue; }
        if let Some(mut entry) = ssh_bookmark(name, value) {
            entry.folder.clone_from(&folder);
            sessions.push(entry);
        } else {
            skipped += 1;
        }
    }
    anyhow::ensure!(!sessions.is_empty(), "No valid SSH bookmarks found in this MobaXterm file ({skipped} skipped)");
    Ok((sessions, skipped))
}

fn ssh_bookmark(name: &str, value: &str) -> Option<SavedSession> {
    // #icon#protocol%host%port%user%...#terminal options. Protocol 0 is SSH.
    let (_, data) = value.strip_prefix('#')?.split_once('#')?;
    let mut fields = data.split('#').next()?.split('%');
    if fields.next()? != "0" || name.is_empty() { return None; }
    let host = fields.next()?.trim();
    let port = match fields.next()?.trim() {
        "" => 22,
        s => s.parse::<u16>().ok()?,
    };
    let user = fields.next().unwrap_or_default().trim();
    if port == 0 || host.is_empty() || host.contains(char::is_whitespace)
        || host.contains(char::is_control) || user.contains(char::is_control) { return None; }
    Some(SavedSession::new_ssh(name, host, port, user))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_only_ssh_and_merges_without_overwriting() {
        let text = "\u{feff}[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\nOne=#109#0%host%22%alice%%-1%some-command#options\r\n\
                    [Bookmarks_2]\r\nSubRep=Prod\\West\r\nTwo=#42#0%example.net%2222%bob%more\r\n\
                    Desktop=#91#4%other%3389%user\r\nBroken=#109#0%bad%99999%a\r\n\
                    [Other]\r\nIgnored=#109#0%host%22%ignored";
        let (entries, skipped) = import_bookmarks(text.as_bytes()).unwrap();
        assert_eq!((entries.len(), skipped), (2, 2));
        assert_eq!(entries[0].username, "alice");
        assert!(entries[0].startup_command.is_none() && !entries[0].x11_forwarding && !entries[0].agent_forwarding);
        assert_eq!((&*entries[1].name, &*entries[1].folder, entries[1].port), ("Two", "Prod/West", 2222));
        let mut store = crate::SessionStore::default();
        assert_eq!(store.merge_imported(entries.clone()), 2);
        assert_eq!(store.merge_imported(entries), 0);
    }

    #[test]
    fn accepts_windows_encodings_and_missing_user() {
        let bytes: Vec<_> = "\u{feff}[Bookmarks]\nÁrea=#109#0%example.org%%%".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let (entries, _) = import_bookmarks(&bytes).unwrap();
        assert_eq!((&*entries[0].name, entries[0].port, &*entries[0].username), ("Área", 22, ""));
        assert_eq!(import_bookmarks(b"[Bookmarks]\nEspa\xf1a=#109#0%example%22%a").unwrap().0[0].name, "España");
        assert!(import_bookmarks(b"[Bookmarks]\nNo=#109#0%%22%user").is_err());
    }
}
