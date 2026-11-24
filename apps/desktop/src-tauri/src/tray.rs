use crate::commands::DesktopRuntimeState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

pub const TRAY_ID: &str = "vergil-tray";

pub struct TrayHandleState {
    toggle_item: MenuItem<tauri::Wry>,
}

#[must_use]
pub const fn tray_toggle_label(is_enabled: bool) -> &'static str {
    if is_enabled {
        "Tạm dừng bảo vệ"
    } else {
        "Bật bảo vệ"
    }
}

#[must_use]
pub const fn tray_tooltip(is_enabled: bool) -> &'static str {
    if is_enabled {
        "Vergil — Đang bảo vệ"
    } else {
        "Vergil — Đang tạm dừng"
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn sync_tray_status(app: &AppHandle, is_enabled: bool) {
    if let Some(tray_state) = app.try_state::<TrayHandleState>() {
        let _ = tray_state
            .toggle_item
            .set_text(tray_toggle_label(is_enabled));
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tray_tooltip(is_enabled)));
    }
}

pub fn setup_tray(
    app: &tauri::App,
    runtime_state: Arc<DesktopRuntimeState>,
    is_quitting: Arc<AtomicBool>,
) -> tauri::Result<()> {
    let initial_enabled = runtime_state.is_protection_enabled();
    let open = MenuItem::with_id(app, "open", "Mở Vergil", true, None::<&str>)?;
    let toggle = MenuItem::with_id(
        app,
        "toggle_protection",
        tray_toggle_label(initial_enabled),
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Thoát", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &toggle, &quit])?;

    app.manage(TrayHandleState {
        toggle_item: toggle,
    });

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tray_tooltip(initial_enabled))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "toggle_protection" => {
                if let Ok(updated) = runtime_state.toggle_protection_enabled() {
                    let _ = app.emit("vergil://protection-changed", &updated);
                    sync_tray_status(app, updated.is_enabled);
                }
            }
            "quit" => {
                is_quitting.store(true, Ordering::Relaxed);
                app.cleanup_before_exit();
                app.exit(0);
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

#[cfg(test)]
mod tests {
    use super::{tray_toggle_label, tray_tooltip};

    #[test]
    fn tray_labels_and_tooltips_reflect_protection_state() {
        assert_eq!(tray_toggle_label(true), "Tạm dừng bảo vệ");
        assert_eq!(tray_toggle_label(false), "Bật bảo vệ");
        assert_eq!(tray_tooltip(true), "Vergil — Đang bảo vệ");
        assert_eq!(tray_tooltip(false), "Vergil — Đang tạm dừng");
    }
}
