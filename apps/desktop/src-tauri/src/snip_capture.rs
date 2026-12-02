use crate::commands::{DesktopRuntimeState, ScanErrorEvent};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, RgbaImage};
use shared_contract::{
    build_safe_preview, ScanChannel, ScanInput, ScanReport, ScanRequest, ScanStartedEvent,
};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl,
    WebviewWindowBuilder,
};
use uuid::Uuid;

pub const SNIP_WINDOW_LABEL: &str = "snip";
pub const SNIP_INTRO_WINDOW_LABEL: &str = "snip-intro";
pub const SNIP_SHORTCUT: &str = "Alt+Q";

const SNIP_ROUTE: &str = "index.html#/snip";
const MAX_SNIP_BASE64_LEN: usize = 6_500_000;
const MIN_SNIP_PX: u32 = 8;
const PREVIEW_JPEG_QUALITY: u8 = 75;
const SNIP_INTRO_WIDTH: f64 = 248.0;
const SNIP_INTRO_HEIGHT: f64 = 76.0;
const VIEWPORT_MIN_CROP_W: u32 = 120;
const VIEWPORT_MIN_CROP_H: u32 = 80;
const VIEWPORT_MAX_WIDTH: u32 = 768;
const VIEWPORT_MAX_HEIGHT: u32 = 540;
const VIEWPORT_JPEG_QUALITY: u8 = 64;
const MAX_VIEWPORT_BASE64_LEN: usize = 350_000;

static ESCAPE_HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);

pub struct SnipScreenBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub scale_factor: f64,
    pub source_app: Option<String>,
    pub context_url: Option<String>,
    pub logical_x: f64,
    pub logical_y: f64,
}

pub struct SnipState {
    buffer: Mutex<Option<SnipScreenBuffer>>,
    shortcut: Mutex<String>,
}

impl Default for SnipState {
    fn default() -> Self {
        Self {
            buffer: Mutex::new(None),
            shortcut: Mutex::new(SNIP_SHORTCUT.to_owned()),
        }
    }
}

impl SnipState {
    pub fn set_buffer(&self, buf: SnipScreenBuffer) {
        if let Ok(mut guard) = self.buffer.lock() {
            *guard = Some(buf);
        }
    }

    pub fn take_buffer(&self) -> Option<SnipScreenBuffer> {
        self.buffer.lock().ok().and_then(|mut guard| guard.take())
    }

