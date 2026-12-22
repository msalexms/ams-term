//! First-run welcome tour and the "What's new" note shown once after an update.

use std::collections::BTreeMap;

use egui::{Align, Align2, Context, CornerRadius, RichText, Stroke, Ui, Vec2};

use crate::actions::AppAction;
use crate::keymap::shortcut_text;
use crate::theme::AppTheme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GuideKind {
    Welcome,
    WhatsNew,
}

#[derive(Clone, Copy, Debug)]
pub struct GuideState {
    pub kind: GuideKind,
    pub page: usize,
}

impl GuideState {
    pub fn new(kind: GuideKind) -> Self {
        Self { kind, page: 0 }
    }
}

/// Highlights of the current version, shown once after an update.
pub const WHATS_NEW: &[(&str, &str)] = &[
    ("More files open in the editor", "PDFs, video, audio, more image formats and binaries (as a hex view), local or on a server. Markdown opens rendered; Ctrl+Shift+V switches to the text. The status bar changes the text encoding."),
    ("Terminals", "Right-click a local shell to open it as administrator. Commands have some space around them (Settings → Terminal), and selected text on the line you are typing can be erased with Backspace."),
    ("Files on every local terminal", "PowerShell, Command Prompt and Git Bash tabs have a Files panel too, and each kind of file has its own icon. Ctrl+click a bookmark takes the terminal to that folder."),
    ("Back where you left off", "Tabs reopen in the folder they were in, with their open files. Session folders fold, and sessions can be dragged between them."),
    ("AI agents", "Agents can run commands apart from your terminal, follow logs and sync folders. The AI Hub shows each request and its answer, and you choose which tools they get."),
    ("Lighter", "Less than half the memory and CPU of the previous version, and smoother with busy terminals."),
];

struct Page {
    title: &'static str,
    lines: Vec<(String, String)>,
}

fn pages(keys: &BTreeMap<String, String>) -> Vec<Page> {
    let k = |id: &str| {
        let t = shortcut_text(keys, id);
        if t.is_empty() { "(unassigned)".to_string() } else { t }
    };
    vec![
        Page {
            title: "Welcome to AMS Term",
            lines: vec![
                ("Terminals".into(), "Local shells (PowerShell, WSL…) and SSH servers, in tabs and split panes.".into()),
                ("Files".into(), format!("Browse and edit the files of a server without leaving the window. Open the panel with {}.", k("sftp.toggle"))),
                ("Editor".into(), "A fast built-in editor that also opens huge log files.".into()),
                ("AI agents".into(), "Optional: let AI tools drive your terminals through a local server (Settings → AI agents).".into()),
            ],
        },
        Page {
            title: "Connect to a server",
            lines: vec![
                ("Add one".into(), "Press the + in the Sessions panel, fill in host, user and how you log in. 'Test connection' checks it before you save.".into()),
                ("Already use OpenSSH?".into(), "Import your hosts from ~/.ssh/config in one click (Sessions panel menu, or Settings → Sessions).".into()),
                ("Stay organised".into(), "Folders, favourites (star) and colour labels — right-click a session to colour it or move it to a folder. Red for production is a good habit.".into()),
                ("Safe by default".into(), "Passwords go to the Windows credential vault, never to a file. Each server's key is remembered and a change is refused (Settings → Sessions → Trusted servers).".into()),
            ],
        },
        Page {
            title: "Files and editor",
            lines: vec![
                ("Select".into(), "Click, Ctrl-click, Shift-click, or drag a box over files and folders.".into()),
                ("Right-click".into(), "Open, download, rename, cut/copy/paste, permissions, properties, delete… Drag a file onto a folder to move it.".into()),
                ("In the terminal".into(), "Ctrl+click a file path in the output to open it in the editor.".into()),
                ("Big logs".into(), "Ctrl+G goes to a line or a time; the ERROR / WARN buttons in the find bar jump between problems; Filter puts matching lines in a new tab.".to_string()),
            ],
        },
        Page {
            title: "Keyboard shortcuts",
            lines: vec![
                (k("palette"), "Command palette — find anything".into()),
                (k("tab.new"), "New tab".into()),
                (format!("{} / {}", k("tab.next"), k("tab.prev")), "Next / previous tab".into()),
                (k("pane.split_h"), "Split the pane".into()),
                (k("find.terminal"), "Find in the terminal".into()),
                (k("settings"), "Settings (every shortcut can be changed there)".into()),
            ],
        },
    ]
}

