<p align="center">
  <img src="assets/icon-256.png" width="128" height="128" alt="ams-term icon">
</p>

<h1 align="center">ams-term</h1>

<p align="center">
  <b>A fast, native terminal for Windows with an SSH/SFTP manager and an AI-agent workspace, written in Rust.</b><br>
  Local shells, SSH, remote files, a code editor, and MCP control for coding agents, all in one window.
</p>

<p align="center">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11-0b0c0e">
  <img alt="Language" src="https://img.shields.io/badge/rust-2024-0b0c0e?logo=rust">
  <img alt="License" src="https://img.shields.io/badge/license-MIT-0b0c0e">
</p>

https://github.com/user-attachments/assets/2bbd0020-fef4-47ff-901b-a244363944fd

<p align="center">
  <a href="https://github.com/msalexms/ams-term/releases/latest"><b>Download for Windows</b></a>
  · Video in 1080p60: <a href="https://github.com/msalexms/ams-term/releases/download/v0.7.1/ams-term-promo-en-1080p60.mp4">English</a>, <a href="https://github.com/msalexms/ams-term/releases/download/v0.7.1/ams-term-promo-es-1080p60.mp4">Español</a>
</p>

<img src="docs/screenshots/workspace.png" alt="ams-term workspace: four SSH terminals tiled in rows and columns, one following a live log, next to a rendered Markdown file" width="960">

ams-term is a lightweight alternative to MobaXterm. It is GPU-rendered with `egui`/`wgpu`, starts instantly and uses no CPU while idle. It includes a built-in **MCP (Model Context Protocol)** server, so agents such as **Claude Code**, **OpenCode** and **Cursor** can open sessions, run commands, read the screen and move files, while you watch and set what they are allowed to do.

---

## A tour

The still pictures are screenshots. The moving ones come from the video above, which redraws the app to animate it.

### Tiling workspace
Put terminals and editors side by side, in rows and columns, as many as you need. Drag a tab
onto another to join them, drag a pane's header to move it, maximize one tile, or type into
every terminal at once with **broadcast**. Layouts are kept between restarts.

<img src="docs/media/panes.webp" alt="Panes being split, swapped, maximized and joined by the editor and the Files panel, with the shortcut for each step" width="900">

### It remembers your commands
Start typing a command you have used before and the rest shows in grey: **Tab** or **→** writes
it. Commands from the same server come first. It works in local shells and over SSH with nothing
to install on the server.

<img src="docs/screenshots/suggestions.png" alt="Typing git l in an SSH terminal, with the rest of a git log command used before suggested in grey" width="900">

### SSH with a file browser that follows you
Every SSH session comes with a remote **Files** panel that runs over the same connection and
follows the terminal's current folder. Multi-select, drag and drop, upload and download whole
folders, change permissions, and open any file in the built-in editor.

<img src="docs/screenshots/ssh-sftp.png" alt="SSH terminal next to the remote Files panel" width="900">

### A real editor, for remote files too
Syntax highlighting, two editors side by side, and saving straight back to the server.

<img src="docs/screenshots/editor.png" alt="Python file from the server open in the editor next to the terminal" width="900">

### Markdown, PDFs, media and binaries
Files open in the same tabs whatever they are, local or on a server. Markdown is rendered as
you open it, and stays fast with documents of several megabytes; PDFs, images, video and audio
have their own viewers, and anything else opens as a hex view.

<img src="docs/media/files.webp" alt="Opening a Markdown file, a PDF, a picture, a video, an audio file and a binary one after another" width="900">

<img src="docs/screenshots/markdown.png" alt="A README from the server rendered with a table, a note, a task list and highlighted code" width="900">

<img src="docs/screenshots/pdf.png" alt="A PDF from the server open next to the terminal, with zoom and fit to width" width="900">

### Log tailing in the editor
Open a log and turn on **Live** (**⋯ → Follow live changes**): the file follows as the server writes to it, with levels and
timestamps highlighted. Filter it down to errors and warnings in a new read-only tab that keeps
the original line numbers, jump to the next `ERROR` / `WARN`, or go to a time.

<img src="docs/screenshots/log-live.png" alt="A log file following live writes, with INFO, WARN and ERROR highlighted" width="900">

<img src="docs/screenshots/log-filter.png" alt="The same log filtered to errors and warnings, keeping the original line numbers" width="900">

### Built for AI agents
ams-term runs an **MCP server**, so Claude Code, Cursor, OpenCode and other agents can list your
sessions, run commands, read the screen and read or write remote files. The **AI Hub** shows
every call as it happens, with its request and its answer, and the jobs still running. You choose in the settings which tools agents get and whether
they have full access, read only access or none. What they run shows in a terminal, and
**Take control** lets you type in it too.

<img src="docs/media/agents.webp" alt="With the permission guard on Read only, an agent's rm -rf command is blocked" width="900">