    #[must_use]
    pub fn get_shortcut(&self) -> String {
        self.shortcut
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|_| SNIP_SHORTCUT.to_owned())
    }

    pub fn set_shortcut(&self, shortcut: &str) {
        if let Ok(mut guard) = self.shortcut.lock() {
            shortcut.clone_into(&mut guard);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalCropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn compute_physical_crop_rect(
    logical_x: f64,
    logical_y: f64,
    logical_w: f64,
    logical_h: f64,
    scale_factor: f64,
    image_w: u32,
    image_h: u32,
) -> Option<PhysicalCropRect> {
    if !logical_x.is_finite()
        || !logical_y.is_finite()
        || !logical_w.is_finite()
        || !logical_h.is_finite()
        || !scale_factor.is_finite()
        || logical_w <= 0.0
        || logical_h <= 0.0
        || scale_factor <= 0.0
        || image_w < MIN_SNIP_PX
        || image_h < MIN_SNIP_PX
    {
        return None;
    }

    let max_w = f64::from(image_w);
    let max_h = f64::from(image_h);

    let x1 = (logical_x * scale_factor).round().clamp(0.0, max_w) as u32;
    let y1 = (logical_y * scale_factor).round().clamp(0.0, max_h) as u32;
    let x2 = ((logical_x + logical_w) * scale_factor)
        .round()
        .clamp(0.0, max_w) as u32;
    let y2 = ((logical_y + logical_h) * scale_factor)
        .round()
        .clamp(0.0, max_h) as u32;

    if x2 <= x1 || y2 <= y1 {
        return None;
    }

    let width = x2 - x1;
    let height = y2 - y1;
    if width < MIN_SNIP_PX || height < MIN_SNIP_PX {
        return None;
    }

    Some(PhysicalCropRect {
        x: x1,
        y: y1,
        width,
        height,
    })
}

pub fn encode_rgba_image_to_base64(rgba: &[u8], img_w: u32, img_h: u32) -> Result<String, String> {
    let img = RgbaImage::from_raw(img_w, img_h, rgba.to_vec())
        .ok_or_else(|| "Invalid RGBA image dimensions".to_owned())?;
    encode_dynamic_to_base64(DynamicImage::ImageRgba8(img))
}

pub fn encode_cropped_rgba_to_base64(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    rect: PhysicalCropRect,
) -> Result<String, String> {
    if rect.width == 0
        || rect.height == 0
        || rect.x.saturating_add(rect.width) > img_w
        || rect.y.saturating_add(rect.height) > img_h
    {
        return Err("Crop rectangle exceeds captured screen bounds".to_owned());
    }

    let img = RgbaImage::from_raw(img_w, img_h, rgba.to_vec())
        .ok_or_else(|| "Invalid RGBA buffer dimensions".to_owned())?;
    let cropped =
        image::imageops::crop_imm(&img, rect.x, rect.y, rect.width, rect.height).to_image();
    encode_dynamic_to_base64(DynamicImage::ImageRgba8(cropped))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn encode_dynamic_to_base64(mut dyn_img: DynamicImage) -> Result<String, String> {
    let mut png_bytes = Vec::new();
    dyn_img
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| format!("Failed encoding PNG: {e}"))?;
    let png_b64 = BASE64_STANDARD.encode(&png_bytes);
    if png_b64.len() <= MAX_SNIP_BASE64_LEN {
        return Ok(png_b64);
    }

    for _ in 0..5 {
        let mut jpeg_bytes = Vec::new();
        let rgb = DynamicImage::ImageRgb8(dyn_img.to_rgb8());
        rgb.write_to(&mut Cursor::new(&mut jpeg_bytes), ImageFormat::Jpeg)
            .map_err(|e| format!("Failed encoding JPEG: {e}"))?;
        let jpeg_b64 = BASE64_STANDARD.encode(&jpeg_bytes);
        if jpeg_b64.len() <= MAX_SNIP_BASE64_LEN {
            return Ok(jpeg_b64);
        }

        let next_w = ((f64::from(dyn_img.width()) * 0.75).round() as u32).max(320);
        let next_h = ((f64::from(dyn_img.height()) * 0.75).round() as u32).max(240);
        if next_w >= dyn_img.width() && next_h >= dyn_img.height() {
            break;
        }
        dyn_img = dyn_img.resize(next_w, next_h, image::imageops::FilterType::Triangle);
    }

    Err("Captured image exceeds maximum allowed payload size".to_owned())
}

#[must_use]
pub fn compute_monitor_local_crop(
    viewport: crate::window_manager::OverlayBounds,
    monitor_x: i32,
    monitor_y: i32,
    img_w: u32,
    img_h: u32,
) -> Option<PhysicalCropRect> {
    if img_w < VIEWPORT_MIN_CROP_W || img_h < VIEWPORT_MIN_CROP_H {
        return None;
    }

    let mon_left = i64::from(monitor_x);
    let mon_top = i64::from(monitor_y);
    let mon_right = mon_left.saturating_add(i64::from(img_w));
    let mon_bottom = mon_top.saturating_add(i64::from(img_h));

    let vp_left = i64::from(viewport.x);
    let vp_top = i64::from(viewport.y);
    let vp_right = vp_left.saturating_add(i64::from(viewport.width));
    let vp_bottom = vp_top.saturating_add(i64::from(viewport.height));

    let inter_left = mon_left.max(vp_left);
    let inter_top = mon_top.max(vp_top);
    let inter_right = mon_right.min(vp_right);
    let inter_bottom = mon_bottom.min(vp_bottom);

    if inter_right <= inter_left || inter_bottom <= inter_top {
        return None;
    }

    let width = u32::try_from(inter_right - inter_left).ok()?;
    let height = u32::try_from(inter_bottom - inter_top).ok()?;
    if width < VIEWPORT_MIN_CROP_W || height < VIEWPORT_MIN_CROP_H {
        return None;
    }

    let x = u32::try_from(inter_left - mon_left).ok()?;
    let y = u32::try_from(inter_top - mon_top).ok()?;
    if x.saturating_add(width) > img_w || y.saturating_add(height) > img_h {
        return None;
    }

    Some(PhysicalCropRect {
        x,
        y,
        width,
        height,
    })
}

pub fn encode_viewport_jpeg_base64(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    crop: PhysicalCropRect,
) -> Result<String, String> {
    if crop.width < VIEWPORT_MIN_CROP_W
        || crop.height < VIEWPORT_MIN_CROP_H
        || crop.x.saturating_add(crop.width) > img_w
        || crop.y.saturating_add(crop.height) > img_h
    {
        return Err("Viewport crop rectangle exceeds captured monitor bounds".to_owned());
    }

    let img = RgbaImage::from_raw(img_w, img_h, rgba.to_vec())
        .ok_or_else(|| "Invalid RGBA buffer dimensions".to_owned())?;
    let cropped =
        image::imageops::crop_imm(&img, crop.x, crop.y, crop.width, crop.height).to_image();
    let mut dyn_img = DynamicImage::ImageRgba8(cropped);

    if dyn_img.width() > VIEWPORT_MAX_WIDTH || dyn_img.height() > VIEWPORT_MAX_HEIGHT {
        dyn_img = dyn_img.resize(
            VIEWPORT_MAX_WIDTH,
            VIEWPORT_MAX_HEIGHT,
            image::imageops::FilterType::Triangle,
        );
    }

    for &(quality, max_w, max_h) in &[
        (
            VIEWPORT_JPEG_QUALITY,
            VIEWPORT_MAX_WIDTH,
            VIEWPORT_MAX_HEIGHT,
        ),
        (55u8, 640u32, 480u32),
    ] {
        if dyn_img.width() > max_w || dyn_img.height() > max_h {
            dyn_img = dyn_img.resize(max_w, max_h, image::imageops::FilterType::Triangle);
        }
        let rgb = dyn_img.to_rgb8();
        let mut jpeg_bytes = Vec::with_capacity((rgb.width() as usize * rgb.height() as usize) / 6);
        let encoder = JpegEncoder::new_with_quality(&mut jpeg_bytes, quality);
        rgb.write_with_encoder(encoder)
            .map_err(|e| format!("Failed encoding viewport JPEG: {e}"))?;
        let b64 = BASE64_STANDARD.encode(&jpeg_bytes);
        if b64.len() <= MAX_VIEWPORT_BASE64_LEN {
            return Ok(b64);
        }
    }

    Err("Captured viewport JPEG exceeds payload cap".to_owned())
}

fn viewport_hosts_match(current_host: &str, expected_host: &str) -> bool {
    let cur = current_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let exp = expected_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if cur.is_empty() || exp.is_empty() {
        return false;
    }
    cur == exp || cur.ends_with(&format!(".{exp}")) || exp.ends_with(&format!(".{cur}"))
}

/// Selectively captures the browser's webpage viewport (`Document` bounds) as a compact
/// JPEG base64 string when the browser is visible, foregrounded, and still on `expected_host`.
#[must_use]
pub fn capture_browser_viewport_jpeg(hwnd_val: isize, expected_host: &str) -> Option<String> {
    if hwnd_val == 0 || !crate::window_manager::is_window_foreground_and_visible(hwnd_val) {
        return None;
    }

    let current_host = crate::browser_watcher::extract_host_for_hwnd(hwnd_val)?;
    if !viewport_hosts_match(&current_host, expected_host)
        || crate::prefilter::is_vn_finance_or_gov_host(&current_host)
    {
        return None;
    }

    let viewport = crate::window_manager::resolve_browser_viewport_bounds(hwnd_val)?;
    let monitors = xcap::Monitor::all().ok()?;
    let best_monitor = monitors.into_iter().max_by_key(|m| {
        compute_monitor_local_crop(viewport, m.x(), m.y(), m.width(), m.height())
            .map_or(0u64, |r| u64::from(r.width) * u64::from(r.height))
    })?;

    // Verify monitor actually overlaps the viewport before calling BitBlt capture.
    compute_monitor_local_crop(
        viewport,
        best_monitor.x(),
        best_monitor.y(),
        best_monitor.width(),
        best_monitor.height(),
    )?;

    if !crate::window_manager::is_window_foreground_and_visible(hwnd_val) {
        return None;
    }

    let mon_x = best_monitor.x();
    let mon_y = best_monitor.y();
    let captured = best_monitor.capture_image().ok()?;

    if !crate::window_manager::is_window_foreground_and_visible(hwnd_val) {
        return None;
    }

    let img_w = captured.width();
    let img_h = captured.height();
    let crop = compute_monitor_local_crop(viewport, mon_x, mon_y, img_w, img_h)?;
    encode_viewport_jpeg_base64(&captured.into_raw(), img_w, img_h, crop).ok()
}

const SHORTCUT_CONFIG_FILE: &str = "snip-shortcut.txt";

pub fn normalize_shortcut(raw: &str) -> Result<String, String> {
    let parts: Vec<&str> = raw
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 2 {
        return Err(
            "Phím tắt phải gồm ít nhất 1 phím bổ trợ (Ctrl/Alt/Shift) và 1 phím chính.".to_owned(),
        );
    }

    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    let mut has_super = false;
    let mut main_key: Option<String> = None;

    for part in parts {
        match part.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => has_ctrl = true,
            "ALT" | "OPTION" => has_alt = true,
            "SHIFT" => has_shift = true,
            "SUPER" | "WIN" | "META" | "CMD" | "COMMAND" => has_super = true,
            "ESC" | "ESCAPE" => {
                return Err("Không thể đặt phím Escape làm phím tắt chụp màn hình.".to_owned());
            }
            upper => {
                let valid_main = (upper.len() == 1
                    && upper.chars().all(|c| c.is_ascii_alphanumeric()))
                    || (upper.starts_with('F')
                        && upper[1..]
                            .parse::<u8>()
                            .is_ok_and(|n| (1..=12).contains(&n)));
                if !valid_main {
                    return Err(format!("Phím chính không hợp lệ: {part}"));
                }
                if main_key.is_some() {
                    return Err("Chỉ được chọn một phím chính trong tổ hợp phím tắt.".to_owned());
                }
                main_key = Some(upper.to_owned());
            }
        }
    }

    if !(has_ctrl || has_alt || has_shift || has_super) {
        return Err(
            "Phím tắt phải có ít nhất một phím bổ trợ (Ctrl, Alt, Shift hoặc Win).".to_owned(),
        );
    }
    let key = main_key.ok_or_else(|| "Thiếu phím chính (ví dụ: Q, S, F9).".to_owned())?;

    let mut out = Vec::with_capacity(5);
    if has_ctrl {
        out.push("Ctrl".to_owned());
    }
    if has_alt {
        out.push("Alt".to_owned());
    }
    if has_shift {
        out.push("Shift".to_owned());
    }
    if has_super {
        out.push("Super".to_owned());
    }
    out.push(key);
    Ok(out.join("+"))
}

fn shortcut_config_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join(SHORTCUT_CONFIG_FILE))
}

