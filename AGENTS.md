# ams-term

A native Windows terminal in Rust (egui/wgpu) with SSH/SFTP, a code editor and a built-in MCP server that lets coding agents drive it. Windows 10/11 only: ConPTY, the Credential Manager and the installer don't exist elsewhere.

## Verify

```powershell
cargo test --workspace
```

This is the whole verification, and CI runs the same (`.github/workflows/ci.yml`). It includes the repo checks in `crates/ams-repo-checks`: agent-doc budgets and links, and the version that must agree across files. A cold build takes about 10 minutes; for a change that only touches docs, `cargo test -p ams-repo-checks` is enough.

`cargo clippy` is not clean (about 40 warnings) and is not part of verification. Add no new warnings in the code you touch, and leave unrelated ones alone.

## Rules

- Don't run `cargo fmt` on the workspace or on a crate. The code is not rustfmt-formatted (long lines are deliberate), and a run rewrites about 1,200 hunks across unrelated files. Match the surrounding style by hand.
- Running the app (`cargo run -p ams-app`) uses the user's real settings and sessions under `%APPDATA%\amstech\ams-term\config`, and an MCP server on port 7878 that the user's own agents may be connected to. Ask before starting or closing `ams-term.exe`. To measure or try something without touching any of that, set `AMS_CONFIG_DIR` to an empty folder with a `settings.toml` that has another `agent_port`, and close only the instance you started.
- Keep changes to what was asked. Don't refactor or reformat code you aren't changing: the big files (`crates/ams-app/src/app.rs` is about 10,000 lines) make unrelated diffs hard to review.
- Code, comments, commits and these docs are in English. Answer the user in the language they write in.

## Commits and releases

- Work on a branch. Commit when the user asks; don't push, tag or publish a release unless they ask.
- Messages follow the history: `feat(scope): …`, `fix: …`, `perf(editor): …`, `test: …`. The subject says what the user notices; the body says why when it isn't obvious.

## Documenting

Document only invariants, traps and decisions that the code doesn't show. Remove obsolete instructions in the same commit: agents follow stale advice too. Add a rule only after the same mistake happens twice and a test can't catch it.

## Map

Read the matching guide before editing. Claude Code can load rules by path; in OpenCode open them explicitly.

| When | Read |
|---|---|
| Changing saved settings, sessions or snippets (`crates/ams-core/src/storage.rs`, `crates/ams-core/src/snippets.rs`) | `.claude/rules/config-compat.md` |
| Changing MCP tools, HTTP routes or the bridge in `crates/ams-agent/` or `crates/ams-mcp/` | `.claude/rules/mcp-tools.md` |
| Writing or reviewing agent instructions, skills or decisions | `.claude/rules/agent-docs.md` |
| Preparing a version bump, What's new or an installer | Invoke the `release` skill (`.claude/skills/release/SKILL.md`) |
| Wondering why something is done a certain way | `docs/decisions/`: one short file per decision |