<img src="docs/screenshots/ai-hub.png" alt="AI Hub listing recent agent calls (run_command, exec_command, sync_directory, follow_log) and a running job, beside the terminals" width="900">

### Light on your PC
With four local terminals open, ams-term takes about 90 MB: 0.55% of 16 GB of memory.

<img src="docs/media/ram.webp" alt="90 MB drawn to scale on a 16 GB bar: a thin green line at the left end" width="900">

| | ams-term 0.7.1 on Windows 11 |
|---|---|
| Memory, four local terminals open | about 90 MB |
| CPU while idle | about 0% |
| Time to open the window | 0.3 s or less |
| Size of `ams-term.exe` | 28 MB |

Memory is the private working set of `ams-term.exe`; the shells you open use their own.

### Light or dark
21 themes, 6 of them light all the way: the terminal, the editor and the panels, with colours
chosen to read well on a pale background.

<img src="docs/screenshots/light.png" alt="The Signal Paper light theme: a light terminal next to a rendered Markdown file" width="900">

### Find your way around
A short tour shows what the app can do the first time you open it, and lets you try the shortcuts
as they come up. See it again whenever you like in **Settings → About**.

<img src="docs/screenshots/tour.png" alt="The guided tour explaining saved servers, with an animated example and a shortcut to try" width="900">

---

## Features

### Terminal
- **Native Windows ConPTY** with automatic shell discovery: Windows PowerShell, PowerShell 7, Command Prompt, Git Bash and every installed **WSL** distribution.
- **Administrator terminals:** right-click a local shell (or use **+ → Open as administrator**). Windows asks for permission and the shell opens in a normal tab, marked *Admin*. Agents can't see or use these tabs.
- **Files for local terminals too:** PowerShell, Command Prompt and Git Bash tabs browse the Windows drives in the Files panel (`/C:/Users/me`, with `/` listing the drives), and WSL tabs browse their distro. The panel follows the folder shown in the prompt.
- **Panels stay where you put them:** hiding Sessions, Files or the editor and showing them again puts them back in the same place and size, per tab, whatever else you toggled or moved meanwhile.
- **Command suggestions:** what you typed before comes back in grey as you type, for that server first and then for the same kind of shell. **Tab** or **→** takes it, and when there is nothing to suggest Tab works as usual.
  - The last 5,000 commands are kept in a file on your PC; nothing is written to or read from the servers.
  - Passwords are never seen, because they aren't shown on the screen. Commands that look like they carry a secret, and those that start with a space, aren't kept.
  - Turn it off, keep Tab for the shell or delete what is remembered in **Settings → Terminal**.
- **Edit what you're typing with the mouse:** select part of the command line you're typing and press Backspace or Delete to erase it, or Ctrl+X to cut it. Full-screen programs such as vim get the keys as usual.
- **Pick up where you left off:** closing with tabs open reopens them next time, each terminal in the folder it was in (SSH terminals go back to theirs once connected), with the files that were open in the editor and the one in front. With nothing open, the app starts on the home screen.
- Built on `alacritty_terminal`, rendered on the GPU:
  - cached row layout;
  - coalesced background draws;
  - event-driven repaint, so no CPU is used while idle.
- **Tiling workspace:**
  - split right and down;
  - move focus or swap tiles with the keyboard;
  - maximize a tile;
  - **broadcast** typing to every pane;
  - move a pane to its own tab;
  - join tabs and tear them out;
  - layouts are kept between restarts.
- **Space around commands**, so that each one is easy to find: a blank line before each prompt and between a command and its output. It is only drawn, never sent or copied; change it in **Settings → Terminal**.
- **Scrollback search** (`Ctrl+F`), clickable paths (Ctrl+click), session recording to a file, and a notice when a long command finishes in the background.
- **Settings → Terminal → Highlight terminal output** is on by default. Commands such as `cat main.py`, `head config.yaml`, `tail -f server.log` and `Get-Content script.ps1` use the editor's language detection and syntax preferences. The terminal also recognizes structured text and logs without a filename. Existing ANSI colors, copied text, full-screen programs and recordings are unaffected.