fn load_persisted_shortcut(app: &AppHandle) -> String {
    let Some(path) = shortcut_config_path(app) else {
        return SNIP_SHORTCUT.to_owned();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return SNIP_SHORTCUT.to_owned();
    };
    normalize_shortcut(raw.trim()).unwrap_or_else(|_| SNIP_SHORTCUT.to_owned())
}

fn save_persisted_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    let path = shortcut_config_path(app)
        .ok_or_else(|| "Không xác định được thư mục cấu hình ứng dụng.".to_owned())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Không thể tạo thư mục cấu hình: {e}"))?;
    }
    std::fs::write(path, shortcut).map_err(|e| format!("Không thể lưu cấu hình phím tắt: {e}"))
}

#[cfg(desktop)]
fn bind_global_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
    app.global_shortcut()
        .on_shortcut(shortcut, |app_handle, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                let cloned = app_handle.clone();
                std::thread::spawn(move || {
                    if let Err(err) = start_snip_session(&cloned) {
                        eprintln!("Snip shortcut trigger skipped: {err}");
                    }
                });
            }
        })
        .map_err(|e| {
            format!(
                "Không thể đăng ký phím tắt {shortcut} (có thể đang trùng với ứng dụng khác): {e}"
            )
        })
}

/// Registers the global snip shortcut asynchronously off `.setup()` so main-thread
/// hotkey registration never blocks startup or fails the app if another program owns it.
pub fn register_snip_shortcut(app: &tauri::App) {
    let handle = app.handle().clone();
    let _ = std::thread::Builder::new()
        .name("vergil-shortcut-reg".to_owned())
        .spawn(move || {
            #[cfg(desktop)]
            {
                let shortcut = load_persisted_shortcut(&handle);
                if let Some(state) = handle.try_state::<Arc<SnipState>>() {
                    state.set_shortcut(&shortcut);
                }
                if let Err(err) = bind_global_shortcut(&handle, &shortcut) {
                    eprintln!("Could not register global shortcut {shortcut}: {err}");
                }
            }
        });
}

#[tauri::command]
pub fn get_snip_shortcut(snip_state: State<'_, Arc<SnipState>>) -> String {
    snip_state.get_shortcut()
}

