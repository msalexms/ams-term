//! The AI Hub panel: what agents asked for, and what they have running. How they connect and
//! what they may do is in Settings > AI agents.

use std::time::Duration;

use ams_core::{AgentEvent, Job, JobKind, JobStatus, JobSummary};

use super::*;

/// What the panel remembers between frames.
#[derive(Default)]
pub(super) struct HubState {
    filter: String,
    issues_only: bool,
    open: Option<Open>,
}

/// The dialog on screen.
enum Open {
    /// A call, with its texts already laid out for reading: they can be 64 KB.
    Call { event: Arc<AgentEvent>, request: Option<String>, response: Option<String> },
    Job(Arc<Job>),
}

impl Open {
    fn call(event: &Arc<AgentEvent>) -> Self {
        let pretty = |text: &String| {
            serde_json::from_str::<serde_json::Value>(text)
                .ok()
                .filter(|v| v.is_object() || v.is_array())
                .and_then(|v| serde_json::to_string_pretty(&v).ok())
                .unwrap_or_else(|| text.clone())
        };
        Self::Call { event: event.clone(), request: event.request.clone(), response: event.response.as_ref().map(pretty) }
    }

    fn is_call(&self, ev: &AgentEvent) -> bool {
        matches!(self, Self::Call { event, .. } if event.id == ev.id)
    }
}

/// A call's colour and word: blocked by the guard, ran with an error, or fine.
fn call_status(ev: &AgentEvent, theme: &AppTheme) -> (Color32, &'static str) {
    if !ev.allowed {
        (theme.status_err, "Blocked")
    } else if ev.failed {
        (theme.status_warn, "Error")
    } else {
        (theme.status_ok, "OK")
    }
}

fn job_status(s: &JobSummary, theme: &AppTheme) -> (Color32, String) {
    match (s.status, s.exit_code) {
        (JobStatus::Running, _) => (theme.accent, "Running".into()),
        (JobStatus::Failed, _) => (theme.status_err, "Failed".into()),
        (JobStatus::Stopped, _) => (theme.status_warn, "Stopped".into()),
        (JobStatus::Finished, Some(code)) if code != 0 => (theme.status_warn, format!("Exit {code}")),
        (JobStatus::Finished, _) => (theme.status_ok, "Done".into()),
    }
}

fn format_duration(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        1000..60_000 => format!("{:.1} s", ms as f64 / 1000.0),
        _ => format!("{}m {:02}s", ms / 60_000, ms / 1000 % 60),
    }
}

/// One line of text cut with `…` to `width`.
fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(8.0));
    ui.painter().layout_job(job)
}

