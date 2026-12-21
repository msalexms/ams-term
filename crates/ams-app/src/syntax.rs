//! Tiny, dependency-free syntax highlighter for the built-in editor.
//!
//! A single-pass byte scanner produces coloured runs. It is deliberately simple (no parse
//! tree) so highlighting a 1 MB file stays in the low milliseconds.

use egui::text::{LayoutJob, LayoutSection, TextFormat};
use egui::{Color32, FontId};

use crate::theme::AppTheme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Code,
    Markup,
    Markdown,
    Log,
    Plain,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyStyle {
    None,
    Colon,
    Eq,
}

pub struct Lang {
    pub id: &'static str,
    pub name: &'static str,
    exts: &'static [&'static str],
    pub line_comment: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static [u8],
    triple: bool,
    keywords: &'static [&'static str],
    literals: &'static [&'static str],
    ci: bool,
    kind: Kind,
    key_style: KeyStyle,
    dollar_vars: bool,
    ini_sections: bool,
}

const fn lang(id: &'static str, name: &'static str, exts: &'static [&'static str]) -> Lang {
    Lang {
        id,
        name,
        exts,
        line_comment: &[],
        block: None,
        quotes: b"\"'",
        triple: false,
        keywords: &[],
        literals: &["true", "false", "null", "None", "True", "False", "nil", "undefined"],
        ci: false,
        kind: Kind::Code,
        key_style: KeyStyle::None,
        dollar_vars: false,
        ini_sections: false,
    }
}

const C_LIKE_KW: &[&str] = &[
    "if", "else", "for", "while", "do", "switch", "case", "default", "break", "continue", "return",
    "goto", "struct", "union", "enum", "typedef", "static", "const", "extern", "volatile",
    "sizeof", "void", "int", "char", "short", "long", "float", "double", "unsigned", "signed",
    "class", "public", "private", "protected", "virtual", "namespace", "using", "template",
    "typename", "new", "delete", "try", "catch", "throw", "inline", "auto", "bool", "this",
];

pub static LANGS: &[Lang] = &[
    Lang {
        line_comment: &["//"],
        block: Some(("/*", "*/")),
        keywords: &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
            "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
            "type", "unsafe", "use", "where", "while",
        ],
        ..lang("rust", "Rust", &["rs"])
    },
    Lang {
        line_comment: &["#"],
        triple: true,
        keywords: &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in",
            "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
            "with", "yield", "self", "match", "case",
        ],
        ..lang("python", "Python", &["py", "pyw", "pyi"])
    },
    Lang {
        line_comment: &["//"],
        block: Some(("/*", "*/")),
        quotes: b"\"'`",
        keywords: &[
            "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
            "default", "delete", "do", "else", "export", "extends", "finally", "for", "function",
            "if", "import", "in", "instanceof", "let", "new", "of", "return", "static", "super",
            "switch", "this", "throw", "try", "typeof", "var", "void", "while", "with", "yield",
            "interface", "type", "enum", "implements", "public", "private", "protected",
            "readonly", "namespace", "declare", "abstract", "as",
        ],
        ..lang("javascript", "JavaScript / TypeScript", &["js", "mjs", "cjs", "jsx", "ts", "tsx"])
    },
    Lang {
        quotes: b"\"",
        key_style: KeyStyle::Colon,
        ..lang("json", "JSON", &["json", "jsonc", "json5", "geojson", "webmanifest"])
    },
    Lang {
        line_comment: &["#"],
        triple: true,
        key_style: KeyStyle::Eq,
        ini_sections: true,
        ..lang("toml", "TOML", &["toml", "lock"])
    },
    Lang {
        line_comment: &["#"],
        key_style: KeyStyle::Colon,
        ..lang("yaml", "YAML", &["yml", "yaml"])
    },
    Lang {
        line_comment: &["#"],
        dollar_vars: true,
        keywords: &[
            "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case",
            "esac", "in", "function", "return", "exit", "local", "export", "readonly", "source",
            "echo", "cd", "set", "unset", "shift", "trap", "eval", "exec", "sudo", "alias",
        ],
        ..lang("shell", "Shell", &["sh", "bash", "zsh", "fish", "profile", "bashrc", "zshrc"])
    },
    Lang {
        line_comment: &["#", ";"],
        key_style: KeyStyle::Eq,
        ini_sections: true,
        dollar_vars: true,
        literals: &["true", "false", "yes", "no", "on", "off", "null", "none"],
        ..lang(
            "ini",
            "Config / INI",
            &["conf", "ini", "cfg", "service", "timer", "socket", "properties", "env", "desktop", "repo"],
        )
    },
    Lang {
        line_comment: &["#"],
        dollar_vars: true,
        keywords: &[
            "server", "location", "listen", "server_name", "root", "index", "proxy_pass",
            "upstream", "include", "return", "rewrite", "if", "set", "worker_processes", "events",
            "http", "ssl_certificate", "ssl_certificate_key", "add_header", "try_files",
            "error_page", "access_log", "error_log",
        ],
        ..lang("nginx", "Nginx", &["nginx"])
    },
    Lang {
        kind: Kind::Markdown,
        ..lang("markdown", "Markdown", &["md", "markdown", "mdx"])
    },
    Lang {
        kind: Kind::Markup,
        block: Some(("<!--", "-->")),
        ..lang("html", "HTML / XML", &["html", "htm", "xml", "svg", "xhtml", "vue", "plist", "xaml", "csproj"])
    },
    Lang {
        block: Some(("/*", "*/")),
        line_comment: &["//"],
        keywords: &["@media", "@import", "@keyframes", "@font-face", "important", "var", "calc", "url"],
        ..lang("css", "CSS / SCSS", &["css", "scss", "sass", "less"])
    },
    Lang {
        line_comment: &["//"],
        block: Some(("/*", "*/")),
        quotes: b"\"'`",
        keywords: &[
            "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough",
            "for", "func", "go", "goto", "if", "import", "interface", "map", "package", "range",
            "return", "select", "struct", "switch", "type", "var",
        ],
        ..lang("go", "Go", &["go", "mod", "sum"])
    },
    Lang {
        line_comment: &["//"],
        block: Some(("/*", "*/")),
        keywords: C_LIKE_KW,
        ..lang("c", "C / C++", &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "ino"])
    },
    Lang {
        line_comment: &["//"],
        block: Some(("/*", "*/")),
        keywords: C_LIKE_KW,
        ..lang("java", "Java / C# / Kotlin", &["java", "cs", "kt", "kts", "swift", "scala", "dart"])
    },
    Lang {
        line_comment: &["//", "#"],
        block: Some(("/*", "*/")),
        dollar_vars: true,
        keywords: &[
            "function", "class", "public", "private", "protected", "static", "if", "else", "elseif",
            "foreach", "for", "while", "return", "echo", "namespace", "use", "new", "try", "catch",
            "throw", "require", "include", "require_once", "include_once", "const", "extends",
        ],
        ..lang("php", "PHP", &["php", "phtml"])
    },
    Lang {
        line_comment: &["--"],
        block: Some(("/*", "*/")),
        ci: true,
        keywords: &[
            "select", "from", "where", "insert", "into", "values", "update", "set", "delete",
            "create", "table", "alter", "drop", "index", "join", "left", "right", "inner", "outer",
            "on", "and", "or", "not", "null", "group", "by", "order", "having", "limit", "offset",
            "as", "distinct", "union", "primary", "key", "foreign", "references", "default",
            "unique", "begin", "commit", "rollback", "view", "in", "like", "is", "between",
        ],
        ..lang("sql", "SQL", &["sql"])
    },
    Lang {
        line_comment: &["--"],
        block: Some(("--[[", "]]")),
        keywords: &[
            "and", "break", "do", "else", "elseif", "end", "for", "function", "if", "in", "local",
            "not", "or", "repeat", "return", "then", "until", "while",
        ],
        ..lang("lua", "Lua", &["lua"])
    },
    Lang {
        line_comment: &["#"],
        dollar_vars: true,
        keywords: &[
            "FROM", "RUN", "CMD", "LABEL", "EXPOSE", "ENV", "ADD", "COPY", "ENTRYPOINT", "VOLUME",
            "USER", "WORKDIR", "ARG", "ONBUILD", "STOPSIGNAL", "HEALTHCHECK", "SHELL", "AS",
        ],
        ..lang("dockerfile", "Dockerfile", &["dockerfile"])
    },
    Lang {
        line_comment: &["#"],
        dollar_vars: true,
        key_style: KeyStyle::None,
        keywords: &[
            "ifeq", "ifneq", "ifdef", "ifndef", "else", "endif", "include", "define", "endef",
            "export", ".PHONY",
        ],
        ..lang("make", "Makefile", &["makefile", "mk", "mak"])
    },
    // Fallback for files whose language can't be recognised: still colours strings,
    // numbers, comments, $variables, calls and the keywords most languages share.
    Lang {
        line_comment: &["#", "//"],
        block: Some(("/*", "*/")),
        quotes: b"\"`",
        dollar_vars: true,
        keywords: &[
            "if", "else", "elif", "for", "foreach", "while", "do", "return", "function", "func",
            "fn", "def", "class", "struct", "enum", "import", "from", "export", "const", "let",
            "var", "new", "try", "catch", "except", "finally", "throw", "switch", "case",
            "default", "break", "continue", "public", "private", "static", "void", "int",
            "string", "bool", "in", "is", "not", "and", "or", "end", "then", "fi", "done",
            "echo", "set", "get", "use", "with", "as", "type", "interface", "package", "module",
        ],
        ..lang("generic", "Generic", &[])
    },
    Lang {
        kind: Kind::Log,
        ..lang("log", "Log", &["log", "out", "err", "trace"])
    },
    Lang {
        line_comment: &[],
        kind: Kind::Plain,
        ..lang("plain", "Plain text", &["txt", "text", "csv", "tsv"])
    },
];

