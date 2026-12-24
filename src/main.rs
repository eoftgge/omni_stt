#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{IconData, ViewportBuilder};
use eframe::egui_wgpu::WgpuSetup;
use eframe::icon_data::from_png_bytes;
use eframe::{WgpuConfiguration, wgpu};
use omni_stt::errors::OmniSttErrors;
use omni_stt::gui::app::SubtitlesApp;
use omni_stt::gui::fonts::setup_custom_fonts;
use omni_stt::gui::theme::apply_theme;
use omni_stt::gui::tray::AppTray;
use omni_stt::process::crash;
use omni_stt::process::instance::{self, InstanceLock};
use omni_stt::process::logger::setup_tracing;
use omni_stt::settings::{SettingsManager, logging_settings};
use omni_stt::subtitles::transcript;
use omni_stt::{APP_ID, CONFIG_PATH, ICON_BYTES, SETTINGS_WINDOW_SIZE, TOOLTIP};
use std::path::{Path, PathBuf};

use std::sync::Arc;

/// Picks an adapter whose surface can actually composite transparency.
///
/// The overlay is a transparent, click-through window. `egui-wgpu` configures
/// the surface with `CompositeAlphaMode::PreMultiplied`, falls back to
/// `PostMultiplied`, and when neither is offered quietly settles for `Auto`.
/// On DX12 and Vulkan that is opaque, and the overlay paints the screen black.
///
/// On Windows DX12 presents through DirectComposition (see `run`), which
/// offers `PreMultiplied` on any GPU; Vulkan reports whatever its driver
/// supports. The first adapter offering a transparent mode wins, judged by the
/// same predicate `egui-wgpu` applies when it configures the surface.
/// Software rasterizers (WARP, llvmpipe) offer it too, but render on the CPU,
/// so they only win when no real GPU does.
///
/// GL is the last resort. wgpu hard-codes its report to `Opaque` (a TODO in
/// `wgpu-hal`), and whether it is transparent in practice depends on the
/// driver: it was on an AMD Radeon, it was not on a GeForce GT 710.
fn select_adapter(
    adapters: &[wgpu::Adapter],
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
    let transparent = |adapter: &&wgpu::Adapter| {
        surface.is_some_and(|surface| {
            surface
                .get_capabilities(adapter)
                .alpha_modes
                .iter()
                .any(|mode| {
                    matches!(
                        mode,
                        wgpu::CompositeAlphaMode::PreMultiplied
                            | wgpu::CompositeAlphaMode::PostMultiplied
                    )
                })
        })
    };
    let software =
        |adapter: &&wgpu::Adapter| adapter.get_info().device_type == wgpu::DeviceType::Cpu;

    if let Some(adapter) = adapters
        .iter()
        .filter(transparent)
        .find(|adapter| !software(adapter))
        .or_else(|| adapters.iter().find(transparent))
    {
        let info = adapter.get_info();
        tracing::info!(
            "Adapter {} ({:?}) can composite transparency",
            info.name,
            info.backend
        );
        return Ok(adapter.clone());
    }

    tracing::warn!("No adapter reports a transparent surface, preferring GL");
    adapters
        .iter()
        .find(|a| a.get_info().backend == wgpu::Backend::Gl)
        .or_else(|| adapters.first())
        .cloned()
        .ok_or_else(|| "No WGPU adapters found".to_owned())
}

/// Config, logs and transcripts are relative paths. Anchor them to the
/// program's own folder when it is writable (portable installs, shortcuts,
/// autostart from System32). If the binary lives in a read-only system
/// directory (e.g. `/usr/local/bin` or `/Applications`), fall back to the
/// per-user application data directory. `cargo run` keeps the project root.
fn anchor_to_data_dir() {
    if std::env::var_os("CARGO_MANIFEST_DIR").is_some() {
        return;
    }
    let exe = std::env::current_exe().ok();
    if let Some(dir) = exe.as_deref().and_then(Path::parent)
        && is_writable_dir(dir)
    {
        let _ = std::env::set_current_dir(dir);
        return;
    }

    if let Some(data_dir) = user_data_dir()
        && std::fs::create_dir_all(&data_dir).is_ok()
    {
        let _ = std::env::set_current_dir(&data_dir);
    }
}

fn is_writable_dir(dir: &Path) -> bool {
    let probe = dir.join(format!(".omni_stt_probe_{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn user_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(|base| PathBuf::from(base).join(APP_ID))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(APP_ID)
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local").join("share"))
            })
            .map(|base| base.join(APP_ID))
    }
}

