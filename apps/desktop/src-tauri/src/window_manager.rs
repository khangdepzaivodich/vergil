use crate::commands::{DesktopRuntimeState, PendingAlert, ScanErrorEvent};
use shared_contract::{ProtectionMode, RecommendedAction, RiskLevel, ScanReport};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

pub const OVERLAY_WINDOW_LABEL: &str = "overlay";
pub const TOAST_WINDOW_LABEL: &str = "toast";
pub const PROGRESS_WINDOW_LABEL: &str = "progress";

const OVERLAY_ROUTE: &str = "index.html#/overlay";
const TOAST_ROUTE: &str = "index.html#/toast";
const PROGRESS_ROUTE: &str = "index.html#/progress";

const PROGRESS_WIDTH: u32 = 380;
const PROGRESS_HEIGHT: u32 = 300;

const OVERLAY_WIDTH: f64 = 640.0;
const OVERLAY_HEIGHT: f64 = 580.0;

const TOAST_WIDTH: u32 = 420;
const TOAST_HEIGHT: u32 = 250;
const TOAST_MARGIN: i32 = 16;
const TOAST_TASKBAR_OFFSET: i32 = 56;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertPresentation {
    None,
    Toast,
    Overlay,
}

#[must_use]
pub const fn decide_alert_presentation(
    action: RecommendedAction,
    mode: ProtectionMode,
    risk_level: RiskLevel,
) -> AlertPresentation {
    if matches!(risk_level, RiskLevel::Low) {
        return AlertPresentation::None;
    }
    match action {
        RecommendedAction::Allow => AlertPresentation::None,
        RecommendedAction::ToastWarn => AlertPresentation::Toast,
        RecommendedAction::OverlayBlock => match mode {
            ProtectionMode::StrictGuard => AlertPresentation::Overlay,
            ProtectionMode::WarnOnly => AlertPresentation::Toast,
        },
    }
}

#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn compute_toast_position(
    monitor_x: i32,
    monitor_y: i32,
    monitor_w: u32,
    monitor_h: u32,
    toast_w: u32,
    toast_h: u32,
    margin: i32,
    taskbar_offset: i32,
) -> (i32, i32) {
    let mon_w = i32::try_from(monitor_w).unwrap_or(i32::MAX);
    let mon_h = i32::try_from(monitor_h).unwrap_or(i32::MAX);
    let tw = i32::try_from(toast_w).unwrap_or(i32::MAX);
    let th = i32::try_from(toast_h).unwrap_or(i32::MAX);

    let offset_x = mon_w.saturating_sub(tw).saturating_sub(margin).max(0);
    let offset_y = mon_h
        .saturating_sub(th)
        .saturating_sub(margin.saturating_add(taskbar_offset))
        .max(0);

    (
        monitor_x.saturating_add(offset_x),
        monitor_y.saturating_add(offset_y),
    )
}

pub fn present_scan_alert(
    app: &AppHandle,
    state: &DesktopRuntimeState,
    report: &ScanReport,
    target_hwnd: Option<isize>,
    host: Option<&str>,
) -> AlertPresentation {
    present_scan_alert_with_file(app, state, report, target_hwnd, host, None)
}

pub fn present_scan_alert_with_file(
    app: &AppHandle,
    state: &DesktopRuntimeState,
    report: &ScanReport,
    target_hwnd: Option<isize>,
    host: Option<&str>,
    file_path: Option<PathBuf>,
) -> AlertPresentation {
    let presentation = decide_alert_presentation(
        report.recommended_action,
        state.protection_mode(),
        report.risk_level,
    );
    if presentation == AlertPresentation::None {
        return AlertPresentation::None;
    }

    if presentation == AlertPresentation::Toast
        && app
            .get_webview_window(OVERLAY_WINDOW_LABEL)
            .is_some_and(|w| w.is_visible().unwrap_or(false))
    {
        return AlertPresentation::None;
    }

    let (front_info, was_empty) = state.enqueue_pending_alert(PendingAlert {
        report: report.clone(),
        target_hwnd,
        host: host.map(str::to_owned),
        file_path,
    });
    let _ = app.emit("vergil://alert-queue-updated", &front_info);
    let _ = app.emit("vergil://alert-updated", &front_info.report);

    match presentation {
        AlertPresentation::Overlay => {
            if let Some(toast) = app.get_webview_window(TOAST_WINDOW_LABEL) {
                let _ = toast.close();
            }
            if was_empty
                || !app
                    .get_webview_window(OVERLAY_WINDOW_LABEL)
                    .is_some_and(|w| w.is_visible().unwrap_or(false))
            {
                open_or_show_overlay(app);
            }
        }
        AlertPresentation::Toast => {
            open_or_show_toast(app);
        }
        AlertPresentation::None => {}
    }

    presentation
}