pub fn lang_by_id(id: &str) -> Option<&'static Lang> {
    LANGS.iter().find(|l| l.id == id)
}

/// Extensions that are deliberately shown without colours.
const PLAIN_EXTS: &[&str] = &["txt", "text", "csv", "tsv"];

/// Language for `file_name`, honouring an explicit `syntax` override (`auto` = detect).
/// When the name gives no hint the first bytes of `content` are sniffed, and failing that
/// the generic highlighter is used so nothing is ever left completely uncoloured.
pub fn detect(file_name: &str, syntax: &str, content: &str) -> &'static Lang {
    if syntax != "auto"
        && let Some(l) = lang_by_id(syntax)
    {
        return l;
    }
    let lower = file_name.to_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or(&lower);
    if lower == "dockerfile" || lower.starts_with("dockerfile.") {
        return lang_by_id("dockerfile").unwrap();
    }
    if lower == "makefile" || lower == "gnumakefile" {
        return lang_by_id("make").unwrap();
    }
    if lower.ends_with(".conf") && lower.contains("nginx") {
        return lang_by_id("nginx").unwrap();
    }
    if lower.starts_with('.') && !lower[1..].contains('.') {
        // dotfiles like .bashrc / .env / .gitconfig
        return match &lower[1..] {
            "bashrc" | "zshrc" | "profile" | "bash_profile" | "zprofile" => lang_by_id("shell").unwrap(),
            _ => lang_by_id("ini").unwrap(),
        };
    }
    if let Some(l) = LANGS.iter().find(|l| l.exts.contains(&ext)) {
        return l;
    }
    if PLAIN_EXTS.contains(&ext) {
        return lang_by_id("plain").unwrap();
    }
    sniff(content).and_then(lang_by_id).unwrap_or_else(|| lang_by_id("generic").unwrap())
}

/// Guesses a language id from the beginning of a file.
fn sniff(content: &str) -> Option<&'static str> {
    let mut end = content.len().min(4096);
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    let head = &content[..end];
    let t = head.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    if t.is_empty() {
        return None;
    }
    if let Some(rest) = t.strip_prefix("#!") {
        let line = rest.lines().next().unwrap_or("");
        return Some(if line.contains("python") {
            "python"
        } else if line.contains("node") || line.contains("deno") || line.contains("bun") {
            "javascript"
        } else if line.contains("php") {
            "php"
        } else if line.contains("lua") {
            "lua"
        } else {
            "shell"
        });
    }
    let low = t[..t.floor_char_boundary(200)].to_lowercase();
    if low.starts_with("<?xml") || low.starts_with("<!doctype") || low.starts_with("<html") {
        return Some("html");
    }
    if t.starts_with('<') && t.contains("</") {
        return Some("html");
    }
    if (t.starts_with('{') || t.starts_with('[')) && t.contains("\":") {
        return Some("json");
    }
    let mut total = 0usize;
    let mut yaml = 0usize;
    let mut kv = 0usize;
    let mut section = false;
    for line in t.lines().take(60) {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        total += 1;
        if l.starts_with('[') && l.ends_with(']') && !l.contains(' ') {
            section = true;
            continue;
        }
        let body = l.strip_prefix("- ").unwrap_or(l);
        if let Some((k, rest)) = body.split_once(':')
            && !k.is_empty()
            && k.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
            && (rest.is_empty() || rest.starts_with(' '))
        {
            yaml += 1;
        }
        if let Some((k, _)) = l.split_once('=')
            && !k.trim().is_empty()
            && k.trim().chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        {
            kv += 1;
        }
    }
    if t.starts_with("---\n") || (total >= 2 && yaml * 10 >= total * 6) {
        return Some("yaml");
    }
    if section && kv > 0 || (total >= 2 && kv * 10 >= total * 6) {
        return Some("ini");
    }
    None
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub fg: Color32,
    pub comment: Color32,
    pub string: Color32,
    pub number: Color32,
    pub keyword: Color32,
    pub func: Color32,
    pub ty: Color32,
    pub key: Color32,
    pub punct: Color32,
    pub heading: Color32,
    pub err: Color32,
    pub warn: Color32,
    pub ok: Color32,
}

impl Palette {
    pub fn from_theme(t: &AppTheme) -> Self {
        let mix = |a: Color32, b: Color32, k: f32| {
            let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
            Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
        };
        // Light terminals need the normal (darker) ANSI row, dark ones the bright row.
        let a = |bright: usize| if t.is_dark_term { t.ansi[bright] } else { t.ansi[bright - 8] };
        let saturation = |c: Color32| {
            let mx = c.r().max(c.g()).max(c.b()) as f32;
            let mn = c.r().min(c.g()).min(c.b()) as f32;
            if mx == 0.0 { 0.0 } else { (mx - mn) / mx }
        };
        // Brand colours make themes recognisable; neutral accents (Mono Ice) fall back to ANSI.
        let pick = |brand: Color32, fallback: Color32| {
            if saturation(brand) > 0.35 { brand } else { fallback }
        };
        Self {
            fg: t.term_fg,
            comment: mix(t.term_muted, t.bg_terminal, 0.15),
            string: a(10),
            number: a(11),
            keyword: pick(t.accent, a(13)),
            func: a(12),
            ty: pick(t.accent_secondary, a(14)),
            key: a(12),
            punct: mix(t.term_fg, t.term_muted, 0.55),
            heading: a(11),
            err: t.status_err,
            warn: t.status_warn,
            ok: t.status_ok,
        }
    }
}

struct Runs<'a> {
    text: &'a str,
    sections: Vec<LayoutSection>,
    font: FontId,
}

impl<'a> Runs<'a> {
    fn push(&mut self, start: usize, end: usize, color: Color32) {
        if end <= start {
            return;
        }
        if let Some(last) = self.sections.last_mut()
            && last.format.color == color
            && last.byte_range.end.0 == start
        {
            last.byte_range.end = egui::text::ByteIndex(end);
            return;
        }
        self.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: egui::text::ByteIndex(start)..egui::text::ByteIndex(end),
            format: TextFormat::simple(self.font.clone(), color),
        });
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_ident_part(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// Build a coloured `LayoutJob` for `text`.
pub fn highlight(
    text: &str,
    lang: &Lang,
    pal: &Palette,
    font: FontId,
    wrap_width: f32,
) -> LayoutJob {
    let mut runs = Runs {
        text,
        sections: Vec::with_capacity(text.len() / 6 + 4),
        font: font.clone(),
    };
    match lang.kind {
        Kind::Plain => runs.push(0, text.len(), pal.fg),
        Kind::Markdown => scan_markdown(&mut runs, pal),
        Kind::Log => scan_log(&mut runs, pal),
        Kind::Markup => scan_markup(&mut runs, lang, pal),
        Kind::Code => scan_code(&mut runs, lang, pal),
    }
    if runs.sections.is_empty() {
        runs.push(0, text.len().max(1).min(text.len()), pal.fg);
    }
    let mut job = LayoutJob {
        text: text.to_string(),
        sections: runs.sections,
        ..Default::default()
    };
    job.wrap.max_width = wrap_width;
    // An empty document still needs one section so the cursor has a font height.
    if job.sections.is_empty() {
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: egui::text::ByteIndex(0)..egui::text::ByteIndex(0),
            format: TextFormat::simple(font, pal.fg),
        });
    }
    job
}

