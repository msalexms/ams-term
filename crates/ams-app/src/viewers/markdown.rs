//! Markdown shown rendered. The text is parsed into a flat list of items (paragraphs, table
//! rows, code…), and only the ones on screen are laid out: the rest have an estimated height
//! that is corrected as they come into view, without moving what is being read.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, mpsc};

use egui::text::{LayoutJob, TextFormat};
use egui::text_selection::LabelSelectionState;
use egui::{Align, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Galley, Id, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeWithOffset};

use crate::syntax::{self, Palette};
use crate::theme::AppTheme;

/// Text longer than this is parsed in the background.
const PARSE_INLINE: usize = 256 * 1024;
/// Longer code blocks are cut in parts, so that only the visible ones are laid out.
const CODE_LINES: usize = 400;
const MAX_WIDTH_EM: f32 = 62.0;

const BOLD: u16 = 1;
const ITALIC: u16 = 1 << 1;
const STRIKE: u16 = 1 << 2;
const CODE: u16 = 1 << 3;
const LINK: u16 = 1 << 4;
const SUP: u16 = 1 << 5;
const SUB: u16 = 1 << 6;
const MATH: u16 = 1 << 7;
const UNDER: u16 = 1 << 8;
const MARK: u16 = 1 << 9;

/// What the user asked for, for the editor to do.
pub enum MdEvent {
    Link(String),
    /// The box at this byte of the text was ticked or cleared.
    ToggleTask(usize),
    /// A picture came into view and has to be read.
    LoadImage(String),
}

#[derive(Clone, Default, Hash)]
struct Inline {
    text: String,
    /// Styles, each up to a byte of `text`.
    runs: Vec<(usize, u16)>,
    /// Links by character range, as the cursor counts.
    links: Vec<(Range<usize>, Arc<str>)>,
}

impl Inline {
    fn push(&mut self, text: &str, style: u16) {
        self.text.push_str(text);
        match self.runs.last_mut() {
            Some((end, s)) if *s == style => *end = self.text.len(),
            _ => self.runs.push((self.text.len(), style)),
        }
    }

    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum Tint {
    Plain,
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Hash)]
enum Marker {
    Text(String),
    Task(bool, #[allow(dead_code)] usize),
}

#[derive(Hash)]
enum Kind {
    /// `level` 1 to 6 for headings, 0 for the rest.
    Text { inline: Inline, level: u8 },
    Code { lang: String, text: String },
    Row { table: usize, cells: Vec<Inline>, header: bool, odd: bool },
    Image { src: String, alt: String, link: Option<Arc<str>>, width: Option<u32> },
    Rule,
}

struct Item {
    kind: Kind,
    /// Left margin and space above, in ems.
    indent: f32,
    gap: f32,
    marker: Option<Marker>,
    /// Quote bars: where (in ems), which quote and its colour.
    bars: Vec<(f32, u32, Tint)>,
    centre: bool,
    /// The `<details>` it is in, and the one it opens.
    fold: Option<usize>,
    opens: Option<usize>,
    /// Where it is in the text.
    src: usize,
    key: u64,
}

struct Table {
    aligns: Vec<Alignment>,
    /// The longest text of each column, to work out the widths without laying out every row.
    longest: Vec<Inline>,
    word: Vec<String>,
}

struct Fold {
    open: bool,
    parent: Option<usize>,
}

#[derive(Default)]
struct Doc {
    items: Vec<Item>,
    tables: Vec<Table>,
    folds: Vec<Fold>,
    anchors: HashMap<String, usize>,
}

// ───────────────────────────── parsing ─────────────────────────────

#[derive(Clone, Copy)]
enum Container {
    List { next: Option<u64> },
    Item,
    Quote { bar: (u32, Tint) },
    Indent,
}

#[derive(Default)]
struct Builder {
    doc: Doc,
    cur: Inline,
    cur_src: usize,
    chars: usize,
    /// How many times each style is on.
    on: [u8; 16],
    links: Vec<(usize, Arc<str>)>,
    stack: Vec<Container>,
    marker: Option<Marker>,
    level: u8,
    para: bool,
    quotes: u32,
    fold: Option<usize>,
    centre: u8,
    cells: Option<Vec<Inline>>,
    table: Option<(usize, usize)>,
    rows: usize,
    heading_id: Option<String>,
    /// The open HTML heading asked to be centred.
    heading_centred: bool,
    slugs: HashMap<String, usize>,
    notes: Vec<String>,
    code: Option<(String, String, usize)>,
    html: Option<(String, usize)>,
    image: Option<(String, String, Option<u32>)>,
    /// Text of a `<script>`, `<style>` or `<title>` isn't shown.
    skip: Option<String>,
    summary: bool,
}

fn parse(text: &str) -> Doc {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
        | Options::ENABLE_DEFINITION_LIST;
    let mut b = Builder::default();
    for (event, range) in TextMergeWithOffset::new(Parser::new_ext(text, opts).into_offset_iter()) {
        b.event(event, range);
    }
    b.flush(0.75);
    b.doc
}

impl Builder {
    fn style(&self) -> u16 {
        self.on.iter().enumerate().fold(0, |s, (i, n)| if *n > 0 { s | 1 << i } else { s })
    }

    fn set(&mut self, style: u16, on: bool) {
        let n = &mut self.on[style.trailing_zeros() as usize];
        *n = if on { n.saturating_add(1) } else { n.saturating_sub(1) };
    }

