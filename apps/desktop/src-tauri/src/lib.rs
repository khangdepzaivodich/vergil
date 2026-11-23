pub mod browser_watcher;
pub mod commands;

use browser_watcher::spawn_browser_watcher;
use commands::{
    get_active_browser, get_monthly_stats, get_protection_status, get_recent_activity,
    list_local_history, resolve_alert, set_protection_enabled, set_protection_mode,
    submit_feedback, trigger_manual_scan, DesktopRuntimeState,
};
use std::sync::Arc;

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
        let abgr = u32::from_str_radix(hex_token.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?;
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
                    hwnd.0 as *mut c_void,
                    20,
                    &use_dark_mode as *const _ as *const c_void,
                    std::mem::size_of::<i32>() as u32,
                );
            }
        }
    }
}

fn show_main_window(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
fn set_close_to_tray(
    enabled: bool,
    state: tauri::State<'_, Arc<std::sync::atomic::AtomicBool>>,
) {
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
            let exe_str = format!("\"{}\"", exe.display());
            let status = std::process::Command::new("reg")
                .args(["add", RUN_KEY, "/v", "Vergil", "/t", "REG_SZ", "/d", &exe_str, "/f"])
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

fn setup_tray(app: &tauri::App, is_quitting: Arc<std::sync::atomic::AtomicBool>) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let open = MenuItem::with_id(app, "open", "Mở Vergil", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Thoát", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;

    let mut builder = TrayIconBuilder::new()
        .tooltip("Vergil")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "quit" => {
                is_quitting.store(true, std::sync::atomic::Ordering::Relaxed);
                app.cleanup_before_exit();
                std::process::exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime_state = Arc::new(DesktopRuntimeState::default());
    let watcher_state = Arc::clone(&runtime_state);

    let is_quitting = std::sync::atomic::AtomicBool::new(false);
    let is_quitting = Arc::new(is_quitting);
    let is_quitting_tray = Arc::clone(&is_quitting);
    let is_quitting_window = Arc::clone(&is_quitting);

    let close_to_tray = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let close_to_tray_window = Arc::clone(&close_to_tray);

    let builder = tauri::Builder::default()
        .manage(runtime_state)
        .manage(close_to_tray)
        .setup(move |app| {
            spawn_browser_watcher(app.handle().clone(), watcher_state);
            setup_tray(app, is_quitting_tray)?;
            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                // Close button: hide to tray instead of quitting, unless explicit exit or close_to_tray is disabled.
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    if close_to_tray_window.load(std::sync::atomic::Ordering::Relaxed)
                        && !is_quitting_window.load(std::sync::atomic::Ordering::Relaxed)
                    {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                // Minimize button: hide to tray when close_to_tray is enabled.
                tauri::WindowEvent::Resized(_) => {
                    if close_to_tray_window.load(std::sync::atomic::Ordering::Relaxed)
                        && window.is_minimized().unwrap_or(false)
                    {
                        let _ = window.hide();
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_protection_status,
            set_protection_enabled,
            set_protection_mode,
            get_active_browser,
            get_recent_activity,
            trigger_manual_scan,
            resolve_alert,
            list_local_history,
            submit_feedback,
            get_monthly_stats,
            get_windows_accent_color,
            set_window_theme,
            set_close_to_tray,
            get_start_with_windows,
            set_start_with_windows,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("Failed to start Vergil desktop application: {err}");
    }
}