// ─────────────────────────────────────────────────────────────────────────────
// syntect engine (Sublime grammars from bat's curated set via `two-face`)
// ─────────────────────────────────────────────────────────────────────────────

/// Files up to this size use syntect; larger ones fall back to the fast built-in scanners.
const SYNTECT_LIMIT: usize = 150_000;

static SYNTAXES: std::sync::LazyLock<syntect::parsing::SyntaxSet> =
    std::sync::LazyLock::new(two_face::syntax::extra_newlines);

fn palette_hash(pal: &Palette) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in [
        pal.fg, pal.comment, pal.string, pal.number, pal.keyword, pal.func, pal.ty, pal.key,
        pal.punct, pal.heading, pal.err, pal.warn, pal.ok,
    ] {
        c.to_array().hash(&mut h);
    }
    h.finish()
}

/// Cached syntect theme keyed by palette colors, avoiding reparsing 17 `ScopeSelectors`
/// on every re-highlight.
static SYNTECT_THEME_CACHE: std::sync::LazyLock<
    parking_lot::Mutex<Option<(u64, std::sync::Arc<syntect::highlighting::Theme>)>>,
> = std::sync::LazyLock::new(|| parking_lot::Mutex::new(None));

fn cached_syntect_theme(pal: &Palette) -> std::sync::Arc<syntect::highlighting::Theme> {
    let key = palette_hash(pal);
    let mut guard = SYNTECT_THEME_CACHE.lock();
    if let Some((cached_key, theme)) = guard.as_ref()
        && *cached_key == key
    {
        return std::sync::Arc::clone(theme);
    }
    let theme = std::sync::Arc::new(syntect_theme(pal));
    *guard = Some((key, std::sync::Arc::clone(&theme)));
    theme
}

/// A syntect theme whose colours come from the app palette, so highlighting follows the
/// selected ams-term theme instead of a bundled one.
fn syntect_theme(pal: &Palette) -> syntect::highlighting::Theme {
    use std::str::FromStr;
    use syntect::highlighting::{Color, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings};
    let c = |c: Color32| Color { r: c.r(), g: c.g(), b: c.b(), a: 255 };
    let rule = |scopes: &str, color: Color32| ThemeItem {
        scope: ScopeSelectors::from_str(scopes).expect("valid scope selector"),
        style: StyleModifier { foreground: Some(c(color)), ..Default::default() },
    };
    Theme {
        name: None,
        author: None,
        settings: ThemeSettings { foreground: Some(c(pal.fg)), ..Default::default() },
        scopes: vec![
            rule("comment, punctuation.definition.comment", pal.comment),
            rule("string, punctuation.definition.string", pal.string),
            rule("constant.numeric, constant.language, constant.character, constant.other", pal.number),
            rule("keyword, storage, keyword.control, entity.name.tag", pal.keyword),
            rule("keyword.operator, punctuation", pal.punct),
            rule("punctuation.definition.string, punctuation.definition.comment", pal.string),
            rule("entity.name.function, support.function, meta.function-call variable.function", pal.func),
            rule("entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, entity.name.namespace, support.type, support.class, entity.other.inherited-class", pal.ty),
            rule("variable.language, variable.other.constant", pal.number),
            rule("entity.other.attribute-name, support.type.property-name, meta.mapping.key, entity.name.label", pal.key),
            rule("markup.heading, entity.name.section", pal.heading),
            rule("markup.raw, markup.inline.raw", pal.string),
            rule("markup.underline.link, string.other.link", pal.func),
            rule("markup.list punctuation.definition.list, markup.bold, markup.italic", pal.keyword),
            rule("markup.inserted", pal.ok),
            rule("markup.deleted, markup.error, invalid", pal.err),
            rule("markup.warning, markup.changed", pal.warn),
        ],
    }
}

/// The syntect grammar for this file, if there is a real one (never "Plain Text").
fn syntect_syntax(
    file_name: &str,
    lang: &Lang,
    forced: bool,
    text: &str,
) -> Option<&'static syntect::parsing::SyntaxReference> {
    let set = &*SYNTAXES;
    let lower = file_name.to_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or(&lower);
    let found = if forced {
        lang.exts.first().and_then(|e| set.find_syntax_by_extension(e))
    } else {
        set.find_syntax_by_extension(file_name)
            .or_else(|| set.find_syntax_by_extension(ext))
            .or_else(|| {
                text.lines().next().and_then(|first| set.find_syntax_by_first_line(first))
            })
    };
    found.filter(|sx| sx.name != "Plain Text")
}

/// Highlights a document: syntect for recognised languages, the built-in scanners otherwise
/// (logs, generic fallback, very large files). `cache` makes re-highlighting after an edit
/// incremental.
#[allow(clippy::too_many_arguments)]
pub fn highlight_doc(
    cache: &mut Option<SyntectCache>,
    text: &str,
    file_name: &str,
    lang: &Lang,
    forced: bool,
    pal: &Palette,
    font: FontId,
    wrap_width: f32,
) -> LayoutJob {
    let builtin_only = matches!(lang.kind, Kind::Log | Kind::Plain);
    if !builtin_only
        && text.len() <= SYNTECT_LIMIT
        && let Some(sx) = syntect_syntax(file_name, lang, forced, text)
    {
        let c = syntect_update(cache, text, sx, pal);
        return syntect_job(c, text, pal, font, wrap_width);
    }
    if matches!(lang.kind, Kind::Log) && text.len() > LIGHT_LOG_BYTES {
        let c = cache.get_or_insert_with(SyntectCache::empty);
        return highlight_log_light_inc(&mut c.light, text, pal, font, wrap_width);
    }
    *cache = None;
    highlight(text, lang, pal, font, wrap_width)
}

/// Logs bigger than this get the lighter colouring below: the text layout cost grows with the
/// number of colour runs, and every keystroke in a big window pays it again.
pub const LIGHT_LOG_BYTES: usize = 96 * 1024;

/// Log colouring with far fewer colour runs (timestamps, `[tags]`, levels, `key=value` and
/// level words; punctuation and quoted strings stay plain), so typing in a big log stays snappy.
#[cfg(test)]
pub fn highlight_log_light(text: &str, pal: &Palette, font: FontId, wrap_width: f32) -> LayoutJob {
    let mut runs = Runs { text, sections: Vec::with_capacity(text.len() / 24 + 4), font: font.clone() };
    scan_log_light(&mut runs, pal);
    let mut job = LayoutJob { text: text.to_string(), sections: runs.sections, ..Default::default() };
    job.wrap.max_width = wrap_width;
    if job.sections.is_empty() {
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: egui::text::ByteIndex(0)..egui::text::ByteIndex(text.len()),
            format: TextFormat::simple(font, pal.fg),
        });
    }
    job
}

/// The last light-coloured text and its runs, so an edit only re-scans the lines it touches.
pub struct LightCache {
    text: String,
    sections: Vec<LayoutSection>,
    font: FontId,
    pal: u64,
}

fn pal_key(pal: &Palette) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in [
        pal.fg, pal.comment, pal.string, pal.number, pal.keyword, pal.func, pal.ty, pal.key,
        pal.punct, pal.heading, pal.err, pal.warn, pal.ok,
    ] {
        c.to_array().hash(&mut h);
    }
    h.finish()
}

fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let m = a.len().min(b.len());
    let mut i = 0;
    while i + 64 <= m && a[i..i + 64] == b[i..i + 64] {
        i += 64;
    }
    while i < m && a[i] == b[i] {
        i += 1;
    }
    i
}

fn common_suffix(a: &[u8], b: &[u8], max: usize) -> usize {
    let m = a.len().min(b.len()).min(max);
    let mut i = 0;
    while i + 64 <= m && a[a.len() - i - 64..a.len() - i] == b[b.len() - i - 64..b.len() - i] {
        i += 64;
    }
    while i < m && a[a.len() - 1 - i] == b[b.len() - 1 - i] {
        i += 1;
    }
    i
}

