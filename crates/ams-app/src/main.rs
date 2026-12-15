#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod fonts;
mod modals;
mod sidebar;
mod split_pane;
mod terminal_widget;
mod theme;

use std::sync::Arc;

use ams_core::SessionManager;

const ICON_RGBA_64: &[u8] = include_bytes!("../../../assets/icon-64.rgba");

fn main() -> eframe::Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .try_init();

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("ams-term-rt")
            .build()
            .expect("Failed to start Tokio runtime"),
    );

    let manager = SessionManager::load_default();
    let settings = manager.settings();

    // Note: Concrete CombinedSpawner and ams_agent::start_server are wired as soon as ams-pty/ams-ssh/ams-agent merge.
    let agent_port = settings.agent_port;

    let icon_data = egui::IconData {
        rgba: ICON_RGBA_64.to_vec(),
        width: 64,
        height: 64,
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ams-term")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([720.0, 480.0])
            .with_icon(icon_data),
        ..Default::default()
    };

    eframe::run_native(
        "ams-term",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(app::AmsTermApp::new(
                cc,
                manager,
                runtime,
                agent_port,
                None,
            )))
        }),
    )
}
