//! The release version is written in several files that nothing ties together. A release that
//! bumps one and not the others ships an installer named after the wrong version.

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("can't read {rel}: {e}"))
}

/// `version = "x"` inside `[workspace.package]` of the root `Cargo.toml`.
fn workspace_version() -> String {
    let text = read("Cargo.toml");
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
        } else if in_section && let Some(rest) = line.strip_prefix("version") {
            return rest.trim_start_matches([' ', '=']).trim_matches('"').to_string();
        }
    }
    panic!("no version in [workspace.package] of Cargo.toml");
}

/// The text between `before` and the next `after`, for the first `before` in the file.
fn between(rel: &str, before: &str, after: &str) -> String {
    let text = read(rel);
    let start = text.find(before).unwrap_or_else(|| panic!("{rel}: `{before}` not found")) + before.len();
    let len = text[start..].find(after).unwrap_or_else(|| panic!("{rel}: `{after}` not found after `{before}`"));
    text[start..start + len].to_string()
}

#[test]
fn version_agrees_everywhere() {
    let want = workspace_version();
    let found = [
        ("installer/ams-term.iss (#define MyAppVersion)", between("installer/ams-term.iss", "#define MyAppVersion \"", "\"")),
        ("installer/build-installer.ps1 ($OutExe)", between("installer/build-installer.ps1", "ams-term-setup-", "-x64.exe")),
    ];
    for (place, got) in found {
        assert_eq!(
            got, want,
            "{place} says {got} but Cargo.toml [workspace.package] says {want}. \
             Set it to {want} (the release skill lists every place: .claude/skills/release/SKILL.md)."
        );
    }
}

#[test]
fn cargo_lock_matches_workspace_version() {
    let want = workspace_version();
    let lock = read("Cargo.lock");
    let mut name = "";
    for line in lock.lines() {
        if let Some(n) = line.strip_prefix("name = ") {
            name = n.trim_matches('"');
        } else if let Some(v) = line.strip_prefix("version = ")
            && name.starts_with("ams-")
        {
            let v = v.trim_matches('"');
            assert_eq!(
                v, want,
                "Cargo.lock has {name} {v} but the workspace is {want}. Run `cargo build --workspace` and commit Cargo.lock."
            );
        }
    }
}
