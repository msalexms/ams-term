//! Checks the files that instruct coding agents: `AGENTS.md`, `CLAUDE.md`, `.claude/rules/`,
//! `.claude/skills/` and `docs/decisions/`. An instruction that is stale, broken or too long to
//! read in one go is followed anyway, so these fail the build instead of relying on review.
//!
//! The budgets and the reasons for them are in `.claude/rules/agent-docs.md`.

use std::path::{Path, PathBuf};

/// Files allowed over budget, with the size they may not grow past: (path, max lines, max bytes).
/// Keep it empty. An entry needs a reason next to it and an owner's yes.
const EXCEPTIONS: &[(&str, usize, usize)] = &[];

const ROOT_FILES: &[&str] = &["AGENTS.md", "CLAUDE.md"];
const AUTHORING_GUIDE: &str = ".claude/rules/agent-docs.md";
/// Folders whose output is never committed; paths into them can't be checked.
const BUILD_OUTPUT: &[&str] = &["target/", "dist/"];

struct Budget {
    lines: usize,
    bytes: usize,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn rel(path: &Path) -> String {
    path.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/")
}

fn md_files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            md_files_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
}

/// Every agent doc, as repo-relative paths with `/`.
fn agent_docs() -> Vec<String> {
    let root = root();
    let mut files = Vec::new();
    for dir in [".claude/rules", ".claude/skills", "docs/decisions"] {
        md_files_under(&root.join(dir), &mut files);
    }
    let mut docs: Vec<String> = ROOT_FILES.iter().map(|s| s.to_string()).collect();
    docs.extend(files.iter().map(|p| rel(p)));
    docs.sort();
    docs
}

fn budget(doc: &str) -> Budget {
    if ROOT_FILES.contains(&doc) {
        Budget { lines: 200, bytes: 24_000 }
    } else if doc == AUTHORING_GUIDE {
        Budget { lines: 60, bytes: 6_000 }
    } else if doc.starts_with("docs/decisions/") {
        Budget { lines: 39, bytes: 50_000 }
    } else if doc.ends_with("/SKILL.md") {
        // Roughly 5,000 tokens.
        Budget { lines: 500, bytes: 20_000 }
    } else {
        Budget { lines: 500, bytes: 50_000 }
    }
}

fn read(doc: &str) -> String {
    std::fs::read_to_string(root().join(doc)).unwrap_or_else(|e| panic!("can't read {doc}: {e}"))
}

/// The lines that are prose: no YAML frontmatter, no fenced code. Each with its 1-based number.
fn prose_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut lines = text.lines().enumerate().peekable();
    if lines.peek().is_some_and(|(_, l)| l.trim() == "---") {
        lines.next();
        for (_, l) in lines.by_ref() {
            if l.trim() == "---" {
                break;
            }
        }
    }
    let mut in_fence = false;
    for (i, line) in lines {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence {
            out.push((i + 1, line));
        }
    }
    out
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|&c| c == '#').count();
    (level > 0 && line[level..].starts_with(' ')).then(|| (level, line[level..].trim()))
}

/// GitHub's anchor for a heading.
fn slug(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == ' ' || *c == '_')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// Inline code spans in a line (outside fences).
fn code_spans(line: &str) -> Vec<&str> {
    line.split('`').skip(1).step_by(2).collect()
}

/// A code span that names a file or folder of this repository, minus any `:line` suffix: a
/// slash-separated path whose first folder exists at the root, or that ends in a file extension.
/// Other slashed spans (`releases/latest`, an API route) are left alone.
fn as_repo_path(span: &str) -> Option<&str> {
    let path = span.split(':').next().unwrap();
    // SKILL.md is the common name of a skill entry point, not a root file.
    if !path.contains('/') && path != "SKILL.md" && (path.ends_with(".md") || matches!(path, "Cargo.toml" | "Cargo.lock")) {
        return Some(path);
    }
    let path_chars = path.chars().all(|c| c.is_ascii_alphanumeric() || "_.-/".contains(c));
    let looks_like_file = path.rsplit('/').next().is_some_and(|name| name.contains('.') && !name.ends_with('.'));
    let first = path.split('/').next().unwrap();
    let ok = path_chars
        && path.contains('/')
        && !path.starts_with('/')
        && !path.contains("//")
        && !BUILD_OUTPUT.iter().any(|b| path.starts_with(b))
        && (looks_like_file || root().join(first).is_dir());
    ok.then(|| path.trim_end_matches('/'))
}

/// Markdown link targets `](target)` in a line, skipping web links.
fn link_targets(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(i) = rest.find("](") {
        rest = &rest[i + 2..];
        let Some(end) = rest.find(')') else { break };
        let target = &rest[..end];
        if !target.contains("://") && !target.starts_with("mailto:") {
            out.push(target);
        }
        rest = &rest[end..];
    }
    out
}

fn anchors(doc: &str) -> Vec<String> {
    prose_lines(&read(doc)).iter().filter_map(|(_, l)| heading(l)).map(|(_, t)| slug(t)).collect()
}

