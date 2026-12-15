<img src="assets/icon.svg" width="64" height="64" alt="ams-term logo">

# ams-term

**Ultra-fast, GPU-accelerated minimalist terminal, SSH/SFTP manager, and native AI-agent workspace built in pure Rust.**

Designed as a blazing-fast, low-memory, zero-bloat alternative to MobaXterm with first-class **MCP (Model Context Protocol)** and HTTP/WebSocket control for AI coding agents (**Claude Code**, **OpenCode**, **Cursor**, etc.).

---

## Features

- **Pure Native Rust + GPU Rendering (`eframe` / `wgpu`)**: Dirty-row `Galley` text caching, coalesced background rects, zero-idle-CPU event-driven wakeups, and instant Windows startup.
- **MobaXterm-Style Minimalist Workspace**:
  - Collapsible sidebar (`Ctrl+B`) with **Sessions**, **SFTP**, and **AI Hub** tabs
  - Tabbed workspace + recursive horizontal/vertical **Split Panes** (`Ctrl+Shift+D`, `Ctrl+Shift+E`)
  - **MultiExec Broadcast** mode to type into all panes simultaneously
  - **Command Palette** (`Ctrl+K`) and **Scrollback Search** (`Ctrl+F`)
  - 4 curated themes: **Obsidian**, **Tokyo Night**, **Moba Minimal Dark**, **Paper Light**
- **Native Windows ConPTY (`portable-pty`) + Auto Shell Discovery**:
  - Auto-detects **Windows PowerShell**, **PowerShell 7 (`pwsh`)**, **Command Prompt (`cmd`)**, **Git Bash**, and installed **WSL** distributions.
- **Pure-Rust Async SSH & Multiplexed SFTP (`russh` + `russh-sftp`)**:
  - Password, keyboard-interactive, and SSH key authentication (with auto-discovery of `~/.ssh/id_*`)
  - TOFU host-key verification (`known_hosts.toml`) and Windows Credential Manager (`keyring`) password vault
  - `~/.ssh/config` one-click host importer
  - Live SFTP file browser & text editor multiplexed over the same SSH connection
- **AI-Native MCP & REST/WebSocket Engine**:
  - Built-in MCP Streamable HTTP endpoint (`POST http://127.0.0.1:7878/mcp`) + dedicated `ams-term-mcp.exe` stdio bridge
  - 19 agent tools (`list_sessions`, `open_local_session`, `open_ssh_session`, `run_command`, `read_screen`, `read_output_since`, `send_input`, `send_keys`, `wait_for_output`, `resize_session`, `sftp_*`, etc.)
  - Shell-aware non-echoing sentinel command wrapper with exact exit codes and ANSI-stripped incremental output ring
  - Real-time **AI Hub** permission guard (`Full Access` | `Read Only` | `Paused`), optional Bearer token, and live activity feed + glowing `AI` tab badge

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+T` | New Local PowerShell Tab |
| `Ctrl+W` | Close Active Tab / Pane |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / Previous Tab |
| `Ctrl+Shift+D` | Split Pane Horizontally |
| `Ctrl+Shift+E` | Split Pane Vertically |
| `Ctrl+B` | Toggle Left Sidebar |
| `Ctrl+K` | Open Command Palette |
| `Ctrl+F` | Search Terminal Scrollback |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy Selection / Paste |
| `Shift+PageUp` / `Shift+PageDown` | Scroll History |
| `Ctrl++` / `Ctrl+-` | Increase / Decrease Font Size |

---

## Connecting AI Agents (MCP)

Launch `ams-term.exe` first. It starts the local MCP server on `http://127.0.0.1:7878/mcp` (or next free port, discovered automatically by `ams-term-mcp.exe` via `%LOCALAPPDATA%\amstech\ams-term\data\runtime.json`).

### Claude Code / Cursor (HTTP MCP)

```json
{
  "mcpServers": {
    "ams-term": {
      "type": "http",
      "url": "http://127.0.0.1:7878/mcp"
    }
  }
}
```

### Stdio MCP Bridge (`ams-term-mcp.exe`)

```json
{
  "mcpServers": {
    "ams-term": {
      "command": "ams-term-mcp"
    }
  }
}
```

### OpenCode

```json
{
  "mcp": {
    "ams-term": {
      "type": "remote",
      "url": "http://127.0.0.1:7878/mcp",
      "enabled": true
    }
  }
}
```

### CLI Usage (`ams-term-mcp`)

```powershell
ams-term-mcp status
ams-term-mcp sessions
ams-term-mcp exec <session_id> "uname -a"
```

---

## Building from Source

```powershell
cargo test --workspace
cargo build --release --workspace
.\installer\build-installer.ps1
```
