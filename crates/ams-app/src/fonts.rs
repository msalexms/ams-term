use std::path::Path;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontId};

/// Technical micro-label face (Bahnschrift where available, UI font otherwise).
pub fn label_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ams_label".into()))
}

/// Changes each time egui starts its font texture again: when it fills up, and when a theme changes
/// how glyphs are drawn. Galleys kept from an earlier generation point at glyphs that are gone.
/// To be asked in every pass; a pass without it may count as a change.
pub fn atlas_generation(ctx: &egui::Context) -> u64 {
    // egui drops its own galleys at the same time, so a text that comes back as another galley
    // gives it away. How full the texture is doesn't: a new one can look as full as the old.
    type Seen = (u64, u64, Option<Arc<egui::Galley>>);
    let id = egui::Id::NULL.with(("ams_font_atlas", ctx.viewport_id()));
    let pass = ctx.cumulative_pass_nr();
    let (seen_pass, mut generation, probe) = ctx.data(|d| d.get_temp::<Seen>(id)).unwrap_or_default();
    if probe.is_none() || seen_pass != pass {
        let now = ctx.fonts_mut(|f| f.layout_no_wrap("a".to_owned(), FontId::proportional(12.0), egui::Color32::WHITE));
        if !probe.is_some_and(|p| Arc::ptr_eq(&p, &now)) {
            generation += 1;
        }
        ctx.data_mut(|d| d.insert_temp(id, (pass, generation, Some(now))));
    }
    generation
}

/// OpenMono (Anomaly, SIL OFL 1.1) — bundled so the terminal looks identical everywhere.
static OPEN_MONO_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/OpenMono-Regular.ttf");

pub fn install_fonts(ctx: &egui::Context, preferred_mono: &str) {
    let mut fonts = FontDefinitions::default();

    // OpenMono is always installed (as primary unless another face is preferred) so it can
    // also serve as glyph fallback.
    fonts.font_data.insert(
        "ams_openmono".to_owned(),
        Arc::new(FontData::from_static(OPEN_MONO_REGULAR)),
    );
    let use_openmono = !matches!(preferred_mono, "Cascadia Mono" | "Cascadia Code" | "Consolas");

    let mono_candidates: Vec<&str> = match preferred_mono {
        "Consolas" => vec![
            r"C:\Windows\Fonts\consola.ttf",
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\CascadiaCode.ttf",
        ],
        "Cascadia Code" => vec![
            r"C:\Windows\Fonts\CascadiaCode.ttf",
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\consola.ttf",
        ],
        "Cascadia Mono" => vec![
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\CascadiaCode.ttf",
            r"C:\Windows\Fonts\consola.ttf",
        ],
        _ => vec![
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\CascadiaCode.ttf",
            r"C:\Windows\Fonts\consola.ttf",
        ],
    };

    for path_str in mono_candidates {
        let p = Path::new(path_str);
        if p.exists()
            && let Ok(bytes) = std::fs::read(p)
        {
            fonts
                .font_data
                .insert("ams_mono".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "ams_mono".to_owned());
            break;
        }
    }

    {
        let mono = fonts.families.entry(FontFamily::Monospace).or_default();
        mono.retain(|f| f != "ams_openmono");
        if use_openmono {
            mono.insert(0, "ams_openmono".to_owned());
        } else {
            let pos = mono.iter().position(|f| f == "ams_mono").map(|i| i + 1).unwrap_or(0);
            mono.insert(pos, "ams_openmono".to_owned());
        }
    }

    let mut ui_font_candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let user_fonts = Path::new(&local).join("Microsoft").join("Windows").join("Fonts");
        for name in [
            "Inter-Regular.ttf",
            "Geist-Regular.ttf",
            "SegoeUI.ttf",
        ] {
            ui_font_candidates.push(user_fonts.join(name));
        }
    }
    for sys_path in [
        r"C:\Windows\Fonts\Inter-Regular.ttf",
        r"C:\Windows\Fonts\Geist-Regular.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\SegUIVar.ttf",
        r"C:\Windows\Fonts\arial.ttf",
    ] {
        ui_font_candidates.push(std::path::PathBuf::from(sys_path));
    }
    for p in ui_font_candidates {
        if p.exists()
            && let Ok(bytes) = std::fs::read(&p)
        {
            fonts
                .font_data
                .insert("ams_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "ams_ui".to_owned());
            break;
        }
    }

    let symbol_font = Path::new(r"C:\Windows\Fonts\seguisym.ttf");
    if symbol_font.exists()
        && let Ok(bytes) = std::fs::read(symbol_font)
    {
        fonts
            .font_data
            .insert("ams_symbols".to_owned(), Arc::new(FontData::from_owned(bytes)));
        let prop = fonts.families.entry(FontFamily::Proportional).or_default();
        let fallback_pos = prop
            .iter()
            .position(|f| f == "ams_ui")
            .map(|i| i + 1)
            .unwrap_or(0);
        prop.insert(fallback_pos, "ams_symbols".to_owned());
        let mono = fonts.families.entry(FontFamily::Monospace).or_default();
        let mono_pos = mono
            .iter()
            .position(|f| f == "ams_mono")
            .map(|i| i + 1)
            .unwrap_or(0);
        mono.insert(mono_pos, "ams_symbols".to_owned());
    }

    // Condensed DIN-style face for section labels, status readouts and kbd hints.
    let label_font_path = Path::new(r"C:\Windows\Fonts\bahnschrift.ttf");
    let mut label_stack: Vec<String> = Vec::new();
    if label_font_path.exists()
        && let Ok(bytes) = std::fs::read(label_font_path)
    {
        fonts
            .font_data
            .insert("ams_label".to_owned(), Arc::new(FontData::from_owned(bytes)));
        label_stack.push("ams_label".to_owned());
    }
    label_stack.extend(
        fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default(),
    );
    fonts
        .families
        .insert(FontFamily::Name("ams_label".into()), label_stack);

    ctx.set_fonts(fonts);
}