/// Same result as [`highlight_log_light`], but re-scans only the lines around the edit when
/// `cache` holds the previous version of the text (typing costs the edited line, not the window).
pub fn highlight_log_light_inc(
    cache: &mut Option<LightCache>,
    text: &str,
    pal: &Palette,
    font: FontId,
    wrap_width: f32,
) -> LayoutJob {
    let pk = pal_key(pal);
    let mk = |text: &str, sections: Vec<LayoutSection>| {
        let mut job = LayoutJob { text: text.to_string(), sections, ..Default::default() };
        job.wrap.max_width = wrap_width;
        job
    };
    let sections = match cache.take() {
        Some(old) if old.pal == pk && old.font == font && !old.sections.is_empty() => {
            if old.text == text {
                old.sections
            } else {
                let (ob, nb) = (old.text.as_bytes(), text.as_bytes());
                let p = common_prefix(ob, nb);
                let suf = common_suffix(ob, nb, ob.len().min(nb.len()) - p);
                // Widen to whole lines: runs never cross a newline except by merging.
                let start = nb[..p].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
                let new_edit_end = nb.len() - suf;
                let end = nb[new_edit_end..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .map_or(nb.len(), |i| new_edit_end + i + 1);
                let old_end = (end as isize - (nb.len() as isize - ob.len() as isize)) as usize;
                let delta = nb.len() as isize - ob.len() as isize;
                let mut runs = Runs { text, sections: Vec::with_capacity(old.sections.len() + 8), font: font.clone() };
                // Untouched runs before the edited lines (a straddling one is cut at `start`).
                for sec in &old.sections {
                    if sec.byte_range.start.0 >= start {
                        break;
                    }
                    let e = sec.byte_range.end.0.min(start);
                    runs.push(sec.byte_range.start.0, e, sec.format.color);
                }
                scan_log_light_range(&mut runs, pal, start, end);
                // Untouched runs after them, moved by the edit's size.
                for sec in old.sections.iter().filter(|s| s.byte_range.end.0 > old_end) {
                    let a = sec.byte_range.start.0.max(old_end);
                    let b = sec.byte_range.end.0;
                    runs.push((a as isize + delta) as usize, (b as isize + delta) as usize, sec.format.color);
                }
                runs.sections
            }
        }
        _ => {
            let mut runs = Runs { text, sections: Vec::with_capacity(text.len() / 24 + 4), font: font.clone() };
            scan_log_light(&mut runs, pal);
            runs.sections
        }
    };
    let mut sections = sections;
    if sections.is_empty() {
        sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: egui::text::ByteIndex(0)..egui::text::ByteIndex(text.len()),
            format: TextFormat::simple(font.clone(), pal.fg),
        });
    }
    let job = mk(text, sections.clone());
    *cache = Some(LightCache { text: text.to_string(), sections, font, pal: pk });
    job
}

fn scan_log_light(runs: &mut Runs, pal: &Palette) {
    let n = runs.text.len();
    scan_log_light_range(runs, pal, 0, n);
}

fn scan_log_light_range(runs: &mut Runs, pal: &Palette, from: usize, to: usize) {
    let text = runs.text;
    let bytes = text.as_bytes();
    let n = to;
    let mut i = from;
    while i < n {
        let b = bytes[i];
        if let Some(e) = log_timestamp_end(bytes, i) {
            runs.push(i, e, pal.comment);
            i = e;
            continue;
        }
        if b == b'[' {
            let limit = (i + 48).min(n);
            if let Some(off) = bytes[i + 1..limit].iter().position(|&c| c == b']' || c == b'\n')
                && bytes[i + 1 + off] == b']'
            {
                let e = i + 1 + off + 1;
                let color = log_word_color(text[i + 1..e - 1].trim(), pal).unwrap_or(pal.ty);
                runs.push(i, e, color);
                i = e;
                continue;
            }
        }
        if is_log_token_byte(b) {
            let s = i;
            while i < n && is_log_token_byte(bytes[i]) {
                i += 1;
            }
            let tok = &text[s..i];
            match log_word_color(tok, pal) {
                Some(c) => runs.push(s, i, c),
                None => runs.push(s, i, pal.fg),
            }
            continue;
        }
        // Whitespace, punctuation, anything else: plain, merged into the neighbouring run.
        let mut e = i + 1;
        while e < n && (bytes[e] & 0xC0) == 0x80 {
            e += 1;
        }
        runs.push(i, e, pal.fg);
        i = e;
    }
}

/// Lines between parser checkpoints.
const CP_STEP: usize = 32;

type Checkpoint = (usize, syntect::parsing::ParseState, syntect::highlighting::HighlightState);

/// Per-document highlighting state, so an edit only re-parses the lines it can affect.
pub struct SyntectCache {
    light: Option<LightCache>,
    key: u64,
    text: String,
    /// Colour runs per line: (byte length, rgb).
    lines: Vec<Vec<(u32, [u8; 3])>>,
    /// Parser + highlighter state *before* line `idx`; sorted, first entry is line 0.
    cps: Vec<Checkpoint>,
}

impl SyntectCache {
    fn empty() -> Self {
        SyntectCache { light: None, key: 0, text: String::new(), lines: Vec::new(), cps: Vec::new() }
    }
}

fn syntect_key(syntax: &syntect::parsing::SyntaxReference, pal: &Palette) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    syntax.name.hash(&mut h);
    for c in [
        pal.fg, pal.comment, pal.string, pal.number, pal.keyword, pal.func, pal.ty, pal.key,
        pal.punct, pal.heading, pal.err, pal.warn, pal.ok,
    ] {
        c.to_array().hash(&mut h);
    }
    h.finish()
}

fn syntect_update<'a>(
    cache: &'a mut Option<SyntectCache>,
    text: &str,
    syntax: &syntect::parsing::SyntaxReference,
    pal: &Palette,
) -> &'a SyntectCache {
    use syntect::highlighting::{HighlightIterator, HighlightState, Highlighter};
    use syntect::parsing::{ParseState, ScopeStack};

    let key = syntect_key(syntax, pal);
    let theme = cached_syntect_theme(pal);
    let hl = Highlighter::new(&theme);
    let new_lines: Vec<&str> = text.split_inclusive('\n').collect();
    let n = new_lines.len();

    let old = cache.take().filter(|o| o.key == key);
    // First differing line and length of the identical tail.
    let (first_diff, same_tail, old_n) = match &old {
        Some(o) => {
            let old_lines: Vec<&str> = o.text.split_inclusive('\n').collect();
            let m = old_lines.len();
            let common = n.min(m);
            let mut d = 0;
            while d < common && new_lines[d] == old_lines[d] {
                d += 1;
            }
            let mut t = 0;
            while t < common - d && new_lines[n - 1 - t] == old_lines[m - 1 - t] {
                t += 1;
            }
            (d, t, m)
        }
        None => (0, 0, 0),
    };
    if let Some(o) = old.as_ref()
        && first_diff == n
        && n == old_n
        && o.text.len() == text.len()
    {
        *cache = old;
        return cache.as_ref().unwrap();
    }

    // Resume from the closest checkpoint at or before the first change.
    let (mut lines, mut cps, old_runs, tail_cps, start) = match old {
        Some(mut o) => {
            let pos = o.cps.partition_point(|c| c.0 <= first_diff).saturating_sub(1);
            let tail = o.cps.split_off(pos + 1);
            let start = o.cps[pos].0;
            let lines = o.lines[..start].to_vec();
            (lines, o.cps, o.lines, tail, start)
        }
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), 0),
    };
    if cps.is_empty() {
        cps.push((
            0,
            ParseState::new(syntax),
            HighlightState::new(&hl, ScopeStack::new()),
        ));
    }
    let (_, mut parse, mut hstate) = cps.last().cloned().unwrap();

    let delta = n as isize - old_n as isize;
    let sync_from = n - same_tail;
    let mut i = start;
    while i < n {
        if i > start && i % CP_STEP == 0 {
            cps.push((i, parse.clone(), hstate.clone()));
        }
        // Back in unchanged territory with the same parser state: the rest is already known.
        if i >= sync_from && i > start && !tail_cps.is_empty() {
            let j = (i as isize - delta) as usize;
            if let Ok(k) = tail_cps.binary_search_by_key(&j, |c| c.0)
                && tail_cps[k].1 == parse
                && tail_cps[k].2 == hstate
            {
                lines.extend_from_slice(&old_runs[j..]);
                for (idx, p, h) in tail_cps.into_iter().skip(k) {
                    cps.push(((idx as isize + delta) as usize, p, h));
                }
                break;
            }
        }
        let line = new_lines[i];
        let mut runs: Vec<(u32, [u8; 3])> = Vec::new();
        match parse.parse_line(line, &SYNTAXES) {
            Ok(ops) => {
                for (style, piece) in HighlightIterator::new(&mut hstate, &ops, line, &hl) {
                    let f = style.foreground;
                    runs.push((piece.len() as u32, [f.r, f.g, f.b]));
                }
            }
            Err(_) => runs.push((line.len() as u32, [pal.fg.r(), pal.fg.g(), pal.fg.b()])),
        }
        lines.push(runs);
        i += 1;
    }

    *cache = Some(SyntectCache { light: None, key, text: text.to_string(), lines, cps });
    cache.as_ref().unwrap()
}