#[tauri::command]
pub fn set_snip_shortcut(
    shortcut: String,
    app: AppHandle,
    snip_state: State<'_, Arc<SnipState>>,
) -> Result<String, String> {
    let normalized = normalize_shortcut(&shortcut)?;
    let previous = snip_state.get_shortcut();

    #[cfg(desktop)]
    if normalized != previous {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = app.global_shortcut().unregister(previous.as_str());
        if let Err(err) = bind_global_shortcut(&app, &normalized) {
            let _ = bind_global_shortcut(&app, &previous);
            return Err(err);
        }
    }

    save_persisted_shortcut(&app, &normalized)?;
    snip_state.set_shortcut(&normalized);
    Ok(normalized)
}

#[must_use]
pub fn select_monitor_index_for_point(
    monitors: &[(i32, i32, u32, u32, bool)],
    point: Option<(i32, i32)>,
) -> Option<usize> {
    if monitors.is_empty() {
        return None;
    }
    if let Some((px, py)) = point {
        let pxi = i64::from(px);
        let pyi = i64::from(py);
        if let Some(idx) = monitors.iter().position(|&(mx, my, mw, mh, _)| {
            let x1 = i64::from(mx);
            let y1 = i64::from(my);
            let x2 = x1 + i64::from(mw);
            let y2 = y1 + i64::from(mh);
            pxi >= x1 && pxi < x2 && pyi >= y1 && pyi < y2
        }) {
            return Some(idx);
        }
    }
    monitors.iter().position(|m| m.4).or(Some(0))
}

fn resolve_snip_target_point() -> Option<(i32, i32)> {
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct WinPoint {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetCursorPos(lp_point: *mut WinPoint) -> i32;
        }
        let mut pt = WinPoint { x: 0, y: 0 };
        // SAFETY: `pt` is a stack-allocated Win32 POINT out-parameter.
        if unsafe { GetCursorPos(&mut pt) } != 0 {
            return Some((pt.x, pt.y));
        }
    }

    let active = x_win::get_active_window().ok()?;
    if active.id != 0 && active.position.width > 0 && active.position.height > 0 {
        let cx = active.position.x.saturating_add(active.position.width / 2);
        let cy = active.position.y.saturating_add(active.position.height / 2);
        return Some((cx, cy));
    }
    None
}

fn resolve_snip_context() -> (Option<String>, Option<String>) {
    if let Some(chat) = crate::clipboard_watcher::current_foreground_chat_app() {
        return (Some(chat), None);
    }
    if let Some(tab) = crate::browser_watcher::capture_foreground_browser() {
        return (Some(tab.browser_name), Some(tab.url));
    }
    if let Ok(active) = x_win::get_active_window() {
        if active.id != 0 {
            let exec_lower = active.info.exec_name.to_ascii_lowercase();
            let name_lower = active.info.name.to_ascii_lowercase();
            if !exec_lower.contains("vergil") && !name_lower.contains("vergil") {
                let name = active.info.name.trim();
                let exec = active.info.exec_name.trim();
                let chosen = if !name.is_empty() { name } else { exec };
                if !chosen.is_empty() {
                    return (Some(chosen.to_owned()), None);
                }
            }
        }
    }
    (None, None)
}

pub fn start_snip_session(app: &AppHandle) -> Result<(), String> {
    if is_snip_window_open(app) {
        if let Some(snip_state) = app.try_state::<Arc<SnipState>>() {
            let _ = snip_state.take_buffer();
        }
        close_snip_window(app);
        return Ok(());
    }

    if let Some(runtime) = app.try_state::<Arc<DesktopRuntimeState>>() {
        if !runtime.is_protection_enabled() {
            return Err("Bảo vệ đang tạm dừng".to_owned());
        }
    }

    let (source_app, context_url) = resolve_snip_context();
    let target_point = resolve_snip_target_point();
    let monitors = xcap::Monitor::all().map_err(|e| format!("Failed listing monitors: {e}"))?;
    let monitor_rects: Vec<(i32, i32, u32, u32, bool)> = monitors
        .iter()
        .map(|m| (m.x(), m.y(), m.width(), m.height(), m.is_primary()))
        .collect();
    let monitor_idx = select_monitor_index_for_point(&monitor_rects, target_point)
        .ok_or_else(|| "No active monitor found for screen snip".to_owned())?;
    let monitor = monitors
        .get(monitor_idx)
        .ok_or_else(|| "No active monitor found for screen snip".to_owned())?;

    let captured = monitor
        .capture_image()
        .map_err(|e| format!("Failed capturing screen for snip: {e}"))?;
    let img_w = captured.width();
    let img_h = captured.height();
    let rgba = captured.into_raw();

    let raw_scale = f64::from(monitor.scale_factor());
    let scale_factor = if raw_scale.is_finite() && raw_scale > 0.0 {
        raw_scale
    } else {
        1.0
    };

    let logical_x = f64::from(monitor.x()) / scale_factor;
    let logical_y = f64::from(monitor.y()) / scale_factor;
    let logical_w = f64::from(img_w) / scale_factor;
    let logical_h = f64::from(img_h) / scale_factor;

    // Show the lightweight camera intro HUD immediately after BitBlt capture so it never
    // appears inside the captured screenshot while giving instant feedback during JPEG/WebView prep.
    show_snip_intro(app, logical_x, logical_y, logical_w, logical_h);
    register_temp_escape_shortcut(app);

    let preview_b64 = encode_preview_jpeg_base64(&rgba, img_w, img_h).inspect_err(|_| {
        close_snip_window(app);
    })?;

    let snip_state = app
        .try_state::<Arc<SnipState>>()
        .ok_or_else(|| "SnipState is not managed".to_owned())?;
    snip_state.set_buffer(SnipScreenBuffer {
        width: img_w,
        height: img_h,
        rgba,
        scale_factor,
        source_app,
        context_url,
        logical_x,
        logical_y,
    });

    if let Err(err) = ensure_snip_window_ready(app, logical_x, logical_y, logical_w, logical_h) {
        let _ = snip_state.take_buffer();
        close_snip_window(app);
        return Err(err);
    }
    let _ = app.emit_to(SNIP_WINDOW_LABEL, "vergil://snip-started", preview_b64);
    Ok(())
}

