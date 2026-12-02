use crate::file_guard::truncate_utf8_bytes;
use crate::local_store::LocalStore;
use crate::prefilter::{evaluate_url_prefilter, LocalPrefilterOutcome};
use crate::snip_capture::PhysicalCropRect;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};
use regex::Regex;
use shared_contract::{
    validate_http_url, ScanChannel, ScanReport, MAX_BASE64_LEN, MAX_EXTRACTED_URLS, MAX_TEXT_LEN,
};
use std::collections::HashSet;
use std::sync::OnceLock;
use url::Url;

const MAX_QR_PAYLOADS: usize = 5;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecodedQrData {
    pub payloads: Vec<String>,
    pub extracted_urls: Vec<String>,
    pub summary_text: Option<String>,
}

fn url_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r#"https?://[^\s<>()\[\]"'`,;]+"#).ok())
        .as_ref()
}

/// Decodes any QR codes present in an RGBA image buffer strictly in memory.
/// Never writes image bytes or decoded raw payloads to disk or logs.
#[must_use]
pub fn decode_qr_from_rgba(rgba: &[u8], width: u32, height: u32) -> DecodedQrData {
    let Some(img) = RgbaImage::from_raw(width, height, rgba.to_vec()) else {
        return DecodedQrData::default();
    };
    decode_qr_from_dynamic(DynamicImage::ImageRgba8(img))
}

/// Decodes any QR codes present inside a cropped region of an RGBA screenshot buffer.
#[must_use]
pub fn decode_qr_from_cropped_rgba(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    rect: PhysicalCropRect,
) -> DecodedQrData {
    if rect.width == 0
        || rect.height == 0
        || rect.x.saturating_add(rect.width) > img_w
        || rect.y.saturating_add(rect.height) > img_h
    {
        return DecodedQrData::default();
    }
    let Some(img) = RgbaImage::from_raw(img_w, img_h, rgba.to_vec()) else {
        return DecodedQrData::default();
    };
    let cropped =
        image::imageops::crop_imm(&img, rect.x, rect.y, rect.width, rect.height).to_image();
    decode_qr_from_dynamic(DynamicImage::ImageRgba8(cropped))
}

/// Decodes any QR codes directly from raw encoded image bytes (PNG/JPEG/WebP).
#[must_use]
pub fn decode_qr_from_image_bytes(bytes: &[u8]) -> DecodedQrData {
    let Ok(dyn_img) = image::load_from_memory(bytes) else {
        return DecodedQrData::default();
    };
    decode_qr_from_dynamic(dyn_img)
}

/// Normalizes arbitrary image bytes into a bounded JPEG `(pure_base64, data_url)` suitable for
/// Vision LLM analysis without exceeding `shared_contract::MAX_BASE64_LEN`.
pub fn encode_image_bytes_for_vision(
    bytes: &[u8],
    max_dim: u32,
) -> Result<(String, String), String> {
    let dyn_img = image::load_from_memory(bytes)
        .map_err(|e| format!("Không thể đọc định dạng ảnh (hỗ trợ PNG, JPG, WebP): {e}"))?;
    let max_dim = max_dim.max(256);

    for (dim, quality) in [(max_dim, 85u8), (max_dim.min(1280), 70u8)] {
        let resized = if dyn_img.width() > dim || dyn_img.height() > dim {
            dyn_img.resize(dim, dim, FilterType::Triangle)
        } else {
            dyn_img.clone()
        };
        let rgb = resized.to_rgb8();
        let mut jpeg_bytes = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_bytes, quality);
        encoder
            .encode_image(&rgb)
            .map_err(|e| format!("Không thể nén ảnh kiểm tra: {e}"))?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg_bytes);
        if b64.len() <= MAX_BASE64_LEN {
            let data_url = format!("data:image/jpeg;base64,{b64}");
            return Ok((b64, data_url));
        }
    }

    Err("Ảnh quá lớn để gửi phân tích (vượt quá giới hạn 7 MB sau khi nén).".to_owned())
}

