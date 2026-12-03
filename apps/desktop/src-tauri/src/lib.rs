pub mod browser_watcher;
pub mod clipboard_watcher;
pub mod commands;
pub mod embedded_backend;
pub mod file_guard;
pub mod local_store;
pub mod prefilter;
pub mod qr_decoder;
pub mod scan_client;
pub mod snip_capture;
pub mod tray;
pub mod uia_elements;
pub mod window_manager;

use browser_watcher::spawn_browser_watcher;
use commands::{
    clear_local_history, delete_local_scan, dismiss_scan_error, get_active_browser,
    get_local_scan_image, get_monthly_stats, get_pending_alert, get_pending_alert_queue_info,
    get_pending_scan_error, get_protection_status, get_recent_activity, list_local_history,
    move_alert_file_to_trash, open_providers_window, reset_scanned_websites, resolve_alert,
    scan_local_file_path, scan_manual_image_bytes, set_protection_enabled, set_protection_mode,
    show_main_window, submit_feedback, trash_local_file, trigger_manual_scan, DesktopRuntimeState,
};
use snip_capture::{
    cancel_snip_capture, complete_snip_capture, get_snip_preview, get_snip_shortcut,
    set_snip_shortcut, show_snip_window, start_manual_snip, SnipState,
};
use std::sync::Arc;

#[tauri::command]
fn get_scan_progress() -> Option<scan_client::ScanProgressSnapshot> {
    scan_client::current_progress()
}

#[tauri::command]
fn get_windows_accent_color() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let output = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\DWM",
                "/v",
                "AccentColor",
            ])
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let hex_token = stdout
            .split_whitespace()
            .find(|tok| tok.starts_with("0x") || tok.starts_with("0X"))?;
        let abgr = u32::from_str_radix(
            hex_token.trim_start_matches("0x").trim_start_matches("0X"),
            16,
        )
        .ok()?;
        let r = abgr & 0xff;
        let g = (abgr >> 8) & 0xff;
        let b = (abgr >> 16) & 0xff;
        Some(format!("#{r:02x}{g:02x}{b:02x}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[tauri::command]
fn set_window_theme(window: tauri::Window, dark: bool) {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: *mut c_void,
                dwAttribute: u32,
                pvAttribute: *const c_void,
                cbAttribute: u32,
            ) -> i32;
        }

        if let Ok(hwnd) = window.hwnd() {
            let use_dark_mode: i32 = if dark { 1 } else { 0 };
            unsafe {
                // DWMWA_USE_IMMERSIVE_DARK_MODE = 20 (Windows 10 20H1+ / Windows 11)
                DwmSetWindowAttribute(
                    hwnd.0,
                    20,
                    &use_dark_mode as *const _ as *const c_void,
                    std::mem::size_of::<i32>() as u32,
                );
            }
        }
    }
}

#[tauri::command]
fn set_close_to_tray(enabled: bool, state: tauri::State<'_, Arc<std::sync::atomic::AtomicBool>>) {
    state.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

#[tauri::command]
fn get_start_with_windows() -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        let output = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Vergil",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        Ok(output.status.success())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(false)
    }
}

#[tauri::command]
fn set_start_with_windows(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let exe_str = format!("\"{}\" --minimized", exe.display());
            let status = std::process::Command::new("reg")
                .args([
                    "add", RUN_KEY, "/v", "Vergil", "/t", "REG_SZ", "/d", &exe_str, "/f",
                ])
                .status()
                .map_err(|e| e.to_string())?;
            if !status.success() {
                return Err("Failed to add startup registry entry".into());
            }
        } else {
            let _ = std::process::Command::new("reg")
                .args(["delete", RUN_KEY, "/v", "Vergil", "/f"])
                .status();
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enabled;
        Ok(())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime_state = Arc::new(DesktopRuntimeState::default());
    let backend_url_for_embed = runtime_state.backend_base_url().to_owned();
    let watcher_state = Arc::clone(&runtime_state);
    let file_guard_state = Arc::clone(&runtime_state);
    let clipboard_state = Arc::clone(&runtime_state);
    let sync_state = Arc::clone(&runtime_state);
    let tray_state = Arc::clone(&runtime_state);
    let embedded_guard = Arc::new(embedded_backend::EmbeddedBackendGuard::default());
    let embedded_guard_setup = Arc::clone(&embedded_guard);
    let embedded_guard_exit = Arc::clone(&embedded_guard);
    let snip_state = Arc::new(SnipState::default());

    let is_quitting = std::sync::atomic::AtomicBool::new(false);
    let is_quitting = Arc::new(is_quitting);
    let is_quitting_tray = Arc::clone(&is_quitting);
    let is_quitting_window = Arc::clone(&is_quitting);

    let close_to_tray = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let close_to_tray_window = Arc::clone(&close_to_tray);

    let builder = tauri::Builder::default();

    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        tray::show_main_window(app);
    }));

    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_global_shortcut::Builder::new().build());

    let builder = builder
        .manage(runtime_state)
        .manage(snip_state)
        .manage(close_to_tray)
        .manage(embedded_guard)
        .setup(move |app| {
            embedded_guard_setup.store(embedded_backend::spawn_if_needed(&backend_url_for_embed));
            spawn_browser_watcher(app.handle().clone(), watcher_state);
            file_guard::spawn_file_guard(app.handle().clone(), file_guard_state);
            clipboard_watcher::spawn_clipboard_watcher(app.handle().clone(), clipboard_state);
            local_store::spawn_threat_sync(sync_state);
            snip_capture::register_snip_shortcut(app);
            tray::setup_tray(app, tray_state, is_quitting_tray)?;
            if std::env::args().any(|arg| arg == "--minimized") {
                if let Some(win) = tauri::Manager::get_webview_window(app, "main") {
                    let _ = win.hide();
                }
            }
            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() == snip_capture::SNIP_WINDOW_LABEL
                || window.label() == snip_capture::SNIP_INTRO_WINDOW_LABEL
            {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    if !is_quitting_window.load(std::sync::atomic::Ordering::Relaxed) {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                return;
            }
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Close button: hide to tray instead of quitting, unless explicit exit or close_to_tray is disabled.
                if close_to_tray_window.load(std::sync::atomic::Ordering::Relaxed)
                    && !is_quitting_window.load(std::sync::atomic::Ordering::Relaxed)
                {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_protection_status,
            set_protection_enabled,
            set_protection_mode,
            get_active_browser,
            get_recent_activity,
            get_pending_alert,
            get_pending_alert_queue_info,
            get_pending_scan_error,
            dismiss_scan_error,
            open_providers_window,
            trigger_manual_scan,
            resolve_alert,
            move_alert_file_to_trash,
            show_main_window,
            list_local_history,
            submit_feedback,
            scan_local_file_path,
            scan_manual_image_bytes,
            trash_local_file,
            get_monthly_stats,
            get_local_scan_image,
            delete_local_scan,
            clear_local_history,
            reset_scanned_websites,
            start_manual_snip,
            get_snip_preview,
            get_snip_shortcut,
            set_snip_shortcut,
            show_snip_window,
            cancel_snip_capture,
            complete_snip_capture,
            get_scan_progress,
            get_windows_accent_color,
            set_window_theme,
            set_close_to_tray,
            get_start_with_windows,
            set_start_with_windows,
        ]);

    match builder.build(tauri::generate_context!()) {
        Ok(app) => {
            app.run(move |_app_handle, event| {
                if let tauri::RunEvent::Exit = event {
                    embedded_guard_exit.shutdown();
                }
            });
        }
        Err(err) => {
            eprintln!("Failed to start Vergil desktop application: {err}");
        }
    }
}