fn is_snip_window_open(app: &AppHandle) -> bool {
    app.get_webview_window(SNIP_WINDOW_LABEL)
        .is_some_and(|win| win.is_visible().unwrap_or(false))
        || app
            .get_webview_window(SNIP_INTRO_WINDOW_LABEL)
            .is_some_and(|win| win.is_visible().unwrap_or(false))
}

fn show_snip_intro(
    app: &AppHandle,
    logical_x: f64,
    logical_y: f64,
    logical_w: f64,
    logical_h: f64,
) {
    let intro_x = logical_x + ((logical_w - SNIP_INTRO_WIDTH) / 2.0).max(0.0);
    let intro_y = logical_y + ((logical_h - SNIP_INTRO_HEIGHT) / 2.0).max(0.0);
    if let Some(win) = app.get_webview_window(SNIP_INTRO_WINDOW_LABEL) {
        let _ = win.set_ignore_cursor_events(true);
        let _ = win.set_position(LogicalPosition::new(intro_x, intro_y));
        let _ = win.set_always_on_top(true);
        let _ = win.show();
    }
}

fn hide_snip_intro(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(SNIP_INTRO_WINDOW_LABEL) {
        let _ = win.set_always_on_top(false);
        let _ = win.set_ignore_cursor_events(true);
        let _ = win.hide();
    }
}

fn encode_preview_jpeg_base64(rgba: &[u8], width: u32, height: u32) -> Result<String, String> {
    let img = RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| "Invalid RGBA image dimensions".to_owned())?;
    let rgb = DynamicImage::ImageRgba8(img).to_rgb8();
    let mut buf = Vec::with_capacity((width as usize * height as usize) / 4);
    let encoder = JpegEncoder::new_with_quality(&mut buf, PREVIEW_JPEG_QUALITY);
    rgb.write_with_encoder(encoder)
        .map_err(|e| format!("Failed encoding preview JPEG: {e}"))?;
    Ok(BASE64_STANDARD.encode(buf))
}

fn ensure_snip_window_ready(
    app: &AppHandle,
    logical_x: f64,
    logical_y: f64,
    logical_w: f64,
    logical_h: f64,
) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(SNIP_WINDOW_LABEL) {
        let _ = win.set_position(LogicalPosition::new(logical_x, logical_y));
        let _ = win.set_size(LogicalSize::new(logical_w, logical_h));
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(
        app,
        SNIP_WINDOW_LABEL,
        WebviewUrl::App(PathBuf::from(SNIP_ROUTE)),
    )
    .title("Chụp vùng kiểm tra — Vergil")
    .position(logical_x, logical_y)
    .inner_size(logical_w, logical_h)
    .visible(false)
    .always_on_top(true)
    .decorations(false)
    .transparent(false)
    .shadow(false)
    .resizable(false)
    .skip_taskbar(true)
    .focused(false)
    .build()
    .map_err(|e| format!("Failed to open snip window: {e}"))?;
    drop(win);
    Ok(())
}

fn register_temp_escape_shortcut(app: &AppHandle) {
    #[cfg(desktop)]
    {
        use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
        if ESCAPE_HOOK_ACTIVE.swap(true, Ordering::SeqCst) {
            return;
        }
        if app
            .global_shortcut()
            .on_shortcut("Escape", |app_handle, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    let cloned = app_handle.clone();
                    std::thread::spawn(move || {
                        if let Some(snip_state) = cloned.try_state::<Arc<SnipState>>() {
                            let _ = snip_state.take_buffer();
                        }
                        close_snip_window(&cloned);
                    });
                }
            })
            .is_err()
        {
            ESCAPE_HOOK_ACTIVE.store(false, Ordering::SeqCst);
        }
    }
}

fn unregister_temp_escape_shortcut(app: &AppHandle) {
    #[cfg(desktop)]
    if ESCAPE_HOOK_ACTIVE.swap(false, Ordering::SeqCst) {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = app.global_shortcut().unregister("Escape");
    }
}

fn close_snip_window(app: &AppHandle) {
    unregister_temp_escape_shortcut(app);
    hide_snip_intro(app);
    if let Some(win) = app.get_webview_window(SNIP_WINDOW_LABEL) {
        let _ = win.set_always_on_top(false);
        let _ = win.set_ignore_cursor_events(true);
        let _ = win.hide();
    }
}

#[tauri::command]
pub async fn get_snip_preview(snip_state: State<'_, Arc<SnipState>>) -> Result<String, String> {
    let (rgba, width, height) = {
        let guard = snip_state
            .buffer
            .lock()
            .map_err(|_| "SnipState lock poisoned".to_owned())?;
        let buf = guard
            .as_ref()
            .ok_or_else(|| "Không có ảnh màn hình đang chờ cắt".to_owned())?;
        (buf.rgba.clone(), buf.width, buf.height)
    };

    tokio::task::spawn_blocking(move || encode_preview_jpeg_base64(&rgba, width, height))
        .await
        .map_err(|e| format!("Failed joining preview encoder task: {e}"))?
}

fn place_snip_window(
    app: &AppHandle,
    logical_x: f64,
    logical_y: f64,
    logical_w: f64,
    logical_h: f64,
) {
    if let Some(win) = app.get_webview_window(SNIP_WINDOW_LABEL) {
        let _ = win.set_ignore_cursor_events(false);
        let _ = win.set_position(LogicalPosition::new(logical_x, logical_y));
        let _ = win.set_size(LogicalSize::new(logical_w, logical_h));
        let _ = win.set_always_on_top(true);
        let _ = win.show();
        hide_snip_intro(app);
        register_temp_escape_shortcut(app);

        // Only transfer foreground focus when this process already owns foreground,
        // avoiding Windows 11 SetForegroundWindow rejection & red taskbar flashing.
        #[cfg(target_os = "windows")]
        if let Ok(hwnd) = win.hwnd() {
            use std::ffi::c_void;
            #[link(name = "user32")]
            extern "system" {
                fn GetForegroundWindow() -> *mut c_void;
                fn GetWindowThreadProcessId(hwnd: *mut c_void, lpdw_process_id: *mut u32) -> u32;
                fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
            }
            unsafe {
                let fg = GetForegroundWindow();
                if !fg.is_null() {
                    let mut fg_pid: u32 = 0;
                    GetWindowThreadProcessId(fg, &mut fg_pid);
                    if fg_pid == std::process::id() {
                        let _ = SetForegroundWindow(hwnd.0);
                    }
                }
            }
        }
    }
}

