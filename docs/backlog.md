# Backlog

Known gaps left for later. Remove an entry in the commit that fixes it.

## Files panel on local terminals

- **UNC paths are not browsable.** `WindowsFiles` maps `/C:/x` to `C:\x` and `/` to the drive list; `\\server\share` has no form in that scheme. A cwd on a share leaves the panel at the start folder.
- **Large folders list slowly.** `C:\Windows\System32` (about 4,700 entries) takes about 5 s, because `entry()` reads metadata again for every file. Use the `DirEntry` metadata from `read_dir` instead.
- **Dropping a path on cmd still expands `%VAR%`.** `terminal_path_arg` quotes with `"..."`, which cmd doesn't protect from `%` expansion. Rare in real paths.
- **A Linux prompt that looks like `C:\x>` is read as a Windows cwd.** `extract_cwd_from_prompt` doesn't know the shell. Unlikely in practice.
- **Git Bash reports `/c/...` and the panel uses `/C:/...`.** Both open the same folder; only the breadcrumb casing differs.

## Agents

- **WSL tabs expose Windows drives to agents through `/mnt/c`.** `agent_sftp()` hides the local Windows files of PowerShell/cmd/Git Bash tabs, but a WSL tab's sftp_* tools can still reach `C:` that way. This predates the local Files panel.

## Editor formats

- **The hex view is read-only and loads at most 64 MB** of a file; the rest isn't shown.
- **Big files opened in windows (over the edit limit) can't be reopened or saved in another encoding**; the menu disables both.
- **Remote video and audio are downloaded whole before playing**, into `%TEMP%\ams-term-preview` (emptied at startup). There is no streaming.
- **Password-protected PDFs** only show an error; there is no password prompt, text selection, search or links.
- **Formats Media Foundation lacks** (for example some mkv/webm codecs without the Windows extensions) show its error instead of playing.

- **Not yet tried by hand:** playing, seeking and the volume of media, PDF zoom and scrolling, and the encoding menu (reopen and save). Opening each format was checked in the app; these interactions are covered only by unit tests.

## Restoring tabs

- **Files opened from a WSL tab's Files panel don't reopen.** They are saved only for Windows shells (as `C:\…`) and saved SSH sessions; a WSL path would need `\\wsl.localhost\<distro>\…`, which starts the distro to check.
- **A WSL folder that was deleted meanwhile** makes `wsl.exe --cd` print an error and start in `/`.
- **SSH terminals return to their folder by typing ` cd '<path>'`** once connected. Only POSIX paths are restored; Windows SSH servers start in their default folder.
- **`ams-term --edit <file>` loses the front tab to the restored one.** When tabs are restored, the file that was in front at close (`restore_active_file`) takes the front after the `--edit` file has opened, so the file asked for ends up behind.
- **Settings from before 0.6 (`workspace` without `workspace_tabs`) can briefly show restored files over the terminal**, because their tabs open after the files load.

## Window

- **Maximizing leaves a faint mark of the previous window size** in the gaps between panels, when the backdrop opacity is under 100% and frosted glass is off (it is on by default). The window is transparent there, and what Windows painted at the first size shows through. Seen on Windows 11.
