use crate::commands::{DesktopRuntimeState, PendingAlert, ScanErrorEvent};
use shared_contract::{ProtectionMode, RecommendedAction, RiskLevel, ScanReport};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindowBuilder,
};

static OVERLAY_SYNC_GEN: AtomicU64 = AtomicU64::new(0);

pub const OVERLAY_WINDOW_LABEL: &str = "overlay";
pub const TOAST_WINDOW_LABEL: &str = "toast";
pub const PROGRESS_WINDOW_LABEL: &str = "progress";

const OVERLAY_ROUTE: &str = "index.html#/overlay";
const TOAST_ROUTE: &str = "index.html#/toast";
const PROGRESS_ROUTE: &str = "index.html#/progress";

const PROGRESS_WIDTH: u32 = 380;
const PROGRESS_HEIGHT: u32 = 300;

const OVERLAY_MIN_COVER_WIDTH: u32 = 640;
const OVERLAY_MIN_COVER_HEIGHT: u32 = 560;
const VIEWPORT_MIN_WIDTH: u32 = 480;
const VIEWPORT_MIN_HEIGHT: u32 = 300;
const FALLBACK_BROWSER_CHROME_INSET_PX: i32 = 115;
const OVERLAY_FALLBACK_WIDTH: f64 = 680.0;
const OVERLAY_FALLBACK_HEIGHT: f64 = 620.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Clamps a browser window rectangle to the monitor's usable work area and checks whether it is
/// large enough to cover cleanly with the translucent backdrop + centered alert card.
#[must_use]
pub fn compute_browser_overlay_bounds(
    window_rect: ScreenRect,
    work_area: ScreenRect,
) -> Option<OverlayBounds> {
    let left = window_rect.left.max(work_area.left);
    let top = window_rect.top.max(work_area.top);
    let right = window_rect.right.min(work_area.right);
    let bottom = window_rect.bottom.min(work_area.bottom);

    if right <= left || bottom <= top {
        return None;
    }

    let width = u32::try_from(right - left).ok()?;
    let height = u32::try_from(bottom - top).ok()?;
    if width < OVERLAY_MIN_COVER_WIDTH || height < OVERLAY_MIN_COVER_HEIGHT {
        return None;
    }

    Some(OverlayBounds {
        x: left,
        y: top,
        width,
        height,
    })
}

/// Computes overlay bounds restricted strictly to the browser's webpage viewport (`document_rect`
/// or a safe top-chrome inset fallback), leaving the browser's tab bar and address bar uncovered.
#[must_use]
pub fn compute_browser_viewport_bounds(
    window_rect: ScreenRect,
    document_rect: Option<ScreenRect>,
    work_area: ScreenRect,
) -> Option<OverlayBounds> {
    let win_left = window_rect.left.max(work_area.left);
    let win_top = window_rect.top.max(work_area.top);
    let win_right = window_rect.right.min(work_area.right);
    let win_bottom = window_rect.bottom.min(work_area.bottom);

    if win_right <= win_left || win_bottom <= win_top {
        return None;
    }

    let win_width = u32::try_from(win_right - win_left).ok()?;
    let win_height = u32::try_from(win_bottom - win_top).ok()?;
    if win_width < VIEWPORT_MIN_WIDTH || win_height < VIEWPORT_MIN_HEIGHT {
        return None;
    }

    if let Some(doc) = document_rect {
        let left = doc.left.max(win_left);
        let top = doc.top.max(win_top);
        let right = doc.right.min(win_right);
        let bottom = doc.bottom.min(win_bottom);
        if right > left && bottom > top {
            if let (Ok(width), Ok(height)) =
                (u32::try_from(right - left), u32::try_from(bottom - top))
            {
                if width >= VIEWPORT_MIN_WIDTH && height >= VIEWPORT_MIN_HEIGHT {
                    return Some(OverlayBounds {
                        x: left,
                        y: top,
                        width,
                        height,
                    });
                }
            }
        }
    }

    let inset_top = win_top.saturating_add(FALLBACK_BROWSER_CHROME_INSET_PX);
    if win_bottom > inset_top {
        if let Ok(inset_h) = u32::try_from(win_bottom - inset_top) {
            if inset_h >= VIEWPORT_MIN_HEIGHT {
                return Some(OverlayBounds {
                    x: win_left,
                    y: inset_top,
                    width: win_width,
                    height: inset_h,
                });
            }
        }
    }

    compute_browser_overlay_bounds(window_rect, work_area)
}

