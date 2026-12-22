#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app;
mod columns;
mod editor;
mod filesearch;
mod logtime;
mod watch;
mod welcome;
mod sftp_view;
mod fonts;
mod home;
mod keymap;
mod backdrop;
mod menu;
mod modals;
mod pixel_icons;
mod signal_icons;
mod session_editor;
mod sidebar;
mod split_pane;
mod syntax;
mod text_encoding;
mod tiling;
mod tour;
mod viewers;
mod winfx;
mod terminal_widget;
mod theme;

use std::sync::Arc;

use ams_core::{
    DetectedShell, IconPack, OpenLocalRequest, OpenSshRequest, SessionHandle, SessionManager,
    SessionSpawner, SessionTransport, ThemeName,
};
use async_trait::async_trait;

const ICON_RGBA_64: &[u8] = include_bytes!("../../../assets/icon-64.rgba");

struct CombinedSpawner;

#[async_trait]
impl SessionSpawner for CombinedSpawner {
    async fn spawn_local(
        &self,
        req: &OpenLocalRequest,
        session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>> {
        ams_pty::spawn_local_pty(req, session).await
    }

    async fn spawn_ssh(
        &self,
        req: &OpenSshRequest,
        session: Arc<SessionHandle>,
    ) -> anyhow::Result<Arc<dyn SessionTransport>> {
        ams_ssh::spawn_ssh_session(req, session).await
    }

    fn detect_shells(&self) -> Vec<DetectedShell> {
        ams_pty::detect_local_shells()
    }
}

fn parse_theme_arg() -> Option<ThemeName> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--theme"
            && let Some(val) = args.next()
        {
            return match val.to_ascii_lowercase().as_str() {
                "mono_ice" | "mono-ice" | "ice" | "mono" => Some(ThemeName::MonoIce),
                "signal_orange" | "signal-orange" | "signal" | "signal_graphite" | "orange" => {
                    Some(ThemeName::SignalOrange)
                }
                "acid_lime" | "acid-lime" | "lime" | "acid" => Some(ThemeName::AcidLime),
                "violet_night" | "violet-night" | "violet" => Some(ThemeName::VioletNight),
                "mint_phosphor" | "mint-phosphor" | "mint" => Some(ThemeName::MintPhosphor),
                "amber_instrument" | "amber-instrument" | "amber_signal" => {
                    Some(ThemeName::AmberInstrument)
                }
                "signal_paper" | "signal-paper" | "paper_signal" => Some(ThemeName::SignalPaper),
                "cupertino_dark" | "cupertino-dark" | "aurora" | "midnight" | "dark" => {
                    Some(ThemeName::CupertinoDark)
                }
                "moba_graphite" | "moba-graphite" | "graphite" => Some(ThemeName::MobaGraphite),
                "moba_classic" | "moba-classic" | "classic" | "moba" => {
                    Some(ThemeName::MobaClassic)
                }
                "carbon_mono" | "carbon-mono" | "carbon" => Some(ThemeName::CarbonMono),
                "paper_light" | "paper-light" | "light" => Some(ThemeName::PaperLight),
                "gruvbox_retro" | "gruvbox-retro" | "gruvbox" => Some(ThemeName::GruvboxRetro),
                "win2k_steel" | "win2k-steel" | "win2k" | "steel" => Some(ThemeName::Win2kSteel),
                "thinkpad_crimson" | "thinkpad-crimson" | "thinkpad" | "crimson" => {
                    Some(ThemeName::ThinkpadCrimson)
                }
                "phosphor_moss" | "phosphor-moss" | "phosphor" | "moss" => {
                    Some(ThemeName::PhosphorMoss)
                }
                "nordic_slate" | "nordic-slate" | "nordic" | "nord" => {
                    Some(ThemeName::NordicSlate)
                }
                "warm_parchment" | "warm-parchment" | "parchment" => {
                    Some(ThemeName::WarmParchment)
                }
                "obsidian_copper" | "obsidian-copper" | "copper" | "amber" => {
                    Some(ThemeName::ObsidianCopper)
                }
                "anomaly_ink" | "anomaly-ink" | "anomaly" => Some(ThemeName::AnomalyInk),
                "cupertino_silver" | "cupertino-silver" | "cupertino" | "apple" => {
                    Some(ThemeName::CupertinoSilver)
                }
                _ => None,
            };
        }
    }
    None
}