### SSH & SFTP
- Pure-Rust async SSH (`russh`) supporting password, keyboard-interactive, key-file and agent authentication.
- **A short session dialog:** only what a session needs is in view. Paste `user@host:port` and the fields fill in.
- Trust-on-first-use host key verification, passwords stored in the **Windows Credential Manager**, and a one-click `~/.ssh/config` import.
- **MobaXterm import:** choose **Settings → Sessions → Import sessions from file** and select a `.mxtsessions` export or `MobaXterm.ini`. SSH bookmarks bring over names, folders, hosts, ports and usernames. Duplicates are skipped. Supply missing usernames, passwords and private keys separately. Commands and forwarding options are not imported from MobaXterm.
- Failed SSH connections stay in their tab with a description of the problem. Press **R** to retry. For a saved host, choose **Edit session → Save & Connect** to correct the profile and retry in place.
- **X11 forwarding:** start a Windows X server such as VcXsrv with local TCP access and access control enabled. In the SSH profile, enable **Forward X11 applications** and reconnect. The SSH server needs `X11Forwarding yes` and `xauth`. Run a graphical program such as `xclock` on the remote host; SSH sets its `DISPLAY` automatically.
  - Only enable this for trusted hosts: remote applications can interact with the local X display. This opens individual windows, not a remote desktop.
  - The local display defaults to `:0` (127.0.0.1:6000). For a different display, set `DISPLAY` before starting ams-term, e.g. `localhost:1.0`. For cookie authentication, use `XAUTHORITY` or `%USERPROFILE%\.Xauthority`. Keep the X server inaccessible from the network.
- Sessions can be organized with folders, colour labels, pins and fuzzy search. Click a folder to fold it down to its name (it stays folded after a restart); its **+** adds a new session to that folder. Drag a session onto another folder to move it there. Dropped connections reconnect automatically, and daily backups are made.
- **Remote file browser** over the same connection:
  - an icon for each kind of file: code, scripts, configuration, logs, documents, media, archives, keys…;
  - drag the divider down to 190 logical pixels; the toolbar wraps and the file list prioritizes names;
  - multi-select, drag and drop, cut/copy/paste;
  - whole-folder upload and download;
  - permissions and owner/group;
  - bookmarks (Ctrl+click a bookmark or a recent folder to take the terminal there too);
  - "open with default app", which uploads your saved changes back.
- **SSH tunnels** and **snippets/macros** panels.

### Editor
- A built-in code editor with syntax highlighting from `syntect` and bat's language set. Two editors can sit side by side.
- Log-file mode:
  - follows the file while it grows;
  - jumps to the next `ERROR`/`WARN`;
  - goes to a timestamp;
  - bookmarks lines;
  - filters by level.
- **Markdown** opens rendered, local or remote: tables, task lists you can tick, notes and alerts, footnotes, highlighted code with a Copy button, pictures next to the file, collapsible sections and the usual HTML. `Ctrl+Shift+V` or **Edit** switches to the text, and **Rendered view to the side** follows what you type. Pictures on the web are shown as links, so opening a file never contacts another server; Mermaid diagrams and formulas show their source.
- Text in any encoding: UTF-8 and UTF-16 (with or without BOM) and the common Windows and ISO code pages. The encoding is detected on open; the status bar can reopen or save the file in another one. A character the encoding can't hold stops the save instead of being replaced.
- Other files open in the same tabs, local or remote:
  - PDFs, page by page with zoom (rendered by Windows);
  - video and audio (mp4, mkv, webm, mov, mp3, flac, wav…) through Windows' Media Foundation, with play, seek, volume and loop; remote media is downloaded to a temporary copy first;
  - images: png, jpg, gif, bmp, webp, ico, tiff;
  - binary files as a hex view with offset, hex and ASCII columns, selection, Ctrl+C as hex and "Go to offset". Any text file can be shown as bytes too.

### AI agents (MCP)
- An **MCP Streamable HTTP** endpoint at `http://127.0.0.1:7878/mcp`, plus an `ams-term-mcp.exe` stdio bridge and CLI.
- **33 tools**. You choose which ones agents get, by group or one by one:
  - sessions: `list_sessions`, `open_local_session`, `open_ssh_session`, `close_session`;
  - the terminal: `run_command`, `read_screen`, `read_output_since`, `send_input`, `send_keys`, `wait_for_output`, `resize_session`;
  - independent commands: `exec_command`, `follow_log`, `read_job`, `list_jobs`, `stop_job`;
  - files: `sftp_list/read/write/upload/download/mkdir/delete` and `sync_directory`;
  - saved profiles and folders: `list_saved_sessions`, `save_session_profile`, `delete_session_profile`, `list_session_folders`, `manage_session_folder`;
  - snippets and settings: `list_snippets`, `save_snippet`, `delete_snippet`, `reload_config`.
- `run_command` wraps each command in a shell-aware sentinel. That gives exact exit codes and clean, ANSI-stripped output. On SSH sessions the wrapper is hidden from the terminal you watch: you see the plain command and its output.
- `exec_command` runs apart from the terminal, on another channel of the same SSH connection, so several commands can run at once. With `background` it returns a job id to read or stop later. It has no TTY: interactive programs need `run_command` or `send_input`.
- `sync_directory` compares a local and a remote folder and copies only what changed. It only reports what it would do unless called with `dry_run: false`, and deletes extra files only with `delete: true`.
- Independent commands and their output show live in an "Agent" tab. Terminals an agent opens are its own until you press **Take control**.
- The **AI Hub** panel lists running jobs, with their live output and a stop button, and the agents' calls: status, duration, a filter, and "Issues" for blocked or failed calls. Click a call to see its request (passwords masked) and the response the agent got.
- **Settings > AI agents** has the permission guard (`Full`, `Read only`, `Paused`), an optional Bearer token, copy-ready client configs and the list of tools.