fn decode_qr_from_dynamic(dyn_img: DynamicImage) -> DecodedQrData {
    let gray = dyn_img.to_luma8();
    let Ok(width) = usize::try_from(gray.width()) else {
        return DecodedQrData::default();
    };
    let Ok(height) = usize::try_from(gray.height()) else {
        return DecodedQrData::default();
    };
    if width == 0 || height == 0 {
        return DecodedQrData::default();
    }

    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
        let Ok(px) = u32::try_from(x) else {
            return 255;
        };
        let Ok(py) = u32::try_from(y) else {
            return 255;
        };
        gray.get_pixel(px, py)[0]
    });

    let mut payloads = Vec::new();
    let mut seen_payloads = HashSet::new();
    let mut extracted_urls = Vec::new();
    let mut seen_urls = HashSet::new();

    for grid in prepared.detect_grids() {
        if payloads.len() >= MAX_QR_PAYLOADS {
            break;
        }
        let Ok((_meta, content)) = grid.decode() else {
            continue;
        };
        let trimmed = content.trim();
        if trimmed.is_empty() || !seen_payloads.insert(trimmed.to_owned()) {
            continue;
        }
        payloads.push(trimmed.to_owned());

        collect_valid_urls(trimmed, &mut extracted_urls, &mut seen_urls);
    }

    if payloads.is_empty() {
        return DecodedQrData::default();
    }

    let combined = format!("Nội dung mã QR giải mã cục bộ:\n{}", payloads.join("\n"));
    let bounded = truncate_utf8_bytes(&combined, MAX_TEXT_LEN);

    DecodedQrData {
        payloads,
        extracted_urls,
        summary_text: Some(bounded),
    }
}

fn collect_valid_urls(text: &str, out: &mut Vec<String>, seen: &mut HashSet<String>) {
    if out.len() >= MAX_EXTRACTED_URLS {
        return;
    }
    if validate_http_url(text, "extractedUrls").is_ok() && seen.insert(text.to_owned()) {
        out.push(text.to_owned());
    }
    if let Some(re) = url_regex() {
        for m in re.find_iter(text) {
            if out.len() >= MAX_EXTRACTED_URLS {
                break;
            }
            let raw = m.as_str().trim_end_matches(['.', ',', ';', ')', ']']);
            if validate_http_url(raw, "extractedUrls").is_ok() && seen.insert(raw.to_owned()) {
                out.push(raw.to_owned());
            }
        }
    }
}

