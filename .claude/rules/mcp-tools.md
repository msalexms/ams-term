---
paths:
  - "crates/ams-agent/**"
  - "crates/ams-mcp/**"
---

# MCP tools and the agent HTTP API

The AI Hub's guard (Full / Read only / Paused) is what users rely on to let an agent look without letting it act. It only works if every entry point declares what it does.

- A tool in `tool_definitions()` (`crates/ams-agent/src/lib.rs`) is `is_write: true` if it changes anything: sends input or keys, runs a command, opens or closes a session, writes, uploads, deletes or creates remote files. Only pure reads are `false`. Read only mode blocks exactly the `true` ones.
- A new `/api/v1/...` route calls `ensure_permission(manager, is_write)` before doing anything, like the existing handlers. `ams-term-mcp` (the CLI and stdio bridge in `crates/ams-mcp/`) talks to these routes, so a route without the check is a way around the guard.
- Adding or removing a tool means updating the tool count and list in `README.md` under "AI agents (MCP)"; a test fails until they match.
- `run_command` frames output between `__AMS_S_<token>__` and `__AMS_E_<token>__:<exit code>` markers. The wrapper is built and parsed in `crates/ams-core/src/session.rs` and hidden from the user's view by `crates/ams-core/src/echo_filter.rs`; change all of them together, for every shell kind (PowerShell, cmd, POSIX).
