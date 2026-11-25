use crate::commands::DesktopRuntimeState;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use image::{DynamicImage, ImageFormat, RgbaImage};
use shared_contract::{
    build_safe_preview, ScanChannel, ScanInput, ScanReport, ScanRequest, ScanStartedEvent,
};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{
    AppHandle, Emitter, LogicalPosition, Manager, State, WebviewUrl, WebviewWindowBuilder,
};
use uuid::Uuid;

pub const SNIP_WINDOW_LABEL: &str = "snip";
pub const SNIP_SHORTCUT: &str = "Alt+Q";

const SNIP_ROUTE: &str = "index.html#/snip";
const MAX_SNIP_BASE64_LEN: usize = 6_500_000;
const MIN_SNIP_PX: u32 = 8;
const OFFSCREEN_POS: f64 = -30_000.0;

static SNIP_SEQ: AtomicU64 = AtomicU64::new(0);
static CURRENT_LABEL: Mutex<String> = Mutex::new(String::new());

pub struct SnipScreenBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub scale_factor: f64,
    pub source_app: Option<String>,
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

pub fn start_snip_session(app: &AppHandle) -> Result<(), String> {
    if let Some(runtime) = app.try_state::<Arc<DesktopRuntimeState>>() {
        if !runtime.is_protection_enabled() {
            return Err("Bảo vệ đang tạm dừng".to_owned());
        }
    }

    let source_app = crate::clipboard_watcher::current_foreground_chat_app();
    let monitors = xcap::Monitor::all().map_err(|e| format!("Failed listing monitors: {e}"))?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary())
        .or_else(|| monitors.first())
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

    let snip_state = app
        .try_state::<Arc<SnipState>>()
        .ok_or_else(|| "SnipState is not managed".to_owned())?;
    snip_state.set_buffer(SnipScreenBuffer {
        width: img_w,
        height: img_h,
        rgba,
        scale_factor,
        source_app,
        logical_x,
        logical_y,
    });

    open_or_show_snip_window(app, logical_x, logical_y, logical_w, logical_h)?;
    let _ = app.emit("vergil://snip-started", ());
    Ok(())
}

fn open_or_show_snip_window(
    app: &AppHandle,
    logical_x: f64,
    logical_y: f64,
    logical_w: f64,
    logical_h: f64,
) -> Result<(), String> {
    close_snip_window(app);

    let label = format!(
        "{SNIP_WINDOW_LABEL}-{}",
        SNIP_SEQ.fetch_add(1, Ordering::SeqCst)
    );
    if let Ok(mut guard) = CURRENT_LABEL.lock() {
        label.clone_into(&mut guard);
    }

    let win = WebviewWindowBuilder::new(
        app,
        label.as_str(),
        WebviewUrl::App(PathBuf::from(SNIP_ROUTE)),
    )
    .title("Chụp vùng kiểm tra — Vergil")
    .position(OFFSCREEN_POS, OFFSCREEN_POS)
    .inner_size(logical_w, logical_h)
    .always_on_top(true)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .resizable(false)
    .skip_taskbar(true)
    .focused(false)
    .build()
    .map_err(|e| format!("Failed to open snip window: {e}"))?;
    drop(win);

    // Safety net: if the page never reports ready, still place the window on screen.
    let fallback_app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(3000));
        if current_snip_label() == label {
            place_snip_window(&fallback_app, logical_x, logical_y);
        }
    });
    Ok(())
}