#[tauri::command]
pub async fn show_snip_window(
    app: AppHandle,
    snip_state: State<'_, Arc<SnipState>>,
) -> Result<(), String> {
    let bounds = snip_state.buffer.lock().ok().and_then(|guard| {
        guard.as_ref().map(|b| {
            (
                b.logical_x,
                b.logical_y,
                f64::from(b.width) / b.scale_factor,
                f64::from(b.height) / b.scale_factor,
            )
        })
    });
    if let Some((x, y, w, h)) = bounds {
        place_snip_window(&app, x, y, w, h);
    } else {
        close_snip_window(&app);
    }
    Ok(())
}

#[tauri::command]
pub async fn start_manual_snip(app: AppHandle) -> Result<(), String> {
    tokio::task::spawn_blocking(move || start_snip_session(&app))
        .await
        .map_err(|e| format!("Failed starting snip session: {e}"))?
}

#[tauri::command]
pub async fn cancel_snip_capture(
    app: AppHandle,
    snip_state: State<'_, Arc<SnipState>>,
) -> Result<(), String> {
    let _ = snip_state.take_buffer();
    close_snip_window(&app);
    Ok(())
}

#[tauri::command]
pub async fn complete_snip_capture(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    app: AppHandle,
    runtime_state: State<'_, Arc<DesktopRuntimeState>>,
    snip_state: State<'_, Arc<SnipState>>,
) -> Result<ScanReport, String> {
    close_snip_window(&app);
    let buffer = snip_state.take_buffer().ok_or_else(|| {
        let msg = "Không có ảnh màn hình đang chờ cắt".to_owned();
        emit_snip_error(&app, &runtime_state, "[Ảnh chụp màn hình]", &msg);
        msg
    })?;

    let rect = compute_physical_crop_rect(
        x,
        y,
        width,
        height,
        buffer.scale_factor,
        buffer.width,
        buffer.height,
    )
    .ok_or_else(|| {
        let msg = "Vùng chọn quá nhỏ hoặc không hợp lệ".to_owned();
        emit_snip_error(&app, &runtime_state, "[Ảnh chụp màn hình]", &msg);
        msg
    })?;

    let capture_start = std::time::Instant::now();
    let (qr, b64) = match tokio::task::spawn_blocking(move || -> Result<_, String> {
        let decoded_qr = crate::qr_decoder::decode_qr_from_cropped_rgba(
            &buffer.rgba,
            buffer.width,
            buffer.height,
            rect,
        );
        let encoded =
            encode_cropped_rgba_to_base64(&buffer.rgba, buffer.width, buffer.height, rect)?;
        Ok((decoded_qr, encoded))
    })
    .await
    {
        Ok(Ok(res)) => res,
        Ok(Err(err)) => {
            emit_snip_error(&app, &runtime_state, "[Ảnh chụp màn hình]", &err);
            return Err(err);
        }
        Err(err) => {
            let msg = format!("Không thể xử lý ảnh chụp: {err}");
            emit_snip_error(&app, &runtime_state, "[Ảnh chụp màn hình]", &msg);
            return Err(msg);
        }
    };
    let local_ms = u32::try_from(capture_start.elapsed().as_millis()).ok();

    if let Some(report) = crate::qr_decoder::check_qr_urls_local_blacklist(
        &qr.extracted_urls,
        runtime_state.local_store().map(Arc::as_ref),
    ) {
        runtime_state.record_local_scan(&report);
        runtime_state.record_local_scan_image(report.scan_id, &b64);
        let _ = app.emit("vergil://scan-completed", &report);
        crate::window_manager::present_manual_scan_result(&app, &runtime_state, &report);
        return Ok(report);
    }

    let mut merged_urls = qr.extracted_urls;
    if let Some(ctx_url) = buffer.context_url {
        if !merged_urls.iter().any(|u| u == &ctx_url)
            && merged_urls.len() < shared_contract::MAX_EXTRACTED_URLS
        {
            merged_urls.push(ctx_url);
        }
    }

    let scan_req = ScanRequest {
        client_id: Some(runtime_state.client_id()),
        channel: ScanChannel::ChatImage,
        input: ScanInput::Chat {
            text: qr.summary_text,
            extracted_urls: merged_urls,
            image_base64: Some(b64),
            source_app: buffer.source_app,
        },
        client_latency_ms: local_ms,
    };

    if let Err(violations) = scan_req.validate() {
        let msg = format!("Dữ liệu ảnh chụp không hợp lệ: {violations:?}");
        emit_snip_error(&app, &runtime_state, "[Ảnh chụp màn hình]", &msg);
        return Err(msg);
    }

    let started_evt = ScanStartedEvent {
        scan_id: Uuid::new_v4(),
        channel: ScanChannel::ChatImage,
        target_preview: build_safe_preview(&scan_req.input),
    };
    let _ = app.emit("vergil://scan-started", &started_evt);

    match post_image_scan(&app, &runtime_state, &scan_req).await {
        Ok(report) => {
            runtime_state.set_backend_connected(true);
            runtime_state.record_local_scan(&report);
            if let ScanInput::Chat {
                image_base64: Some(ref b64),
                ..
            } = scan_req.input
            {
                runtime_state.record_local_scan_image(report.scan_id, b64);
            }
            let _ = app.emit("vergil://scan-completed", &report);
            crate::window_manager::present_manual_scan_result(&app, &runtime_state, &report);
            Ok(report)
        }
        Err(err) => {
            emit_snip_error(&app, &runtime_state, &started_evt.target_preview, &err);
            Err(err)
        }
    }
}

