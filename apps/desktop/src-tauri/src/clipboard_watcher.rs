use crate::commands::DesktopRuntimeState;
use crate::file_guard::truncate_utf8_bytes;
use regex::Regex;
use sha2::{Digest, Sha256};
use shared_contract::{
    build_safe_preview, validate_http_url, ScanChannel, ScanInput, ScanReport, ScanRequest,
    ScanStartedEvent, MAX_EXTRACTED_URLS, MAX_TEXT_LEN,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;
use uuid::Uuid;

const POLL_INTERVAL: Duration = Duration::from_millis(700);
const RESCAN_TTL: Duration = Duration::from_secs(120);
const MIN_CLIPBOARD_CHARS: usize = 6;
const MAX_CLIPBOARD_CHARS: usize = 8_000;

const CHAT_SCAM_SIGNALS: &[&str] = &[
    "otp",
    "mã xác thực",
    "mã xác nhận",
    "mã bảo mật",
    "chuyển khoản",
    "số tài khoản",
    "stk",
    "tài khoản bị khóa",
    "công an",
    "vneid",
    "dịch vụ công",
    "cục thuế",
    "hoàn thuế",
    ".apk",
    "anydesk",
    "ultraviewer",
    "teamviewer",
    "nhận thưởng",
    "trúng thưởng",
    "xác minh danh tính",
    "link nhận quà",
    "cvv",
    "mật khẩu ngân hàng",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardCandidate {
    pub text: String,
    pub extracted_urls: Vec<String>,
    pub source_app: Option<String>,
}

enum ClipboardJob {
    Text {
        candidate: ClipboardCandidate,
        hash: [u8; 32],
    },
    Image {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        source_app: String,
        hash: [u8; 32],
    },
}

fn url_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r#"https?://[^\s<>()\[\]"'`,;]+"#).ok())
        .as_ref()
}

#[must_use]
pub fn detect_source_chat_app(
    exec_name: &str,
    app_name: &str,
    window_title: &str,
) -> Option<&'static str> {
    let exec = exec_name.to_ascii_lowercase();
    let app = app_name.to_ascii_lowercase();
    let title = window_title.to_ascii_lowercase();
    let has =
        |needle: &str| exec.contains(needle) || app.contains(needle) || title.contains(needle);

    if has("zalo") {
        Some("Zalo PC")
    } else if has("whatsapp") {
        Some("WhatsApp")
    } else if has("telegram") {
        Some("Telegram")
    } else if has("messenger") {
        Some("Messenger")
    } else if has("viber") {
        Some("Viber")
    } else {
        None
    }
}

#[must_use]
pub fn current_foreground_chat_app() -> Option<String> {
    let active = x_win::get_active_window().ok()?;
    if active.id == 0 {
        return None;
    }
    detect_source_chat_app(&active.info.exec_name, &active.info.name, &active.title)
        .map(str::to_owned)
}

#[must_use]
pub fn has_scam_chat_signal(text: &str) -> bool {
    let lower = text.to_lowercase();
    CHAT_SCAM_SIGNALS.iter().any(|cue| lower.contains(cue))
}

