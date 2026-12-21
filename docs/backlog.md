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