fn parse_icons_arg() -> Option<IconPack> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--icons"
            && let Some(val) = args.next()
        {
            return match val.to_ascii_lowercase().as_str() {
                "signal" | "circuit" => Some(IconPack::Signal),
                "win2k" | "win2k_classic" | "win2k-classic" | "classic" => {
                    Some(IconPack::Win2kClassic)
                }
                "beos" | "iso" | "iso_beos" | "iso-beos" => Some(IconPack::IsoBeos),
                "aseprite" | "indie" | "indie_aseprite" | "indie-aseprite" => {
                    Some(IconPack::IndieAseprite)
                }
                "pc98" | "enamel" | "pc98_hardware" | "pc98-hardware" => {
                    Some(IconPack::Pc98Hardware)
                }
                "crt" | "dither" | "crt_dither" | "crt-dither" => Some(IconPack::CrtDither),
                "anomaly" | "editorial" | "anomaly_editorial" | "anomaly-editorial" => {
                    Some(IconPack::AnomalyEditorial)
                }
                "apple" | "cupertino" | "sf" | "apple_cupertino" | "apple-cupertino" => {
                    Some(IconPack::AppleCupertino)
                }
                _ => None,
            };
        }
    }
    None
}

fn main() -> eframe::Result<()> {
    // Started by another ams-term, as administrator, to run one shell for it.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(ams_pty::elevated::HELPER_ARG) {
        let served = ams_pty::elevated::run_helper(&args.next().unwrap_or_default());
        std::process::exit(i32::from(served.is_err()));
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .try_init();

    let theme_override = parse_theme_arg();
    let icon_override = parse_icons_arg();

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            // Network and pipes, not computing: a worker per core only adds idle threads.
            .worker_threads(std::thread::available_parallelism().map_or(4, |n| n.get().min(4)))
            .enable_all()
            .thread_name("ams-term-rt")
            .build()
            .expect("Failed to start Tokio runtime"),
    );

    let manager = SessionManager::load_default();
    manager.set_spawner(Arc::new(CombinedSpawner));
    let settings = manager.settings();

    let (agent_port, server_handle) = if settings.agent_enabled {
        match runtime.block_on(ams_agent::start_server(
            manager.clone(),
            settings.agent_port,
            true,
        )) {
            Ok(handle) => {
                let p = handle.port;
                tracing::info!("ams-term AI MCP/HTTP server listening on 127.0.0.1:{p}");
                (p, Some(handle))
            }
            Err(e) => {
                tracing::error!("Failed to start ams-agent server: {e}");
                (0, None)
            }
        }
    } else {
        (0, None)
    };

    let server_slot = std::sync::Mutex::new(server_handle);
    let on_exit_cb: Box<dyn FnOnce() + Send> = Box::new(move || {
        if let Ok(mut guard) = server_slot.lock()
            && let Some(mut handle) = guard.take()
        {
            handle.shutdown();
        }
    });

    let icon_data = egui::IconData {
        rgba: ICON_RGBA_64.to_vec(),
        width: 64,
        height: 64,
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ams-term")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([900.0, 600.0])
            .with_transparent(true)
            // No native frame: the top ribbon is the title bar (see `window_controls`).
            .with_decorations(false)
            .with_icon(icon_data),
        wgpu_options: wgpu_options(),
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
                theme_override,
                icon_override,
                Some(on_exit_cb),
            )))
        }),
    )
}

/// On Windows the Vulkan backend (eframe's usual pick on NVIDIA) can present an occasional
/// black frame; DirectX 12 is the native, steadier path. `WGPU_BACKEND=vulkan` still overrides.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
    let mut config = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(create) = &mut config.wgpu_setup {
        // wgpu's defaults are sized for games: GPU memory in blocks of hundreds of MB, and a
        // table of a million bindings (61 MB on DirectX 12). A terminal needs a few MB of
        // glyphs and triangles, and a couple of bindings per texture.
        let base = create.device_descriptor.clone();
        create.device_descriptor = Arc::new(move |adapter| {
            let mut desc = base(adapter);
            desc.memory_hints = eframe::wgpu::MemoryHints::MemoryUsage;
            desc.required_limits.max_non_sampler_bindings = 16_384;
            desc
        });
    }
    if cfg!(windows)
        && std::env::var_os("WGPU_BACKEND").is_none()
        && let WgpuSetup::CreateNew(create) = &mut config.wgpu_setup
    {
        create.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
        // Present through DirectComposition so the window can be see-through (premultiplied alpha).
        create.instance_descriptor.backend_options.dx12.presentation_system =
            eframe::wgpu::Dx12SwapchainKind::DxgiFromVisual;
    }
    config
}