fn current_snip_label() -> String {
    CURRENT_LABEL
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

fn close_snip_window(app: &AppHandle) {
    let label = current_snip_label();
    if label.is_empty() {
        return;
    }
    if let Some(win) = app.get_webview_window(&label) {
        let _ = win.close();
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

    tokio::task::spawn_blocking(move || {
        let img = RgbaImage::from_raw(width, height, rgba)
            .ok_or_else(|| "Invalid RGBA image dimensions".to_owned())?;
        let rgb = DynamicImage::ImageRgba8(img).to_rgb8();
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(rgb)
            .write_to(&mut buf, ImageFormat::Jpeg)
            .map_err(|e| format!("Failed encoding preview JPEG: {e}"))?;
        Ok(BASE64_STANDARD.encode(buf.into_inner()))
    })
    .await
    .map_err(|e| format!("Failed joining preview encoder task: {e}"))?
}

fn place_snip_window(app: &AppHandle, logical_x: f64, logical_y: f64) {
    if let Some(win) = app.get_webview_window(&current_snip_label()) {
        let _ = win.set_position(LogicalPosition::new(logical_x, logical_y));
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub fn show_snip_window(
    app: AppHandle,
    snip_state: State<'_, Arc<SnipState>>,
) -> Result<(), String> {
    let origin = snip_state
        .buffer
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|b| (b.logical_x, b.logical_y)));
    if let Some((x, y)) = origin {
        place_snip_window(&app, x, y);
    }
    Ok(())
}

#[tauri::command]
pub fn start_manual_snip(app: AppHandle) -> Result<(), String> {
    start_snip_session(&app)
}

#[tauri::command]
pub fn cancel_snip_capture(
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
    let buffer = snip_state
        .take_buffer()
        .ok_or_else(|| "Không có ảnh màn hình đang chờ cắt".to_owned())?;

    let rect = compute_physical_crop_rect(
        x,
        y,
        width,
        height,
        buffer.scale_factor,
        buffer.width,
        buffer.height,
    )
    .ok_or_else(|| "Vùng chọn quá nhỏ hoặc không hợp lệ".to_owned())?;

    let b64 = tokio::task::spawn_blocking(move || {
        encode_cropped_rgba_to_base64(&buffer.rgba, buffer.width, buffer.height, rect)
    })
    .await
    .map_err(|e| format!("Failed joining image encoder task: {e}"))??;

    let scan_req = ScanRequest {
        client_id: Some(runtime_state.client_id()),
        channel: ScanChannel::ChatImage,
        input: ScanInput::Chat {
            text: None,
            extracted_urls: Vec::new(),
            image_base64: Some(b64),
            source_app: buffer.source_app,
        },
        client_latency_ms: None,
    };

    scan_req
        .validate()
        .map_err(|violations| format!("Invalid snip scan request: {violations:?}"))?;

    let started_evt = ScanStartedEvent {
        scan_id: Uuid::new_v4(),
        channel: ScanChannel::ChatImage,
        target_preview: build_safe_preview(&scan_req.input),
    };
    let _ = app.emit("vergil://scan-started", &started_evt);

    match post_image_scan(&runtime_state, &scan_req).await {
        Ok(report) => {
            runtime_state.set_backend_connected(true);
            runtime_state.record_local_scan(&report);
            let _ = app.emit("vergil://scan-completed", &report);
            crate::window_manager::present_scan_alert(&app, &runtime_state, &report, None, None);
            Ok(report)
        }
        Err(err) => {
            runtime_state.set_backend_connected(false);
            let _ = app.emit("vergil://scan-error", &err);
            Err(err)
        }
    }
}

async fn post_image_scan(
    state: &DesktopRuntimeState,
    req: &ScanRequest,
) -> Result<ScanReport, String> {
    let url = format!("{}/api/v1/scans", state.backend_base_url());
    let resp = state
        .http()
        .post(&url)
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .json(req)
        .send()
        .await
        .map_err(|e| format!("Vision scan request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("Vision scan HTTP {status}: {detail}"));
    }

    resp.json::<ScanReport>()
        .await
        .map_err(|e| format!("Failed to decode ScanReport: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{
        compute_physical_crop_rect, encode_cropped_rgba_to_base64, normalize_shortcut,
        PhysicalCropRect, MAX_SNIP_BASE64_LEN,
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
}
