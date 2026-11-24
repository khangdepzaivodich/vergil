use crate::commands::DesktopRuntimeState;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use image::{DynamicImage, ImageFormat, RgbaImage};
use shared_contract::{
    build_safe_preview, ScanChannel, ScanInput, ScanReport, ScanRequest, ScanStartedEvent,
};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl,
    WebviewWindowBuilder,
};
use uuid::Uuid;

pub const SNIP_WINDOW_LABEL: &str = "snip";
pub const SNIP_SHORTCUT: &str = "Alt+Q";

const SNIP_ROUTE: &str = "index.html#/snip";
const MAX_SNIP_BASE64_LEN: usize = 6_500_000;
const MIN_SNIP_PX: u32 = 8;

pub struct SnipScreenBuffer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub scale_factor: f64,
    pub source_app: Option<String>,
}

#[derive(Default)]
pub struct SnipState {
    buffer: Mutex<Option<SnipScreenBuffer>>,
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

/// Registers the global `Alt+Q` shortcut asynchronously off `.setup()` so main-thread
/// hotkey registration never blocks startup or fails the app if another program owns `Alt+Q`.
pub fn register_snip_shortcut(app: &tauri::App) {
    let handle = app.handle().clone();
    let _ = std::thread::Builder::new()
        .name("vergil-shortcut-reg".to_owned())
        .spawn(move || {
            #[cfg(desktop)]
            {
                use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
                if let Err(err) = handle.global_shortcut().on_shortcut(
                    SNIP_SHORTCUT,
                    |app_handle, _shortcut, event| {
                        if event.state == ShortcutState::Pressed {
                            let cloned = app_handle.clone();
                            std::thread::spawn(move || {
                                if let Err(err) = start_snip_session(&cloned) {
                                    eprintln!("Snip shortcut trigger skipped: {err}");
                                }
                            });
                        }
                    },
                ) {
                    eprintln!("Could not register global shortcut {SNIP_SHORTCUT}: {err}");
                }
            }
        });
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
    if let Some(win) = app.get_webview_window(SNIP_WINDOW_LABEL) {
        let _ = win.set_position(LogicalPosition::new(logical_x, logical_y));
        let _ = win.set_size(LogicalSize::new(logical_w, logical_h));
        let _ = win.set_always_on_top(true);
        let _ = win.show();
        let _ = win.set_focus();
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
    .always_on_top(true)
    .decorations(false)
    .transparent(true)
    .resizable(false)
    .skip_taskbar(true)
    .focused(true)
    .build()
    .map_err(|e| format!("Failed to open snip window: {e}"))?;

    let _ = win.show();
    let _ = win.set_focus();
    Ok(())
}

fn close_snip_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(SNIP_WINDOW_LABEL) {
        let _ = win.close();
    }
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
        compute_physical_crop_rect, encode_cropped_rgba_to_base64, PhysicalCropRect,
        MAX_SNIP_BASE64_LEN,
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
}
