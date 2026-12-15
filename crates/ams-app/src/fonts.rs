use std::path::Path;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

pub fn install_fonts(ctx: &egui::Context, preferred_mono: &str) {
    let mut fonts = FontDefinitions::default();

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

    let ui_font = Path::new(r"C:\Windows\Fonts\segoeui.ttf");
    if ui_font.exists()
        && let Ok(bytes) = std::fs::read(ui_font)
    {
        fonts
            .font_data
            .insert("ams_ui".to_owned(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "ams_ui".to_owned());
    }

    ctx.set_fonts(fonts);
}
