---
paths:
  - "crates/ams-agent/**"
  - "crates/ams-mcp/**"
---

# MCP tools and the agent HTTP API

The guard (Full / Read only / Paused) is what users rely on to let an agent look without letting it act. It only works if every entry point declares what it does.

- A tool in `tool_definitions()` (`crates/ams-agent/src/lib.rs`) is `is_write: true` if it changes anything: sends input or keys, runs a command, opens or closes a session, writes, uploads, deletes or creates remote files. Only pure reads are `false`. Read only mode blocks exactly the `true` ones.
- The `sftp_*` tools get files through `SessionHandle::agent_sftp()`, never `sftp()`. A local PowerShell or cmd tab's Files panel spans every Windows drive; agents in Read only mode must not reach those files.
- A new `/api/v1/...` route calls `ensure_tool(manager, "<tool>")` before doing anything: it checks the guard and that the user has not turned that tool off (`agent_disabled_tools`). Use `ensure_permission(manager, is_write)` only when no tool does the same. `ams-term-mcp` (the CLI and stdio bridge in `crates/ams-mcp/`) talks to these routes, so a route without the check is a way around the guard.
- Commands that don't go through the terminal run as jobs (`SessionManager::start_exec` / `start_job`), which print in the session's agent view. The view is a tab for the user: agents must not get it as a session, so list sessions with `agent_sessions()`. Terminals opened as administrator are hidden too: check `open_to_agents()` in anything that takes a session id.
- A saved password goes only to the host it was saved for: `check_saved_target` for connections, and `save_session_profile` refuses to change the address of a profile that has one.
- When adding or removing a tool, update the count under "AI agents (MCP)" in `README.md` and check the examples by hand. The test checks only the count.
- `run_command` frames output between `__AMS_S_<token>__` and `__AMS_E_<token>__:<exit code>` markers. The wrapper is built and parsed in `crates/ams-core/src/session.rs` and hidden from the user's view by `crates/ams-core/src/echo_filter.rs`; change all of them together, for every shell kind (PowerShell, cmd, POSIX).