fn syntect_job(
    c: &SyntectCache,
    text: &str,
    pal: &Palette,
    font: FontId,
    wrap_width: f32,
) -> LayoutJob {
    let mut runs = Runs { text, sections: Vec::with_capacity(c.lines.len() * 3 + 4), font: font.clone() };
    let mut at = 0usize;
    for line in &c.lines {
        for (len, rgb) in line {
            runs.push(at, at + *len as usize, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
            at += *len as usize;
        }
    }
    let mut job = LayoutJob { text: text.to_string(), sections: runs.sections, ..Default::default() };
    job.wrap.max_width = wrap_width;
    if job.sections.is_empty() {
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: egui::text::ByteIndex(0)..egui::text::ByteIndex(0),
            format: TextFormat::simple(font, pal.fg),
        });
    }
    job
}

/// Single-colour job for very large files.
pub fn plain_job(text: &str, pal: &Palette, font: FontId, wrap_width: f32) -> LayoutJob {
    let mut job = LayoutJob::single_section(text.to_string(), TextFormat::simple(font, pal.fg));
    job.wrap.max_width = wrap_width;
    job
}

fn starts_with_at(bytes: &[u8], i: usize, pat: &str) -> bool {
    bytes.len() >= i + pat.len() && &bytes[i..i + pat.len()] == pat.as_bytes()
}

fn line_end(bytes: &[u8], i: usize) -> usize {
    bytes[i..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|p| i + p)
        .unwrap_or(bytes.len())
}

fn find_from(bytes: &[u8], i: usize, pat: &str) -> Option<usize> {
    let p = pat.as_bytes();
    if p.is_empty() || bytes.len() < p.len() {
        return None;
    }
    (i..=bytes.len() - p.len()).find(|&k| &bytes[k..k + p.len()] == p)
}

fn scan_code(runs: &mut Runs, lang: &Lang, pal: &Palette) {
    let text = runs.text;
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    let mut line_start = true;

    while i < n {
        let b = bytes[i];

        if b == b'\n' {
            runs.push(i, i + 1, pal.fg);
            i += 1;
            line_start = true;
            continue;
        }
        if b == b' ' || b == b'\t' || b == b'\r' {
            let s = i;
            while i < n && matches!(bytes[i], b' ' | b'\t' | b'\r') {
                i += 1;
            }
            runs.push(s, i, pal.fg);
            continue;
        }

        let at_line_start = line_start;
        line_start = false;

        // line comments
        if let Some(_p) = lang.line_comment.iter().find(|p| starts_with_at(bytes, i, p)) {
            let e = line_end(bytes, i);
            runs.push(i, e, pal.comment);
            i = e;
            continue;
        }
        // block comments
        if let Some((open, close)) = lang.block
            && starts_with_at(bytes, i, open)
        {
            let e = find_from(bytes, i + open.len(), close)
                .map(|p| p + close.len())
                .unwrap_or(n);
            runs.push(i, e, pal.comment);
            i = e;
            continue;
        }
        // INI / TOML [section]
        if lang.ini_sections && at_line_start && b == b'[' {
            let e = line_end(bytes, i);
            runs.push(i, e, pal.ty);
            i = e;
            continue;
        }
        // strings
        if lang.quotes.contains(&b) {
            let q = b;
            let s = i;
            if lang.triple && i + 2 < n && bytes[i + 1] == q && bytes[i + 2] == q {
                let pat: String = std::iter::repeat_n(q as char, 3).collect();
                let e = find_from(bytes, i + 3, &pat).map(|p| p + 3).unwrap_or(n);
                runs.push(s, e, pal.string);
                i = e;
                continue;
            }
            i += 1;
            while i < n {
                let c = bytes[i];
                if c == b'\\' {
                    i = (i + 2).min(n);
                    continue;
                }
                if c == q {
                    i += 1;
                    break;
                }
                if c == b'\n' && q != b'`' {
                    break;
                }
                i += 1;
            }
            let mut color = pal.string;
            if lang.key_style == KeyStyle::Colon {
                let mut k = i;
                while k < n && matches!(bytes[k], b' ' | b'\t') {
                    k += 1;
                }
                if k < n && bytes[k] == b':' {
                    color = pal.key;
                }
            }
            runs.push(s, i, color);
            continue;
        }
        // numbers
        if b.is_ascii_digit() {
            let s = i;
            while i < n && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_')) {
                i += 1;
            }
            runs.push(s, i, pal.number);
            continue;
        }
        // $variables
        if lang.dollar_vars && b == b'$' {
            let s = i;
            i += 1;
            if i < n && bytes[i] == b'{' {
                i = find_from(bytes, i, "}").map(|p| p + 1).unwrap_or(n);
            } else {
                while i < n && is_ident_part(bytes[i]) {
                    i += 1;
                }
                if i == s + 1 && i < n && matches!(bytes[i], b'@' | b'?' | b'#' | b'!' | b'$') {
                    i += 1;
                }
            }
            runs.push(s, i, pal.number);
            continue;
        }
        // identifiers / keywords
        if is_ident_start(b) || (lang.key_style != KeyStyle::None && b == b'-') {
            let s = i;
            i += 1;
            while i < n
                && (is_ident_part(bytes[i])
                    || (matches!(bytes[i], b'-' | b'.') && lang.key_style != KeyStyle::None))
            {
                i += 1;
            }
            let word = &text[s..i];
            let mut k = i;
            while k < n && matches!(bytes[k], b' ' | b'\t') {
                k += 1;
            }
            let next = bytes.get(k).copied();
            let is_kw = if lang.ci {
                lang.keywords.iter().any(|w| w.eq_ignore_ascii_case(word))
            } else {
                lang.keywords.contains(&word)
            };
            let color = if is_kw {
                pal.keyword
            } else if lang.literals.contains(&word) {
                pal.number
            } else if (lang.key_style == KeyStyle::Colon && next == Some(b':'))
                || (lang.key_style == KeyStyle::Eq && next == Some(b'='))
            {
                pal.key
            } else if next == Some(b'(') {
                pal.func
            } else if word.as_bytes()[0].is_ascii_uppercase() && word.len() > 1 {
                pal.ty
            } else {
                pal.fg
            };
            runs.push(s, i, color);
            continue;
        }
        // punctuation (advance one UTF-8 char)
        let mut e = i + 1;
        while e < n && (bytes[e] & 0xC0) == 0x80 {
            e += 1;
        }
        runs.push(i, e, pal.punct);
        i = e;
    }
}