pub fn present_manual_scan_result(
    app: &AppHandle,
    state: &DesktopRuntimeState,
    report: &ScanReport,
) -> AlertPresentation {
    let presentation = present_scan_alert(app, state, report, None, None);
    if presentation != AlertPresentation::None {
        return presentation;
    }

    let (front_info, _) = state.enqueue_pending_alert(PendingAlert {
        report: report.clone(),
        target_hwnd: None,
        host: None,
        file_path: None,
    });
    let _ = app.emit("vergil://alert-queue-updated", &front_info);
    let _ = app.emit("vergil://alert-updated", &front_info.report);
    open_or_show_toast(app);
    AlertPresentation::Toast
}

pub fn present_scan_error(app: &AppHandle, state: &DesktopRuntimeState, error: &ScanErrorEvent) {
    state.set_pending_alert(None);
    state.set_pending_scan_error(Some(error.clone()));
    let _ = app.emit("vergil://scan-error", error);

    if let Some(overlay) = app.get_webview_window(OVERLAY_WINDOW_LABEL) {
        let _ = overlay.close();
    }
    open_or_show_toast(app);
}

fn open_or_show_overlay(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(OVERLAY_WINDOW_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_always_on_top(true);
        let _ = win.set_focus();
        return;
    }

    if let Ok(builder) = WebviewWindowBuilder::new(
        app,
        OVERLAY_WINDOW_LABEL,
        WebviewUrl::App(PathBuf::from(OVERLAY_ROUTE)),
    )
    .title("Cảnh báo bảo mật — Vergil")
    .inner_size(OVERLAY_WIDTH, OVERLAY_HEIGHT)
    .always_on_top(true)
    .decorations(false)
    .resizable(false)
    .center()
    .focused(true)
    .build()
    {
        let _ = builder.show();
        let _ = builder.set_focus();
    }
}

fn open_or_show_toast(app: &AppHandle) {
    show_corner_window(
        app,
        TOAST_WINDOW_LABEL,
        TOAST_ROUTE,
        "Cảnh báo — Vergil",
        TOAST_WIDTH,
        TOAST_HEIGHT,
    );
}

/// Shows the small, non-focus-stealing "scan progress" window in the bottom-right corner.
pub fn show_progress_window(app: &AppHandle) {
    show_corner_window(
        app,
        PROGRESS_WINDOW_LABEL,
        PROGRESS_ROUTE,
        "Vergil đang quét",
        PROGRESS_WIDTH,
        PROGRESS_HEIGHT,
    );
}

fn show_corner_window(
    app: &AppHandle,
    label: &str,
    route: &str,
    title: &str,
    width: u32,
    height: u32,
) {
    if let Some(win) = app.get_webview_window(label) {
        place_bottom_right(&win);
        let _ = win.set_always_on_top(true);
        let _ = win.show();
        return;
    }

    // Built hidden, then placed using the window's real physical size, so the result is correct
    // at any display scaling. Positioning with pre-converted logical values put windows partly
    // off-screen at 125% scaling.
    if let Ok(win) = WebviewWindowBuilder::new(app, label, WebviewUrl::App(PathBuf::from(route)))
        .title(title)
        .inner_size(f64::from(width), f64::from(height))
        .visible(false)
        .always_on_top(true)
        .decorations(false)
        .resizable(false)
        .skip_taskbar(true)
        .focused(false)
        .build()
    {
        place_bottom_right(&win);
        let _ = win.show();
    }
}

/// Moves `win` to the bottom-right corner of its monitor, above the taskbar, in physical pixels.
#[allow(clippy::cast_possible_truncation)]
fn place_bottom_right(win: &tauri::WebviewWindow) {
    let monitor = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten());
    let (Some(monitor), Ok(outer)) = (monitor, win.outer_size()) else {
        return;
    };
    let scale = if monitor.scale_factor() > 0.0 {
        monitor.scale_factor()
    } else {
        1.0
    };
    let px = |v: i32| (f64::from(v) * scale).round() as i32;
    let (x, y) = compute_toast_position(
        monitor.position().x,
        monitor.position().y,
        monitor.size().width,
        monitor.size().height,
        outer.width,
        outer.height,
        px(TOAST_MARGIN),
        px(TOAST_TASKBAR_OFFSET),
    );
    let _ = win.set_position(PhysicalPosition::new(x, y));
}
pub fn close_progress_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(PROGRESS_WINDOW_LABEL) {
        let _ = win.close();
    }
}

pub fn close_alert_windows(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(OVERLAY_WINDOW_LABEL) {
        let _ = win.close();
    }
    if let Some(win) = app.get_webview_window(TOAST_WINDOW_LABEL) {
        let _ = win.close();
    }
}

