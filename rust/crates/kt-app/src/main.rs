#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use kt_app::app_core::AppCore;
use kt_app::progress::{CatalogLang, ProgressStore};
use kt_app::tracking::{GAME_WINDOW_TITLES, spawn_tracking_thread};
use kt_app::ui::KompasAppUi;
use kt_app::webview_bridge::start_webview_bridge;
use kt_core::SINGLE_INSTANCE_MUTEX;
use kt_core::paths::AppPaths;
use kt_win32::capture::WindowFinder;
use kt_win32::game_settings::{
    is_process_elevated, launch_genshin_borderless, relaunch_current_exe_elevated,
};
use kt_win32::hotkey::UnifiedHotkeyManager;
use kt_win32::runtime::SingleInstanceMutex;
use kt_win32::tray::{SystemTrayApp, TrayCallbacks, TrayState};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW};
use windows::core::w;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/app_icon.png");

fn load_viewport_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

use eframe::egui;

fn show_admin_required() {
    let path = AppPaths::resolve().cache_dir.join("overlay_state/progress.json");
    let message = match ProgressStore::load(path).prefs.catalog_lang {
        CatalogLang::Id => w!("KompasTeyvat memerlukan izin administrator.\n\nKlik kanan KompasTeyvat.exe, pilih “Run as administrator” (Jalankan sebagai administrator), lalu pilih Ya di jendela Windows."),
        CatalogLang::En => w!("KompasTeyvat requires administrator privileges.\n\nRight-click KompasTeyvat.exe, choose “Run as administrator”, then select Yes in the Windows prompt."),
    };
    unsafe {
        let _ = MessageBoxW(None, message, w!("KompasTeyvat"), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    }
}

fn can_start(
    elevated: bool,
    args: &[String],
    relaunch: impl FnOnce() -> bool,
    warn: impl FnOnce(),
) -> bool {
    if elevated {
        return true;
    }
    // Never continue in the original process, even if Windows rejected the request.
    let skip_prompt = args.iter().any(|a| matches!(a.as_str(), "--no-elevate" | "--hoyolab-login"));
    if skip_prompt || !relaunch() {
        warn();
    }
    false
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if !can_start(
        is_process_elevated(),
        &args,
        || relaunch_current_exe_elevated(&["--no-elevate"]),
        show_admin_required,
    ) {
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--hoyolab-login") {
        let map_id = args
            .get(pos + 1)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(2);
        let silent = args.iter().any(|a| a == "--silent");
        kt_app::webview_bridge::run_hoyolab_login_subprocess(map_id, silent);
        return;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let _instance_guard = match SingleInstanceMutex::try_acquire(SINGLE_INSTANCE_MUTEX) {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => return,
        Err(_) => None,
    };

    let executable = std::env::current_exe().ok();
    let paths = AppPaths::resolve();
    let core = AppCore::new(paths);

    let wv_tx = start_webview_bridge(Arc::clone(&core));
    *core.webview_tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(wv_tx);

    let core_suppress = Arc::clone(&core);
    let hotkey_mgr = Arc::new(UnifiedHotkeyManager::new(
        true,
        Some(Arc::new(move |action: &str| {
            let own = core_suppress.mmap_overlay.hwnds();
            if !WindowFinder::is_foreground_game_or_own(GAME_WINDOW_TITLES, &own) {
                return false;
            }
            if action == "mmap_mark" || action == "mmap_guide" {
                return core_suppress
                    .telemetry
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .map_open;
            }
            true
        })),
    ));

    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "mmap_toggle",
            "alt+m",
            Arc::new(move || c.toggle_mmap_pins()),
            true,
            None,
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "minimap_toggle",
            "alt+`",
            Arc::new(move || c.toggle_minimap_pins()),
            true,
            None,
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "pin_guide",
            "alt+h",
            Arc::new(move || c.toggle_nearest_pin_guide()),
            true,
            None,
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "pin_guide_next",
            "alt+n",
            Arc::new(move || c.next_pin_guide_tip()),
            true,
            None,
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "nav_mark",
            "alt+f",
            Arc::new(move || c.mark_nearest_pin()),
            true,
            None,
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "nav_undo",
            "alt+t",
            Arc::new(move || c.undo_last_mark()),
            true,
            None,
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "mmap_guide",
            "shift+mouse_left",
            Arc::new(move || c.open_pin_guide_at_cursor()),
            true,
            Some(true),
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "mmap_mark",
            "shift+right",
            Arc::new(move || c.mark_pin_at_cursor()),
            true,
            Some(true),
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "route_prev",
            "alt+[",
            Arc::new(move || c.step_farming_cluster(-1)),
            true,
            None,
        );
    }
    {
        let c = Arc::clone(&core);
        hotkey_mgr.register(
            "route_next",
            "alt+]",
            Arc::new(move || c.step_farming_cluster(1)),
            true,
            None,
        );
    }
    hotkey_mgr.start();

    let tray = SystemTrayApp::new(
        TrayCallbacks {
            menu_state: Some(Arc::new({
                let c = Arc::clone(&core);
                move || {
                    let prefs = c.runtime_prefs();
                    (
                        prefs.mmap_pins_enabled,
                        prefs.catalog_lang.short_label().to_ascii_lowercase(),
                    )
                }
            })),
            on_open_map: Some(Arc::new({
                let c = Arc::clone(&core);
                move || c.request_show_window()
            })),
            on_toggle_engine: Some(Arc::new({
                let c = Arc::clone(&core);
                move || c.toggle_mmap_pins()
            })),
            on_launch_borderless: Some(Arc::new(|| {
                let _ = launch_genshin_borderless(None, None, None, false);
            })),
            on_quit: Some(Arc::new({
                let c = Arc::clone(&core);
                move || c.request_quit()
            })),
            ..Default::default()
        },
        true,
        Some("en".to_owned()),
    );
    tray.start();
    tray.set_state(
        TrayState::Connected,
        "KompasTeyvat — Active (Alt+M / Alt+` / Alt+H)",
        Some(true),
    );

    let track_handle = spawn_tracking_thread(Arc::clone(&core));

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("KompasTeyvat")
        .with_inner_size([960.0, 650.0])
        .with_min_inner_size([780.0, 520.0]);
    if let Some(icon) = load_viewport_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let ui_core = Arc::clone(&core);
    let _ = eframe::run_native(
        "KompasTeyvat",
        native_options,
        Box::new(move |cc| Ok(Box::new(KompasAppUi::new(cc, ui_core)))),
    );

    core.quit_requested.store(true, Ordering::Release);
    hotkey_mgr.stop();
    tray.close();
    core.shutdown_overlays();
    let _ = track_handle.join();
    drop(_instance_guard);
    if core.restart_requested.load(Ordering::Acquire) && let Some(exe) = executable {
        if let Err(err) = std::process::Command::new(exe).spawn() {
            tracing::error!("Restart failed: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_elevated_process_can_start() {
        for arg in ["", "--minimized", "--no-elevate", "--hoyolab-login"] {
            let args = vec![arg.to_owned()];
            assert!(can_start(true, &args, || panic!("unexpected UAC"), || panic!("unexpected warning")));
            for accepted in [false, true] {
                let mut requested = false;
                let mut warned = false;
                assert!(!can_start(false, &args, || { requested = true; accepted }, || warned = true));
                assert_eq!(requested, matches!(arg, "" | "--minimized"));
                assert_eq!(warned, !requested || !accepted);
            }
        }
    }
}