pub(super) fn render(ui: &mut Ui, atlas: &PixelIconAtlas, hub: &mut HubState, manager: &Arc<SessionManager>, agent_port: u16, theme: &AppTheme, actions: &mut Vec<AppAction>) {
    // Only when something is not as usual; the status bar always shows it.
    let notice = match manager.permission_mode() {
        _ if agent_port == 0 => Some((theme.status_err, "The MCP server is off")),
        AgentPermissionMode::Paused => Some((theme.status_err, "Paused: every call is blocked")),
        AgentPermissionMode::ReadOnly => Some((theme.status_warn, "Read only: agents can look, not act")),
        AgentPermissionMode::FullAccess => None,
    };
    if let Some((color, text)) = notice {
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::new(18.0, 16.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.0, color);
            ui.label(RichText::new(text).size(11.5).color(theme.fg_muted));
        });
        ui.add_space(4.0);
    }

    let events = manager.recent_agent_events();
    let jobs = manager.jobs().all();
    if events.is_empty() && jobs.is_empty() {
        ui.add_space((ui.available_height() * 0.28).clamp(16.0, 120.0));
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            atlas.paint_colored(ui.painter(), PixelIcon::AiRobot, r, alpha_c(theme.fg_muted, 170));
            ui.add_space(10.0);
            ui.label(RichText::new("No requests yet").size(13.0).color(theme.fg_primary));
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("What your AI agents ask for shows here, with the answer they get.").size(11.5).color(theme.fg_muted)).wrap_mode(egui::TextWrapMode::Wrap));
            ui.add_space(12.0);
            if tool_button(ui, atlas, Glyph::None, Some("Connect an agent\u{2026}"), false, BtnKind::Primary, true, "How to connect Claude Code, Cursor or OpenCode", theme).clicked() {
                actions.push(AppAction::OpenAgentSettings);
            }
        });
        hub.open = None;
        return;
    }

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let field_w = (ui.available_width() - 56.0).max(90.0);
        egui::Frame::new()
            .fill(theme.bg_surface)
            .stroke(Stroke::new(1.0, theme.border))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_min_width(field_w - 20.0);
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    let (icon, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    atlas.paint_colored(ui.painter(), PixelIcon::Search, icon, theme.fg_muted);
                    ui.add(
                        egui::TextEdit::singleline(&mut hub.filter)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .font(FontId::proportional(12.5))
                            .hint_text("Search…")
                            .desired_width((field_w - 49.0).max(40.0)),
                    );
                });
            });
        ui.scope(|ui| {
            if pill_button(ui, "Issues", hub.issues_only, theme) {
                hub.issues_only = !hub.issues_only;
            }
        })
        .response
        .on_hover_text("Only blocked calls and calls that failed");
    });
    ui.add_space(8.0);

    let needle = hub.filter.trim().to_lowercase();
    let shown: Vec<&Arc<AgentEvent>> = events
        .iter()
        .rev()
        .filter(|ev| !hub.issues_only || !ev.allowed || ev.failed)
        .filter(|ev| needle.is_empty() || [ev.tool.as_str(), ev.summary.as_str(), ev.session_id.as_deref().unwrap_or("")].iter().any(|t| t.to_lowercase().contains(&needle)))
        .collect();

    egui::ScrollArea::vertical().id_salt("agent_activity").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        if !jobs.is_empty() {
            section_title(ui, "Jobs", Some(jobs.len()), theme);
            for job in jobs.iter().rev() {
                let selected = matches!(&hub.open, Some(Open::Job(j)) if j.id == job.id);
                if job_row(ui, job, selected, theme) {
                    hub.open = Some(Open::Job(job.clone()));
                }
            }
            if jobs.iter().any(|j| j.is_running()) {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            ui.add_space(10.0);
        }
        ui.horizontal(|ui| {
            section_title(ui, "Requests", Some(shown.len()), theme);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let clear = ui.add(egui::Button::new(RichText::new("Clear").size(10.5).color(theme.fg_muted)).frame(false));
                if clear.on_hover_text("Forget the requests listed here").on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    manager.clear_agent_events();
                }
            });
        });
        if shown.is_empty() {
            ui.label(RichText::new(if events.is_empty() { "No requests." } else { "No request matches." }).size(11.5).color(theme.fg_muted));
        }
        // Rows out of view only take their place: the list can hold 200.
        for ev in shown {
            let selected = hub.open.as_ref().is_some_and(|o| o.is_call(ev));
            let (tone, word) = call_status(ev, theme);
            let mut meta = ev.timestamp.with_timezone(&chrono::Local).format("%H:%M:%S").to_string();
            if let Some(ms) = ev.duration_ms {
                meta = format!("{}  \u{b7}  {meta}", format_duration(ms));
            }
            if row(ui, tone, &ev.tool, (word != "OK").then_some(word), &meta, &ev.summary, selected, 0.0, theme).is_some_and(|r| r.clicked()) {
                hub.open = Some(Open::call(ev));
            }
        }
    });

    let closed = match &hub.open {
        Some(Open::Call { event, request, response }) => call_dialog(ui.ctx(), atlas, event, request.as_deref(), response.as_deref(), theme),
        Some(Open::Job(job)) => job_dialog(ui.ctx(), atlas, job, theme),
        None => false,
    };
    if closed {
        hub.open = None;
    }
}

/// Two lines: a state dot, the name and when; then what it did. `None` when out of view.
#[allow(clippy::too_many_arguments)]
fn row(ui: &mut Ui, tone: Color32, name: &str, word: Option<&str>, meta: &str, detail: &str, selected: bool, keep_right: f32, theme: &AppTheme) -> Option<egui::Response> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.contains_pointer() || selected {
        ui.painter().rect_filled(rect, CornerRadius::same(8), if selected { alpha_c(theme.accent, 36) } else { theme.bg_hover });
    }
    ui.painter().circle_filled(Pos2::new(rect.left() + 11.0, rect.top() + 13.0), 3.0, tone);
    let (left, right) = (rect.left() + 21.0, rect.right() - 8.0 - keep_right);
    let meta = one_line(ui, meta, FontId::proportional(10.5), theme.fg_muted, 130.0);
    let meta_x = right - meta.size().x;
    let word = word.map(|w| one_line(ui, w, FontId::proportional(10.5), tone, 60.0));
    let word_w = word.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let name = one_line(ui, name, FontId::proportional(12.5), theme.fg_primary, meta_x - left - word_w - 8.0);
    let name_w = name.size().x;
    let detail = one_line(ui, detail, FontId::proportional(11.0), theme.fg_muted, right - left);
    let p = ui.painter();
    p.galley(Pos2::new(left, rect.top() + 4.0), name, theme.fg_primary);
    if let Some(g) = word {
        p.galley(Pos2::new(left + name_w + 7.0, rect.top() + 6.0), g, tone);
    }
    p.galley(Pos2::new(meta_x, rect.top() + 6.0), meta, theme.fg_muted);
    p.galley(Pos2::new(left, rect.top() + 21.0), detail, theme.fg_muted);
    Some(resp)
}