/// Colours the parts of a log line people scan for: time, level, key=value, paths, numbers.
fn scan_log(runs: &mut Runs, pal: &Palette) {
    let text = runs.text;
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        let b = bytes[i];
        if b == b'\n' || b == b' ' || b == b'\t' || b == b'\r' {
            let s = i;
            while i < n && matches!(bytes[i], b'\n' | b' ' | b'\t' | b'\r') {
                i += 1;
            }
            runs.push(s, i, pal.fg);
            continue;
        }
        if let Some(e) = log_timestamp_end(bytes, i) {
            runs.push(i, e, pal.comment);
            i = e;
            continue;
        }
        // [tag] / [LEVEL]
        if b == b'[' {
            let limit = (i + 48).min(n);
            if let Some(off) = bytes[i + 1..limit].iter().position(|&c| c == b']' || c == b'\n')
                && bytes[i + 1 + off] == b']'
            {
                let e = i + 1 + off + 1;
                let color = log_word_color(text[i + 1..e - 1].trim(), pal).unwrap_or(pal.ty);
                runs.push(i, e, color);
                i = e;
                continue;
            }
        }
        // "quoted"
        if b == b'"' || (b == b'\'' && (i == 0 || !is_ident_part(bytes[i - 1]))) {
            let q = b;
            let mut k = i + 1;
            while k < n && bytes[k] != q && bytes[k] != b'\n' {
                if bytes[k] == b'\\' {
                    k += 1;
                }
                k += 1;
            }
            if k < n && bytes[k] == q {
                runs.push(i, k + 1, pal.string);
                i = k + 1;
                continue;
            }
        }
        if is_log_token_byte(b) {
            let s = i;
            while i < n && is_log_token_byte(bytes[i]) {
                i += 1;
            }
            let tok = &text[s..i];
            if let Some((k, v)) = tok.split_once('=')
                && !k.is_empty()
                && k.bytes().all(|c| is_ident_part(c) || matches!(c, b'.' | b'-'))
            {
                let eq = s + k.len();
                runs.push(s, eq, pal.key);
                runs.push(eq, eq + 1, pal.punct);
                runs.push(eq + 1, i, log_word_color(v, pal).unwrap_or(pal.fg));
            } else {
                runs.push(s, i, log_word_color(tok, pal).unwrap_or(pal.fg));
            }
            continue;
        }
        let mut e = i + 1;
        while e < n && (bytes[e] & 0xC0) == 0x80 {
            e += 1;
        }
        runs.push(i, e, pal.punct);
        i = e;
    }
}

fn is_log_token_byte(b: u8) -> bool {
    is_ident_part(b) || matches!(b, b'-' | b'.' | b'/' | b'\\' | b':' | b'@' | b'%' | b'=' | b'~' | b'+')
}

/// `2026-12-13 02:10:06(.123)(Z)` or `02:10:06(.123)` starting at `i`.
fn log_timestamp_end(b: &[u8], i: usize) -> Option<usize> {
    let d = |k: usize| b.get(k).is_some_and(|c| c.is_ascii_digit());
    let time_at = |k: usize| {
        (d(k) && d(k + 1) && b.get(k + 2) == Some(&b':') && d(k + 3) && d(k + 4)
            && b.get(k + 5) == Some(&b':') && d(k + 6) && d(k + 7))
            .then_some(k + 8)
    };
    let mut end;
    if i > 0 && is_ident_part(b[i - 1]) {
        return None;
    }
    if d(i) && d(i + 1) && d(i + 2) && d(i + 3) && b.get(i + 4) == Some(&b'-')
        && d(i + 5) && d(i + 6) && b.get(i + 7) == Some(&b'-') && d(i + 8) && d(i + 9)
    {
        end = i + 10;
        if matches!(b.get(end), Some(b' ') | Some(b'T'))
            && let Some(t) = time_at(end + 1)
        {
            end = t;
        } else {
            return Some(end);
        }
    } else {
        end = time_at(i)?;
    }
    if b.get(end) == Some(&b'.') || b.get(end) == Some(&b',') {
        let mut k = end + 1;
        while d(k) {
            k += 1;
        }
        if k > end + 1 {
            end = k;
        }
    }
    if b.get(end) == Some(&b'Z') {
        end += 1;
    }
    Some(end)
}

fn log_word_color(word: &str, pal: &Palette) -> Option<Color32> {
    let w = word.trim_end_matches([':', ',', '.', ';']);
    if w.is_empty() {
        return None;
    }
    let up = w.to_ascii_uppercase();
    match up.as_str() {
        "ERROR" | "ERR" | "FATAL" | "CRITICAL" | "CRIT" | "PANIC" | "SEVERE" | "FAIL" | "FAILED"
        | "FAILURE" | "EXCEPTION" | "TRACEBACK" | "KILLED" | "ABORT" | "ABORTED" | "DENIED"
        | "REFUSED" | "TIMEOUT" | "OOM" => return Some(pal.err),
        "WARN" | "WARNING" | "DEPRECATED" | "RETRY" | "RETRYING" | "STOPPED" | "SKIPPED" => {
            return Some(pal.warn)
        }
        "INFO" | "NOTICE" => return Some(pal.func),
        "DEBUG" | "TRACE" | "VERBOSE" => return Some(pal.comment),
        "OK" | "SUCCESS" | "SUCCEEDED" | "DONE" | "FINISHED" | "PASSED" | "STARTED" | "READY"
        | "COMPLETE" | "COMPLETED" | "CONNECTED" => return Some(pal.ok),
        "TRUE" | "FALSE" | "NULL" | "NONE" => return Some(pal.number),
        _ => {}
    }
    let b = w.as_bytes();
    if w.contains("://") {
        return Some(pal.func);
    }
    if b[0] == b'/' || w.starts_with("~/") || w.starts_with("./") || w.starts_with("../")
        || (b.len() > 2 && b[1] == b':' && b[2] == b'\\' && b[0].is_ascii_alphabetic())
    {
        return Some(pal.string);
    }
    if b[0].is_ascii_digit() || (b[0] == b'-' && b.len() > 1 && b[1].is_ascii_digit()) {
        return Some(pal.number);
    }
    None
}

fn scan_markdown(runs: &mut Runs, pal: &Palette) {
    let text = runs.text;
    let mut in_fence = false;
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let end = pos + line.len();
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            runs.push(pos, end, pal.comment);
        } else if in_fence {
            runs.push(pos, end, pal.string);
        } else if trimmed.starts_with('#') {
            runs.push(pos, end, pal.heading);
        } else if trimmed.starts_with('>') {
            runs.push(pos, end, pal.comment);
        } else {
            let mut cur = pos;
            if let Some(rest) = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .or_else(|| trimmed.strip_prefix("+ "))
            {
                let marker_end = pos + indent + 1;
                runs.push(pos, pos + indent, pal.fg);
                runs.push(pos + indent, marker_end, pal.keyword);
                cur = marker_end;
                let _ = rest;
            }
            // inline `code`
            let bytes = line.as_bytes();
            let mut k = cur - pos;
            let mut seg = k;
            while k < bytes.len() {
                if bytes[k] == b'`' {
                    if let Some(c) = line[k + 1..].find('`') {
                        runs.push(pos + seg, pos + k, pal.fg);
                        runs.push(pos + k, pos + k + c + 2, pal.string);
                        k += c + 2;
                        seg = k;
                        continue;
                    }
                }
                k += 1;
            }
            runs.push(pos + seg, end, pal.fg);
        }
        pos = end;
    }
}