/// Everything wrong with one doc, each as "file:line: problem. How to fix."
fn problems(doc: &str, map: &[&str]) -> Vec<String> {
    let text = read(doc);
    let mut out = Vec::new();
    let lines = text.lines().count();
    let bytes = text.len();

    let b = budget(doc);
    let (max_lines, max_bytes) = match EXCEPTIONS.iter().find(|(p, _, _)| *p == doc) {
        Some(&(_, l, by)) => (l, by),
        None => (b.lines, b.bytes),
    };
    if lines > max_lines || bytes > max_bytes {
        out.push(format!(
            "{doc}: {lines} lines / {bytes} bytes, over its budget of {max_lines} lines / {max_bytes} bytes. \
             Cut what the code already says, or split it into one topic per file (see {AUTHORING_GUIDE})."
        ));
    }

    let prose = prose_lines(&text);
    if lines > 100 && !prose.iter().take(25).any(|(_, l)| heading(l) == Some((2, "Contents"))) {
        out.push(format!("{doc}: {lines} lines and no `## Contents` index in its first lines. Add one that lists the sections."));
    }

    let mut prev = 0;
    for &(n, line) in &prose {
        if let Some((level, title)) = heading(line) {
            if level > prev + 1 {
                out.push(format!("{doc}:{n}: heading `{title}` is level {level} right after level {prev}. Don't skip levels."));
            }
            prev = level;
        }
    }

    let dir = Path::new(doc).parent().unwrap_or(Path::new(""));
    for &(n, line) in &prose {
        for span in code_spans(line) {
            if let Some(path) = as_repo_path(span)
                && !root().join(path).exists()
                && !(doc.starts_with(".claude/skills/") && root().join(dir).join(path).exists())
            {
                out.push(format!("{doc}:{n}: `{path}` doesn't exist. Fix the path, or remove the line if the file is gone."));
            }
        }
        for target in link_targets(line) {
            let (file, anchor) = target.split_once('#').unwrap_or((target, ""));
            let file_rel = if file.is_empty() { doc.to_string() } else { rel_join(dir, file) };
            if !root().join(&file_rel).exists() {
                out.push(format!("{doc}:{n}: link to `{target}` doesn't resolve. Point it at an existing file."));
            } else if !anchor.is_empty() && file_rel.ends_with(".md") && !anchors(&file_rel).contains(&anchor.to_string()) {
                out.push(format!("{doc}:{n}: no heading `#{anchor}` in {file_rel}. Use an existing heading's anchor."));
            }
        }
    }

    // Root files are the map itself; a skill's reference files are reached from its SKILL.md.
    if !ROOT_FILES.contains(&doc) {
        let skill_ref = doc.starts_with(".claude/skills/") && !doc.ends_with("/SKILL.md");
        if skill_ref {
            let skill_dir = doc.split('/').take(3).collect::<Vec<_>>().join("/");
            let skill = read(&format!("{skill_dir}/SKILL.md"));
            if !prose_lines(&skill).iter().any(|(_, line)| {
                link_targets(line).into_iter().map(|s| s.split('#').next().unwrap()).chain(code_spans(line))
                    .any(|s| s == doc || rel_join(Path::new(&skill_dir), s) == doc)
            }) {
                out.push(format!("{doc}: its SKILL.md never mentions it. Link it from {skill_dir}/SKILL.md or delete it."));
            }
        } else if !doc.starts_with("docs/decisions/") && !map.contains(&doc) {
            out.push(format!("{doc}: not in the map in AGENTS.md. Add a row saying when to read it."));
        }
    }
    out
}

fn rel_join(dir: &Path, file: &str) -> String {
    let mut parts: Vec<String> = dir.to_string_lossy().replace('\\', "/").split('/').filter(|s| !s.is_empty()).map(String::from).collect();
    for part in file.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p.to_string()),
        }
    }
    parts.join("/")
}

/// Only the destination column of a routing row counts, not examples elsewhere in the file.
fn map_paths(text: &str) -> Vec<&str> {
    prose_lines(text).into_iter().map(|(_, line)| line)
        .skip_while(|line| heading(line) != Some((2, "Map"))).skip(1)
        .take_while(|line| !matches!(heading(line), Some((1 | 2, _))))
        .filter_map(|line| line.trim().strip_prefix('|')?.split_once('|').map(|(_, target)| target))
        .flat_map(|target| code_spans(target).into_iter().chain(link_targets(target)))
        .map(|path| path.split('#').next().unwrap())
        .collect()
}

#[test]
fn map_ignores_mentions_outside_routing_rows() {
    let text = "`intro.md`\n## Map\n| `source.md` | `rule.md` |\n| Change | [guide](guide.md#start) |\n```\n| X | `example.md` |\n```\n## Other\n| X | `extra.md` |";
    assert_eq!(map_paths(text), ["rule.md", "guide.md"]);
}

#[test]
fn agent_docs_are_within_budget_and_resolve() {
    let text = read("AGENTS.md");
    let map = map_paths(&text);
    let all: Vec<String> = agent_docs().iter().flat_map(|d| problems(d, &map)).collect();
    assert!(all.is_empty(), "agent docs need fixing:\n  {}", all.join("\n  "));
}

#[test]
fn decisions_folder_is_in_the_map() {
    let text = read("AGENTS.md");
    assert!(map_paths(&text).contains(&"docs/decisions/"), "AGENTS.md doesn't point to docs/decisions/. Add it to the map.");
}

#[test]
fn claude_md_imports_agents_md() {
    let text = read("CLAUDE.md");
    assert!(
        text.lines().eq(["@AGENTS.md"]),
        "Keep only `@AGENTS.md` in CLAUDE.md. Put shared instructions in AGENTS.md."
    );
}

#[test]
fn exception_list_stays_empty() {
    assert!(
        EXCEPTIONS.is_empty(),
        "EXCEPTIONS in this file has entries. Bring those docs back within budget instead; \
         if the owner agreed to an exception, write the reason next to it and change this test."
    );
}