fn run(lock: InstanceLock) -> Result<(), OmniSttErrors> {
    let general = logging_settings(CONFIG_PATH);
    let tracing_control = setup_tracing(general.level(), general.log_to_file, general);
    if !transcript::is_local_offset_known() {
        tracing::warn!("Local timezone unavailable, transcript timestamps will be in UTC");
    }
    let settings_manager = SettingsManager::new(CONFIG_PATH);
    let mut wgpu_configuration = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(ref mut setup) = wgpu_configuration.wgpu_setup {
        // By default wgpu also brings up Vulkan and GL, and their drivers stay
        // loaded for the whole session, tens of megabytes for nothing. DX12 is
        // on every Windows this runs on, and `relaunch_with_other_backends` covers
        // the rest. `WGPU_BACKEND=vulkan` still overrides.
        if cfg!(windows) && wgpu::Backends::from_env().is_none() {
            setup.instance_descriptor.backends = wgpu::Backends::DX12;
        }
        // The default hint reserves GPU memory in blocks of 64 to 256 MB,
        // sized for games; a few lines of text never fill the first one.
        let describe_device = Arc::clone(&setup.device_descriptor);
        setup.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor {
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..describe_device(adapter)
        });
        // A DXGI swapchain made from the HWND is always opaque; one made from a
        // DirectComposition visual is not, on any GPU. The environment variable
        // `WGPU_DX12_PRESENTATION_SYSTEM=Hwnd` still switches back.
        setup
            .instance_descriptor
            .backend_options
            .dx12
            .presentation_system =
            wgpu::Dx12SwapchainKind::from_env().unwrap_or(wgpu::Dx12SwapchainKind::DxgiFromVisual);
        setup.native_adapter_selector = Some(Arc::new(select_adapter));
    }
    let icon = from_png_bytes(ICON_BYTES).unwrap_or_else(|_| {
        tracing::warn!("Bytes of icon is incorrect...");
        IconData::default()
    });
    let tray_icon = icon.clone();

    let native_options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: wgpu_configuration,
        viewport: ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_icon(icon)
            .with_inner_size(SETTINGS_WINDOW_SIZE)
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top()
            .with_transparent(true),
        ..Default::default()
    };

    tracing::info!("Starting application");
    let res = eframe::run_native(
        TOOLTIP,
        native_options,
        Box::new(move |cc| {
            apply_theme(&cc.egui_ctx);
            setup_custom_fonts(&cc.egui_ctx);
            // See `apply_overlay_window`: hiding clears a Windows GDI
            // redirection artifact of flip-model presentation, and a GL window
            // never comes back from it.
            let hide_during_restyle = cfg!(windows)
                && cc
                    .wgpu_render_state
                    .as_ref()
                    .is_some_and(|rs| rs.adapter.get_info().backend != wgpu::Backend::Gl);
            let ctx = cc.egui_ctx.clone();
            let tray = AppTray::spawn(tray_icon, ctx);
            let app =
                SubtitlesApp::new(settings_manager, tracing_control, tray, hide_during_restyle);
            crash::mark_started();
            Ok(Box::new(app))
        }),
    );
    if let Err(e) = res {
        tracing::error!("err: {}", e);
        if !crash::has_started() {
            // The new process needs it.
            drop(lock);
            if relaunch_with_other_backends() {
                return Ok(());
            }
        }
        return Err(OmniSttErrors::Internal(e.to_string()));
    }

    Ok(())
}

/// Starts the program again on Vulkan or GL after DX12, the only backend tried
/// on Windows, has failed. A new process, because by now the settings and the
/// tray have been handed to the window that never opened. The variable it is
/// started with also keeps it from doing this a second time.
fn relaunch_with_other_backends() -> bool {
    if !cfg!(windows) || wgpu::Backends::from_env().is_some() {
        return false;
    }
    tracing::warn!("DX12 failed, starting again on Vulkan or GL");
    std::env::current_exe()
        .and_then(|exe| {
            std::process::Command::new(exe)
                .env("WGPU_BACKEND", "vulkan,gl")
                .spawn()
        })
        .is_ok()
}

fn main() {
    #[cfg(target_os = "macos")]
    embed_plist::embed_info_plist!("../Info.plist");

    anchor_to_data_dir();
    crash::install_panic_hook();
    // Must precede the runtime: reading the local UTC offset only works while
    // the process is still single-threaded. See `transcript::init_local_offset`.
    transcript::init_local_offset();
    let rt = tokio::runtime::Runtime::new().expect("Should be able to get rt main thread");
    let _e = rt.enter();

    let Some(lock) = instance::acquire() else {
        instance::report_already_running();
        return;
    };

    if let Err(err) = run(lock) {
        eprintln!("OmniSTT {:?}", err);
        crash::report(&err.to_string());
        std::process::exit(1);
    }
}