/// Returns true when clicked to open it.
fn job_row(ui: &mut Ui, job: &Arc<Job>, selected: bool, theme: &AppTheme) -> bool {
    let s = job.summary();
    let (tone, word) = job_status(&s, theme);
    let running = s.status == JobStatus::Running;
    let kind = match s.kind {
        JobKind::Command => "Command",
        JobKind::FollowLog => "Log",
        JobKind::Sync => "Folder sync",
    };
    let stop_w = if running { 28.0 } else { 0.0 };
    let Some(resp) = row(ui, tone, kind, Some(&word), &format_duration(s.elapsed_ms), &s.title, selected, stop_w, theme) else { return false };
    if running {
        let rect = Rect::from_center_size(Pos2::new(resp.rect.right() - 17.0, resp.rect.center().y), Vec2::splat(22.0));
        let stop = ui.interact(rect, resp.id.with("stop"), Sense::click()).on_hover_text("Stop").on_hover_cursor(CursorIcon::PointingHand);
        if stop.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(6), theme.bg_surface);
        }
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), Vec2::splat(8.0)), CornerRadius::same(2), if stop.hovered() { theme.status_err } else { theme.fg_muted });
        if stop.clicked() {
            job.request_stop();
            return false;
        }
    }
    resp.clicked()
}

/// Read-only text that can be selected, with its name and a copy button above.
fn code_section(ui: &mut Ui, atlas: &PixelIconAtlas, title: &str, text: &str, height: f32, follow: bool, theme: &AppTheme) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title.to_uppercase()).size(10.0).color(theme.fg_muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if compact_copy_button(ui, atlas, "Copy", theme) {
                ui.ctx().copy_text(text.to_string());
            }
        });
    });
    egui::Frame::new()
        .fill(theme.bg_terminal)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt(("agent_code", title)).max_height(height).min_scrolled_height(height).auto_shrink([false, true]).stick_to_bottom(follow).show(ui, |ui| {
                let mut view = text;
                ui.add(
                    egui::TextEdit::multiline(&mut view)
                        .font(FontId::monospace(11.5))
                        .text_color(if theme.is_dark_term { theme.term_fg } else { theme.fg_primary })
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .desired_rows(1)
                        .desired_width(f32::INFINITY),
                );
            });
        });
}

fn status_line(ui: &mut Ui, tone: Color32, word: &str, text: &str, theme: &AppTheme) {
    ui.horizontal(|ui| {
        egui::Frame::new().fill(tone.gamma_multiply(0.16)).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(7, 2)).show(ui, |ui| {
            ui.label(RichText::new(word).size(11.0).color(tone));
        });
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(theme.fg_primary)).truncate()).on_hover_text(text);
    });
}

fn dialog_size(ctx: &egui::Context) -> (f32, f32) {
    let screen = ctx.content_rect().size();
    (720.0_f32.min(screen.x - 32.0).max(320.0), (screen.y - 330.0).clamp(120.0, 340.0))
}

