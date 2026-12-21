//! Color rendered output without changing the terminal grid, copied text or recordings.
use std::collections::HashMap;
use std::sync::LazyLock;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use ams_core::{AppSettings, EditorRule, SessionHandle, ThemeName};
use egui::{Color32, FontId};
use regex::Regex;
use crate::syntax::{self, Palette, SyntectCache};
use super::{AppTheme, CellSnap};

#[derive(Default)]
pub(super) struct OutputCache {
    key: Option<(u64, usize, usize, usize, ThemeName)>,
    rules: Vec<EditorRule>,
    colors: Vec<Color32>,
    parser: Option<SyntectCache>,
    last_file: Option<String>,
    /// Colours of the rows on screen last time, by content, so scrolling only colours new ones.
    row_colors: HashMap<u64, Box<[Color32]>>,
    old_row_colors: HashMap<u64, Box<[Color32]>>,
}

// Use only the echoed command. Never capture input or open paths printed by the shell.
static VIEWER: LazyLock<Regex> = LazyLock::new(|| Regex::new(
    r"(?i)^(?:sudo\s+)?(?:/[^\s]*/)?(?:cat|bat|batcat|head|tail|type|get-content|gc)\s+(.+)$",
).unwrap());
static ARG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]+)"|'([^']+)'|([^\s;|&]+)"#).unwrap());

fn viewer_file(command: &str) -> Option<String> {
    let args = VIEWER.captures(command)?.get(1)?.as_str();
    let mut skip_value = false;
    for arg in ARG.captures_iter(args) {
        let word = arg.get(1).or_else(|| arg.get(2)).or_else(|| arg.get(3))?.as_str();
        if skip_value { skip_value = false; continue; }
        if word.starts_with('-') {
            skip_value = matches!(word.to_ascii_lowercase().as_str(), "-n" | "-c" | "--lines" | "--bytes" | "-tail" | "-totalcount" | "-encoding" | "-readcount");
            continue;
        }
        let name = word.rsplit(['/', '\\']).next()?;
        return (!name.is_empty()).then(|| name.to_string());
    }
    None
}

enum Boundary {
    Viewer(String),
    Prompt,
    Output,
}

fn boundary(line: &str) -> Boundary {
    let line = line.trim_end();
    let prompt = line.char_indices().find_map(|(i, c)| {
        if !matches!(c, '$' | '#' | '%' | '>' | '❯' | '➜') { return None; }
        let prefix = &line[..i];
        let tail = &line[i + c.len_utf8()..];
        let shell = prefix.is_empty() || prefix.contains('@') || prefix.starts_with("PS ")
            || prefix.ends_with(']') || prefix.starts_with(['~', '/']) || prefix.contains(":\\");
        if !shell || (!tail.is_empty() && !tail.starts_with(' ') && c != '>') { return None; }
        Some((prefix, c, tail.trim_start()))
    });
    let command = prompt.map_or(line, |(_, _, cmd)| cmd);
    if let Some(file) = viewer_file(command) { return Boundary::Viewer(file); }
    match prompt {
        // Avoid ending a file at a shell/Python comment or a Markdown quote.
        Some(("", '#' | '>', cmd)) if !cmd.is_empty() => Boundary::Output,
        Some(_) => Boundary::Prompt,
        None => Boundary::Output,
    }
}

/// A long `cat` often scrolls the command above the viewport. Bound the lookback and
/// release the terminal lock before parsing any commands or running editor grammars.
pub(super) fn history_context(session: &SessionHandle, offset: usize) -> Vec<String> {
    let term = session.terminal.term.lock();
    let grid = term.grid();
    let count = grid.history_size().saturating_sub(offset).min(256);
    let mut lines = Vec::new();
    for n in 1..=count {
        let row = &grid[Line(-((offset + n) as i32))];
        if !(0..grid.columns()).any(|i| matches!(row[Column(i)].c, '$' | '#' | '%' | '>' | '❯' | '➜')) { continue; }
        lines.push((0..grid.columns()).map(|i| row[Column(i)].c).collect());
    }
    lines
}