#[must_use]
pub fn hosts_match_for_alert(current_host: &str, flagged_host: &str) -> bool {
    let cur = current_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let flagged = flagged_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if cur.is_empty() || flagged.is_empty() {
        return false;
    }
    cur == flagged || cur.ends_with(&format!(".{flagged}")) || flagged.ends_with(&format!(".{cur}"))
}

const TOAST_WIDTH: u32 = 440;
const TOAST_HEIGHT: u32 = 380;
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

    let overlay_bounds = if presentation == AlertPresentation::Overlay {
        resolve_overlay_bounds(target_hwnd)
    } else {
        None
    };
    let highlight_targets = match (target_hwnd.filter(|&h| h != 0), overlay_bounds) {
        (Some(hwnd), Some(bounds)) if presentation == AlertPresentation::Overlay => {
            let policy = crate::uia_elements::highlight_policy_for_report(report);
            crate::uia_elements::inspect_browser_page_targets(hwnd, bounds, host, policy)
        }
        _ => Vec::new(),
    };

    let flagged_host = host.map(str::to_owned);
    let (front_info, was_empty) = state.enqueue_pending_alert(PendingAlert {
        report: report.clone(),
        target_hwnd,
        host: flagged_host.clone(),
        file_path,
        highlight_targets,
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
                open_or_show_overlay_with_bounds(app, overlay_bounds, target_hwnd, flagged_host);
            } else {
                start_overlay_zorder_sync(app.clone(), target_hwnd, flagged_host);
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
        highlight_targets: Vec::new(),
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

fn resolve_overlay_bounds(target_hwnd: Option<isize>) -> Option<OverlayBounds> {
    let hwnd_val = target_hwnd.filter(|&h| h != 0)?;

    #[cfg(target_os = "windows")]
    {
        win32::resolve_browser_overlay_bounds(hwnd_val)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd_val;
        None
    }
}

pub fn sync_overlay_bounds(
    app: &AppHandle,
    target_hwnd: Option<isize>,
    flagged_host: Option<String>,
) {
    if let Some(win) = app.get_webview_window(OVERLAY_WINDOW_LABEL) {
        apply_overlay_geometry(&win, resolve_overlay_bounds(target_hwnd));
    }
    start_overlay_zorder_sync(app.clone(), target_hwnd, flagged_host);
}

fn apply_overlay_geometry(win: &tauri::WebviewWindow, bounds: Option<OverlayBounds>) {
    if let Some(b) = bounds {
        let _ = win.set_size(PhysicalSize::new(b.width, b.height));
        let _ = win.set_position(PhysicalPosition::new(b.x, b.y));
    } else {
        let _ = win.set_size(LogicalSize::new(
            OVERLAY_FALLBACK_WIDTH,
            OVERLAY_FALLBACK_HEIGHT,
        ));
        let _ = win.center();
    }
}

fn open_or_show_overlay_with_bounds(
    app: &AppHandle,
    bounds: Option<OverlayBounds>,
    target_hwnd: Option<isize>,
    flagged_host: Option<String>,
) {
    if let Some(win) = app.get_webview_window(OVERLAY_WINDOW_LABEL) {
        let _ = win.unminimize();
        let _ = win.set_always_on_top(false);
        apply_overlay_geometry(&win, bounds);
        let _ = win.show();
        let _ = win.set_focus();
        start_overlay_zorder_sync(app.clone(), target_hwnd, flagged_host);
        return;
    }

    if let Ok(win) = WebviewWindowBuilder::new(
        app,
        OVERLAY_WINDOW_LABEL,
        WebviewUrl::App(PathBuf::from(OVERLAY_ROUTE)),
    )
    .title("Cảnh báo bảo mật — Vergil")
    .inner_size(OVERLAY_FALLBACK_WIDTH, OVERLAY_FALLBACK_HEIGHT)
    .visible(false)
    .transparent(true)
    .background_color(Color(0, 0, 0, 0))
    .shadow(false)
    .always_on_top(false)
    .decorations(false)
    .resizable(false)
    .skip_taskbar(true)
    .focused(true)
    .build()
    {
        apply_overlay_geometry(&win, bounds);
        let _ = win.show();
        let _ = win.set_focus();
        start_overlay_zorder_sync(app.clone(), target_hwnd, flagged_host);
    }
}

fn start_overlay_zorder_sync(
    app: AppHandle,
    target_hwnd: Option<isize>,
    flagged_host: Option<String>,
) {
    let my_gen = OVERLAY_SYNC_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(target) = target_hwnd.filter(|&h| h != 0) else {
        return;
    };

    #[cfg(target_os = "windows")]
    tauri::async_runtime::spawn(async move {
        let mut last_bounds: Option<OverlayBounds> = None;
        let mut is_topmost = false;
        let mut is_hidden = false;
        let mut last_other_fg: isize = 0;
        let mut last_title = win32::get_window_title(target);
        let mut on_flagged_tab = true;
        let mut ticks_since_bounds: u8 = 0;

        loop {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            if OVERLAY_SYNC_GEN.load(Ordering::Relaxed) != my_gen {
                break;
            }
            let Some(win) = app.get_webview_window(OVERLAY_WINDOW_LABEL) else {
                break;
            };
            let Ok(hwnd_raw) = win.hwnd() else {
                break;
            };
            let overlay_hwnd = hwnd_raw.0 as isize;

            match win32::inspect_overlay_target_state(overlay_hwnd, target) {
                win32::OverlayTargetState::TargetGone => {
                    let _ = win.close();
                    break;
                }
                win32::OverlayTargetState::TargetMinimized => {
                    if is_topmost {
                        win32::set_window_topmost(overlay_hwnd, false, None);
                        is_topmost = false;
                    }
                    if !is_hidden {
                        let _ = win.hide();
                        is_hidden = true;
                        last_bounds = None;
                    }
                    last_other_fg = 0;
                }
                win32::OverlayTargetState::BrowserForeground => {
                    if let Some(ref expected_host) = flagged_host {
                        let title = win32::get_window_title(target);
                        if title != last_title {
                            last_title = title.clone();
                            if crate::browser_watcher::is_new_tab_window_title(&title) {
                                on_flagged_tab = false;
                            } else if let Some(current_host) =
                                crate::browser_watcher::extract_host_for_hwnd(target)
                            {
                                on_flagged_tab =
                                    hosts_match_for_alert(&current_host, expected_host);
                            }
                        }
                    }

                    if !on_flagged_tab {
                        if is_topmost {
                            win32::set_window_topmost(overlay_hwnd, false, None);
                            is_topmost = false;
                        }
                        if !is_hidden {
                            let _ = win.hide();
                            is_hidden = true;
                            last_bounds = None;
                        }
                        last_other_fg = 0;
                        continue;
                    }

                    ticks_since_bounds = ticks_since_bounds.wrapping_add(1);
                    if is_hidden || last_bounds.is_none() || ticks_since_bounds >= 6 {
                        ticks_since_bounds = 0;
                        let new_bounds = win32::resolve_browser_overlay_bounds(target);
                        if new_bounds != last_bounds {
                            apply_overlay_geometry(&win, new_bounds);
                            last_bounds = new_bounds;
                        }
                    }
                    if is_hidden {
                        let _ = win.show();
                        is_hidden = false;
                    }
                    if !is_topmost || last_other_fg != 0 {
                        win32::set_window_topmost(overlay_hwnd, true, None);
                        is_topmost = true;
                    }
                    last_other_fg = 0;
                }
                win32::OverlayTargetState::OverlayForeground => {
                    if on_flagged_tab && !is_topmost {
                        win32::set_window_topmost(overlay_hwnd, true, None);
                        is_topmost = true;
                    }
                    last_other_fg = 0;
                }
                win32::OverlayTargetState::OtherAppForeground(other_fg) => {
                    if is_topmost || last_other_fg != other_fg {
                        win32::set_window_topmost(overlay_hwnd, false, Some(other_fg));
                        is_topmost = false;
                        last_other_fg = other_fg;
                    }
                }
            }
        }
    });

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, target, flagged_host, my_gen);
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
    OVERLAY_SYNC_GEN.fetch_add(1, Ordering::Relaxed);
    if let Some(win) = app.get_webview_window(OVERLAY_WINDOW_LABEL) {
        let _ = win.close();
    }
    if let Some(win) = app.get_webview_window(TOAST_WINDOW_LABEL) {
        let _ = win.close();
    }
}

#[must_use]
pub fn resolve_browser_viewport_bounds(hwnd_val: isize) -> Option<OverlayBounds> {
    if hwnd_val == 0 {
        return None;
    }

    #[cfg(target_os = "windows")]
    {
        win32::resolve_browser_overlay_bounds(hwnd_val)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd_val;
        None
    }
}

#[must_use]
pub fn is_window_foreground_and_visible(hwnd_val: isize) -> bool {
    if hwnd_val == 0 {
        return false;
    }

    #[cfg(target_os = "windows")]
    {
        win32::is_window_foreground_and_visible(hwnd_val)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd_val;
        false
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
    use super::{compute_browser_viewport_bounds, OverlayBounds, ScreenRect};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::time::Duration;

    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const VK_CONTROL: u16 = 0x11;
    const VK_W: u16 = 0x57;
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const HWND_TOPMOST: isize = -1;
    const HWND_NOTOPMOST: isize = -2;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum OverlayTargetState {
        TargetGone,
        TargetMinimized,
        BrowserForeground,
        OverlayForeground,
        OtherAppForeground(isize),
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub(super) struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct MonitorInfo {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
    }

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
        fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        fn IsIconic(hwnd: *mut c_void) -> i32;
        fn GetWindowRect(hwnd: *mut c_void, lp_rect: *mut Rect) -> i32;
        fn MonitorFromWindow(hwnd: *mut c_void, dw_flags: u32) -> *mut c_void;
        fn GetMonitorInfoW(h_monitor: *mut c_void, lpmi: *mut MonitorInfo) -> i32;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowTextW(hwnd: *mut c_void, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn SetWindowPos(
            hwnd: *mut c_void,
            hwnd_insert_after: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *mut c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    const fn to_screen_rect(r: Rect) -> ScreenRect {
        ScreenRect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }

    pub(super) fn resolve_browser_overlay_bounds(hwnd_val: isize) -> Option<OverlayBounds> {
        let hwnd = hwnd_val as *mut c_void;
        // SAFETY: Validating target HWND with IsWindow, IsWindowVisible, and IsIconic before
        // querying DWM extended frame bounds / monitor work area into stack-allocated Win32 structs.
        unsafe {
            if IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return None;
            }

            let mut win_rect = Rect::default();
            let dwm_hr = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut win_rect).cast::<c_void>(),
                u32::try_from(size_of::<Rect>()).unwrap_or(16),
            );
            if dwm_hr != 0 && GetWindowRect(hwnd, &raw mut win_rect) == 0 {
                return None;
            }

            let window_screen = to_screen_rect(win_rect);
            let mut monitor_info = MonitorInfo {
                cb_size: u32::try_from(size_of::<MonitorInfo>()).unwrap_or(40),
                rc_monitor: Rect::default(),
                rc_work: Rect::default(),
                dw_flags: 0,
            };
            let h_monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let work_area =
                if !h_monitor.is_null() && GetMonitorInfoW(h_monitor, &raw mut monitor_info) != 0 {
                    to_screen_rect(monitor_info.rc_work)
                } else {
                    window_screen
                };

            let doc_rect = crate::uia_elements::query_browser_document_rect(hwnd_val);
            compute_browser_viewport_bounds(window_screen, doc_rect, work_area)
        }
    }

    pub(super) fn get_window_title(hwnd_val: isize) -> String {
        if hwnd_val == 0 {
            return String::new();
        }
        let hwnd = hwnd_val as *mut c_void;
        let mut buf = [0u16; 512];
        // SAFETY: Validating HWND with IsWindow before calling GetWindowTextW into a fixed stack buffer.
        unsafe {
            if IsWindow(hwnd) == 0 {
                return String::new();
            }
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), 512);
            if len <= 0 {
                return String::new();
            }
            let count = usize::try_from(len).unwrap_or(0).min(buf.len());
            String::from_utf16_lossy(&buf[..count])
        }
    }

    pub(super) fn set_window_topmost(hwnd_val: isize, topmost: bool, behind_hwnd: Option<isize>) {
        if hwnd_val == 0 {
            return;
        }
        let hwnd = hwnd_val as *mut c_void;
        // SAFETY: Validating HWND with IsWindow before non-activating SetWindowPos Z-order adjustments.
        unsafe {
            if IsWindow(hwnd) == 0 {
                return;
            }
            if topmost {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST as *mut c_void,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                return;
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST as *mut c_void,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            if let Some(other_val) = behind_hwnd.filter(|&h| h != 0 && h != hwnd_val) {
                let other = other_val as *mut c_void;
                if IsWindow(other) != 0 {
                    let _ = SetWindowPos(
                        hwnd,
                        other,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    pub(super) fn inspect_overlay_target_state(
        overlay_hwnd_val: isize,
        target_hwnd_val: isize,
    ) -> OverlayTargetState {
        let overlay = overlay_hwnd_val as *mut c_void;
        let target = target_hwnd_val as *mut c_void;
        // SAFETY: Validating target HWND with IsWindow / IsWindowVisible / IsIconic and inspecting GetForegroundWindow.
        unsafe {
            if target.is_null() || IsWindow(target) == 0 {
                return OverlayTargetState::TargetGone;
            }
            if IsWindowVisible(target) == 0 || IsIconic(target) != 0 {
                return OverlayTargetState::TargetMinimized;
            }

            let fg = GetForegroundWindow();
            if fg == target {
                OverlayTargetState::BrowserForeground
            } else if !overlay.is_null() && fg == overlay {
                OverlayTargetState::OverlayForeground
            } else {
                OverlayTargetState::OtherAppForeground(fg as isize)
            }
        }
    }

    pub(super) fn is_window_foreground_and_visible(hwnd_val: isize) -> bool {
        if hwnd_val == 0 {
            return false;
        }
        let hwnd = hwnd_val as *mut c_void;
        // SAFETY: Validating target HWND with IsWindow / IsWindowVisible / IsIconic and GetForegroundWindow.
        unsafe {
            IsWindow(hwnd) != 0
                && IsWindowVisible(hwnd) != 0
                && IsIconic(hwnd) == 0
                && GetForegroundWindow() == hwnd
        }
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
        close_browser_tab_safely, compute_browser_overlay_bounds, compute_toast_position,
        decide_alert_presentation, AlertPresentation, OverlayBounds, ScreenRect,
    };
    use shared_contract::{ProtectionMode, RecommendedAction, RiskLevel};

    #[test]
    fn browser_overlay_bounds_clamps_maximized_window_to_work_area_and_rejects_tiny_windows() {
        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };

        // Maximized window with negative invisible border is clamped neatly into work area
        assert_eq!(
            compute_browser_overlay_bounds(
                ScreenRect {
                    left: -8,
                    top: -8,
                    right: 1928,
                    bottom: 1040,
                },
                work,
            ),
            Some(OverlayBounds {
                x: 0,
                y: 0,
                width: 1920,
                height: 1032,
            })
        );

        // Normal windowed browser on secondary monitor preserves exact bounds
        assert_eq!(
            compute_browser_overlay_bounds(
                ScreenRect {
                    left: 2040,
                    top: 120,
                    right: 3140,
                    bottom: 840,
                },
                ScreenRect {
                    left: 1920,
                    top: 0,
                    right: 3840,
                    bottom: 1040,
                },
            ),
            Some(OverlayBounds {
                x: 2040,
                y: 120,
                width: 1100,
                height: 720,
            })
        );

        // Narrow window below alert card minimum falls back to centered overlay
        assert_eq!(
            compute_browser_overlay_bounds(
                ScreenRect {
                    left: 100,
                    top: 100,
                    right: 600,
                    bottom: 700,
                },
                work,
            ),
            None
        );
    }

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
        assert_eq!(std::mem::size_of::<super::win32::Rect>(), 16);
        assert_eq!(std::mem::size_of::<super::win32::MonitorInfo>(), 40);
    }

    #[test]
    fn browser_viewport_bounds_excludes_tab_bar_using_document_rect_and_falls_back_to_chrome_inset()
    {
        use super::compute_browser_viewport_bounds;

        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let win = ScreenRect {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1040,
        };
        let doc = ScreenRect {
            left: 0,
            top: 108,
            right: 1920,
            bottom: 1032,
        };

        assert_eq!(
            compute_browser_viewport_bounds(win, Some(doc), work),
            Some(OverlayBounds {
                x: 0,
                y: 108,
                width: 1920,
                height: 924,
            })
        );

        assert_eq!(
            compute_browser_viewport_bounds(win, None, work),
            Some(OverlayBounds {
                x: 0,
                y: 115,
                width: 1920,
                height: 917,
            })
        );
    }

    #[test]
    fn hosts_match_for_alert_handles_subdomains_and_different_sites() {
        use super::hosts_match_for_alert;

        assert!(hosts_match_for_alert("chongluadao.vn", "chongluadao.vn"));
        assert!(hosts_match_for_alert(
            "www.chongluadao.vn",
            "chongluadao.vn"
        ));
        assert!(hosts_match_for_alert(
            "chongluadao.vn",
            "app.chongluadao.vn"
        ));
        assert!(!hosts_match_for_alert("google.com", "chongluadao.vn"));
        assert!(!hosts_match_for_alert("", "chongluadao.vn"));
    }
}
