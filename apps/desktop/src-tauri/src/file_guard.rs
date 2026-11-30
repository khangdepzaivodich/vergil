use crate::commands::DesktopRuntimeState;
use chrono::Utc;
use lopdf::{Dictionary, Document, Object};
use notify::{EventKind, RecursiveMode, Watcher};
use regex::Regex;
use sha2::{Digest, Sha256};
use shared_contract::{
    build_safe_preview, validate_http_url, RecommendedAction, RiskLevel, ScanChannel, ScanInput,
    ScanReport, ScanRequest, ScanStartedEvent, ThreatListKind, VerifyQuestion, MAX_EXTRACTED_URLS,
    MAX_TEXT_LEN, SCHEMA_VERSION,
};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;
use uuid::Uuid;

const FILE_DEBOUNCE: Duration = Duration::from_millis(300);
const RESCAN_COOLDOWN: Duration = Duration::from_secs(5);
const MAX_PDF_BYTES: u64 = 20 * 1024 * 1024;
const MAX_HASH_BYTES: u64 = 25 * 1024 * 1024;
const MAGIC_HEADER_LEN: usize = 8;
const MAX_FILE_NAME_CHARS: usize = 255;

const DANGEROUS_EXEC_EXTENSIONS: &[&str] = &[
    "exe", "scr", "lnk", "bat", "cmd", "vbs", "vbe", "js", "jse", "hta", "com", "pif", "msi",
    "ps1", "wsf", "jar", "apk",
];

const DECOY_DOC_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "jpg", "jpeg", "png", "txt", "zip", "rar",
    "csv",
];