fn scan_markup(runs: &mut Runs, lang: &Lang, pal: &Palette) {
    let text = runs.text;
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        if bytes[i] != b'<' {
            let s = i;
            while i < n && bytes[i] != b'<' {
                i += 1;
            }
            runs.push(s, i, pal.fg);
            continue;
        }
        if let Some((open, close)) = lang.block
            && starts_with_at(bytes, i, open)
        {
            let e = find_from(bytes, i + open.len(), close)
                .map(|p| p + close.len())
                .unwrap_or(n);
            runs.push(i, e, pal.comment);
            i = e;
            continue;
        }
        // tag
        runs.push(i, i + 1, pal.punct);
        i += 1;
        if i < n && matches!(bytes[i], b'/' | b'!' | b'?') {
            runs.push(i, i + 1, pal.punct);
            i += 1;
        }
        let s = i;
        while i < n && (is_ident_part(bytes[i]) || matches!(bytes[i], b':' | b'-' | b'.')) {
            i += 1;
        }
        runs.push(s, i, pal.keyword);
        while i < n && bytes[i] != b'>' {
            let c = bytes[i];
            if c == b'"' || c == b'\'' {
                let s = i;
                i += 1;
                while i < n && bytes[i] != c {
                    i += 1;
                }
                i = (i + 1).min(n);
                runs.push(s, i, pal.string);
            } else if is_ident_start(c) {
                let s = i;
                while i < n && (is_ident_part(bytes[i]) || matches!(bytes[i], b':' | b'-' | b'.')) {
                    i += 1;
                }
                runs.push(s, i, pal.ty);
            } else {
                let s = i;
                i += 1;
                while i < n && (bytes[i] & 0xC0) == 0x80 {
                    i += 1;
                }
                runs.push(s, i, pal.punct);
            }
        }
        if i < n {
            runs.push(i, i + 1, pal.punct);
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn light_log_colouring_is_lossless_and_much_coarser() {
        let pal = Palette::from_theme(&crate::theme::AppTheme::from_name(ams_core::ThemeName::default()));
        let line = "[17/12/2026 02:32:37][ERROR][es.x.Y] failed (id=IO-00, intValue=0, status=1) {a=b, c=d}\n";
        let text = line.repeat(200);
        let font = egui::FontId::monospace(13.0);
        let light = highlight_log_light(&text, &pal, font.clone(), f32::INFINITY);
        let full = highlight(&text, &LANGS.iter().find(|l| l.id == "log").unwrap_or(&LANGS[0]), &pal, font, f32::INFINITY);
        assert_eq!(light.text, text);
        let covered: usize = light.sections.iter().map(|s| s.byte_range.end.0 - s.byte_range.start.0).sum();
        assert_eq!(covered, text.len(), "every byte must belong to exactly one run");
        assert!(light.sections.len() * 2 < full.sections.len(), "{} vs {}", light.sections.len(), full.sections.len());
    }

    use super::*;

    #[test]
    fn incremental_light_log_equals_a_full_scan() {
        let pal = Palette::from_theme(&crate::theme::AppTheme::from_name(ams_core::ThemeName::default()));
        let font = egui::FontId::monospace(13.0);
        let line = "[17/12/2026 02:32:37][ERROR][es.x.Y] failed (id=IO-00, intValue=0, status=1) {a=b, c=d}\n";
        let mut text = line.repeat(40);
        let mut cache = None;
        let sig = |j: &LayoutJob| j.sections.iter().map(|s| (s.byte_range.start.0, s.byte_range.end.0, s.format.color)).collect::<Vec<_>>();
        highlight_log_light_inc(&mut cache, &text, &pal, font.clone(), f32::INFINITY);
        // A mix of edits: typing, deleting, adding/removing lines, the very start and end.
        let edits: [(usize, usize, &str); 9] = [
            (500, 500, "x"),
            (501, 501, "[WARN]"),
            (10, 14, ""),
            (0, 0, "hello\n"),
            (700, 700, "\n\n"),
            (900, 1500, ""),
            (0, 3, "[ERROR] "),
            (usize::MAX, usize::MAX, "tail without newline"),
            (usize::MAX - 1, usize::MAX - 1, "é ünï"),
        ];
        for (a, b, ins) in edits {
            let a = a.min(text.len());
            let b = b.min(text.len());
            let (a, b) = if a == usize::MAX - 1 { (text.len(), text.len()) } else { (a, b) };
            let (a, b) = (text.floor_char_boundary(a), text.floor_char_boundary(b));
            text.replace_range(a..b, ins);
            let inc = highlight_log_light_inc(&mut cache, &text, &pal, font.clone(), f32::INFINITY);
            let full = highlight_log_light(&text, &pal, font.clone(), f32::INFINITY);
            assert_eq!(inc.text, full.text);
            assert_eq!(sig(&inc), sig(&full), "after edit {a}..{b} -> {ins:?}");
        }
    }

    fn pal() -> Palette {
        let c = |v: u8| Color32::from_rgb(v, v, v);
        Palette {
            fg: c(1),
            comment: c(2),
            string: c(3),
            number: c(4),
            keyword: c(5),
            func: c(6),
            ty: c(7),
            key: c(8),
            punct: c(9),
            heading: c(10),
            err: c(11),
            warn: c(12),
            ok: c(13),
        }
    }

    #[test]
    fn detects_languages() {
        assert_eq!(detect("main.rs", "auto", "").id, "rust");
        assert_eq!(detect("Dockerfile", "auto", "").id, "dockerfile");
        assert_eq!(detect("nginx.conf", "auto", "").id, "nginx");
        assert_eq!(detect("a.yaml", "auto", "").id, "yaml");
        assert_eq!(detect("a.txt", "python", "").id, "python");
        assert_eq!(detect("a.txt", "auto", "hello").id, "plain");
    }

    #[test]
    fn unknown_files_are_sniffed_then_fall_back_to_generic() {
        assert_eq!(detect("run", "auto", "#!/usr/bin/env python3\nprint(1)").id, "python");
        assert_eq!(detect("deploy", "auto", "#!/bin/bash\nset -e").id, "shell");
        assert_eq!(detect("data.xyz", "auto", "{\"a\": 1}").id, "json");
        assert_eq!(detect("page", "auto", "<?xml version=\"1.0\"?><a/>").id, "html");
        assert_eq!(detect("x.cfg2", "auto", "name: a\nport: 80\ntags:\n  - b\n").id, "yaml");
        assert_eq!(detect("x.cfg2", "auto", "[main]\nkey=1\n").id, "ini");
        assert_eq!(detect("weird.xyz", "auto", "foo bar baz(1) // hi").id, "generic");
        assert_eq!(detect("empty.xyz", "auto", "").id, "generic");
    }

    fn colour_of(job: &LayoutJob, src: &str, needle: &str) -> Color32 {
        let at = src.find(needle).unwrap_or_else(|| panic!("{needle} not in sample"));
        job.sections
            .iter()
            .find(|s| s.byte_range.start.0 <= at && at < s.byte_range.end.0)
            .unwrap()
            .format
            .color
    }

    fn doc_job(src: &str, file: &str) -> LayoutJob {
        let lang = detect(file, "auto", src);
        highlight_doc(&mut None, src, file, lang, false, &pal(), FontId::monospace(13.0), 100.0)
    }

    #[test]
    fn syntect_colours_known_languages_with_app_palette() {
        let p = pal();
        let rs = "// hi\nfn main() {\n    let s = \"x\";\n    run(42);\n}\n";
        let job = doc_job(rs, "main.rs");
        assert_eq!(colour_of(&job, rs, "// hi"), p.comment);
        assert_eq!(colour_of(&job, rs, "fn main"), p.keyword);
        assert_eq!(colour_of(&job, rs, "\"x\""), p.string);
        assert_eq!(colour_of(&job, rs, "42"), p.number);

        // Languages the old scanners lumped together or lacked.
        let ts = "interface A { x: number }\nconst y: string = 'a';\n";
        let job = doc_job(ts, "a.ts");
        assert_eq!(colour_of(&job, ts, "const"), p.keyword);
        assert_eq!(colour_of(&job, ts, "'a'"), p.string);
        let toml = "[package]\nname = \"ams\"\n";
        let job = doc_job(toml, "Cargo.toml");
        assert_eq!(colour_of(&job, toml, "\"ams\""), p.string);
        let docker = "FROM rust:1.80\nRUN cargo build\n";
        assert_ne!(colour_of(&doc_job(docker, "Dockerfile"), docker, "FROM"), p.fg);
    }

    #[test]
    fn syntect_output_covers_text_exactly() {
        for (file, src) in [
            ("a.py", "def f(x):\n    return \"é\" + x  # ñ\n"),
            ("a.json", "{\"a\": [1, 2.5, true], \"b\": null}"),
            ("a.md", "# Title\n- item `code`\n```rs\nfn x(){}\n```"),
            ("a.html", "<div class=\"x\">héy</div><!-- c -->"),
            ("empty.rs", ""),
        ] {
            let job = doc_job(src, file);
            let mut at = 0;
            for sec in &job.sections {
                assert_eq!(sec.byte_range.start.0, at, "gap in {file}");
                at = sec.byte_range.end.0;
            }
            assert_eq!(at, src.len(), "tail in {file}");
        }
    }

    #[test]
    fn incremental_highlighting_matches_a_full_pass_after_random_edits() {
        let base = "/* header */\nfn main() {\n    let a = \"one\";\n    // note\n    run(a, 42);\n}\n\nstruct S { x: u32 }\nimpl S {\n    fn f(&self) -> u32 { self.x }\n}\n";
        let mut text: String = (0..12).map(|_| base).collect();
        let lang = detect("x.rs", "auto", "");
        let sx = syntect_syntax("x.rs", lang, false, &text).unwrap();
        let p = pal();
        let mut cache: Option<SyntectCache> = None;
        syntect_update(&mut cache, &text, sx, &p);
        let mut seed: u64 = 0x9E3779B97F4A7C15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let snippets = ["\"", "/*", "*/", "\n", "fn z() {}\n", "// c\n", "x", "{", "}", "'a", "\"\"\"", "\n\n\n"];
        for step in 0..120 {
            let mut at = (next() as usize) % (text.len() + 1);
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            match next() % 3 {
                0 => text.insert_str(at, snippets[(next() as usize) % snippets.len()]),
                1 => {
                    let mut end = (at + (next() as usize) % 40).min(text.len());
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.replace_range(at..end, "");
                }
                _ => {
                    // single character replacement, the most common real edit
                    let mut end = (at + 1).min(text.len());
                    while !text.is_char_boundary(end) {
                        end += 1;
                    }
                    text.replace_range(at..end, "q");
                }
            }
            syntect_update(&mut cache, &text, sx, &p);
            let mut fresh: Option<SyntectCache> = None;
            syntect_update(&mut fresh, &text, sx, &p);
            assert_eq!(
                cache.as_ref().unwrap().lines,
                fresh.as_ref().unwrap().lines,
                "incremental result diverged at step {step}"
            );
        }
    }

    #[test]
    fn incremental_edit_is_much_cheaper_than_a_full_pass() {
        let mut src = String::new();
        for i in 0..2500 {
            src.push_str(&format!("fn f{i}(a: u32) -> u32 {{ let s = \"x{i}\"; a + {i} }}\n"));
        }
        let lang = detect("big.rs", "auto", "");
        let sx = syntect_syntax("big.rs", lang, false, &src).unwrap();
        let p = pal();
        let mut cache = None;
        let t = std::time::Instant::now();
        syntect_update(&mut cache, &src, sx, &p);
        let full = t.elapsed();
        let edit_at = src.len() / 2;
        src.insert(edit_at, 'x');
        let t = std::time::Instant::now();
        syntect_update(&mut cache, &src, sx, &p);
        let inc = t.elapsed();
        eprintln!("full {full:?}, incremental {inc:?}");
        assert!(inc * 5 < full, "full {full:?} vs incremental {inc:?}");
    }

    #[test]
    fn syntect_is_fast_enough_for_typical_files() {
        let mut src = String::new();
        for i in 0..1900 {
            src.push_str(&format!("fn f{i}(a: u32) -> u32 {{ let s = \"x{i}\"; a + {i} /* c */ }}\n"));
        }
        assert!(src.len() > 100_000 && src.len() < SYNTECT_LIMIT);
        let _warm = doc_job("fn a(){}", "a.rs");
        let t = std::time::Instant::now();
        let job = doc_job(&src, "big.rs");
        let ms = t.elapsed().as_millis();
        eprintln!("syntect {} bytes in {ms} ms", src.len());
        assert!(!job.sections.is_empty());
        // Debug builds are ~10x slower than release, so this is a generous ceiling.
        // Debug builds are ~15x slower and share the CPU with parallel tests.
        let budget = if cfg!(debug_assertions) { 20_000 } else { 1_500 };
        assert!(ms < budget, "took {ms} ms");
    }

    #[test]
    fn syntax_colours_follow_the_selected_theme() {
        use crate::theme::AppTheme;
        let mono = Palette::from_theme(&AppTheme::mono_ice());
        let orange = Palette::from_theme(&AppTheme::signal_orange());
        let paper = Palette::from_theme(&AppTheme::paper_light());
        assert_ne!(mono.keyword, orange.keyword, "brand accent should drive keywords");
        assert_ne!(mono.string, paper.string, "light themes use the darker ANSI row");
        assert_ne!(orange.fg, paper.fg);
    }

    #[test]
    fn log_files_are_coloured() {
        assert_eq!(detect("stop_after_train.log", "auto", "").id, "log");
        let src = "2026-12-13 02:10:06 killed robust_after_mix6\n\
                   2026-12-13 08:56:09 training finished; chain stopped as requested\n\
                   [ERROR] worker=3 path=/srv/a.txt took 4.5s from 10.0.0.1:22 \"x y\"\n";
        let p = pal();
        let job = highlight(src, lang_by_id("log").unwrap(), &p, FontId::monospace(13.0), 100.0);
        let colour_at = |needle: &str| {
            let at = src.find(needle).unwrap();
            job.sections
                .iter()
                .find(|s| s.byte_range.start.0 <= at && at < s.byte_range.end.0)
                .unwrap()
                .format
                .color
        };
        assert_eq!(colour_at("killed"), p.err);
        assert_eq!(colour_at("finished"), p.ok);
        assert_eq!(colour_at("stopped"), p.warn);
        assert_eq!(colour_at("2026-12-13 02"), p.comment);
        assert_eq!(colour_at("[ERROR]"), p.err);
        assert_eq!(colour_at("worker"), p.key);
        assert_eq!(colour_at("/srv/a.txt"), p.string);
        assert_eq!(colour_at("4.5s"), p.number);
        assert_eq!(colour_at("\"x y\""), p.string);
        // contiguous coverage
        let mut at = 0;
        for sec in &job.sections {
            assert_eq!(sec.byte_range.start.0, at);
            at = sec.byte_range.end.0;
        }
        assert_eq!(at, src.len());
    }

    #[test]
    fn generic_highlighter_colours_strings_numbers_and_comments() {
        let src = "name \"x\" 42 # note\nrun(7)";
        let job = highlight(src, lang_by_id("generic").unwrap(), &pal(), FontId::monospace(13.0), 100.0);
        let colours: std::collections::HashSet<_> =
            job.sections.iter().map(|s| s.format.color).collect();
        assert!(colours.len() >= 4, "expected several colours, got {}", colours.len());
    }

    #[test]
    fn sections_cover_text_contiguously() {
        let samples = [
            ("fn main() { let x = \"héllo\"; // ñ\n}\n", "rust"),
            ("{\"a\": [1, 2.5, true], \"b\": null}", "json"),
            ("<div class=\"x\">héy</div><!-- c -->", "html"),
            ("# Title\n- item `code` ünï\n```\nx\n```\n", "markdown"),
            ("[main]\nkey = value # c\n$HOME ${X}\n", "ini"),
        ];
        for (src, id) in samples {
            let job = highlight(src, lang_by_id(id).unwrap(), &pal(), FontId::monospace(13.0), 100.0);
            let mut at = 0;
            for s in &job.sections {
                assert_eq!(s.byte_range.start.0, at, "gap in {id}");
                assert!(src.is_char_boundary(s.byte_range.end.0), "bad boundary in {id}");
                at = s.byte_range.end.0;
            }
            assert_eq!(at, src.len(), "tail in {id}");
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// Mimics a training log: huge tqdm-style lines full of numbers and punctuation.
    fn big_log(bytes: usize) -> String {
        let mut s = String::new();
        let mut i = 0;
        while s.len() < bytes {
            s.push_str(&format!(
                "2026-12-16 11:26:07 [DATA] step {i} loss={:.4} lr=1.2e-5 /home/amstech/ha-model-venv/lib/python3.12/x.py:{i} UserWarning: something\n",
                0.5 + i as f64 * 0.0001
            ));
            let mut bar = String::new();
            for k in 0..60 {
                bar.push_str(&format!(" {k}/1889 [00:38<20:09:22, 38.43s/it]  {}%|{}| ", k % 100, "#".repeat(k % 12)));
            }
            s.push_str(&bar);
            s.push('\n');
            i += 1;
        }
        s
    }

    #[test]
    #[ignore]
    fn where_does_the_time_go_on_a_big_log() {
        let src = big_log(200_000);
        let pal = Palette::from_theme(&crate::theme::AppTheme::mono_ice());
        let font = FontId::monospace(13.0);

        let t = std::time::Instant::now();
        let job = highlight(&src, lang_by_id("log").unwrap(), &pal, font.clone(), 900.0);
        eprintln!("scan_log: {:?}  ({} sections, {} bytes)", t.elapsed(), job.sections.len(), src.len());

        let ctx = egui::Context::default();
        for (label, wrap) in [("wrap on", 900.0_f32), ("wrap off", f32::INFINITY)] {
            let mut job = job.clone();
            job.wrap.max_width = wrap;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let t = std::time::Instant::now();
                let g = ui.fonts_mut(|f| f.layout_job(job.clone()));
                eprintln!("layout ({label}) first: {:?}, rows {}", t.elapsed(), g.rows.len());
                let t = std::time::Instant::now();
                let _ = ui.fonts_mut(|f| f.layout_job(job.clone()));
                eprintln!("layout ({label}) cached call: {:?}", t.elapsed());
            });
            out.textures_delta.clear();
        }
        let t = std::time::Instant::now();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&src, &mut h);
        eprintln!("hash text: {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let _c = job.clone();
        eprintln!("clone job: {:?}", t.elapsed());
    }
}
