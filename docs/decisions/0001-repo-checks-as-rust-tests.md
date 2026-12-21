# 0001 · Repository checks are Rust tests

Date: 2026-12-21

## Decision

The checks on the agent docs and on the version numbers live in a test-only crate, `crates/ams-repo-checks`, and run with `cargo test --workspace`.

## Why

- One verification command for everything. A separate script would be the one step people and agents forget.
- The project is Windows-only and builds with nothing but the Rust toolchain. A Python or Node script would add a dependency just for this; PowerShell would be a second language to test.
- The crate has no dependencies, so `cargo test -p ams-repo-checks` runs in seconds for doc-only changes.

## Also decided

- No subagent roles or reviewer: only Claude Code works on the project, one session at a time. Revisit if parallel agents start.
- `cargo clippy` and `cargo fmt` are not part of verification: the code base isn't clean under either today, and fixing that is a separate decision for the owner.