const TEMP_FILE_SUFFIXES: &[&str] = &[
    ".crdownload",
    ".part",
    ".tmp",
    ".temp",
    ".opdownload",
    ".download",
    ".partial",
    ".!ut",
    ".filepart",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstantFileThreat {
    DoubleExtension {
        decoy: String,
        actual: String,
    },
    UnicodeRloSpoofing,
    SpoofedExecutableMagic {
        claimed_ext: String,
        detected_kind: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedPdfData {
    pub text: Option<String>,
    pub urls: Vec<String>,
}

fn url_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r#"https?://[^\s<>()\[\]"'`,;]+"#).ok())
        .as_ref()
}

#[must_use]
pub fn resolve_watch_directories() -> Vec<(PathBuf, bool)> {
    let mut dirs = Vec::new();
    let mut push_unique = |path: PathBuf, recursive: bool| {
        if path.is_dir() && !dirs.iter().any(|(existing, _)| existing == &path) {
            dirs.push((path, recursive));
        }
    };

    if let Some(downloads) = dirs::download_dir() {
        push_unique(downloads, false);
    }
    if let Some(documents) = dirs::document_dir() {
        push_unique(documents.join("Zalo Received Files"), true);
    }
    if let Ok(custom_zalo) = std::env::var("VERGIL_ZALO_FILES_DIR") {
        let trimmed = custom_zalo.trim();
        if !trimmed.is_empty() {
            push_unique(PathBuf::from(trimmed), true);
        }
    }

    dirs
}

#[must_use]
pub fn is_ignored_temp_file(file_name: &str) -> bool {
    let trimmed = file_name.trim();
    if trimmed.is_empty() || trimmed.starts_with("~$") || trimmed.starts_with('.') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    TEMP_FILE_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

#[must_use]
pub fn has_unicode_rlo(file_name: &str) -> bool {
    file_name
        .chars()
        .any(|c| matches!(c, '\u{202E}' | '\u{2067}'))
}

#[must_use]
pub fn detect_double_extension(file_name: &str) -> Option<(String, String)> {
    let cleaned = file_name.trim().trim_end_matches('.');
    let parts: Vec<&str> = cleaned.split('.').filter(|s| !s.is_empty()).collect();
    if parts.len() < 3 {
        return None;
    }

    let actual = parts[parts.len() - 1].to_ascii_lowercase();
    let decoy = parts[parts.len() - 2].to_ascii_lowercase();
    if DECOY_DOC_EXTENSIONS.contains(&decoy.as_str())
        && DANGEROUS_EXEC_EXTENSIONS.contains(&actual.as_str())
    {
        Some((decoy, actual))
    } else {
        None
    }
}

#[must_use]
pub fn detect_spoofed_magic(file_name: &str, header: &[u8]) -> Option<(&'static str, String)> {
    let cleaned = file_name.trim().trim_end_matches('.');
    let (_, ext) = cleaned.rsplit_once('.')?;
    let claimed_ext = ext.to_ascii_lowercase();
    if !DECOY_DOC_EXTENSIONS.contains(&claimed_ext.as_str()) {
        return None;
    }

    if header.starts_with(b"MZ") {
        Some(("Windows PE Executable (MZ)", claimed_ext))
    } else if header.len() >= 8 && header[..8] == [0x4C, 0x00, 0x00, 0x00, 0x01, 0x14, 0x02, 0x00] {
        Some(("Windows Shortcut (LNK)", claimed_ext))
    } else if header.starts_with(b"\x7fELF") {
        Some(("ELF Executable", claimed_ext))
    } else {
        None
    }
}

pub fn inspect_file_instant(path: &Path) -> Result<Vec<InstantFileThreat>, String> {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Missing valid UTF-8 file name".to_owned())?;

    let mut threats = Vec::new();
    if has_unicode_rlo(file_name) {
        threats.push(InstantFileThreat::UnicodeRloSpoofing);
    }
    if let Some((decoy, actual)) = detect_double_extension(file_name) {
        threats.push(InstantFileThreat::DoubleExtension { decoy, actual });
    }

    let mut file = File::open(path).map_err(|e| format!("Failed to open file read-only: {e}"))?;
    let mut header = [0u8; MAGIC_HEADER_LEN];
    let read_len = read_header_bytes(&mut file, &mut header)?;
    if let Some((detected_kind, claimed_ext)) = detect_spoofed_magic(file_name, &header[..read_len])
    {
        threats.push(InstantFileThreat::SpoofedExecutableMagic {
            claimed_ext,
            detected_kind,
        });
    }

    Ok(threats)
}

fn read_header_bytes(file: &mut File, buf: &mut [u8]) -> Result<usize, String> {
    let mut total = 0;
    while total < buf.len() {
        let n = file
            .read(&mut buf[total..])
            .map_err(|e| format!("Failed reading file header: {e}"))?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

#[must_use]
pub fn bounded_file_name(file_name: &str) -> String {
    let trimmed = file_name.trim();
    if trimmed.chars().count() <= MAX_FILE_NAME_CHARS {
        return trimmed.to_owned();
    }
    trimmed.chars().take(MAX_FILE_NAME_CHARS).collect()
}

#[must_use]
pub fn build_instant_file_threat_report(
    file_name: &str,
    threats: &[InstantFileThreat],
    latency_ms: u32,
) -> ScanReport {
    let safe_name = bounded_file_name(file_name);
    let preview = build_safe_preview(&ScanInput::File {
        file_name: safe_name,
        sha256: None,
        extracted_urls: Vec::new(),
        extracted_pdf_text: None,
        is_double_extension: true,
    });

    let reasons_vi: Vec<String> = threats
        .iter()
        .map(|t| match t {
            InstantFileThreat::DoubleExtension { decoy, actual } => format!(
                "Tệp ngụy trang đuôi kép (.{decoy}.{actual}): thực chất là tệp thực thi nguy hiểm .{actual}, không phải tài liệu .{decoy}."
            ),
            InstantFileThreat::UnicodeRloSpoofing => {
                "Tên tệp chứa ký tự điều khiển ẩn Unicode (RLO) dùng để đánh lừa đảo ngược phần mở rộng."
                    .to_owned()
            }
            InstantFileThreat::SpoofedExecutableMagic {
                claimed_ext,
                detected_kind,
            } => format!(
                "Tệp mang đuôi .{claimed_ext} nhưng dữ liệu bên trong là tệp thực thi/lối tắt ({detected_kind})."
            ),
        })
        .collect();

    let headline_vi = "Cảnh báo nguy hiểm: Phát hiện tệp giả mạo thực thi".to_owned();
    let explanation_vi = format!(
        "Tệp \"{preview}\" có dấu hiệu ngụy trang thành tài liệu/ảnh nhưng thực chất chứa mã thực thi hoặc ký tự đánh lừa. Không mở tệp này."
    );
    let shareable_summary_vi = format!(
        "[Vergil] Cảnh báo NGUY HIỂM (98/100) với tệp \"{preview}\": phát hiện tệp giả mạo đuôi/định dạng thực thi. Tuyệt đối KHÔNG mở tệp và xác nhận lại với người gửi."
    );

    ScanReport {
        schema_version: SCHEMA_VERSION.to_owned(),
        scan_id: Uuid::new_v4(),
        created_at: Utc::now(),
        channel: ScanChannel::FileDownload,
        target_preview: preview,
        risk_level: RiskLevel::Critical,
        risk_score: 98,
        recommended_action: RecommendedAction::OverlayBlock,
        headline_vi,
        explanation_vi,
        reasons_vi,
        verify_questions: vec![
            VerifyQuestion {
                question_vi: "Bạn có chắc chắn mình chủ động tải tài liệu này từ nguồn đáng tin cậy không?".to_owned(),
                safe_answer_hint_vi: "Tài liệu/hóa đơn thật không bao giờ có đuôi .exe, .lnk, .scr hoặc chứa mã thực thi.".to_owned(),
            },
            VerifyQuestion {
                question_vi: "Nếu tệp nhận qua Zalo/tin nhắn, bạn đã gọi xác nhận trực tiếp với người gửi chưa?".to_owned(),
                safe_answer_hint_vi: "Tài khoản Zalo/Facebook bị chiếm quyền thường gửi hàng loạt tệp giả hóa đơn hoặc hồ sơ.".to_owned(),
            },
        ],
        shareable_summary_vi,
        agent_findings: Vec::new(),
        total_latency_ms: latency_ms,
    }
}

#[must_use]
pub fn is_pdf_file(path: &Path) -> bool {
    let has_pdf_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if !has_pdf_ext {
        return false;
    }

    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 5];
    let Ok(n) = read_header_bytes(&mut file, &mut magic) else {
        return false;
    };
    n == 5 && &magic == b"%PDF-"
}

#[must_use]
pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_owned()
}

pub fn extract_pdf_data_from_path(path: &Path) -> Result<ExtractedPdfData, String> {
    let meta = fs::metadata(path).map_err(|e| format!("Failed to read PDF metadata: {e}"))?;
    if meta.len() > MAX_PDF_BYTES {
        return Err(format!(
            "PDF exceeds max size limit ({} bytes > {MAX_PDF_BYTES} bytes)",
            meta.len()
        ));
    }

    let bytes = fs::read(path).map_err(|e| format!("Failed to read PDF file: {e}"))?;
    extract_pdf_data_from_bytes(&bytes)
}

pub fn extract_pdf_data_from_bytes(bytes: &[u8]) -> Result<ExtractedPdfData, String> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_PDF_BYTES {
        return Err("PDF bytes exceed max size limit".to_owned());
    }

    let doc = Document::load_mem(bytes).map_err(|e| format!("Failed to parse PDF: {e}"))?;
    let mut urls = Vec::new();
    let mut seen_urls = HashSet::new();

    for object in doc.objects.values() {
        if let Object::Dictionary(dict) = object {
            collect_dict_uris(&doc, dict, &mut urls, &mut seen_urls);
            if urls.len() >= MAX_EXTRACTED_URLS {
                break;
            }
        }
    }

    let pages = doc.get_pages();
    let mut combined_text = String::new();
    for &page_num in pages.keys() {
        if combined_text.len() >= MAX_TEXT_LEN {
            break;
        }
        if let Ok(page_text) = doc.extract_text(&[page_num]) {
            let trimmed = page_text.trim();
            if !trimmed.is_empty() {
                if !combined_text.is_empty() {
                    combined_text.push('\n');
                }
                combined_text.push_str(trimmed);
            }
        }
    }

    if let Some(re) = url_regex() {
        for m in re.find_iter(&combined_text) {
            if urls.len() >= MAX_EXTRACTED_URLS {
                break;
            }
            push_valid_url(m.as_str(), &mut urls, &mut seen_urls);
        }
    }

    let truncated = truncate_utf8_bytes(combined_text.trim(), MAX_TEXT_LEN);
    let text = if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    };

    Ok(ExtractedPdfData { text, urls })
}

fn collect_dict_uris(
    doc: &Document,
    dict: &Dictionary,
    urls: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    if urls.len() >= MAX_EXTRACTED_URLS {
        return;
    }

    if let Ok(uri_obj) = dict.get(b"URI") {
        if let Some(raw_uri) = resolve_pdf_string(doc, uri_obj) {
            push_valid_url(&raw_uri, urls, seen);
        }
    }

    if let Ok(action_obj) = dict.get(b"A") {
        if let Some(action_dict) = resolve_pdf_dict(doc, action_obj) {
            if let Ok(uri_obj) = action_dict.get(b"URI") {
                if let Some(raw_uri) = resolve_pdf_string(doc, uri_obj) {
                    push_valid_url(&raw_uri, urls, seen);
                }
            }
        }
    }
}

fn resolve_pdf_dict<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Dictionary> {
    match obj {
        Object::Dictionary(d) => Some(d),
        Object::Reference(id) => match doc.get_object(*id) {
            Ok(Object::Dictionary(d)) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

fn resolve_pdf_string(doc: &Document, obj: &Object) -> Option<String> {
    let resolved = match obj {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };
    match resolved {
        Object::String(bytes, _) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn push_valid_url(raw: &str, urls: &mut Vec<String>, seen: &mut HashSet<String>) {
    if urls.len() >= MAX_EXTRACTED_URLS {
        return;
    }
    let cleaned = raw.trim().trim_end_matches(['.', ',', ';', ':', ')', ']']);
    if validate_http_url(cleaned, "extractedUrls").is_ok() && seen.insert(cleaned.to_owned()) {
        urls.push(cleaned.to_owned());
    }
}

#[must_use]
pub fn compute_file_sha256(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > MAX_HASH_BYTES {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hex::encode(hasher.finalize()))
}

/// Starts the background read-only file guard watching `Downloads` and `Zalo Received Files`.
/// Detects spoofed double extensions / Unicode RLO / `MZ` magic headers locally in `< 10ms`
/// and extracts PDF text + hidden URI links before sending to `POST /api/v1/scans`.
pub fn spawn_file_guard(app: AppHandle, state: Arc<DesktopRuntimeState>) {
    let watch_dirs = resolve_watch_directories();
    if watch_dirs.is_empty() {
        return;
    }

    let (tx, mut rx) = mpsc::channel::<PathBuf>(64);
    let mut watcher =
        match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else {
                return;
            };
            if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                return;
            }
            for path in event.paths {
                let _ = tx.try_send(path);
            }
        }) {
            Ok(w) => w,
            Err(err) => {
                eprintln!("Failed to initialize file_guard watcher: {err}");
                return;
            }
        };

    let mut watching_any = false;
    for (dir, recursive) in &watch_dirs {
        let mode = if *recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        if let Err(err) = watcher.watch(dir, mode) {
            eprintln!(
                "file_guard could not watch directory {}: {err}",
                dir.display()
            );
        } else {
            watching_any = true;
        }
    }

    if !watching_any {
        return;
    }

    tauri::async_runtime::spawn(async move {
        let _keep_watcher_alive = watcher;
        let mut recent_files: HashMap<PathBuf, (u64, Option<SystemTime>, Instant)> = HashMap::new();
        let scan_semaphore = Arc::new(tokio::sync::Semaphore::new(4));

        while let Some(path) = rx.recv().await {
            if !state.is_protection_enabled() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|s| s.to_str()).map(str::to_owned)
            else {
                continue;
            };
            if is_ignored_temp_file(&file_name) {
                continue;
            }

            tokio::time::sleep(FILE_DEBOUNCE).await;

            if !state.is_protection_enabled() || !path.is_file() {
                continue;
            }

            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let file_len = meta.len();
            let modified = meta.modified().ok();
            let now = Instant::now();

            if let Some(&(prev_len, prev_mod, seen_at)) = recent_files.get(&path) {
                if prev_len == file_len
                    && prev_mod == modified
                    && now.duration_since(seen_at) < RESCAN_COOLDOWN
                {
                    continue;
                }
            }
            if recent_files.len() > 256 {
                recent_files.retain(|_, (_, _, ts)| now.duration_since(*ts) < RESCAN_COOLDOWN);
            }
            recent_files.insert(path.clone(), (file_len, modified, now));

            let inspect_start = Instant::now();
            let inspect_path = path.clone();
            let Ok(Ok(threats)) =
                tokio::task::spawn_blocking(move || inspect_file_instant(&inspect_path)).await
            else {
                continue;
            };

            if !threats.is_empty() {
                let latency_ms = u32::try_from(inspect_start.elapsed().as_millis()).unwrap_or(1);
                let report = build_instant_file_threat_report(&file_name, &threats, latency_ms);
                state.record_local_scan(&report);
                let _ = app.emit("vergil://scan-completed", &report);
                crate::window_manager::present_scan_alert_with_file(
                    &app,
                    &state,
                    &report,
                    None,
                    None,
                    Some(path.clone()),
                );

                let hash_path = path.clone();
                let sha256 = tokio::task::spawn_blocking(move || compute_file_sha256(&hash_path))
                    .await
                    .ok()
                    .flatten();
                let req = ScanRequest {
                    client_id: Some(state.client_id()),
                    channel: ScanChannel::FileDownload,
                    input: ScanInput::File {
                        file_name: bounded_file_name(&file_name),
                        sha256,
                        extracted_urls: Vec::new(),
                        extracted_pdf_text: None,
                        is_double_extension: true,
                    },
                    client_latency_ms: Some(latency_ms),
                };
                if req.validate().is_ok() {
                    let state_bg = Arc::clone(&state);
                    let sem_bg = Arc::clone(&scan_semaphore);
                    tauri::async_runtime::spawn(async move {
                        let Ok(_permit) = sem_bg.acquire_owned().await else {
                            return;
                        };
                        let _ = post_file_scan(&state_bg, &req).await;
                    });
                }
                continue;
            }

            let hash_path = path.clone();
            let sha256 = tokio::task::spawn_blocking(move || compute_file_sha256(&hash_path))
                .await
                .ok()
                .flatten();

            let hash_lookup_start = Instant::now();
            if let (Some(store), Some(hash)) = (state.local_store(), sha256.as_deref()) {
                if let Some(entry) = store.lookup_file_hash_threat(hash) {
                    match entry.list_kind {
                        ThreatListKind::Blacklist => {
                            let safe_name = bounded_file_name(&file_name);
                            let preview = build_safe_preview(&ScanInput::File {
                                file_name: safe_name,
                                sha256: None,
                                extracted_urls: Vec::new(),
                                extracted_pdf_text: None,
                                is_double_extension: false,
                            });
                            let reason = entry.reason_vi.unwrap_or_else(|| {
                                "Mã băm tệp trùng khớp danh sách độc hại cộng đồng.".to_owned()
                            });
                            let latency_ms = u32::try_from(hash_lookup_start.elapsed().as_millis())
                                .unwrap_or(u32::MAX);
                            let report = ScanReport {
                                schema_version: SCHEMA_VERSION.to_owned(),
                                scan_id: Uuid::new_v4(),
                                created_at: Utc::now(),
                                channel: ScanChannel::FileDownload,
                                target_preview: preview.clone(),
                                risk_level: RiskLevel::Critical,
                                risk_score: 96,
                                recommended_action: RecommendedAction::OverlayBlock,
                                headline_vi: format!(
                                    "Cảnh báo nguy hiểm: Tệp {preview} thuộc danh sách chặn"
                                ),
                                explanation_vi: format!(
                                    "Tệp \"{preview}\" có mã SHA-256 trùng khớp chỉ báo nguy hiểm đã đồng bộ cục bộ: {reason}"
                                ),
                                reasons_vi: vec![reason, format!("SHA-256: {hash}")],
                                verify_questions: vec![VerifyQuestion {
                                    question_vi: "Bạn có chắc nguồn tải tệp này là chính thức và an toàn không?".to_owned(),
                                    safe_answer_hint_vi: "Không mở tệp đã bị cộng đồng cảnh báo mã độc.".to_owned(),
                                }],
                                shareable_summary_vi: format!(
                                    "[Vergil] Cảnh báo NGUY HIỂM (96/100) với tệp {preview}: trùng mã băm cảnh báo cộng đồng."
                                ),
                                agent_findings: Vec::new(),
                                total_latency_ms: latency_ms,
                            };
                            state.record_local_scan(&report);
                            let _ = app.emit("vergil://scan-completed", &report);
                            crate::window_manager::present_scan_alert_with_file(
                                &app,
                                &state,
                                &report,
                                None,
                                None,
                                Some(path.clone()),
                            );
                            continue;
                        }
                        ThreatListKind::Whitelist => continue,
                    }
                }
            }

            let pdf_path = path.clone();
            let Ok(true) = tokio::task::spawn_blocking(move || is_pdf_file(&pdf_path)).await else {
                continue;
            };

            let extract_start = Instant::now();
            let parse_path = path.clone();
            let Ok(Ok(extracted)) =
                tokio::task::spawn_blocking(move || extract_pdf_data_from_path(&parse_path)).await
            else {
                continue;
            };

            let client_latency_ms = u32::try_from(extract_start.elapsed().as_millis()).ok();
            let scan_req = ScanRequest {
                client_id: Some(state.client_id()),
                channel: ScanChannel::FileDownload,
                input: ScanInput::File {
                    file_name: bounded_file_name(&file_name),
                    sha256,
                    extracted_urls: extracted.urls,
                    extracted_pdf_text: extracted.text,
                    is_double_extension: false,
                },
                client_latency_ms,
            };

            if scan_req.validate().is_err() {
                continue;
            }

            let started_evt = ScanStartedEvent {
                scan_id: Uuid::new_v4(),
                channel: ScanChannel::FileDownload,
                target_preview: build_safe_preview(&scan_req.input),
            };
            let _ = app.emit("vergil://scan-started", &started_evt);

            let app_bg = app.clone();
            let state_bg = Arc::clone(&state);
            let sem_bg = Arc::clone(&scan_semaphore);
            let file_path_bg = path.clone();
            tauri::async_runtime::spawn(async move {
                let Ok(_permit) = sem_bg.acquire_owned().await else {
                    return;
                };
                if let Ok(report) = post_file_scan(&state_bg, &scan_req).await {
                    state_bg.record_local_scan(&report);
                    let _ = app_bg.emit("vergil://scan-completed", &report);
                    crate::window_manager::present_scan_alert_with_file(
                        &app_bg,
                        &state_bg,
                        &report,
                        None,
                        None,
                        Some(file_path_bg),
                    );
                }
            });
        }
    });
}

async fn post_file_scan(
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
            format!("File scan request failed: {e}")
        })?;

    if !resp.status().is_success() {
        state.set_backend_connected(false);
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("File scan HTTP {status}: {detail}"));
    }

    state.set_backend_connected(true);
    resp.json::<ScanReport>()
        .await
        .map_err(|e| format!("Failed to decode ScanReport: {e}"))
}