impl OutputCache {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(&mut self, cells: &mut [CellSnap], cols: usize, settings: &AppSettings, theme: &AppTheme,
        generation: u64, offset: usize, history: impl Fn() -> Vec<String>) {
        let key = (generation, offset, cols, cells.len(), theme.kind);
        if self.key == Some(key) && self.rules == settings.editor_rules {
            for (cell, &color) in cells.iter_mut().zip(&self.colors) {
                if cell.plain { cell.fg = color; }
            }
            return;
        }
        if self.rules != settings.editor_rules { self.rules.clone_from(&settings.editor_rules); }
        self.old_row_colors = std::mem::take(&mut self.row_colors);
        if self.key.is_none_or(|k| k.4 != theme.kind) { self.old_row_colors.clear(); }
        let mut file = None;
        let mut need_history = true;
        let mut start = 0;
        let mut line = String::new();
        let mut line_start = 0;
        for row in 0..cells.len() / cols {
            let end = (row + 1) * cols;
            let slice = &cells[row * cols..end];
            line.extend(slice.iter().map(|c| c.ch));
            if slice[cols - 1].flags.contains(Flags::WRAPLINE) { continue; }
            let mark = boundary(&line);
            if need_history && matches!(mark, Boundary::Output) {
                let previous = history().into_iter().map(|s| boundary(&s)).find(|b| !matches!(b, Boundary::Output));
                file = match previous {
                    Some(Boundary::Viewer(name)) => Some(name),
                    None if offset == 0 => self.last_file.take(),
                    _ => None,
                };
            }
            need_history = false;
            if !matches!(mark, Boundary::Output) {
                self.paint_block(&mut cells[start..line_start], cols, file.as_deref(), settings, theme);
                file = match mark { Boundary::Viewer(name) => Some(name), _ => None };
                start = end;
            }
            line_start = end;
            line.clear();
        }
        self.paint_block(&mut cells[start..], cols, file.as_deref(), settings, theme);
        if offset == 0 { self.last_file = file; }
        self.colors.clear();
        self.colors.extend(cells.iter().map(|cell| cell.fg));
        self.key = Some(key);
    }

    fn color_row_cached(&mut self, row: &mut [CellSnap], theme: &AppTheme) {
        let key = row.iter().fold(0u64, |h, c| {
            (h.rotate_left(5) ^ (u64::from(u32::from(c.ch)) << 1 | u64::from(c.plain))).wrapping_mul(0x517c_c1b7_2722_0a95)
        });
        if !self.row_colors.contains_key(&key) && let Some(old) = self.old_row_colors.remove(&key) {
            self.row_colors.insert(key, old);
        }
        if let Some(colors) = self.row_colors.get(&key) {
            for (cell, &color) in row.iter_mut().zip(colors) {
                if cell.plain { cell.fg = color; }
            }
            return;
        }
        color_row(row, theme);
        self.row_colors.insert(key, row.iter().map(|c| c.fg).collect());
    }

    fn paint_block(&mut self, cells: &mut [CellSnap], cols: usize, file: Option<&str>, settings: &AppSettings, theme: &AppTheme) {
        if cells.is_empty() { return; }
        let mut text = String::new();
        let mut positions = Vec::new();
        for (row, slice) in cells.chunks_exact(cols).enumerate() {
            let wrapped = slice[cols - 1].flags.contains(Flags::WRAPLINE);
            let width = if wrapped { cols } else { slice.iter().rposition(|c| c.ch != ' ').map_or(0, |i| i + 1) };
            for (col, cell) in slice[..width].iter().enumerate() {
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
                positions.push((text.len(), row * cols + col));
                text.push(cell.ch);
                text.extend(&cell.zw);
            }
            if !wrapped { text.push('\n'); }
        }
        if positions.is_empty() { return; }
        let name = file.unwrap_or("");
        let rule = settings.editor_rule_for(name);
        let lang = syntax::detect(name, &rule.syntax, &text);
        if lang.id == "log" || (file.is_none() && matches!(lang.id, "generic" | "json"))
            || (lang.id == "plain" && rule.syntax == "auto") {
            for row in cells.chunks_mut(cols) { self.color_row_cached(row, theme); }
            return;
        }
        if lang.id == "plain" { return; }
        let pal = Palette::from_theme(theme);
        let job = syntax::highlight_doc(&mut self.parser, &text, name, lang, rule.syntax != "auto", &pal, FontId::monospace(12.0), f32::INFINITY);
        let mut columns = positions.into_iter().peekable();
        for section in job.sections {
            while let Some((byte, idx)) = columns.next_if(|(byte, _)| *byte < section.byte_range.end.0) {
                if byte >= section.byte_range.start.0 && cells[idx].plain { cells[idx].fg = section.format.color; }
            }
        }
    }
}