fn emit_snip_error(
    app: &AppHandle,
    runtime_state: &DesktopRuntimeState,
    target_preview: &str,
    message: &str,
) {
    let evt = ScanErrorEvent {
        channel: ScanChannel::ChatImage,
        target_preview: target_preview.to_owned(),
        message: message.to_owned(),
    };
    crate::window_manager::present_scan_error(app, runtime_state, &evt);
}

#[derive(serde::Deserialize)]
struct ApiErrorBody {
    error: ApiErrorDetail,
}

#[derive(serde::Deserialize)]
struct ApiErrorDetail {
    message: String,
}

pub fn format_vision_scan_error(status: Option<u16>, raw_detail: &str) -> String {
    let extracted = serde_json::from_str::<ApiErrorBody>(raw_detail)
        .map(|parsed| parsed.error.message)
        .unwrap_or_else(|_| raw_detail.trim().to_owned());
    let lower = extracted.to_ascii_lowercase();

    if lower.contains("does not support raw base64 image") {
        return "Provider CLI hiện tại chưa hỗ trợ phân tích ảnh trực tiếp. Vui lòng mở Kết nối AI để chọn OpenAI-Compatible API (Vision Model).".to_owned();
    }
    if lower.contains("not configured")
        || lower.contains("must be configured")
        || lower.contains("api key")
    {
        return "Vision LLM chưa được cấu hình. Vui lòng mở Kết nối AI để thiết lập API key và Vision Model.".to_owned();
    }
    if lower.contains("content_filtered") || lower.contains("guardrail_intervened") {
        return "Bộ lọc an toàn AI từ chối phân tích ảnh chụp này.".to_owned();
    }
    if extracted.is_empty() {
        return match status {
            Some(code) => format!("Không thể phân tích ảnh chụp (HTTP {code}). Vui lòng kiểm tra cấu hình trong Kết nối AI."),
            None => "Không thể kết nối tới backend để phân tích ảnh chụp.".to_owned(),
        };
    }
    match status {
        Some(code) => format!("Phân tích ảnh thất bại (HTTP {code}): {extracted}"),
        None => extracted,
    }
}