    fn text(&mut self, text: &str, extra: u16, src: usize) {
        if self.skip.is_some() || text.is_empty() {
            return;
        }
        if let Some((_, alt, _)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        let text = if self.cur.text.is_empty() && self.style() & CODE == 0 { text.trim_start_matches(' ') } else { text };
        if self.cur.text.is_empty() {
            self.cur_src = src;
        }
        let style = self.style() | extra;
        if style & (LINK | CODE | MATH) == 0 {
            // Bare addresses are links too.
            let mut rest = text;
            while let Some((at, len)) = find_url(rest) {
                self.push(&rest[..at], style);
                let start = self.chars;
                let url = &rest[at..at + len];
                self.push(url, style | LINK);
                self.cur.links.push((start..self.chars, url.into()));
                rest = &rest[at + len..];
            }
            self.push(rest, style);
        } else {
            self.push(text, style);
        }
    }

    fn push(&mut self, text: &str, style: u16) {
        if !text.is_empty() {
            self.chars += text.chars().count();
            self.cur.push(text, style);
        }
    }

    fn open_link(&mut self, url: &str) {
        self.set(LINK, true);
        self.links.push((self.chars, url.into()));
    }

    fn close_link(&mut self) {
        if let Some((start, url)) = self.links.pop() {
            self.set(LINK, false);
            if self.chars > start {
                self.cur.links.push((start..self.chars, url));
            }
        }
    }

    fn take(&mut self) -> Inline {
        self.chars = 0;
        for (start, _) in &mut self.links {
            *start = 0;
        }
        std::mem::take(&mut self.cur)
    }

    fn flush(&mut self, gap: f32) {
        if self.cur.is_blank() && !matches!(self.marker, Some(Marker::Task(..))) {
            self.take();
            return;
        }
        let (level, src) = (self.level, self.cur_src);
        let mut inline = self.take();
        let end = inline.text.trim_end().len();
        inline.text.truncate(end);
        inline.runs.retain_mut(|(e, _)| {
            let keep = *e <= end;
            *e = (*e).min(end);
            keep || *e == end
        });
        self.item(Kind::Text { inline, level }, gap, src);
    }

    fn item(&mut self, kind: Kind, gap: f32, src: usize) -> usize {
        let mut indent = 0.0;
        let mut bars = Vec::new();
        for c in &self.stack {
            match c {
                Container::List { .. } => {}
                Container::Item | Container::Indent => indent += 1.7,
                Container::Quote { bar } => {
                    bars.push((indent, bar.0, bar.1));
                    indent += 1.1;
                }
            }
        }
        let first = self.doc.items.is_empty();
        let mut item = Item {
            kind,
            indent,
            gap: if first { 0.0 } else { gap },
            marker: self.marker.take(),
            bars,
            centre: self.centre > 0,
            fold: self.fold,
            opens: None,
            src,
            key: 0,
        };
        let mut h = std::hash::DefaultHasher::new();
        (&item.kind, &item.marker, item.indent.to_bits(), item.gap.to_bits(), item.centre).hash(&mut h);
        item.key = h.finish();
        self.doc.items.push(item);
        self.doc.items.len() - 1
    }

    fn tight(&self) -> bool {
        !self.para && self.stack.iter().any(|c| matches!(c, Container::Item))
    }

    fn block_gap(&self) -> f32 {
        if self.tight() { 0.28 } else { 0.8 }
    }

    fn image_done(&mut self, src: usize) {
        let Some((url, alt, width)) = self.image.take() else { return };
        let link = self.links.last().map(|(_, l)| l.clone());
        // Pictures on the web aren't fetched: that would tell their server who reads the file.
        if self.cells.is_some() || is_web(&url) {
            let label = if alt.trim().is_empty() { "image" } else { alt.trim() };
            if link.is_none() {
                self.open_link(&url);
            }
            self.text(&format!("\u{25a3} {label}"), 0, src);
            if link.is_none() {
                self.close_link();
            }
            self.text(" ", 0, src);
            return;
        }
        let gap = self.block_gap();
        self.flush(gap);
        self.item(Kind::Image { src: url, alt, link, width }, gap, src);
    }

    fn event(&mut self, event: Event<'_>, range: Range<usize>) {
        let src = range.start;
        match event {
            Event::Text(t) => {
                if let Some((_, code, _)) = &mut self.code {
                    code.push_str(&t);
                } else if t.contains(':') && self.style() & CODE == 0 {
                    self.text(&emoji(&t), 0, src);
                } else {
                    self.text(&t, 0, src);
                }
            }
            Event::Code(t) => self.text(&t, CODE, src),
            Event::InlineMath(t) => self.text(&t, MATH, src),
            Event::DisplayMath(t) => {
                let gap = self.block_gap();
                self.flush(gap);
                self.centre += 1;
                self.text(t.trim(), MATH, src);
                self.flush(gap);
                self.centre -= 1;
            }
            Event::SoftBreak if self.cur.text.is_empty() => {}
            Event::SoftBreak => self.text(" ", 0, src),
            Event::HardBreak => self.text("\n", 0, src),
            Event::Rule => {
                self.item(Kind::Rule, 1.2, src);
            }
            Event::TaskListMarker(done) => self.marker = Some(Marker::Task(done, src)),
            Event::FootnoteReference(name) => {
                let n = self.note(&name);
                self.open_link(&format!("#fn:{name}"));
                self.text(&n.to_string(), SUP, src);
                self.close_link();
            }
            Event::InlineHtml(t) => self.html(&t, src),
            Event::Html(t) => match &mut self.html {
                Some((buf, _)) => buf.push_str(&t),
                None => self.html(&t, src),
            },
            Event::Start(tag) => self.start(tag, src),
            Event::End(tag) => self.end(tag, src),
        }
    }

    fn note(&mut self, name: &str) -> usize {
        match self.notes.iter().position(|n| n == name) {
            Some(i) => i + 1,
            None => {
                self.notes.push(name.to_string());
                self.notes.len()
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>, src: usize) {
        match tag {
            Tag::Paragraph => {
                let gap = self.block_gap();
                self.flush(gap);
                self.para = true;
            }
            Tag::Heading { level, id, .. } => {
                self.flush(0.8);
                self.level = level as u8;
                self.heading_id = id.map(|i| i.to_string());
                self.set(BOLD, true);
            }
            Tag::BlockQuote(kind) => {
                let gap = self.block_gap();
                self.flush(gap);
                self.quotes += 1;
                let (tint, title) = match kind {
                    None => (Tint::Plain, ""),
                    Some(BlockQuoteKind::Note) => (Tint::Note, "Note"),
                    Some(BlockQuoteKind::Tip) => (Tint::Tip, "Tip"),
                    Some(BlockQuoteKind::Important) => (Tint::Important, "Important"),
                    Some(BlockQuoteKind::Warning) => (Tint::Warning, "Warning"),
                    Some(BlockQuoteKind::Caution) => (Tint::Caution, "Caution"),
                };
                self.stack.push(Container::Quote { bar: (self.quotes, tint) });
                if !title.is_empty() {
                    self.text(title, BOLD, src);
                    self.flush(0.8);
                }
            }
            Tag::CodeBlock(kind) => {
                let gap = self.block_gap();
                self.flush(gap);
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split([' ', ',', '{']).next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new(), src));
            }
            Tag::MetadataBlock(_) => self.code = Some(("yaml".into(), String::new(), src)),
            Tag::HtmlBlock => self.html = Some((String::new(), src)),
            Tag::List(next) => {
                self.flush(0.28);
                self.para = false;
                self.stack.push(Container::List { next });
            }
            Tag::Item => {
                let depth = self.stack.iter().filter(|c| matches!(c, Container::List { .. })).count();
                if let Some(Container::List { next }) = self.stack.last_mut() {
                    self.marker = Some(Marker::Text(match next {
                        Some(n) => {
                            *n += 1;
                            format!("{}.", *n - 1)
                        }
                        None => ["\u{2022}", "\u{25e6}", "\u{25aa}"][(depth.max(1) - 1).min(2)].to_string(),
                    }));
                }
                self.para = false;
                self.stack.push(Container::Item);
            }
            Tag::FootnoteDefinition(name) => {
                self.flush(0.8);
                let n = self.note(&name);
                self.doc.anchors.insert(format!("fn:{name}"), self.doc.items.len());
                self.marker = Some(Marker::Text(format!("{n}.")));
                self.stack.push(Container::Item);
            }
            Tag::DefinitionList => self.flush(0.8),
            Tag::DefinitionListTitle => {
                self.flush(0.8);
                self.set(BOLD, true);
            }
            Tag::DefinitionListDefinition => {
                self.flush(0.8);
                self.stack.push(Container::Indent);
            }
            Tag::Table(aligns) => {
                self.flush(0.8);
                let n = aligns.len();
                self.doc.tables.push(Table { aligns, longest: vec![Inline::default(); n], word: vec![String::new(); n] });
                self.table = Some((self.doc.tables.len() - 1, self.doc.items.len()));
                self.rows = 0;
            }
            Tag::TableHead => {
                self.set(BOLD, true);
                self.cells = Some(Vec::new());
            }
            Tag::TableRow => self.cells = Some(Vec::new()),
            Tag::TableCell => {}
            Tag::Emphasis => self.set(ITALIC, true),
            Tag::Strong => self.set(BOLD, true),
            Tag::Strikethrough => self.set(STRIKE, true),
            Tag::Superscript => self.set(SUP, true),
            Tag::Subscript => self.set(SUB, true),
            Tag::Link { dest_url, .. } => self.open_link(&dest_url),
            Tag::Image { dest_url, .. } => self.image = Some((dest_url.to_string(), String::new(), None)),
        }
    }

    fn end(&mut self, tag: TagEnd, src: usize) {
        match tag {
            TagEnd::Paragraph => {
                self.flush(0.8);
                self.para = false;
            }
            TagEnd::Heading(_) => {
                let title = self.cur.text.clone();
                self.heading(&title);
                self.set(BOLD, false);
                self.level = 0;
            }
            TagEnd::BlockQuote(_) => {
                self.flush(0.8);
                self.stack.pop();
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => self.code_done(),
            TagEnd::HtmlBlock => {
                if let Some((buf, at)) = self.html.take() {
                    self.html(&buf, at);
                    let gap = self.block_gap();
                    self.flush(gap);
                }
            }
            TagEnd::List(_) => {
                self.stack.pop();
                self.marker = None;
            }
            TagEnd::Item | TagEnd::DefinitionListDefinition | TagEnd::FootnoteDefinition => {
                let gap = self.block_gap();
                self.flush(gap);
                // An empty item still shows its bullet.
                if matches!(self.marker, Some(Marker::Text(_))) && matches!(tag, TagEnd::Item) {
                    self.item(Kind::Text { inline: Inline::default(), level: 0 }, 0.28, src);
                }
                self.marker = None;
                self.stack.pop();
            }
            TagEnd::DefinitionListTitle => {
                self.flush(0.8);
                self.set(BOLD, false);
            }
            TagEnd::TableCell => {
                let cell = self.take();
                if let Some(cells) = &mut self.cells {
                    cells.push(cell);
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                let header = matches!(tag, TagEnd::TableHead);
                if header {
                    self.set(BOLD, false);
                }
                if let (Some(cells), Some((table, _))) = (self.cells.take(), self.table) {
                    let t = &mut self.doc.tables[table];
                    for (i, c) in cells.iter().enumerate().take(t.longest.len()) {
                        if c.text.len() > t.longest[i].text.len() {
                            t.longest[i] = c.clone();
                        }
                        for w in c.text.split_whitespace() {
                            if w.len() > t.word[i].len() {
                                t.word[i] = w.to_string();
                            }
                        }
                    }
                    self.rows += 1;
                    let odd = self.rows.is_multiple_of(2);
                    self.item(Kind::Row { table, cells, header, odd }, if header { 0.8 } else { 0.0 }, src);
                }
            }
            TagEnd::Table => {
                if let Some((table, first)) = self.table.take() {
                    // A row's height depends on the widths, and so on the whole table.
                    let mut h = std::hash::DefaultHasher::new();
                    (&self.doc.tables[table].longest, &self.doc.tables[table].word).hash(&mut h);
                    let sig = h.finish();
                    for item in &mut self.doc.items[first..] {
                        item.key ^= sig;
                    }
                }
            }
            TagEnd::Emphasis => self.set(ITALIC, false),
            TagEnd::Strong => self.set(BOLD, false),
            TagEnd::Strikethrough => self.set(STRIKE, false),
            TagEnd::Superscript => self.set(SUP, false),
            TagEnd::Subscript => self.set(SUB, false),
            TagEnd::Link => self.close_link(),
            TagEnd::Image => self.image_done(src),
            _ => {}
        }
    }

    fn heading(&mut self, title: &str) {
        let id = self.heading_id.take().unwrap_or_else(|| {
            let base = slug(title);
            let n = self.slugs.entry(base.clone()).or_insert(0);
            *n += 1;
            if *n == 1 { base } else { format!("{base}-{}", *n - 1) }
        });
        self.doc.anchors.insert(id, self.doc.items.len());
        self.flush(if self.level <= 2 { 1.5 } else { 1.2 });
    }

    fn code_done(&mut self) {
        let Some((lang, text, src)) = self.code.take() else { return };
        let gap = self.block_gap().max(0.5);
        let text = text.trim_end_matches('\n');
        let mut lines = text.split_inclusive('\n').peekable();
        let mut first = true;
        while first || lines.peek().is_some() {
            let part: String = lines.by_ref().take(CODE_LINES).collect();
            let part = part.strip_suffix('\n').unwrap_or(&part).to_string();
            self.item(Kind::Code { lang: lang.clone(), text: part }, if first { gap } else { 0.0 }, src);
            first = false;
        }
    }

    /// The tags people use in Markdown. Unknown ones are left out and their text stays.
    fn html(&mut self, html: &str, src: usize) {
        let block = html.contains('\n') || self.cur.text.is_empty();
        let mut rest = html;
        while !rest.is_empty() {
            let Some(at) = rest.find('<') else {
                self.html_text(rest, src);
                break;
            };
            self.html_text(&rest[..at], src);
            rest = &rest[at..];
            if let Some(comment) = rest.strip_prefix("<!--") {
                rest = comment.find("-->").map_or("", |e| &comment[e + 3..]);
                continue;
            }
            let Some(end) = tag_end(rest) else {
                self.html_text(rest, src);
                break;
            };
            self.tag(&rest[1..end], block, src);
            rest = &rest[end + 1..];
        }
    }

    fn html_text(&mut self, text: &str, src: usize) {
        if text.is_empty() {
            return;
        }
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if !c.is_whitespace() {
                out.push(c);
            } else if !out.ends_with(' ') && !(out.is_empty() && (self.cur.text.is_empty() || self.cur.text.ends_with([' ', '\n']))) {
                out.push(' ');
            }
        }
        self.text(&entities(&out), 0, src);
    }

    fn tag(&mut self, tag: &str, block: bool, src: usize) {
        let close = tag.starts_with('/');
        let body = tag.trim_start_matches('/').trim_end_matches('/');
        let name_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
        let name = body[..name_end].to_ascii_lowercase();
        let attrs = &body[name_end..];
        if self.skip.as_deref().is_some_and(|s| !(close && s == name)) {
            return;
        }
        let gap = self.block_gap();
        match name.as_str() {
            "script" | "style" | "title" => self.skip = (!close).then_some(name),
            "b" | "strong" => self.set(BOLD, !close),
            "i" | "em" | "cite" | "var" => self.set(ITALIC, !close),
            "s" | "del" | "strike" => self.set(STRIKE, !close),
            "u" | "ins" => self.set(UNDER, !close),
            "code" | "kbd" | "samp" | "tt" => self.set(CODE, !close),
            "mark" => self.set(MARK, !close),
            "sup" => self.set(SUP, !close),
            "sub" => self.set(SUB, !close),
            "br" => self.text("\n", 0, src),
            "hr" => {
                self.flush(gap);
                self.item(Kind::Rule, 1.2, src);
            }
            "a" if close => self.close_link(),
            "a" => {
                if let Some(id) = attr(attrs, "id").or_else(|| attr(attrs, "name")) {
                    self.doc.anchors.insert(id, self.doc.items.len());
                }
                // Kept in pairs with `</a>`, also without an address.
                self.open_link(&attr(attrs, "href").unwrap_or_default());
            }
            "img" => {
                let width = attr(attrs, "width").and_then(|w| w.trim_end_matches("px").parse().ok());
                if let Some(url) = attr(attrs, "src") {
                    self.image = Some((url, attr(attrs, "alt").unwrap_or_default(), width));
                    self.image_done(src);
                }
            }
            "p" | "div" | "center" | "tr" | "table" | "ul" | "ol" | "section" | "picture" | "figure" | "figcaption" if block => {
                self.flush(gap);
                if name == "center" || matches!(name.as_str(), "p" | "div") {
                    if close {
                        self.centre = self.centre.saturating_sub(1);
                    } else if self.centre > 0 || name == "center" || attr(attrs, "align").is_some_and(|a| a.eq_ignore_ascii_case("center")) {
                        self.centre += 1;
                    }
                }
            }
            "td" | "th" if close => self.text("    ", 0, src),
            "li" => {
                self.flush(0.28);
                if !close {
                    self.text("\u{2022}  ", 0, src);
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if close {
                    let title = self.cur.text.clone();
                    self.heading(&title);
                    self.set(BOLD, false);
                    self.level = 0;
                    self.centre -= u8::from(std::mem::take(&mut self.heading_centred));
                } else {
                    self.flush(gap);
                    self.level = name.as_bytes()[1] - b'0';
                    self.heading_id = attr(attrs, "id");
                    self.set(BOLD, true);
                    if attr(attrs, "align").is_some_and(|a| a.eq_ignore_ascii_case("center")) {
                        self.centre += 1;
                        self.heading_centred = true;
                    }
                }
            }
            "details" => {
                self.flush(gap);
                if close {
                    self.fold = self.fold.and_then(|f| self.doc.folds[f].parent);
                } else {
                    let open = attrs.to_ascii_lowercase().split_whitespace().any(|a| a == "open" || a.starts_with("open="));
                    self.doc.folds.push(Fold { open, parent: self.fold });
                    self.fold = Some(self.doc.folds.len() - 1);
                }
            }
            "summary" => {
                if close {
                    let inside = self.fold;
                    self.set(BOLD, false);
                    if let Some(f) = inside.filter(|_| self.summary) {
                        self.fold = self.doc.folds[f].parent;
                        if self.cur.is_blank() {
                            self.text("Details", BOLD, src);
                        }
                        self.marker = Some(Marker::Text(String::new()));
                        self.stack.push(Container::Indent);
                        self.flush(0.8);
                        self.stack.pop();
                        if let Some(last) = self.doc.items.last_mut() {
                            last.opens = Some(f);
                        }
                    }
                    self.fold = inside;
                    self.summary = false;
                } else {
                    self.flush(gap);
                    self.summary = true;
                    self.set(BOLD, true);
                }
            }
            _ => {}
        }
    }
}

/// The end of the tag that starts `s`, skipping quoted attributes.
fn tag_end(s: &str) -> Option<usize> {
    let next = s.as_bytes().get(1)?;
    if !next.is_ascii_alphabetic() && *next != b'/' {
        return None;
    }
    let mut quote = None;
    for (i, b) in s.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if q == b => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn attr(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        if at == 0 || !lower.as_bytes()[at - 1].is_ascii_whitespace() {
            continue;
        }
        let Some(value) = attrs[from..].trim_start().strip_prefix('=') else { continue };
        let value = value.trim_start();
        let v = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or(""),
            _ => value.split_whitespace().next().unwrap_or(""),
        };
        return Some(entities(v));
    }
    None
}

fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = s.to_string();
    for (e, c) in [("&nbsp;", "\u{a0}"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&copy;", "\u{a9}"), ("&middot;", "\u{b7}"), ("&bull;", "\u{2022}"), ("&mdash;", "\u{2014}"), ("&ndash;", "\u{2013}"), ("&hellip;", "\u{2026}"), ("&rarr;", "\u{2192}"), ("&larr;", "\u{2190}"), ("&amp;", "&")] {
        out = out.replace(e, c);
    }
    out
}

/// The id GitHub gives to a heading.
fn slug(title: &str) -> String {
    title
        .trim()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_web(url: &str) -> bool {
    let u = url.trim_start().to_ascii_lowercase();
    u.starts_with("http://") || u.starts_with("https://") || u.starts_with("//") || u.starts_with("data:")
}

/// The first bare web address in `s`: where it starts and its length.
fn find_url(s: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    loop {
        let at = from + s[from..].find("http")?;
        from = at + 4;
        let rest = &s[at..];
        let Some(host) = rest.strip_prefix("https://").or_else(|| rest.strip_prefix("http://")) else { continue };
        if s[..at].ends_with(|c: char| c.is_alphanumeric()) || !host.starts_with(|c: char| c.is_alphanumeric() || c == '[') {
            continue;
        }
        let mut url = &rest[..rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`')).unwrap_or(rest.len())];
        loop {
            let unpaired = url.ends_with(')') && url.matches(')').count() > url.matches('(').count();
            match url.char_indices().next_back() {
                Some((i, c)) if unpaired || matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_') => url = &url[..i],
                _ => break,
            }
        }
        return Some((at, url.len()));
    }
}

fn emoji(s: &str) -> std::borrow::Cow<'_, str> {
    const NAMES: &[(&str, &str)] = &[
        ("warning", "\u{26a0}"), ("white_check_mark", "\u{2705}"), ("heavy_check_mark", "\u{2714}"), ("x", "\u{274c}"), ("rocket", "\u{1f680}"),
        ("star", "\u{2b50}"), ("sparkles", "\u{2728}"), ("fire", "\u{1f525}"), ("bug", "\u{1f41b}"), ("bulb", "\u{1f4a1}"),
        ("memo", "\u{1f4dd}"), ("book", "\u{1f4d6}"), ("lock", "\u{1f512}"), ("key", "\u{1f511}"), ("gear", "\u{2699}"),
        ("wrench", "\u{1f527}"), ("hammer", "\u{1f528}"), ("package", "\u{1f4e6}"), ("tada", "\u{1f389}"), ("heart", "\u{2764}"),
        ("information_source", "\u{2139}"), ("construction", "\u{1f6a7}"), ("zap", "\u{26a1}"), ("eyes", "\u{1f440}"), ("link", "\u{1f517}"),
        ("rotating_light", "\u{1f6a8}"), ("pushpin", "\u{1f4cc}"), ("no_entry", "\u{26d4}"), ("question", "\u{2753}"), ("exclamation", "\u{2757}"),
        ("computer", "\u{1f4bb}"), ("folder", "\u{1f4c1}"), ("+1", "\u{1f44d}"), ("arrow_right", "\u{27a1}"), ("point_right", "\u{1f449}"),
    ];
    let mut out = String::new();
    let mut done = 0;
    let mut from = 0;
    while let Some(i) = s[from..].find(':') {
        let at = from + i;
        from = at + 1;
        let Some(len) = s[from..].find(':') else { break };
        if let Some((_, c)) = NAMES.iter().find(|(n, _)| *n == &s[from..from + len]) {
            out.push_str(&s[done..at]);
            out.push_str(c);
            from += len + 1;
            done = from;
        }
    }
    if done == 0 {
        return s.into();
    }
    out.push_str(&s[done..]);
    out.into()
}

// ───────────────────────────── drawing ─────────────────────────────

/// Fonts and colours of one frame.
struct Look<'a> {
    em: f32,
    bold: FontFamily,
    theme: &'a AppTheme,
    pal: Palette,
    link: Color32,
}

impl Look<'_> {
    fn size(&self, level: u8) -> f32 {
        (self.em * [1.0, 1.85, 1.5, 1.25, 1.1, 1.0, 0.92][level.min(6) as usize]).round()
    }

    fn job(&self, inline: &Inline, size: f32, width: f32, halign: Align) -> LayoutJob {
        let mut job = LayoutJob { halign, ..Default::default() };
        job.wrap.max_width = width.max(20.0);
        let mut start = 0;
        for &(end, s) in &inline.runs {
            let code = s & (CODE | MATH) != 0;
            let small = s & (SUP | SUB) != 0;
            let size = size * if small { 0.75 } else if code { 0.92 } else { 1.0 };
            let family = if code {
                FontFamily::Monospace
            } else if s & BOLD != 0 {
                self.bold.clone()
            } else {
                FontFamily::Proportional
            };
            let color = if s & LINK != 0 {
                self.link
            } else if s & STRIKE != 0 {
                self.theme.fg_muted
            } else {
                self.theme.fg_primary
            };
            let line = |on: u16| if s & on != 0 { Stroke::new(1.0, color) } else { Stroke::NONE };
            let background = if s & CODE != 0 {
                self.theme.fg_primary.gamma_multiply(0.11)
            } else if s & MARK != 0 {
                self.theme.status_warn.gamma_multiply(0.3)
            } else {
                Color32::TRANSPARENT
            };
            job.append(
                &inline.text[start..end],
                0.0,
                TextFormat {
                    font_id: FontId::new(size, family),
                    color,
                    background,
                    italics: s & (ITALIC | MATH) != 0,
                    underline: line(UNDER),
                    strikethrough: line(STRIKE),
                    valign: if s & SUP != 0 { Align::TOP } else { Align::BOTTOM },
                    ..Default::default()
                },
            );
            start = end;
        }
        if job.sections.is_empty() {
            job.append(" ", 0.0, TextFormat::simple(FontId::proportional(size), self.theme.fg_primary));
        }
        job
    }

    fn tint(&self, t: Tint) -> Color32 {
        match t {
            Tint::Plain => self.theme.fg_primary.gamma_multiply(0.25),
            Tint::Note => Color32::from_rgb(0x4c, 0x8d, 0xf0),
            Tint::Tip => self.theme.status_ok,
            Tint::Important => Color32::from_rgb(0xa3, 0x71, 0xf7),
            Tint::Warning => self.theme.status_warn,
            Tint::Caution => self.theme.status_err,
        }
    }
}

#[derive(Default)]
struct Slot {
    height: f32,
    measured: bool,
    galleys: Vec<Arc<Galley>>,
}

enum Picture {
    Loading,
    Ready(egui::TextureHandle),
    Failed(String),
}

pub struct MdView {
    id: Id,
    /// What was parsed.
    key: Option<u64>,
    parsing: Option<(u64, mpsc::Receiver<Doc>)>,
    doc: Doc,
    slots: Vec<Slot>,
    /// Where each item starts, and the whole height at the end.
    tops: Vec<f32>,
    tops_dirty: bool,
    widths: Vec<Vec<f32>>,
    /// Width, size of the text and theme that the slots were laid out for.
    layout_for: (u32, u32, u64),
    /// `fonts::atlas_generation` the galleys belong to.
    fonts_for: u64,
    live: Range<usize>,
    offset: f32,
    go_to: Option<usize>,
    pictures: HashMap<String, Picture>,
    /// Byte of the text to show, once it is parsed.
    show_src: Option<usize>,
}

impl MdView {
    pub fn new(doc_id: u64) -> Self {
        Self {
            id: Id::unique(("ams_markdown", doc_id)),
            key: None,
            parsing: None,
            doc: Doc::default(),
            slots: Vec::new(),
            tops: vec![0.0],
            tops_dirty: true,
            widths: Vec::new(),
            layout_for: (0, 0, 0),
            fonts_for: 0,
            live: 0..0,
            offset: 0.0,
            go_to: None,
            pictures: HashMap::new(),
            show_src: None,
        }
    }

    pub fn show_src(&mut self, byte: usize) {
        self.show_src = Some(byte);
    }

    /// The byte of the text that is at the top of the view.
    pub fn top_src(&self) -> usize {
        let i = self.at(self.offset);
        self.doc.items.get(i).map_or(0, |it| it.src)
    }

    pub fn picture_loaded(&mut self, ctx: &egui::Context, src: &str, result: Result<egui::ColorImage, String>) {
        let picture = match result {
            Ok(image) => Picture::Ready(ctx.load_texture(format!("ams_md_{src}"), image, egui::TextureOptions::LINEAR)),
            Err(e) => Picture::Failed(e),
        };
        self.pictures.insert(src.to_string(), picture);
        for (item, slot) in self.doc.items.iter().zip(&mut self.slots) {
            if matches!(&item.kind, Kind::Image { src: s, .. } if s == src) {
                slot.measured = false;
            }
        }
    }

    fn set_doc(&mut self, doc: Doc, key: u64) {
        // What didn't change keeps its height, so that typing doesn't move the view.
        let mut old: HashMap<u64, Slot> = self.doc.items.iter().map(|i| i.key).zip(self.slots.drain(..)).filter(|(_, s)| s.measured).collect();
        let folds: Vec<bool> = self.doc.folds.iter().map(|f| f.open).collect();
        let same_folds = folds.len() == doc.folds.len();
        self.doc = doc;
        if same_folds && self.key.is_some() {
            for (f, open) in self.doc.folds.iter_mut().zip(folds) {
                f.open = open;
            }
        }
        self.slots = self.doc.items.iter().map(|i| old.remove(&i.key).unwrap_or_default()).collect();
        self.live = 0..self.slots.len();
        self.widths = vec![Vec::new(); self.doc.tables.len()];
        self.key = Some(key);
        self.tops_dirty = true;
    }

    fn sync(&mut self, ctx: &egui::Context, text: &str, key: u64) {
        if let Some((k, rx)) = &self.parsing {
            match rx.try_recv() {
                Ok(doc) => {
                    let k = *k;
                    self.parsing = None;
                    self.set_doc(doc, k);
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.parsing = None,
            }
        }
        if self.key == Some(key) {
            return;
        }
        if text.len() <= PARSE_INLINE {
            self.set_doc(parse(text), key);
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (text, ctx) = (text.to_string(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(parse(&text));
            ctx.request_repaint();
        });
        self.parsing = Some((key, rx));
    }

    fn hidden(&self, i: usize) -> bool {
        let mut fold = self.doc.items[i].fold;
        while let Some(f) = fold {
            if !self.doc.folds[f].open {
                return true;
            }
            fold = self.doc.folds[f].parent;
        }
        false
    }

    /// The item drawn at `y`.
    fn at(&self, y: f32) -> usize {
        self.tops.partition_point(|t| *t <= y).saturating_sub(1).min(self.doc.items.len().saturating_sub(1))
    }

    fn estimate(&self, i: usize, look: &Look, width: f32) -> f32 {
        let item = &self.doc.items[i];
        let em = look.em;
        let lines = |text: &str, size: f32, w: f32| (text.len() as f32 * size * 0.5 / w.max(60.0)).ceil().max(1.0) * size * 1.4;
        let h = match &item.kind {
            Kind::Text { inline, level } => lines(&inline.text, look.size(*level), width - item.indent * em),
            Kind::Code { text, .. } => (text.bytes().filter(|b| *b == b'\n').count() + 1) as f32 * em * 1.25 + em * 1.4,
            Kind::Row { cells, .. } => {
                let w = width / cells.len().max(1) as f32;
                cells.iter().map(|c| lines(&c.text, em, w)).fold(em * 1.4, f32::max) + em * 0.8
            }
            Kind::Image { .. } => em * 12.0,
            Kind::Rule => 1.0,
        };
        h + item.gap * em
    }

    fn update_tops(&mut self, look: &Look, width: f32) {
        if !self.tops_dirty {
            return;
        }
        self.tops_dirty = false;
        self.tops.clear();
        let mut y = 0.0;
        for i in 0..self.doc.items.len() {
            self.tops.push(y);
            if self.hidden(i) {
                continue;
            }
            if self.slots[i].height == 0.0 {
                self.slots[i].height = self.estimate(i, look, width);
            }
            y += self.slots[i].height;
        }
        self.tops.push(y);
    }

    fn table_widths(&mut self, ui: &Ui, table: usize, look: &Look, width: f32) {
        if !self.widths[table].is_empty() {
            return;
        }
        let pad = look.em * 1.5;
        let t = &self.doc.tables[table];
        let measure = |job: LayoutJob| ui.painter().layout_job(job).size().x;
        let natural: Vec<f32> = t.longest.iter().map(|c| measure(look.job(c, look.em, f32::INFINITY, Align::LEFT)) + pad + 2.0).collect();
        let least: Vec<f32> = t
            .word
            .iter()
            .zip(&natural)
            .map(|(w, n)| (ui.painter().layout_no_wrap(w.clone(), FontId::proportional(look.em), Color32::WHITE).size().x * 1.08 + pad).min(*n).min(width * 0.5))
            .collect();
        self.widths[table] = share(&natural, &least, width);
    }

    /// Lays out item `i` and returns how much its height changed.
    fn measure(&mut self, ui: &Ui, i: usize, look: &Look, width: f32) -> f32 {
        if self.slots[i].measured && (!self.slots[i].galleys.is_empty() || matches!(self.doc.items[i].kind, Kind::Rule | Kind::Image { .. })) {
            return 0.0;
        }
        if let Kind::Row { table, .. } = self.doc.items[i].kind {
            self.table_widths(ui, table, look, width - self.doc.items[i].indent * look.em);
        }
        let item = &self.doc.items[i];
        let w = (width - item.indent * look.em).max(60.0);
        let mut galleys = Vec::new();
        let h = match &item.kind {
            Kind::Text { inline, level } => {
                let g = ui.painter().layout_job(look.job(inline, look.size(*level), w, if item.centre { Align::Center } else { Align::LEFT }));
                let h = g.size().y + if matches!(level, 1 | 2) { look.em * 0.45 } else { 0.0 };
                galleys.push(g);
                h
            }
            Kind::Code { lang, text, .. } => {
                let font = FontId::monospace((look.em * 0.92).round());
                let g = ui.painter().layout_job(syntax::highlight(text, code_lang(lang), &look.pal, font, f32::INFINITY));
                let h = g.size().y + look.em * 1.4;
                galleys.push(g);
                h
            }
            Kind::Row { table, cells, .. } => {
                let t = &self.doc.tables[*table];
                for (c, cell) in cells.iter().enumerate().take(t.aligns.len()) {
                    let align = match t.aligns[c] {
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::RIGHT,
                        _ => Align::LEFT,
                    };
                    galleys.push(ui.painter().layout_job(look.job(cell, look.em, self.widths[*table][c] - look.em * 1.5, align)));
                }
                galleys.iter().map(|g| g.size().y).fold(look.em, f32::max) + look.em * 0.8
            }
            Kind::Image { src, width: asked, .. } => match self.pictures.get(src) {
                Some(Picture::Ready(tex)) => picture_size(tex.resolution_vec2(), *asked, w).y,
                _ => look.em * 2.6,
            },
            Kind::Rule => 1.0,
        };
        let slot = &mut self.slots[i];
        let new = h + item.gap * look.em;
        let change = new - slot.height;
        slot.height = new;
        slot.measured = true;
        slot.galleys = galleys;
        if change.abs() > 0.01 {
            self.tops_dirty = true;
        }
        change
    }

    /// Draws the document in `ui`, which it fills. `em` is the size of the text.
    pub fn show(&mut self, ui: &mut Ui, text: &str, key: u64, em: f32, theme: &AppTheme) -> Vec<MdEvent> {
        let mut events = Vec::new();
        let ctx = ui.ctx().clone();
        self.sync(&ctx, text, key);
        let body = ui.available_rect_before_wrap();
        if self.key.is_none() {
            ui.painter().text(body.center(), egui::Align2::CENTER_CENTER, "Rendering\u{2026}", FontId::proportional(13.0), theme.fg_muted);
            return events;
        }
        let look = Look {
            em,
            bold: crate::fonts::bold(&ctx),
            theme,
            pal: Palette::from_theme(theme),
            link: if theme.is_dark_ui { Color32::from_rgb(0x6c, 0xb0, 0xff) } else { Color32::from_rgb(0x09, 0x5b, 0xd0) },
        };
        let width = (body.width() - em * 3.4).min(em * MAX_WIDTH_EM).max(120.0);
        let mut h = std::hash::DefaultHasher::new();
        (theme.kind as u8, matches!(look.bold, FontFamily::Name(_)), ctx.pixels_per_point().to_bits()).hash(&mut h);
        let layout_for = (width.to_bits(), em.to_bits(), h.finish());
        if self.layout_for != layout_for {
            // The heights stay as estimates, and what is at the top stays there.
            self.layout_for = layout_for;
            let top = self.at(self.offset);
            for s in &mut self.slots {
                *s = Slot { height: s.height, ..Default::default() };
            }
            self.widths.iter_mut().for_each(Vec::clear);
            self.go_to = self.go_to.or((self.offset > 0.0).then_some(top));
        }
        let fonts_now = crate::fonts::atlas_generation(&ctx);
        if self.fonts_for != fonts_now {
            // Same sizes, only the glyphs moved: nothing changes its place.
            self.fonts_for = fonts_now;
            self.slots.iter_mut().for_each(|s| s.galleys = Vec::new());
        }
        self.update_tops(&look, width);
        if let Some(byte) = self.show_src.take() {
            self.go_to = Some(self.doc.items.partition_point(|i| i.src <= byte).saturating_sub(1));
        }

        // Lay out what will be seen. When something above the top changes its height, the view
        // moves with it, so what is being read stays in place.
        let view_h = body.height();
        let pad = em * 1.6;
        let seen = self.offset;
        let mut offset = seen - pad;
        if ui.rect_contains_pointer(body) && !ctx.egui_wants_keyboard_input() {
            offset += ui.input(|i| {
                let step = |k: Key| i.num_presses(k) as f32;
                (step(Key::ArrowDown) - step(Key::ArrowUp)) * em * 3.0
                    + (step(Key::PageDown) - step(Key::PageUp) + if i.modifiers.shift { -step(Key::Space) } else { step(Key::Space) }) * view_h * 0.9
                    + (step(Key::End) - step(Key::Home)) * 1e9
            });
        }
        if let Some(i) = self.go_to.take().filter(|i| *i < self.doc.items.len()) {
            self.open_folds(i);
            self.update_tops(&look, width);
            self.measure(ui, i, &look, width);
            self.update_tops(&look, width);
            offset = self.tops[i];
        }
        let n = self.doc.items.len();
        let mut range = 0..0;
        for _ in 0..200 {
            let total = self.tops[n];
            offset = offset.min(total + pad * 2.0 - view_h - pad).max(-pad);
            let first = self.at(offset);
            let mut last = first;
            let mut again = false;
            while last < n && self.tops[last] < offset + view_h {
                if !self.hidden(last) {
                    let above = self.tops[last] < offset;
                    let change = self.measure(ui, last, &look, width);
                    if change.abs() > 0.01 {
                        self.update_tops(&look, width);
                        if above && last == first && offset > 0.0 {
                            offset += change;
                            again = true;
                            break;
                        }
                    }
                }
                last += 1;
            }
            range = first..last;
            if !again && offset <= (self.tops[n] + pad - view_h).max(-pad) + 0.5 {
                break;
            }
        }
        for i in self.live.clone() {
            if !(range.start.saturating_sub(20)..range.end + 20).contains(&i)
                && let Some(s) = self.slots.get_mut(i)
            {
                s.galleys = Vec::new();
            }
        }
        self.live = range.start.saturating_sub(20)..range.end + 20;

        let mut scroll = egui::ScrollArea::vertical().id_salt(self.id).auto_shrink([false, false]);
        let wanted = offset + pad;
        if (wanted - seen).abs() > 0.01 {
            scroll = scroll.vertical_scroll_offset(wanted);
        }
        let mut toggled = None;
        let mut clicked: Option<String> = None;
        let out = scroll.show_viewport(ui, |ui, _| {
            let (page, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), self.tops[n] + pad * 2.0), Sense::hover());
            let left = body.left() + ((body.width() - width) * 0.5).max(em);
            let mut bar_ends: HashMap<u32, f32> = HashMap::new();
            for i in range.clone() {
                if self.hidden(i) || self.slots[i].height == 0.0 {
                    continue;
                }
                let item = &self.doc.items[i];
                let slot = &self.slots[i];
                let y = page.top() + pad + self.tops[i];
                let top = y + item.gap * em;
                let bottom = y + slot.height;
                for &(x, quote, tint) in &item.bars {
                    let from = bar_ends.get(&quote).copied().unwrap_or(top);
                    let x = left + x * em;
                    ui.painter().rect_filled(Rect::from_min_max(Pos2::new(x, from), Pos2::new(x + 3.0, bottom)), CornerRadius::ZERO, look.tint(tint));
                    bar_ends.insert(quote, bottom);
                }
                let x = left + item.indent * em;
                let w = (width - item.indent * em).max(60.0);
                let id = self.id.with(i);
                if let Some(m) = &item.marker {
                    let line = slot.galleys.first().and_then(|g| g.rows.first()).map_or(em * 1.4, |r| r.height());
                    let c = Pos2::new(x - em * 0.75, top + line * 0.5);
                    match m {
                        Marker::Text(t) if t.is_empty() => {}
                        Marker::Text(t) => {
                            ui.painter().text(Pos2::new(x - em * 0.45, c.y), egui::Align2::RIGHT_CENTER, t, FontId::proportional(em), theme.fg_muted);
                        }
                        Marker::Task(done, at) => {
                            let r = Rect::from_center_size(c, Vec2::splat((em * 0.95).round()));
                            let resp = ui.interact(r.expand(3.0), id.with("task"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                            let p = ui.painter();
                            if *done {
                                p.rect_filled(r, CornerRadius::same(4), theme.accent);
                                let s = Stroke::new(1.6, theme.on_accent());
                                p.line_segment([r.lerp_inside(Vec2::new(0.24, 0.52)), r.lerp_inside(Vec2::new(0.43, 0.72))], s);
                                p.line_segment([r.lerp_inside(Vec2::new(0.43, 0.72)), r.lerp_inside(Vec2::new(0.77, 0.3))], s);
                            } else {
                                p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.3, if resp.hovered() { theme.fg_primary } else { theme.fg_muted }), StrokeKind::Inside);
                            }
                            if resp.clicked() {
                                events.push(MdEvent::ToggleTask(*at));
                            }
                        }
                    }
                }
                match &item.kind {
                    Kind::Text { inline, level } => {
                        let g = &slot.galleys[0];
                        let pos = Pos2::new(if item.centre { x + w * 0.5 } else { x }, top);
                        if let Some(f) = item.opens {
                            let hit = Rect::from_min_size(Pos2::new(x - em * 1.5, top), g.size() + Vec2::new(em * 1.5, 0.0));
                            let resp = ui.interact(hit, id.with("fold"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                            let c = Pos2::new(x - em * 0.8, top + g.rows.first().map_or(em, |r| r.height()) * 0.5);
                            let r = em * 0.26;
                            let pts = if self.doc.folds[f].open {
                                [c + Vec2::new(-r, -r * 0.6), c + Vec2::new(0.0, r * 0.6), c + Vec2::new(r, -r * 0.6)]
                            } else {
                                [c + Vec2::new(-r * 0.6, -r), c + Vec2::new(r * 0.6, 0.0), c + Vec2::new(-r * 0.6, r)]
                            };
                            let s = Stroke::new(1.6, theme.fg_muted);
                            ui.painter().line_segment([pts[0], pts[1]], s);
                            ui.painter().line_segment([pts[1], pts[2]], s);
                            ui.painter().galley(pos, g.clone(), theme.fg_primary);
                            if resp.clicked() {
                                toggled = Some(f);
                            }
                        } else {
                            clicked = selectable(ui, id, pos, g, inline, &look).or(clicked.take());
                        }
                        if matches!(level, 1 | 2) {
                            ui.painter().hline(x..=x + w, bottom - 0.5, Stroke::new(1.0, theme.border));
                        }
                    }
                    Kind::Code { text, .. } => {
                        let g = &slot.galleys[0];
                        let rect = Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + w, bottom));
                        ui.painter().rect_filled(rect, CornerRadius::same(8), theme.fg_primary.gamma_multiply(0.06));
                        let inner = rect.shrink2(Vec2::new(em * 0.9, em * 0.7));
                        if g.size().x <= inner.width() {
                            selectable(ui, id, inner.min, g, &Inline::default(), &look);
                        } else {
                            // The scroll bar goes in the margin below the code.
                            let lane = Rect::from_min_max(inner.min, Pos2::new(inner.right(), rect.bottom() - 1.0));
                            ui.scope_builder(egui::UiBuilder::new().max_rect(lane).id_salt(id), |ui| {
                                egui::ScrollArea::horizontal().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
                                    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                                    selectable(ui, id, r.min, g, &Inline::default(), &look);
                                });
                            });
                        }
                        if ui.rect_contains_pointer(rect) {
                            let r = Rect::from_min_size(Pos2::new(rect.right() - 52.0, rect.top() + 6.0), Vec2::new(46.0, 22.0));
                            let resp = ui.interact(r, id.with("copy"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                            let (fill, line) = theme.button_colors(resp.hovered());
                            ui.painter().rect(r, CornerRadius::same(6), fill, Stroke::new(1.0, line), StrokeKind::Inside);
                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "Copy", FontId::proportional(11.0), theme.fg_primary);
                            if resp.clicked() {
                                ctx.copy_text(text.clone());
                            }
                        }
                    }
                    Kind::Row { table, cells, header, odd } => {
                        let widths = &self.widths[*table];
                        let rect = Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + widths.iter().sum::<f32>(), bottom));
                        let line = Stroke::new(1.0, theme.button_colors(false).1);
                        if *header || *odd {
                            ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.fg_primary.gamma_multiply(if *header { 0.09 } else { 0.035 }));
                        }
                        if *header {
                            ui.painter().hline(rect.x_range(), rect.top(), line);
                        }
                        ui.painter().hline(rect.x_range(), rect.bottom(), line);
                        ui.painter().vline(rect.left(), rect.y_range(), line);
                        let mut cx = x;
                        for (c, cw) in widths.iter().enumerate() {
                            if let (Some(g), Some(cell)) = (slot.galleys.get(c), cells.get(c)) {
                                let inset = em * 0.75;
                                let gx = match self.doc.tables[*table].aligns[c] {
                                    Alignment::Center => cx + cw * 0.5,
                                    Alignment::Right => cx + cw - inset,
                                    _ => cx + inset,
                                };
                                clicked = selectable(ui, id.with(c), Pos2::new(gx, top + em * 0.4), g, cell, &look).or(clicked.take());
                            }
                            cx += cw;
                            ui.painter().vline(cx, rect.y_range(), line);
                        }
                    }
                    Kind::Image { src, alt, link, width: asked } => {
                        let resp = match self.pictures.get(src) {
                            Some(Picture::Ready(tex)) => {
                                let size = picture_size(tex.resolution_vec2(), *asked, w);
                                let at = Pos2::new(if item.centre { x + (w - size.x) * 0.5 } else { x }, top);
                                let r = Rect::from_min_size(at, size);
                                ui.painter().image(tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                                ui.interact(r, id, Sense::click())
                            }
                            other => {
                                let note = match other {
                                    Some(Picture::Failed(e)) => format!("{}  \u{b7}  {e}", if alt.is_empty() { src } else { alt }),
                                    _ => format!("{}\u{2026}", if alt.is_empty() { src } else { alt }),
                                };
                                let r = Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + w.min(em * 32.0), bottom));
                                ui.painter().rect_filled(r, CornerRadius::same(8), theme.fg_primary.gamma_multiply(0.06));
                                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                                p.text(r.left_center() + Vec2::new(em * 0.8, 0.0), egui::Align2::LEFT_CENTER, note, FontId::proportional(em * 0.9), theme.fg_muted);
                                if other.is_none() {
                                    events.push(MdEvent::LoadImage(src.clone()));
                                }
                                ui.interact(r, id, Sense::click())
                            }
                        };
                        if let Some(link) = link {
                            if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(link.as_ref()).clicked() {
                                clicked = Some(link.to_string());
                            }
                        } else if !alt.is_empty() {
                            resp.on_hover_text(alt);
                        }
                    }
                    Kind::Rule => {
                        ui.painter().hline(x..=x + w, top, Stroke::new(1.5, theme.button_colors(false).1));
                    }
                }
            }
        });
        self.offset = out.state.clamped_offset().y;
        for e in &events {
            if let MdEvent::LoadImage(src) = e {
                self.pictures.insert(src.clone(), Picture::Loading);
            }
        }
        if let Some(f) = toggled {
            self.doc.folds[f].open ^= true;
            self.tops_dirty = true;
            ctx.request_repaint();
        }
        if let Some(url) = clicked {
            match url.strip_prefix('#') {
                Some(anchor) => {
                    let name = percent_decode(anchor);
                    self.go_to = self.doc.anchors.get(&name).or_else(|| self.doc.anchors.get(&name.to_lowercase())).copied();
                    ctx.request_repaint();
                }
                None if !url.is_empty() => events.push(MdEvent::Link(url)),
                None => {}
            }
        }
        events
    }

    fn open_folds(&mut self, i: usize) {
        let mut fold = self.doc.items[i].fold;
        while let Some(f) = fold {
            self.tops_dirty |= !self.doc.folds[f].open;
            self.doc.folds[f].open = true;
            fold = self.doc.folds[f].parent;
        }
    }
}

/// Paints text that can be selected, and returns the link that was clicked.
fn selectable(ui: &Ui, id: Id, pos: Pos2, galley: &Arc<Galley>, inline: &Inline, look: &Look) -> Option<String> {
    let resp = ui.interact(galley.rect.translate(pos.to_vec2()), id, Sense::click_and_drag());
    let mut clicked = None;
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
    }
    if !inline.links.is_empty()
        && let Some(p) = resp.hover_pos()
    {
        let at = galley.cursor_from_pos(p - pos);
        // The cursor sits between two letters: past the middle of one, it is on its right.
        let near = galley.pos_from_cursor(at);
        let i = if p.x - pos.x < near.left() { at.index.0.saturating_sub(1) } else { at.index.0 };
        if let Some((_, url)) = inline.links.iter().find(|(r, u)| r.contains(&i) && !u.is_empty()) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let resp = resp.clone().on_hover_text_at_pointer(url.as_ref());
            if resp.clicked() {
                clicked = Some(url.to_string());
            }
        }
    }
    LabelSelectionState::label_text_selection(ui, &resp, pos, galley.clone(), look.theme.fg_primary, Stroke::NONE);
    clicked
}

fn picture_size(natural: Vec2, asked: Option<u32>, width: f32) -> Vec2 {
    let w = asked.map_or(natural.x, |a| a as f32).min(width).max(1.0);
    Vec2::new(w, natural.y * w / natural.x.max(1.0))
}

/// Shares `total` among columns: all they want if it fits, and if not, what is left after the
/// longest word of each.
fn share(natural: &[f32], least: &[f32], total: f32) -> Vec<f32> {
    let want: f32 = natural.iter().sum();
    if want <= total {
        return natural.to_vec();
    }
    let floor: f32 = least.iter().sum();
    if floor >= total {
        return least.iter().map(|l| l * total / floor).collect();
    }
    let k = (total - floor) / (want - floor);
    natural.iter().zip(least).map(|(n, l)| l + (n - l) * k).collect()
}

fn code_lang(name: &str) -> &'static syntax::Lang {
    let name = name.to_ascii_lowercase();
    let id = match name.as_str() {
        "" | "text" | "txt" | "plain" | "output" | "mermaid" => "plain",
        "console" | "shell-session" | "terminal" => "shell",
        other => other,
    };
    syntax::lang_by_id(id).unwrap_or_else(|| syntax::detect(&format!("x.{id}"), "auto", ""))
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// The file that `target` names from inside the document at `doc`, or `None` when it isn't a
/// path next to it. Paths to other machines are refused: opening one sends them the user's
/// Windows credentials.
pub fn resolve(doc: &str, target: &str) -> Option<String> {
    let doc = doc.strip_prefix("view://").and_then(|r| r.split_once('/')).map_or(doc, |(_, p)| p);
    let target = percent_decode(target.split(['#', '?']).next().unwrap_or("")).replace('\\', "/");
    if target.is_empty() || target.contains(':') || target.starts_with("//") {
        return None;
    }
    let windows = doc.contains('\\') || doc.as_bytes().get(1) == Some(&b':');
    let dir = if target.starts_with('/') && !windows { "" } else { &doc[..doc.rfind(['/', '\\']).unwrap_or(0)] };
    let sep = if windows { '\\' } else { '/' };
    let mut parts: Vec<&str> = dir.split(['/', '\\']).collect();
    // Going up stops at the drive or the root.
    let floor = 1;
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                if parts.len() > floor {
                    parts.pop();
                }
            }
            p => parts.push(p),
        }
    }
    Some(parts.join(&sep.to_string()))
}

pub fn is_markdown(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("md" | "markdown" | "mdown" | "mkd" | "mdx"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(md: &str) -> Vec<String> {
        parse(md)
            .items
            .iter()
            .map(|i| match &i.kind {
                Kind::Text { inline, level: 0 } => inline.text.clone(),
                Kind::Text { inline, level } => format!("h{level} {}", inline.text),
                Kind::Code { lang, text, .. } => format!("[{lang}] {text}"),
                Kind::Row { cells, .. } => cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" | "),
                Kind::Image { src, alt, .. } => format!("img {src} {alt}"),
                Kind::Rule => "---".into(),
            })
            .collect()
    }

    #[test]
    fn every_kind_of_block_becomes_an_item() {
        let md = "---\na: 1\n---\n# Title\n\nOne *two* **three** `four`\nfive.\n\n- a\n- [x] b\n  1. c\n\n> [!WARNING]\n> careful\n\n```rust\nfn x() {}\n```\n\n| A | B |\n|---|--:|\n| 1 | 2 |\n\n![pic](img/a.png)\n\n---\n\nTerm[^1]\n\n[^1]: The note.\n";
        assert_eq!(
            texts(md),
            ["[yaml] a: 1", "h1 Title", "One two three four five.", "a", "b", "c", "Warning", "careful", "[rust] fn x() {}", "A | B", "1 | 2", "img img/a.png pic", "---", "Term1", "The note."]
        );
        let doc = parse(md);
        assert!(matches!(&doc.items[4].marker, Some(Marker::Task(true, at)) if md[*at..].starts_with("[x]")));
        assert!(matches!(&doc.items[5].marker, Some(Marker::Text(t)) if t == "1."));
        assert_eq!(doc.anchors["title"], 1);
        assert_eq!(doc.anchors["fn:1"], 14);
    }

    #[test]
    fn common_html_is_understood_and_the_rest_keeps_its_text() {
        let md = "<h1 align=\"center\">Hi &amp; bye</h1>\n\n<!-- gone\n-->\n\nPress <kbd>F1</kbd><br>now <foo>x</foo>\n\n<details>\n<summary>More</summary>\n\nHidden **text**\n\n</details>\n\n<p align=\"center\">\n  <img src=\"a.png\" width=\"40\">\n</p>\n\nAfter\n";
        assert_eq!(texts(md), ["h1 Hi & bye", "Press F1\nnow x", "More", "Hidden text", "img a.png ", "After"]);
        let doc = parse(md);
        assert!(doc.items[0].centre && doc.items[4].centre && !doc.items[5].centre);
        assert_eq!((doc.items[2].opens, doc.items[3].fold, doc.items[5].fold), (Some(0), Some(0), None));
        assert!(!doc.folds[0].open);
    }

    #[test]
    fn links_are_found_by_character_and_web_pictures_are_only_links() {
        let doc = parse("Añ [uno](a.md) y https://x.org/a_b(c). ![logo](https://x.org/l.png)");
        let Kind::Text { inline, .. } = &doc.items[0].kind else { panic!() };
        let found: Vec<(String, &str)> = inline.links.iter().map(|(r, u)| (inline.text.chars().skip(r.start).take(r.len()).collect(), u.as_ref())).collect();
        assert_eq!(found, [("uno".into(), "a.md"), ("https://x.org/a_b(c)".into(), "https://x.org/a_b(c)"), ("\u{25a3} logo".into(), "https://x.org/l.png")]);
    }

    #[test]
    fn linked_files_are_looked_for_next_to_the_document_and_never_on_other_machines() {
        assert_eq!(resolve("/srv/docs/a.md", "../img/x%20y.png").as_deref(), Some("/srv/img/x y.png"));
        assert_eq!(resolve("/srv/docs/a.md", "/etc/motd").as_deref(), Some("/etc/motd"));
        assert_eq!(resolve("view://3//srv/a.md", "b.md#part").as_deref(), Some("/srv/b.md"));
        assert_eq!(resolve(r"C:\docs\a.md", "img/x.png").as_deref(), Some(r"C:\docs\img\x.png"));
        assert_eq!(resolve(r"C:\docs\a.md", "../../../x.png").as_deref(), Some(r"C:\x.png"));
        for bad in [r"\\evil\share\x.png", "//evil/x.png", "file://evil/x.png", "C:/x.png", "#top", "..\\\\evil"] {
            let r = resolve(r"C:\docs\a.md", bad);
            assert!(r.as_deref().is_none_or(|p| p.starts_with(r"C:\")), "{bad}: {r:?}");
        }
        assert_eq!(resolve(r"C:\docs\a.md", r"\\evil\share\x.png"), None);
    }

    #[test]
    fn columns_share_the_width() {
        assert_eq!(share(&[50.0, 60.0], &[20.0, 20.0], 200.0), [50.0, 60.0]);
        let s = share(&[50.0, 500.0], &[50.0, 80.0], 300.0);
        assert!((s.iter().sum::<f32>() - 300.0).abs() < 0.01 && s[0] == 50.0);
    }

    fn frame(ctx: &egui::Context, v: &mut MdView, md: &str, wheel: f32) -> Vec<(String, f32)> {
        let wheel = (wheel != 0.0).then(|| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, wheel),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
            source: egui::MouseWheelSource::Unknown,
        });
        frame_at(ctx, v, md, Pos2::new(400.0, 300.0), wheel).0
    }

    fn frame_at(ctx: &egui::Context, v: &mut MdView, md: &str, pointer: Pos2, event: Option<egui::Event>) -> (Vec<(String, f32)>, Vec<MdEvent>) {
        let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))), ..Default::default() };
        input.events.push(egui::Event::PointerMoved(pointer));
        input.events.extend(event);
        let theme = AppTheme::mono_ice();
        let mut events = Vec::new();
        let mut out = ctx.run_ui(input, |ui| events.extend(v.show(ui, md, 1, 14.0, &theme)));
        out.textures_delta.clear();
        let texts = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos.y)),
                _ => None,
            })
            .collect();
        (texts, events)
    }

    fn click(ctx: &egui::Context, v: &mut MdView, md: &str, pos: Pos2) -> Vec<MdEvent> {
        let mut events = frame_at(ctx, v, md, pos, None).1;
        for pressed in [true, false] {
            let press = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            events.extend(frame_at(ctx, v, md, pos, Some(press)).1);
        }
        events
    }

    #[test]
    fn links_sections_and_boxes_answer_to_a_click() {
        let ctx = egui::Context::default();
        let md = format!("[down](#the-end)\n\n[page](b.md)\n\n<details><summary>More</summary>\n\nInside\n\n</details>\n\n- [ ] do\n\n{}\n## The end\n\nBye\n", "word\n\n".repeat(80));
        let mut v = MdView::new(1);
        let seen = frame(&ctx, &mut v, &md, 0.0);
        let y = |seen: &[(String, f32)], t: &str| seen.iter().find(|(s, _)| s == t).unwrap_or_else(|| panic!("no {t} in {seen:?}")).1 + 8.0;
        let left = (900.0 - 14.0 * MAX_WIDTH_EM.min((900.0 - 14.0 * 3.4) / 14.0)) * 0.5;

        let events = click(&ctx, &mut v, &md, Pos2::new(left + 10.0, y(&seen, "page")));
        assert!(matches!(&events[..], [MdEvent::Link(l)] if l == "b.md"));
        // Right of the text there is no link.
        assert!(click(&ctx, &mut v, &md, Pos2::new(left + 300.0, y(&seen, "page"))).is_empty());

        assert!(!seen.iter().any(|(t, _)| t == "Inside"));
        click(&ctx, &mut v, &md, Pos2::new(left + 30.0, y(&seen, "More")));
        let seen = frame(&ctx, &mut v, &md, 0.0);
        assert!(y(&seen, "Inside") > y(&seen, "More"));

        let events = click(&ctx, &mut v, &md, Pos2::new(left + 14.0 * 0.95, y(&seen, "do")));
        assert!(matches!(&events[..], [MdEvent::ToggleTask(at)] if md[*at..].starts_with("[ ] do")));

        click(&ctx, &mut v, &md, Pos2::new(left + 10.0, y(&seen, "down")));
        let seen = frame(&ctx, &mut v, &md, 0.0);
        assert!(y(&seen, "The end") < 600.0);
    }

    fn long_doc(sections: usize) -> String {
        (0..sections)
            .map(|i| format!("## Part {i}\n\n{}\n\n- one\n- two `code` and [link](#part-3)\n\n```rust\nfn f{i}() -> u32 {{ {i} }}\n```\n\n| a | b |\n|---|---|\n| {i} | some text |\n\n", "Words that fill a few lines. ".repeat(i % 17)))
            .collect()
    }

    #[test]
    fn scrolling_up_over_unseen_text_never_makes_it_jump() {
        let ctx = egui::Context::default();
        let md = long_doc(60);
        let mut v = MdView::new(1);
        frame(&ctx, &mut v, &md, 0.0);
        let target = v.doc.anchors["part-40"];
        v.go_to = Some(target);
        let mut before = frame(&ctx, &mut v, &md, 0.0);
        assert!(before.iter().any(|(t, y)| t == "Part 40" && *y < 60.0), "{before:?}");
        for step in 0..120 {
            let now = frame(&ctx, &mut v, &md, if step % 2 == 0 { 60.0 } else { 0.0 });
            // What is in both frames has moved the same, and only down.
            let moves: Vec<f32> = now.iter().filter(|(t, _)| t.starts_with("Part")).filter_map(|(t, y)| before.iter().find(|(b, _)| b == t).map(|(_, b)| y - b)).collect();
            for m in &moves {
                assert!(*m >= -1.0 && *m <= 130.0 && (m - moves[0]).abs() < 1.5, "step {step}: {moves:?}");
            }
            before = now;
        }
    }

    #[test]
    fn a_new_font_texture_lays_the_text_out_again() {
        let ctx = egui::Context::default();
        let mut v = MdView::new(1);
        let first = |v: &MdView| v.slots[0].galleys[0].clone();
        let md = "# Title\n\nText\n";
        ctx.set_visuals(egui::Visuals::dark());
        frame(&ctx, &mut v, md, 0.0);
        let seen = frame(&ctx, &mut v, md, 0.0);
        let dark = first(&v);
        frame(&ctx, &mut v, md, 0.0);
        assert!(Arc::ptr_eq(&dark, &first(&v)), "kept while nothing changes");
        ctx.set_visuals(egui::Visuals::light());
        frame(&ctx, &mut v, md, 0.0);
        assert_eq!(frame(&ctx, &mut v, md, 0.0), seen, "in the same place");
        assert!(!Arc::ptr_eq(&dark, &first(&v)), "light themes draw their glyphs differently");
    }

    #[test]
    fn only_what_is_seen_is_laid_out() {
        let ctx = egui::Context::default();
        let md = long_doc(2000);
        let mut v = MdView::new(1);
        v.set_doc(parse(&md), 1);
        frame(&ctx, &mut v, &md, 0.0);
        let laid = v.slots.iter().filter(|s| !s.galleys.is_empty()).count();
        assert!(v.slots.len() > 10_000 && laid < 60, "{laid} of {}", v.slots.len());
    }

    /// `cargo test -p ams-app --release markdown_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn markdown_cost() {
        let ctx = egui::Context::default();
        let md = long_doc(6000);
        let t = std::time::Instant::now();
        let doc = parse(&md);
        println!("parse {:.1} MB: {:?}, {} items", md.len() as f32 / 1e6, t.elapsed(), doc.items.len());
        let mut v = MdView::new(1);
        v.set_doc(doc, 1);
        let t = std::time::Instant::now();
        frame(&ctx, &mut v, &md, 0.0);
        println!("first frame: {:?}", t.elapsed());
        let t = std::time::Instant::now();
        for _ in 0..200 {
            frame(&ctx, &mut v, &md, 0.0);
        }
        println!("idle frame: {:?}", t.elapsed() / 200);
        let t = std::time::Instant::now();
        for _ in 0..200 {
            frame(&ctx, &mut v, &md, -200.0);
        }
        println!("scrolling frame: {:?}", t.elapsed() / 200);
    }
}