/// Draws the guide. Returns nothing; talks to the app through `actions`.
pub fn render_guide(
    ctx: &Context,
    state: &mut Option<GuideState>,
    keys: &BTreeMap<String, String>,
    theme: &AppTheme,
    actions: &mut Vec<AppAction>,
) {
    let Some(mut st) = *state else { return };
    let whats_new = st.kind == GuideKind::WhatsNew;
    let pages = if whats_new { Vec::new() } else { pages(keys) };
    let last = if whats_new { 0 } else { pages.len() - 1 };
    st.page = st.page.min(last);

    let mut finish = false;
    let mut action: Option<AppAction> = None;
    let mut step: i32 = 0;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        finish = true;
    }

    egui::Window::new("ams_guide")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(520.0, 0.0))
        .frame(
            egui::Frame::new()
                .fill(theme.bg_surface)
                .stroke(Stroke::new(1.0, theme.border))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(egui::Margin::same(22)),
        )
        .show(ctx, |ui| {
            ui.set_min_width(476.0);
            let title = if whats_new { "What's new" } else { pages[st.page].title };
            ui.label(RichText::new(title).size(19.0).strong().color(theme.fg_primary));
            if whats_new {
                ui.label(
                    RichText::new(format!("AMS Term {}", env!("CARGO_PKG_VERSION")))
                        .size(11.5)
                        .color(theme.fg_muted),
                );
            } else {
                ui.label(
                    RichText::new(format!("Step {} of {}", st.page + 1, pages.len()))
                        .size(11.0)
                        .color(theme.fg_muted),
                );
            }
            ui.add_space(12.0);
            if whats_new {
                for (head, body) in WHATS_NEW {
                    row(ui, head, body, theme, false);
                }
            } else {
                let mono = st.page == last;
                for (head, body) in &pages[st.page].lines {
                    row(ui, head, body, theme, mono);
                }
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if !whats_new {
                    if ui.small_button("Skip").clicked() {
                        finish = true;
                    }
                    ui.add_space(8.0);
                    for i in 0..pages.len() {
                        let c = if i == st.page { theme.accent } else { theme.border };
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.5, c);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if whats_new {
                        if accent_button(ui, "Got it", theme) {
                            finish = true;
                        }
                    } else if st.page == last {
                        if accent_button(ui, "Start", theme) {
                            finish = true;
                        }
                        if ui.button("Add a server").clicked() {
                            action = Some(AppAction::OpenSessionEditor(None));
                            finish = true;
                        }
                        if ui.button("Import ~/.ssh/config").clicked() {
                            action = Some(AppAction::ImportSshConfig);
                            finish = true;
                        }
                    } else {
                        if accent_button(ui, "Next", theme) {
                            step = 1;
                        }
                        if st.page > 0 && ui.button("Back").clicked() {
                            step = -1;
                        }
                    }
                });
            });
        });

    if step != 0 {
        st.page = (st.page as i32 + step).clamp(0, last as i32) as usize;
    }
    if let Some(a) = action {
        actions.push(a);
    }
    if finish {
        actions.push(AppAction::GuideDone);
        *state = None;
    } else {
        *state = Some(st);
    }
}

fn row(ui: &mut Ui, head: &str, body: &str, theme: &AppTheme, mono_head: bool) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui(Vec2::new(150.0, 0.0), |ui| {
            let mut t = RichText::new(head).size(12.5).strong().color(theme.accent);
            if mono_head {
                t = t.monospace();
            }
            ui.label(t);
        });
        ui.add(egui::Label::new(RichText::new(body).size(12.5).color(theme.fg_primary)).wrap());
    });
    ui.add_space(5.0);
}

fn accent_button(ui: &mut Ui, label: &str, theme: &AppTheme) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).color(theme.on_accent()))
            .fill(theme.accent)
            .min_size(Vec2::new(78.0, 30.0)),
    )
    .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_content_and_shortcuts_resolve() {
        let p = pages(&BTreeMap::new());
        assert_eq!(p.len(), 4);
        for page in &p {
            assert!(!page.lines.is_empty());
            for (h, b) in &page.lines {
                assert!(!h.is_empty() && !b.is_empty());
                assert!(!h.contains("unassigned"), "default shortcut missing: {h}");
            }
        }
    }

    #[test]
    fn overridden_shortcuts_show_up() {
        let mut k = BTreeMap::new();
        k.insert("palette".to_string(), "Ctrl+P".to_string());
        let p = pages(&k);
        assert!(p[3].lines.iter().any(|(h, _)| h == "Ctrl+P"));
    }

    #[test]
    fn the_guide_renders_every_page_and_finishes() {
        let theme = AppTheme::from_name(ams_core::ThemeName::MonoIce);
        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        for kind in [GuideKind::Welcome, GuideKind::WhatsNew] {
            let mut st = Some(GuideState { kind, page: 99 });
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                render_guide(ui.ctx(), &mut st, &BTreeMap::new(), &theme, &mut actions);
            });
            out.textures_delta.clear();
            assert!(st.is_some(), "still open until the user finishes");
        }
        // Escape closes it and records that it was seen.
        let mut st = Some(GuideState::new(GuideKind::Welcome));
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut out = ctx.run_ui(input, |ui| {
            render_guide(ui.ctx(), &mut st, &BTreeMap::new(), &theme, &mut actions);
        });
        out.textures_delta.clear();
        assert!(st.is_none());
        assert!(actions.iter().any(|a| matches!(a, AppAction::GuideDone)));
    }
}
