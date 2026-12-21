---
paths:
  - "crates/ams-core/src/storage.rs"
  - "crates/ams-core/src/snippets.rs"
---

# Saved settings and sessions

Users go back and forth between versions (an older installer, a downgrade after a bug). Before 0.6.2 a file with one value this version didn't know loaded as defaults, and the next save wiped the user's appearance and saved sessions. These rules keep that from coming back.

- Load `settings.toml`, `sessions.toml` and `snippets.toml` through `load_lenient` (in `crates/ams-core/src/storage.rs`), never with a bare `toml::from_str`. It recovers readable values and tries to save a `*.unreadable-<time>.toml` copy before anything overwrites the file.
- A new field must parse when it is missing, so files from older versions still load strictly. `AppSettings` has `#[serde(default)]` on the struct: give the field its value in `impl Default for AppSettings`. Structs without it, such as `SavedSession`, need `#[serde(default)]` (or `default = "…"`) on the field. Don't rename or change the type of a saved field: add a new one and keep reading the old one.
- Passwords and other secrets live only in the Windows Credential Manager (the `keyring` entries in `storage.rs`). Never add one to a saved type or to `export_sessions_json`, which users move between machines.
- Add a test with the old file's text when you change a saved shape; the `legacy_toml` tests in `storage.rs` show the pattern.

To check that a real config folder reads without loss (it writes nothing):

```powershell
$env:AMS_CHECK_CONFIG = "$env:APPDATA\amstech\ams-term\config"; cargo test -p ams-core current_config_reads_without_loss
```