static LOG: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
    r"(?i)\b(?:trace|debug|info|notice|warn(?:ing)?|error|fatal|critical|panic|failed|success)\b",
    r"|\b\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d|\b\d\d:\d\d:\d\d|\b\w+=",
)).unwrap());

static TOKENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
    r#""(?:[^"\\]|\\.)*""#,
    r"|\b(?:\d{4}-\d\d-\d\d[T ])?\d\d:\d\d:\d\d(?:[.,]\d+)?Z?",
    r"|\b[\w.-]+=",
    r"|(?i:\b(?:error|fatal|critical|panic|failed|warn(?:ing)?|success|info|notice|trace|debug|true|false|null)\b)",
    r"|-?\b[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?\b",
)).unwrap());

pub(super) fn color_row(cells: &mut [CellSnap], theme: &AppTheme) {
    // Keep a character for each column, including wide glyph spacers. Combining marks
    // inherit the color of their base cell and do not occupy extra columns.
    let Some(last) = cells.iter().rposition(|c| c.ch != ' ') else { return };
    let text: String = cells[..=last].iter().map(|c| c.ch).collect();
    let line = text.trim_start();
    let scalar = line.strip_suffix(',').unwrap_or(line);
    let json = line.starts_with(['{', '"']) || line.starts_with('[') && line.ends_with(']')
        || line.contains("\":") || matches!(scalar, "true" | "false" | "null")
        || matches!(scalar.as_bytes().first(), Some(b'-' | b'0'..=b'9')) && scalar.parse::<f64>().is_ok();
    if !json && !LOG.is_match(line) { return; }

    let mut columns = text.char_indices().zip(cells).peekable();
    // The token's shape tells its kind: capture groups would cost several times the search.
    for token in TOKENS.find_iter(&text) {
        let word = token.as_str();
        let is_word = |list: &[&str]| list.iter().any(|w| word.eq_ignore_ascii_case(w));
        let color = if word.starts_with('"') {
            if text[token.end()..].trim_start().starts_with(':') { theme.ansi[6] } else { theme.ansi[2] }
        } else if word.ends_with('=') { theme.ansi[6] }
        else if word.starts_with(|c: char| c == '-' || c.is_numeric()) {
            if word.contains(':') { theme.ansi[4] } else { theme.ansi[3] }
        }
        else if is_word(&["trace", "debug"]) { theme.ansi[4] }
        else if is_word(&["error", "fatal", "critical", "panic", "failed"]) { theme.ansi[1] }
        else if is_word(&["warn", "warning"]) { theme.ansi[3] }
        else if is_word(&["success", "info", "notice"]) { theme.ansi[2] }
        else { theme.ansi[5] };
        while let Some(((byte, _), cell)) = columns.next_if(|((byte, _), _)| *byte < token.end()) {
            if byte >= token.start() && cell.plain { cell.fg = color; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Flags;

    fn row(text: &str, theme: &AppTheme) -> Vec<CellSnap> {
        text.chars().map(|ch| CellSnap { ch, fg: theme.term_fg, plain: true, bg: None, flags: Flags::empty(), zw: vec![] }).collect()
    }

    fn screen(lines: &[&str], theme: &AppTheme) -> Vec<CellSnap> {
        lines.iter().flat_map(|s| row(&format!("{s:<72}"), theme)).collect()
    }

    #[test]
    fn detects_viewers_on_remote_and_windows_prompts() {
        for (text, expected) in [
            ("alice@server:~/src$ cat main.py", "main.py"),
            ("[root@server cfg]# tail -f -n 40 /var/log/service.log", "service.log"),
            ("PS C:\\work> Get-Content -Tail 30 'C:\\My Config\\env file.yaml' -Wait", "env file.yaml"),
            ("C:\\work>type src\\main.rs", "main.rs"),
            ("$ sudo /bin/head -n 5 ./Dockerfile | less", "Dockerfile"),
        ] {
            assert!(matches!(boundary(text), Boundary::Viewer(name) if name == expected), "{text}");
        }
        assert!(matches!(boundary("$ echo cat main.rs"), Boundary::Prompt));
        assert!(matches!(boundary("# application settings"), Boundary::Output));
    }

    #[test]
    fn editor_grammars_apply_to_separate_files_without_recoloring_prompts_or_ansi() {
        let theme = AppTheme::moba_graphite();
        let settings = AppSettings::default();
        let mut cache = OutputCache::default();
        let lines = ["user@host:~$ cat main.py", "def hello(name):", "    return 'Hola, ñ'", "$ cat schema.sql", "SELECT 23 FROM users;", "$ echo 42", "42 results"];
        let mut cells = screen(&lines, &theme);
        cells[72].plain = false;
        cells[72].fg = theme.status_err;
        cache.apply(&mut cells, 72, &settings, &theme, 1, 0, Vec::new);
        assert_eq!(cells[72].fg, theme.status_err);
        assert_ne!(cells[73].fg, theme.term_fg);
        assert_ne!(cells[4 * 72].fg, theme.term_fg);
        for i in [0, 3, 5, 6] {
            assert!(cells[i * 72..(i + 1) * 72].iter().all(|c| c.fg == theme.term_fg));
        }
    }

    #[test]
    fn scrollback_editor_overrides_and_cached_colors_follow_the_view() {
        let theme = AppTheme::paper_light();
        let mut settings = AppSettings::default();
        let mut cache = OutputCache::default();
        let history = || vec!["some output".into(), "$ head config.py".into()];
        let mut cells = screen(&["return 42"], &theme);
        cache.apply(&mut cells, 72, &settings, &theme, 1, 6, history);
        assert_ne!(cells[0].fg, theme.term_fg);
        let mut next = screen(&["return 42"], &theme);
        cache.apply(&mut next, 72, &settings, &theme, 1, 6, || panic!("should use cache"));
        assert_eq!(next[0].fg, cells[0].fg);
        settings.editor_rules.iter_mut().find(|r| r.ext == "py").unwrap().syntax = "plain".into();
        let mut plain = screen(&["return 42"], &theme);
        cache.apply(&mut plain, 72, &settings, &theme, 1, 6, history);
        assert!(plain.iter().all(|c| c.fg == theme.term_fg));
    }

    #[test]
    fn detects_markup_from_content_and_handles_utf8_at_the_sniff_limit() {
        let theme = AppTheme::paper_light();
        let mut cells = screen(&["<html><body>hello</body></html>"], &theme);
        OutputCache::default().apply(&mut cells, 72, &AppSettings::default(), &theme, 1, 0, Vec::new);
        assert!(cells.iter().any(|c| c.fg != theme.term_fg));
        assert_eq!(syntax::detect("", "auto", &format!("{}€", "a".repeat(199))).id, "generic");
    }

    #[test]
    fn json_keys_escaped_strings_numbers_and_literals_use_character_columns() {
        let theme = AppTheme::paper_light();
        let text = r#"  {"á":"a\"b", "n":-4.2e3,"ok":true}"#;
        let mut cells = row(text, &theme);
        color_row(&mut cells, &theme);
        let color = |s: &str| cells[text[..text.find(s).unwrap()].chars().count()].fg;
        assert_eq!(color("á"), theme.ansi[6]);
        assert_eq!(color("b"), theme.ansi[2]);
        assert_eq!(color("-4"), theme.ansi[3]);
        assert_eq!(color("true"), theme.ansi[5]);
    }

    #[test]
    fn indented_array_values_and_wrapped_fields_are_colored() {
        let theme = AppTheme::moba_graphite();
        for (text, token, color) in [("  -3.5", '-', 3), ("   false,", 'f', 5), ("end\", \"count\": 3}", '3', 3)] {
            let mut cells = row(text, &theme);
            color_row(&mut cells, &theme);
            assert_eq!(cells.iter().find(|c| c.ch == token).unwrap().fg, theme.ansi[color]);
        }
    }

    #[test]
    fn log_levels_preserve_explicit_colors_and_plain_shell_output() {
        let theme = AppTheme::paper_light();
        let mut cells = row("12:30:00 [ERROR] code=500 WARN", &theme);
        cells[10].plain = false;
        color_row(&mut cells, &theme);
        assert_eq!(cells[0].fg, theme.ansi[4]);
        assert_eq!(cells[10].fg, theme.term_fg);
        assert_eq!(cells[11].fg, theme.ansi[1]);
        assert_eq!(cells.last().unwrap().fg, theme.ansi[3]);
        let mut plain = row("$ tail -f /var/log/service-123.log", &theme);
        color_row(&mut plain, &theme);
        assert!(plain.iter().all(|c| c.fg == theme.term_fg));
    }
}