/// The bold face of the UI font. It is read the first time it is asked for, and until the next
/// frame (or without one on this PC) the normal face is used.
pub fn bold(ctx: &egui::Context) -> FontFamily {
    static MISSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let family = FontFamily::Name("ams_bold".into());
    let mut fonts = ctx.fonts(|f| f.definitions().clone());
    if fonts.families.contains_key(&family) {
        return family;
    }
    if MISSING.load(std::sync::atomic::Ordering::Relaxed) {
        return FontFamily::Proportional;
    }
    let mut files = vec![Path::new(r"C:\Windows\Fonts\segoeuib.ttf").to_path_buf(), Path::new(r"C:\Windows\Fonts\arialbd.ttf").to_path_buf()];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let user = Path::new(&local).join(r"Microsoft\Windows\Fonts");
        // The same family as the normal face, which is picked in this order.
        for (name, normal) in [("Geist-Bold.ttf", "Geist-Regular.ttf"), ("Inter-Bold.ttf", "Inter-Regular.ttf")] {
            if user.join(normal).exists() {
                files.insert(0, user.join(name));
            }
        }
    }
    let Some(bytes) = files.iter().find_map(|f| std::fs::read(f).ok()) else {
        MISSING.store(true, std::sync::atomic::Ordering::Relaxed);
        return FontFamily::Proportional;
    };
    fonts.font_data.insert("ams_bold".to_owned(), Arc::new(FontData::from_owned(bytes)));
    let mut stack = vec!["ams_bold".to_owned()];
    stack.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(family, stack);
    ctx.set_fonts(fonts);
    ctx.request_repaint();
    FontFamily::Proportional
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_font_texture_starts_a_new_generation() {
        let ctx = egui::Context::default();
        let frame = |size: f32| {
            let mut generation = 0;
            let input = egui::RawInput { max_texture_side: Some(1024), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                generation = atlas_generation(ui.ctx());
                if size > 0.0 {
                    let _ = ui.painter().layout_no_wrap("ABCDEFGHIJKLMNOPQRSTUVWXYZ".into(), FontId::proportional(size), egui::Color32::WHITE);
                }
            });
            out.textures_delta.clear();
            generation
        };
        let first = frame(12.0);
        assert_eq!(frame(12.0), first, "the same text again changes nothing");
        assert_eq!(frame(12.0), first);
        let last = (0..40).map(|i| frame(60.0 + i as f32)).last().unwrap();
        assert!(last > first, "hundreds of big glyphs do not fit");

        // From dark to light, with few glyphs in the texture.
        ctx.set_visuals(egui::Visuals::dark());
        frame(12.0);
        let dark = frame(12.0);
        assert_eq!(frame(12.0), dark);
        ctx.set_visuals(egui::Visuals::light());
        frame(12.0);
        assert!(frame(12.0) > dark, "light themes draw their glyphs differently");
    }
}