#[cfg(test)]
mod tests {
    use super::{
        build_instant_file_threat_report, detect_double_extension, extract_pdf_data_from_bytes,
        has_unicode_rlo, inspect_file_instant, is_ignored_temp_file, truncate_utf8_bytes,
        InstantFileThreat,
    };
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document, Object, Stream};
    use shared_contract::{RecommendedAction, RiskLevel, ScanChannel};
    use std::fs;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn temp_test_file(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vergil_file_guard_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir should be created");
        let path = dir.join(name);
        fs::write(&path, bytes).expect("temp file should be written");
        path
    }

    #[test]
    fn ignores_browser_temp_and_office_lock_files() {
        assert!(is_ignored_temp_file("Unconfirmed 12345.crdownload"));
        assert!(is_ignored_temp_file("invoice.pdf.part"));
        assert!(is_ignored_temp_file("download.TMP"));
        assert!(is_ignored_temp_file("~$BaoGia.docx"));
        assert!(is_ignored_temp_file(".DS_Store"));
        assert!(is_ignored_temp_file("   "));

        assert!(!is_ignored_temp_file("HoaDon.pdf"));
        assert!(!is_ignored_temp_file("HoaDon.pdf.exe"));
    }

    #[test]
    fn detects_double_extension_and_unicode_rlo_spoofing() {
        assert_eq!(
            detect_double_extension("HoaDon_Thue_2026.pdf.exe"),
            Some(("pdf".to_owned(), "exe".to_owned()))
        );
        assert_eq!(
            detect_double_extension("BaoGia.DOCX.LNK"),
            Some(("docx".to_owned(), "lnk".to_owned()))
        );
        assert_eq!(detect_double_extension("HoaDon.v2.pdf"), None);
        assert_eq!(detect_double_extension("setup.exe"), None);

        assert!(has_unicode_rlo("BaoGia\u{202E}fdp.exe"));
        assert!(!has_unicode_rlo("BaoGia_2026.pdf"));
    }

    #[test]
    fn detects_mz_executable_and_lnk_spoofed_as_pdf() {
        let mz_path = temp_test_file("HoaDon.pdf", b"MZ\x90\x00\x03\x00\x00\x00fake-pe");
        let mz_threats = inspect_file_instant(&mz_path).expect("inspect should succeed");
        assert!(mz_threats.iter().any(|t| matches!(
            t,
            InstantFileThreat::SpoofedExecutableMagic { claimed_ext, detected_kind }
                if claimed_ext == "pdf" && detected_kind.contains("MZ")
        )));
        let _ = fs::remove_file(&mz_path);
        if let Some(parent) = mz_path.parent() {
            let _ = fs::remove_dir(parent);
        }

        let lnk_path = temp_test_file(
            "BienLai.jpg",
            &[0x4C, 0x00, 0x00, 0x00, 0x01, 0x14, 0x02, 0x00, 0x00, 0x00],
        );
        let lnk_threats = inspect_file_instant(&lnk_path).expect("inspect should succeed");
        assert!(lnk_threats.iter().any(|t| matches!(
            t,
            InstantFileThreat::SpoofedExecutableMagic { claimed_ext, detected_kind }
                if claimed_ext == "jpg" && detected_kind.contains("LNK")
        )));
        let _ = fs::remove_file(&lnk_path);
        if let Some(parent) = lnk_path.parent() {
            let _ = fs::remove_dir(parent);
        }
    }

    #[test]
    fn extracts_text_and_hidden_uri_links_from_pdf_fixture() {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! {
                "F1" => font_id,
            },
        });
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 12.into()]),
                Operation::new("Td", vec![72.into(), 720.into()]),
                Operation::new(
                    "Tj",
                    vec![Object::string_literal("Thong bao nhan qua MoMo khan cap")],
                ),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            content.encode().expect("PDF content should encode"),
        ));
        let annot_id = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => vec![72.into(), 700.into(), 220.into(), 730.into()],
            "A" => dictionary! {
                "S" => "URI",
                "URI" => Object::string_literal("https://momo-vn.com/qua"),
            },
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => content_id,
            "Resources" => resources_id,
            "Annots" => vec![annot_id.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let mut pdf_bytes = Vec::new();
        doc.save_to(&mut pdf_bytes)
            .expect("PDF fixture should serialize");

        let extracted = extract_pdf_data_from_bytes(&pdf_bytes).expect("PDF should parse");
        assert!(extracted
            .text
            .as_deref()
            .is_some_and(|t| t.contains("MoMo")));
        assert_eq!(extracted.urls, vec!["https://momo-vn.com/qua".to_owned()]);
    }

    #[test]
    fn truncates_vietnamese_utf8_text_within_byte_limit() {
        let sample = "Cảnh báo chuyển khoản khẩn cấp ".repeat(50);
        let out = truncate_utf8_bytes(&sample, 40);
        assert!(out.len() <= 40);
        assert!(std::str::from_utf8(out.as_bytes()).is_ok());
    }

    #[test]
    fn instant_threat_report_produces_critical_overlay_block() {
        let report = build_instant_file_threat_report(
            "HoaDon.pdf.exe",
            &[InstantFileThreat::DoubleExtension {
                decoy: "pdf".to_owned(),
                actual: "exe".to_owned(),
            }],
            4,
        );
        assert_eq!(report.channel, ScanChannel::FileDownload);
        assert_eq!(report.risk_level, RiskLevel::Critical);
        assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
        assert_eq!(report.risk_score, 98);
        assert!(!report.reasons_vi.is_empty());
        assert_eq!(report.verify_questions.len(), 2);
    }
}