### Look & feel
- **21 themes**, 15 dark and 6 light, and **8 icon styles**.
- A frameless window whose tab bar is the title bar.
- Ambient backdrops, including your own: pick the colours and where they glow, and optionally let them drift slowly.
- A dock you can place floating, in the tab bar, on a left rail, or hide. Its size and the top bar's go from 80% to 160%, each on its own.
- Every shortcut can be rebound, and settings are searchable.
- A guided tour on the first start, and in **Settings → About** afterwards.

---

## Install

Download the latest `ams-term-setup-<version>-x64.exe` from the [Releases](https://github.com/msalexms/ams-term/releases) page and run it. The installer adds `ams-term.exe` (the app) and `ams-term-mcp.exe` (the MCP bridge).

### Build from source

You need a recent stable Rust toolchain (edition 2024) on Windows.

```powershell
git clone https://github.com/msalexms/ams-term.git
cd ams-term
cargo build --release --workspace     # target\release\ams-term.exe
cargo test --workspace
.\installer\build-installer.ps1       # optional: builds dist\ams-term-setup-*.exe (Inno Setup 6)
```

---

## Keyboard shortcuts

All of them can be rebound in **Settings → Shortcuts**.

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Command palette |
| `Ctrl+T` / `Ctrl+W` | New PowerShell tab / close terminal |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl+Shift+D` / `Ctrl+Shift+E` | Split pane right / down |
| `Ctrl+Alt+Arrows` | Focus the tile in that direction |
| `Ctrl+Alt+Shift+Arrows` | Swap tiles |
| `Ctrl+Shift+M` | Maximize / restore the focused tile |
| `Ctrl+Shift+N` | Move the terminal to a new tab |
| `Ctrl+Shift+I` | Broadcast typing to all panes |
| `F6` / `F7` | Switch between editor and terminal / show them side by side |
| `F8` | Files panel |
| `F9` | Open the file to the side, or back in the main editor |
| `Ctrl+Shift+R` | Reconnect SSH session |
| `Ctrl+B` | Show / hide the sidebar |
| `Ctrl+Shift+B` / `S` / `U` / `A` | Sessions / Snippets / Tunnels / AI Hub panel |
| `Tab` or `→` | Take the suggested command (fixed) |
| `Ctrl+F` | Find in terminal |
| `Ctrl+O` | Open a local file in the editor |
| `Ctrl+Shift+V` | Markdown: switch between the rendered view and the text (fixed) |
| `Ctrl+,` | Settings |

---

## Connecting AI agents (MCP)

Start `ams-term.exe` first. It serves MCP on `http://127.0.0.1:7878/mcp`. If that port is busy it uses the next free one, which `ams-term-mcp.exe` finds through `%LOCALAPPDATA%\amstech\ams-term\data\runtime.json`. **Settings > AI agents** has copy-ready configs for each client.

**Claude Code / Cursor (HTTP)**

```json
{
  "mcpServers": {
    "ams-term": { "type": "http", "url": "http://127.0.0.1:7878/mcp" }
  }
}
```

**Any client over stdio** (`ams-term-mcp.exe` must be on `PATH`):

```json
{
  "mcpServers": {
    "ams-term": { "command": "ams-term-mcp" }
  }
}
```

**OpenCode**

```json
{
  "mcp": {
    "ams-term": { "type": "remote", "url": "http://127.0.0.1:7878/mcp", "enabled": true }
  }
}
```

**CLI**

```powershell
ams-term-mcp status
ams-term-mcp sessions
ams-term-mcp exec <session_id> "uname -a"
```

---

## Project layout

| Crate | Purpose |
|---|---|
| `crates/ams-app` | The desktop app (egui/wgpu UI, terminal widget, editor, panels) |
| `crates/ams-core` | Settings, sessions, storage and shared types |
| `crates/ams-pty` | Local shells over Windows ConPTY |
| `crates/ams-ssh` | SSH and SFTP client (`russh`) |
| `crates/ams-agent` | MCP / HTTP / WebSocket agent server and tools |
| `crates/ams-mcp` | `ams-term-mcp.exe`, the stdio bridge and CLI |

`assets/icon-source/` contains the master app icon and the Blender scene that renders it.

---

## License

[MIT](LICENSE). The bundled OpenMono font is under the SIL Open Font License; see [`assets/fonts/OpenMono-OFL.txt`](assets/fonts/OpenMono-OFL.txt).
