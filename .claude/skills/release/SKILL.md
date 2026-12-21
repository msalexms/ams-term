---
name: release
description: Prepares a new ams-term version (version bump in every file, What's new, installer build, release commit). Use when the user asks to release, bump the version, cut vX.Y.Z or build the installer for a new version.
---

# Release a version

The version lives in several files that must agree; `crates/ams-repo-checks/tests/versions.rs` fails if they don't. Ask the user for the new version if they didn't give one (patch for fixes, minor for features).

## Steps

1. Start from a clean tree on the branch the user names, with `cargo test --workspace` passing.
2. Set the new version in:
   - `Cargo.toml`: `version` under `[workspace.package]`;
   - `installer/ams-term.iss`: `#define MyAppVersion`;
   - `installer/build-installer.ps1`: the `ams-term-setup-<version>-x64.exe` name in `$OutExe`.
3. Run `cargo build --workspace` so `Cargo.lock` picks up the new version.
4. Check `WHATS_NEW` in `crates/ams-app/src/welcome.rs`. It is shown once after every update, patch releases included, so it must still be true for this version. For a new minor version, rewrite it around what users will notice; for a patch, add or adjust an entry only if the fix is visible. Short titles, one or two plain sentences each.
5. Run `cargo test --workspace` again.

## Only when the user asks

- Commit the release changes together: `chore: release vX.Y.Z (<what users notice, in a few words>)`.
- Build the installer: `.\installer\build-installer.ps1` writes `dist\ams-term-setup-X.Y.Z-x64.exe` (it installs Inno Setup 6 with winget if missing).
- Use an annotated tag `vX.Y.Z`, message `ams-term vX.Y.Z`. Push only if separately requested.
- Publish the GitHub release with the installer `.exe` attached. The app's update check reads `releases/latest` and offers the first `.exe` asset, so a release without it tells users there is an update they can't download.