async fn post_image_scan(
    app: &AppHandle,
    state: &DesktopRuntimeState,
    req: &ScanRequest,
) -> Result<ScanReport, String> {
    use crate::scan_client::{scan_with_progress, ScanCallError};
    scan_with_progress(app, state, req, std::time::Duration::from_secs(60))
        .await
        .map_err(|err| match err {
            ScanCallError::Transport(e) => {
                format_vision_scan_error(None, &format!("Không thể kết nối máy chủ phân tích: {e}"))
            }
            ScanCallError::Http { status, detail } => {
                format_vision_scan_error(Some(status), &detail)
            }
            ScanCallError::Decode(e) => {
                format!("Không thể đọc kết quả phân tích từ backend: {e}")
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{
        compute_physical_crop_rect, encode_cropped_rgba_to_base64, format_vision_scan_error,
        normalize_shortcut, PhysicalCropRect, MAX_SNIP_BASE64_LEN,
    };
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
    use base64::Engine;

    #[test]
    fn computes_physical_crop_rect_across_dpi_scales() {
        // 100% scale
        assert_eq!(
            compute_physical_crop_rect(100.0, 200.0, 300.0, 150.0, 1.0, 1920, 1080),
            Some(PhysicalCropRect {
                x: 100,
                y: 200,
                width: 300,
                height: 150
            })
        );

        // 125% scale
        assert_eq!(
            compute_physical_crop_rect(100.0, 80.0, 200.0, 120.0, 1.25, 2400, 1350),
            Some(PhysicalCropRect {
                x: 125,
                y: 100,
                width: 250,
                height: 150
            })
        );

        // 150% scale with out-of-bounds clamping
        assert_eq!(
            compute_physical_crop_rect(1800.0, 900.0, 300.0, 300.0, 1.5, 2880, 1620),
            Some(PhysicalCropRect {
                x: 2700,
                y: 1350,
                width: 180,
                height: 270
            })
        );

        // Tiny < 8px selection rejected
        assert_eq!(
            compute_physical_crop_rect(10.0, 10.0, 5.0, 40.0, 1.0, 1920, 1080),
            None
        );
        // Zero / NaN inputs rejected
        assert_eq!(
            compute_physical_crop_rect(f64::NAN, 10.0, 50.0, 50.0, 1.0, 1920, 1080),
            None
        );
    }

    #[test]
    fn encodes_cropped_rgba_to_valid_png_base64_within_contract_limit() {
        let width = 100u32;
        let height = 80u32;
        let rgba = vec![120u8; (width * height * 4) as usize];
        let rect = PhysicalCropRect {
            x: 10,
            y: 15,
            width: 40,
            height: 30,
        };

        let b64 = encode_cropped_rgba_to_base64(&rgba, width, height, rect)
            .expect("cropped RGBA should encode to base64");
        assert!(b64.len() <= MAX_SNIP_BASE64_LEN);

        let decoded = BASE64_STANDARD
            .decode(&b64)
            .expect("output must be valid base64");
        assert!(decoded.starts_with(b"\x89PNG\r\n\x1a\n"));

        let loaded = image::load_from_memory(&decoded).expect("decoded bytes must be valid PNG");
        assert_eq!(loaded.width(), 40);
        assert_eq!(loaded.height(), 30);
    }

    #[test]
    fn normalizes_and_validates_snip_shortcuts() {
        assert_eq!(normalize_shortcut("alt + q"), Ok("Alt+Q".to_owned()));
        assert_eq!(
            normalize_shortcut("shift+ctrl+s"),
            Ok("Ctrl+Shift+S".to_owned())
        );
        assert_eq!(normalize_shortcut("ctrl+f9"), Ok("Ctrl+F9".to_owned()));

        assert!(normalize_shortcut("Q").is_err());
        assert!(normalize_shortcut("Ctrl+Escape").is_err());
        assert!(normalize_shortcut("Ctrl+Alt").is_err());
        assert!(normalize_shortcut("Ctrl+A+B").is_err());
    }

    #[test]
    fn formats_vision_scan_errors_honestly_for_ui() {
        let cli_json = r#"{"error":{"code":"SERVICE_UNAVAILABLE","message":"AI provider failed: CLI harness provider does not support raw base64 image attachments","requestId":"00000000-0000-0000-0000-000000000000"}}"#;
        let cli_msg = format_vision_scan_error(Some(503), cli_json);
        assert!(cli_msg.contains("Kết nối AI"));
        assert!(cli_msg.contains("OpenAI-Compatible API"));

        let uncfg_json = r#"{"error":{"code":"SERVICE_UNAVAILABLE","message":"AI provider is not configured: OPENAI_COMPAT_BASE_URL and OPENAI_COMPAT_MODEL must be configured","requestId":"00000000-0000-0000-0000-000000000000"}}"#;
        let uncfg_msg = format_vision_scan_error(Some(503), uncfg_json);
        assert!(uncfg_msg.contains("Vision LLM chưa được cấu hình"));
        assert!(uncfg_msg.contains("Kết nối AI"));

        let other_msg = format_vision_scan_error(Some(502), "upstream gateway error");
        assert!(other_msg.contains("HTTP 502"));
        assert!(other_msg.contains("upstream gateway error"));

        let filtered_json = r#"{"error":{"code":"SERVICE_UNAVAILABLE","message":"AI provider failed: bedrock content_filtered (stopReason=content_filtered)"}}"#;
        let filtered_msg = format_vision_scan_error(Some(503), filtered_json);
        assert_eq!(
            filtered_msg,
            "Bộ lọc an toàn AI từ chối phân tích ảnh chụp này."
        );
    }

    #[test]
    fn computes_monitor_local_crop_across_primary_and_negative_secondary_monitors() {
        use super::compute_monitor_local_crop;
        use crate::window_manager::OverlayBounds;

        // Primary monitor at (0, 0), 1920x1080
        let vp = OverlayBounds {
            x: 100,
            y: 120,
            width: 1200,
            height: 800,
        };
        assert_eq!(
            compute_monitor_local_crop(vp, 0, 0, 1920, 1080),
            Some(PhysicalCropRect {
                x: 100,
                y: 120,
                width: 1200,
                height: 800
            })
        );

        // Secondary monitor to the left at (-1920, 0)
        let left_vp = OverlayBounds {
            x: -1800,
            y: 90,
            width: 1100,
            height: 750,
        };
        assert_eq!(
            compute_monitor_local_crop(left_vp, -1920, 0, 1920, 1080),
            Some(PhysicalCropRect {
                x: 120,
                y: 90,
                width: 1100,
                height: 750
            })
        );

        // Partially overhanging monitor boundary clamps cleanly
        let clamp_vp = OverlayBounds {
            x: 1500,
            y: 700,
            width: 800,
            height: 600,
        };
        assert_eq!(
            compute_monitor_local_crop(clamp_vp, 0, 0, 1920, 1080),
            Some(PhysicalCropRect {
                x: 1500,
                y: 700,
                width: 420,
                height: 380
            })
        );

        // Too small intersection (< 120x80) rejected
        let tiny_overlap = OverlayBounds {
            x: 1850,
            y: 100,
            width: 500,
            height: 500,
        };
        assert_eq!(
            compute_monitor_local_crop(tiny_overlap, 0, 0, 1920, 1080),
            None
        );
    }

    #[test]
    fn encodes_viewport_jpeg_resized_and_compact_for_vision_llm() {
        use super::{
            encode_viewport_jpeg_base64, MAX_VIEWPORT_BASE64_LEN, VIEWPORT_MAX_HEIGHT,
            VIEWPORT_MAX_WIDTH,
        };

        let img_w = 1440u32;
        let img_h = 960u32;
        let rgba = vec![96u8; (img_w * img_h * 4) as usize];
        let crop = PhysicalCropRect {
            x: 40,
            y: 60,
            width: 1280,
            height: 900,
        };

        let b64 = encode_viewport_jpeg_base64(&rgba, img_w, img_h, crop)
            .expect("viewport JPEG should encode cleanly");
        assert!(b64.starts_with("/9j/"));
        assert!(b64.len() <= MAX_VIEWPORT_BASE64_LEN);

        let decoded = BASE64_STANDARD
            .decode(&b64)
            .expect("viewport JPEG must decode as valid base64");
        let loaded =
            image::load_from_memory(&decoded).expect("decoded viewport bytes must be valid JPEG");
        assert!(loaded.width() <= VIEWPORT_MAX_WIDTH);
        assert!(loaded.height() <= VIEWPORT_MAX_HEIGHT);
    }

    #[test]
    fn selects_monitor_containing_cursor_across_primary_and_negative_secondary() {
        use super::select_monitor_index_for_point;

        let monitors = [
            (-1920, 0, 1920, 1080, false),
            (0, 0, 2560, 1440, true),
            (2560, 0, 1920, 1080, false),
        ];

        assert_eq!(
            select_monitor_index_for_point(&monitors, Some((-500, 400))),
            Some(0)
        );
        assert_eq!(
            select_monitor_index_for_point(&monitors, Some((100, 100))),
            Some(1)
        );
        assert_eq!(
            select_monitor_index_for_point(&monitors, Some((3000, 200))),
            Some(2)
        );
        // Out-of-bounds or missing point falls back to primary monitor.
        assert_eq!(
            select_monitor_index_for_point(&monitors, Some((9999, 9999))),
            Some(1)
        );
        assert_eq!(select_monitor_index_for_point(&monitors, None), Some(1));
        assert_eq!(select_monitor_index_for_point(&[], Some((0, 0))), None);
    }
}