/// The request and response of one call. Returns true once dismissed.
fn call_dialog(ctx: &egui::Context, atlas: &PixelIconAtlas, ev: &AgentEvent, request: Option<&str>, response: Option<&str>, theme: &AppTheme) -> bool {
    let (tone, word) = call_status(ev, theme);
    let mut meta = vec![ev.timestamp.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()];
    meta.extend(ev.duration_ms.map(format_duration));
    meta.extend(ev.session_id.clone());
    let (width, body_h) = dialog_size(ctx);
    let mut done = false;
    let close = dialog_shell(ctx, "agent_call", &ev.tool, &meta.join("  \u{b7}  "), width, theme, |ui, part| match part {
        Part::Body => {
            status_line(ui, tone, word, &ev.summary, theme);
            ui.add_space(2.0);
            let note = |ui: &mut Ui, title: &str, text: &str| {
                ui.label(RichText::new(title).size(10.0).color(theme.fg_muted));
                ui.label(RichText::new(text).size(12.0).color(theme.fg_muted));
            };
            match request {
                Some(r) if r.trim() != "{}" => code_section(ui, atlas, "Request", r, body_h * 0.35, false, theme),
                Some(_) => note(ui, "REQUEST", "This tool was called without parameters."),
                None => note(ui, "REQUEST", "Not recorded: only MCP tool calls keep their request and response."),
            }
            ui.add_space(4.0);
            match response {
                Some(r) if !r.trim().is_empty() => code_section(ui, atlas, "Response", r, body_h * 0.65, false, theme),
                Some(_) => note(ui, "RESPONSE", "The answer was empty."),
                None => {}
            }
        }
        Part::Footer => done |= dlg_button(ui, "Close", true, theme).clicked(),
    });
    close || done
}

/// A job's output as it grows. Returns true once dismissed.
fn job_dialog(ctx: &egui::Context, atlas: &PixelIconAtlas, job: &Arc<Job>, theme: &AppTheme) -> bool {
    let s = job.summary();
    let (tone, word) = job_status(&s, theme);
    let running = s.status == JobStatus::Running;
    if running {
        ctx.request_repaint_after(Duration::from_millis(250));
    }
    let (width, body_h) = dialog_size(ctx);
    let mut done = false;
    let title = match s.kind {
        JobKind::Command => "Command",
        JobKind::FollowLog => "Log",
        JobKind::Sync => "Folder sync",
    };
    let close = dialog_shell(ctx, "agent_job", title, &format!("{}  \u{b7}  {}  \u{b7}  {}", s.job_id, format_duration(s.elapsed_ms), s.session_id), width, theme, |ui, part| match part {
        Part::Body => {
            status_line(ui, tone, &word, s.error.as_deref().unwrap_or(&s.title), theme);
            ui.add_space(2.0);
            code_section(ui, atlas, "Output", &job.tail(48 * 1024), body_h, true, theme);
        }
        Part::Footer => {
            done |= dlg_button(ui, "Close", true, theme).clicked();
            if running && dlg_button(ui, "Stop", false, theme).clicked() {
                job.request_stop();
            }
        }
    });
    close || done
}

#[cfg(test)]
mod tests {
    use super::*;
    use ams_core::AgentCallDetail;

    fn frame(ctx: &egui::Context, atlas: &PixelIconAtlas, hub: &mut HubState, manager: &Arc<SessionManager>) -> Vec<String> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.set_width(300.0);
            render(ui, atlas, hub, manager, 7878, &AppTheme::mono_ice(), &mut Vec::new());
        });
        out.textures_delta.clear();
        fn texts(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        out.shapes.iter().for_each(|s| texts(&s.shape, &mut found));
        found
    }

    #[test]
    fn a_call_without_parameters_says_so_and_shows_its_answer() {
        let ctx = egui::Context::default();
        let mut atlas = PixelIconAtlas::default();
        atlas.ensure_loaded(&ctx);
        let manager = SessionManager::new(Default::default(), Default::default());
        let mut hub = HubState::default();
        assert!(frame(&ctx, &atlas, &mut hub, &manager).iter().any(|t| t == "No requests yet"));

        let detail = AgentCallDetail { request: Some("{}".into()), response: Some("[{\"id\":\"ssh-1\"}]".into()), duration_ms: Some(3), failed: false };
        let ev = manager.record_agent_call("mcp", "list_sessions", None, "listed 1 live sessions", true, detail);
        let shown = frame(&ctx, &atlas, &mut hub, &manager);
        assert!(shown.iter().any(|t| t == "list_sessions") && !shown.iter().any(|t| t.contains("7878")), "{shown:?}");

        hub.open = Some(Open::call(&ev));
        frame(&ctx, &atlas, &mut hub, &manager);
        let shown = frame(&ctx, &atlas, &mut hub, &manager);
        assert!(shown.iter().any(|t| t.contains("without parameters")), "{shown:?}");
        assert!(shown.iter().any(|t| t.contains("\"id\": \"ssh-1\"")), "{shown:?}");
    }
}