/// Evaluates URLs decoded from a QR image against the local SQLite threat blacklist (`< 10ms`).
/// Returns an immediate `ChatImage` `ScanReport` if any decoded QR URL matches a blacklisted domain.
#[must_use]
pub fn check_qr_urls_local_blacklist(
    urls: &[String],
    local_store: Option<&LocalStore>,
) -> Option<ScanReport> {
    let store = local_store?;
    for url in urls {
        let Ok(parsed) = Url::parse(url) else {
            continue;
        };
        let Some(host) = parsed.host_str() else {
            continue;
        };
        if let LocalPrefilterOutcome::BlockBlacklisted { mut report } =
            evaluate_url_prefilter(url, host, &[], Some(store))
        {
            report.channel = ScanChannel::ChatImage;
            if !report.reasons_vi.iter().any(|r| r.contains("mã QR")) {
                report
                    .reasons_vi
                    .push("URL được giải mã trực tiếp từ mã QR trong ảnh.".to_owned());
            }
            return Some(report);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        check_qr_urls_local_blacklist, decode_qr_from_image_bytes, decode_qr_from_rgba,
        encode_image_bytes_for_vision,
    };
    use crate::local_store::LocalStore;
    use base64::Engine;
    use chrono::Utc;
    use image::{DynamicImage, ImageFormat, RgbaImage};
    use qrcode::{Color, QrCode};
    use shared_contract::{
        RecommendedAction, RiskLevel, ScanChannel, ThreatEntry, ThreatIndicatorType,
        ThreatListKind, MAX_BASE64_LEN,
    };
    use std::io::Cursor;
    use uuid::Uuid;

    fn render_qr_rgba(payload: &str) -> (Vec<u8>, u32, u32) {
        let code = QrCode::new(payload.as_bytes()).expect("qr encode");
        let modules = code.width();
        let quiet = 4usize;
        let scale = 4usize;
        let side = (modules + quiet * 2) * scale;
        let mut rgba = vec![255u8; side * side * 4];
        let colors = code.to_colors();

        for my in 0..modules {
            for mx in 0..modules {
                if colors[my * modules + mx] == Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let py = (my + quiet) * scale + dy;
                            let px = (mx + quiet) * scale + dx;
                            let idx = (py * side + px) * 4;
                            rgba[idx] = 0;
                            rgba[idx + 1] = 0;
                            rgba[idx + 2] = 0;
                            rgba[idx + 3] = 255;
                        }
                    }
                }
            }
        }
        (rgba, side as u32, side as u32)
    }

    #[test]
    fn decodes_qr_url_payload_from_rgba_in_memory() {
        let (rgba, w, h) = render_qr_rgba("https://momo-vn.com/nhan-qua");
        let decoded = decode_qr_from_rgba(&rgba, w, h);

        assert_eq!(decoded.payloads, vec!["https://momo-vn.com/nhan-qua"]);
        assert_eq!(decoded.extracted_urls, vec!["https://momo-vn.com/nhan-qua"]);
        assert!(decoded
            .summary_text
            .as_deref()
            .is_some_and(|s| s.contains("https://momo-vn.com/nhan-qua")));
    }

    #[test]
    fn returns_empty_when_image_contains_no_qr() {
        let blank = vec![255u8; 64 * 64 * 4];
        let decoded = decode_qr_from_rgba(&blank, 64, 64);
        assert!(decoded.payloads.is_empty());
        assert!(decoded.extracted_urls.is_empty());
        assert!(decoded.summary_text.is_none());
    }

    #[test]
    fn flags_blacklisted_qr_url_immediately_offline() {
        let (rgba, w, h) = render_qr_rgba("https://login.momo-vn.com/otp");
        let decoded = decode_qr_from_rgba(&rgba, w, h);
        let store = LocalStore::open_in_memory().expect("sqlite should open");
        store
            .upsert_threats(&[ThreatEntry {
                threat_id: Uuid::new_v4(),
                list_kind: ThreatListKind::Blacklist,
                indicator_type: ThreatIndicatorType::Domain,
                indicator_value: "momo-vn.com".to_owned(),
                reason_vi: Some("Giả mạo MoMo phát tán qua QR".to_owned()),
                confidence: 0.99,
                updated_at: Utc::now(),
                is_active: true,
            }])
            .expect("upsert");

        let report = check_qr_urls_local_blacklist(&decoded.extracted_urls, Some(&store))
            .expect("blacklisted QR URL should trigger local block");
        assert_eq!(report.channel, ScanChannel::ChatImage);
        assert_eq!(report.risk_level, RiskLevel::Critical);
        assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
        assert!(report.reasons_vi.iter().any(|r| r.contains("mã QR")));
    }

    #[test]
    fn decodes_qr_from_png_encoded_bytes() {
        let (rgba, w, h) = render_qr_rgba("https://momo-vn.com/qua-tang");
        let img = RgbaImage::from_raw(w, h, rgba).expect("rgba buffer should fit");
        let mut png_bytes = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("png encode should succeed");

        let decoded = decode_qr_from_image_bytes(&png_bytes);
        assert_eq!(decoded.extracted_urls, vec!["https://momo-vn.com/qua-tang"]);
    }

    #[test]
    fn resizes_large_image_for_vision_within_contract_limit() {
        let img = RgbaImage::from_pixel(2400, 1200, image::Rgba([24, 118, 210, 255]));
        let mut png_bytes = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("png encode should succeed");

        let (b64, data_url) =
            encode_image_bytes_for_vision(&png_bytes, 1600).expect("vision encode should succeed");
        assert!(b64.len() <= MAX_BASE64_LEN);
        assert!(data_url.starts_with("data:image/jpeg;base64,"));

        let decoded_bytes = base64::engine::general_purpose::STANDARD
            .decode(&b64)
            .expect("valid base64");
        let resized = image::load_from_memory(&decoded_bytes).expect("valid jpeg");
        assert_eq!(resized.width(), 1600);
        assert_eq!(resized.height(), 800);
    }
}