pub fn close_browser_tab_safely(target_hwnd: Option<isize>) -> bool {
    let Some(hwnd_val) = target_hwnd.filter(|&h| h != 0) else {
        return false;
    };

    #[cfg(target_os = "windows")]
    {
        win32::close_tab_for_hwnd(hwnd_val)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd_val;
        false
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::time::Duration;

    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const VK_CONTROL: u16 = 0x11;
    const VK_W: u16 = 0x57;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct MouseInput {
        dx: i32,
        dy: i32,
        mouse_data: u32,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct KeybdInput {
        w_vk: u16,
        w_scan: u16,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) union InputUnion {
        mi: MouseInput,
        ki: KeybdInput,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct Input {
        r#type: u32,
        u: InputUnion,
    }

    #[link(name = "user32")]
    extern "system" {
        fn IsWindow(hwnd: *mut c_void) -> i32;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        fn GetForegroundWindow() -> *mut c_void;
        fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
    }

    const fn key_input(vk: u16, flags: u32) -> Input {
        Input {
            r#type: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    w_vk: vk,
                    w_scan: 0,
                    dw_flags: flags,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        }
    }

    pub(super) fn close_tab_for_hwnd(hwnd_val: isize) -> bool {
        let hwnd = hwnd_val as *mut c_void;
        // SAFETY: Validating target HWND with IsWindow before focusing and verifying
        // GetForegroundWindow matches the exact browser HWND prior to sending Ctrl+W.
        unsafe {
            if IsWindow(hwnd) == 0 {
                return false;
            }
            if SetForegroundWindow(hwnd) == 0 {
                return false;
            }
            std::thread::sleep(Duration::from_millis(40));
            if GetForegroundWindow() != hwnd {
                return false;
            }
            let inputs = [
                key_input(VK_CONTROL, 0),
                key_input(VK_W, 0),
                key_input(VK_W, KEYEVENTF_KEYUP),
                key_input(VK_CONTROL, KEYEVENTF_KEYUP),
            ];
            let cb_size = i32::try_from(size_of::<Input>()).unwrap_or(40);
            let sent = SendInput(
                u32::try_from(inputs.len()).unwrap_or(4),
                inputs.as_ptr(),
                cb_size,
            );
            sent == 4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        close_browser_tab_safely, compute_toast_position, decide_alert_presentation,
        AlertPresentation,
    };
    use shared_contract::{ProtectionMode, RecommendedAction, RiskLevel};

    #[test]
    fn presentation_matrix_respects_action_mode_and_risk() {
        assert_eq!(
            decide_alert_presentation(
                RecommendedAction::OverlayBlock,
                ProtectionMode::StrictGuard,
                RiskLevel::Critical
            ),
            AlertPresentation::Overlay
        );
        assert_eq!(
            decide_alert_presentation(
                RecommendedAction::OverlayBlock,
                ProtectionMode::WarnOnly,
                RiskLevel::Critical
            ),
            AlertPresentation::Toast
        );
        assert_eq!(
            decide_alert_presentation(
                RecommendedAction::ToastWarn,
                ProtectionMode::StrictGuard,
                RiskLevel::Medium
            ),
            AlertPresentation::Toast
        );
        assert_eq!(
            decide_alert_presentation(
                RecommendedAction::ToastWarn,
                ProtectionMode::WarnOnly,
                RiskLevel::High
            ),
            AlertPresentation::Toast
        );
        assert_eq!(
            decide_alert_presentation(
                RecommendedAction::Allow,
                ProtectionMode::StrictGuard,
                RiskLevel::Low
            ),
            AlertPresentation::None
        );
        assert_eq!(
            decide_alert_presentation(
                RecommendedAction::Allow,
                ProtectionMode::StrictGuard,
                RiskLevel::High
            ),
            AlertPresentation::None
        );
        assert_eq!(
            decide_alert_presentation(
                RecommendedAction::ToastWarn,
                ProtectionMode::StrictGuard,
                RiskLevel::Low
            ),
            AlertPresentation::None
        );
    }

    #[test]
    fn toast_position_places_window_bottom_right_with_margins() {
        assert_eq!(
            compute_toast_position(0, 0, 1920, 1080, 420, 210, 16, 56),
            (1484, 798)
        );
        // Secondary monitor offset to the right
        assert_eq!(
            compute_toast_position(1920, 100, 1280, 720, 420, 210, 16, 56),
            (2764, 538)
        );
        // Tiny screen clamps inside monitor origin
        assert_eq!(
            compute_toast_position(100, 50, 300, 200, 420, 210, 16, 56),
            (100, 50)
        );
    }

    #[test]
    fn close_browser_tab_safely_rejects_missing_or_zero_hwnd() {
        assert!(!close_browser_tab_safely(None));
        assert!(!close_browser_tab_safely(Some(0)));
    }

    #[cfg(all(target_os = "windows", target_pointer_width = "64"))]
    #[test]
    fn win32_input_struct_matches_x64_abi_size() {
        assert_eq!(std::mem::size_of::<super::win32::Input>(), 40);
    }
}