#[must_use]
pub fn evaluate_clipboard_text(raw: &str, source_app: Option<&str>) -> Option<ClipboardCandidate> {
    let trimmed = raw.trim();
    let char_count = trimmed.chars().count();
    if !(MIN_CLIPBOARD_CHARS..=MAX_CLIPBOARD_CHARS).contains(&char_count) {
        return None;
    }

    let mut extracted_urls = Vec::new();
    let mut seen = HashSet::new();
    if let Some(re) = url_regex() {
        for m in re.find_iter(trimmed) {
            if extracted_urls.len() >= MAX_EXTRACTED_URLS {
                break;
            }
            let cleaned = m
                .as_str()
                .trim()
                .trim_end_matches(['.', ',', ';', ':', ')', ']']);
            if validate_http_url(cleaned, "extractedUrls").is_ok()
                && seen.insert(cleaned.to_owned())
            {
                extracted_urls.push(cleaned.to_owned());
            }
        }
    }

    let should_trigger =
        !extracted_urls.is_empty() || (source_app.is_some() && has_scam_chat_signal(trimmed));
    if !should_trigger {
        return None;
    }

    Some(ClipboardCandidate {
        text: truncate_utf8_bytes(trimmed, MAX_TEXT_LEN),
        extracted_urls,
        source_app: source_app.map(str::to_owned),
    })
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

/// Starts the background smart clipboard watcher (`US-28`, `US-25`).
/// Seeds initial clipboard hashes on startup so pre-existing clipboard contents are never scanned,
/// filters out ordinary work/personal text, and never logs raw clipboard data.
pub fn spawn_clipboard_watcher(app: AppHandle, state: Arc<DesktopRuntimeState>) {
    let (tx, mut rx) = mpsc::channel::<ClipboardJob>(16);
    let poll_state = Arc::clone(&state);

    std::thread::Builder::new()
        .name("vergil-clipboard-poller".to_owned())
        .spawn(move || {
            let Ok(mut clipboard) = arboard::Clipboard::new() else {
                return;
            };

            let mut last_text_hash = clipboard
                .get_text()
                .ok()
                .map(|t| sha256_bytes(t.as_bytes()));
            let mut last_image_hash = clipboard
                .get_image()
                .ok()
                .map(|img| sha256_bytes(img.bytes.as_ref()));

            loop {
                std::thread::sleep(POLL_INTERVAL);
                if !poll_state.is_protection_enabled() {
                    continue;
                }

                let mut text_changed = false;
                if let Ok(text) = clipboard.get_text() {
                    let hash = sha256_bytes(text.as_bytes());
                    if last_text_hash != Some(hash) {
                        last_text_hash = Some(hash);
                        text_changed = true;
                        let source_app = current_foreground_chat_app();
                        if let Some(candidate) =
                            evaluate_clipboard_text(&text, source_app.as_deref())
                        {
                            if tx.try_send(ClipboardJob::Text { candidate, hash }).is_err() {
                                continue;
                            }
                        }
                    }
                }

                if text_changed {
                    continue;
                }

                if let Some(chat_app) = current_foreground_chat_app() {
                    if let Ok(img) = clipboard.get_image() {
                        let hash = sha256_bytes(img.bytes.as_ref());
                        if last_image_hash != Some(hash) {
                            last_image_hash = Some(hash);
                            if let (Ok(width), Ok(height)) =
                                (u32::try_from(img.width), u32::try_from(img.height))
                            {
                                if width > 0 && height > 0 {
                                    let _ = tx.try_send(ClipboardJob::Image {
                                        rgba: img.bytes.into_owned(),
                                        width,
                                        height,
                                        source_app: chat_app,
                                        hash,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        })
        .ok();

    tauri::async_runtime::spawn(async move {
        let mut recent_hashes: HashMap<[u8; 32], Instant> = HashMap::new();

        while let Some(job) = rx.recv().await {
            if !state.is_protection_enabled() {
                continue;
            }

            let now = Instant::now();
            let job_hash = match &job {
                ClipboardJob::Text { hash, .. } | ClipboardJob::Image { hash, .. } => *hash,
            };

            if let Some(&seen_at) = recent_hashes.get(&job_hash) {
                if now.duration_since(seen_at) < RESCAN_TTL {
                    continue;
                }
            }
            if recent_hashes.len() > 128 {
                recent_hashes.retain(|_, ts| now.duration_since(*ts) < RESCAN_TTL);
            }
            recent_hashes.insert(job_hash, now);

            let scan_req = match job {
                ClipboardJob::Text { candidate, .. } => ScanRequest {
                    client_id: Some(state.client_id()),
                    channel: ScanChannel::ChatText,
                    input: ScanInput::Chat {
                        text: Some(candidate.text),
                        extracted_urls: candidate.extracted_urls,
                        image_base64: None,
                        source_app: candidate.source_app,
                    },
                    client_latency_ms: None,
                },
                ClipboardJob::Image {
                    rgba,
                    width,
                    height,
                    source_app,
                    ..
                } => {
                    let qr_start = Instant::now();
                    let Ok(Ok((qr, b64))) =
                        tokio::task::spawn_blocking(move || -> Result<_, String> {
                            let decoded_qr =
                                crate::qr_decoder::decode_qr_from_rgba(&rgba, width, height);
                            let encoded = crate::snip_capture::encode_rgba_image_to_base64(
                                &rgba, width, height,
                            )?;
                            Ok((decoded_qr, encoded))
                        })
                        .await
                    else {
                        continue;
                    };
                    let local_ms = u32::try_from(qr_start.elapsed().as_millis()).ok();

                    if let Some(report) = crate::qr_decoder::check_qr_urls_local_blacklist(
                        &qr.extracted_urls,
                        state.local_store().map(Arc::as_ref),
                    ) {
                        state.record_local_scan(&report);
                        state.record_local_scan_image(report.scan_id, &b64);
                        let _ = app.emit("vergil://scan-completed", &report);
                        crate::window_manager::present_scan_alert(
                            &app, &state, &report, None, None,
                        );
                        continue;
                    }

                    ScanRequest {
                        client_id: Some(state.client_id()),
                        channel: ScanChannel::ChatImage,
                        input: ScanInput::Chat {
                            text: qr.summary_text,
                            extracted_urls: qr.extracted_urls,
                            image_base64: Some(b64),
                            source_app: Some(source_app),
                        },
                        client_latency_ms: local_ms,
                    }
                }
            };

            if scan_req.validate().is_err() {
                continue;
            }

            let started_evt = ScanStartedEvent {
                scan_id: Uuid::new_v4(),
                channel: scan_req.channel,
                target_preview: build_safe_preview(&scan_req.input),
            };
            let _ = app.emit("vergil://scan-started", &started_evt);

            if let Ok(report) = post_chat_scan(&state, &scan_req).await {
                state.record_local_scan(&report);
                if let ScanInput::Chat {
                    image_base64: Some(ref b64),
                    ..
                } = scan_req.input
                {
                    state.record_local_scan_image(report.scan_id, b64);
                }
                let _ = app.emit("vergil://scan-completed", &report);
                crate::window_manager::present_scan_alert(&app, &state, &report, None, None);
            }
        }
    });
}

async fn post_chat_scan(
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
        .map_err(|e| {
            state.set_backend_connected(false);
            format!("Clipboard scan request failed: {e}")
        })?;

    if !resp.status().is_success() {
        state.set_backend_connected(false);
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("Clipboard scan HTTP {status}: {detail}"));
    }

    state.set_backend_connected(true);
    resp.json::<ScanReport>()
        .await
        .map_err(|e| format!("Failed to decode ScanReport: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{detect_source_chat_app, evaluate_clipboard_text};

    #[test]
    fn detects_supported_chat_apps() {
        assert_eq!(
            detect_source_chat_app("Zalo.exe", "Zalo", "Zalo - Nhóm lớp"),
            Some("Zalo PC")
        );
        assert_eq!(
            detect_source_chat_app("WhatsApp.exe", "WhatsApp", "WhatsApp"),
            Some("WhatsApp")
        );
        assert_eq!(
            detect_source_chat_app("Telegram.exe", "Telegram Desktop", "Telegram"),
            Some("Telegram")
        );
        assert_eq!(
            detect_source_chat_app("Messenger.exe", "Messenger", "Chat"),
            Some("Messenger")
        );
        assert_eq!(
            detect_source_chat_app("Viber.exe", "Viber", "Viber"),
            Some("Viber")
        );
        assert_eq!(
            detect_source_chat_app("Code.exe", "Visual Studio Code", "main.rs"),
            None
        );
    }

    #[test]
    fn ignores_ordinary_work_text_and_triggers_on_urls_or_chat_scam_signals() {
        // Ordinary text anywhere or even inside Zalo must NOT trigger
        assert!(evaluate_clipboard_text("Chiều nay họp lúc 14h nhé", None).is_none());
        assert!(
            evaluate_clipboard_text("Mai gửi báo cáo tiến độ tuần cho nhóm", Some("Zalo PC"))
                .is_none()
        );
        // Short text rejected
        assert!(evaluate_clipboard_text("hello", Some("Zalo PC")).is_none());

        // URL copied anywhere triggers extraction
        let with_url = evaluate_clipboard_text(
            "Anh bam vao day nhan qua https://momo-vn.com/qua?ref=zalo, nhanh len",
            Some("Zalo PC"),
        )
        .expect("URL in clipboard should trigger candidate");
        assert_eq!(
            with_url.extracted_urls,
            vec!["https://momo-vn.com/qua?ref=zalo".to_owned()]
        );
        assert_eq!(with_url.source_app.as_deref(), Some("Zalo PC"));

        // Vietnamese uppercase scam message inside Zalo without URL triggers
        let chat_scam = evaluate_clipboard_text(
            "YÊU CẦU ĐỌC MÃ XÁC THỰC OTP VÀ CHUYỂN KHOẢN NGAY",
            Some("Zalo PC"),
        )
        .expect("Vietnamese scam signal in chat should trigger");
        assert!(chat_scam.extracted_urls.is_empty());

        // Same text outside chat app (without URL) does not trigger noisy background scans
        assert!(evaluate_clipboard_text("Tài liệu hướng dẫn quy trình OTP nội bộ", None).is_none());
    }
}
