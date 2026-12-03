use crate::commands::DesktopRuntimeState;
use chrono::Utc;
use lopdf::{Dictionary, Document, Object};
use notify::{EventKind, RecursiveMode, Watcher};
use regex::Regex;
use rusqlite::{params, Connection, OpenFlags};
use sha2::{Digest, Sha256};
use shared_contract::{
    build_safe_preview, validate_http_url, RecommendedAction, RiskLevel, ScanChannel, ScanInput,
    ScanReport, ScanRequest, ScanStartedEvent, ThreatListKind, VerifyQuestion, MAX_EXTRACTED_URLS,
    MAX_TEXT_LEN, SCHEMA_VERSION,
};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;
use uuid::Uuid;

const FILE_DEBOUNCE: Duration = Duration::from_millis(300);
const RESCAN_COOLDOWN: Duration = Duration::from_secs(5);
const BROWSER_DOWNLOAD_POLL_INTERVAL: Duration = Duration::from_secs(2);
const BROWSER_PROFILE_REDISCOVERY_INTERVAL: Duration = Duration::from_secs(60);
const MAX_PDF_BYTES: u64 = 20 * 1024 * 1024;
const MAX_HASH_BYTES: u64 = 25 * 1024 * 1024;
const MAX_MANUAL_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_ZIP_INSPECT_BYTES: u64 = 100 * 1024 * 1024;
const MAX_ZIP_EOCD_TAIL: u64 = 65_557;
const MAX_ZIP_CD_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 2048;
const MAX_ZIP_SUSPICIOUS_ENTRIES: usize = 5;
const MAX_TEXT_SCAN_BYTES: usize = 64 * 1024;
const MAGIC_HEADER_LEN: usize = 8;
const MAX_FILE_NAME_CHARS: usize = 255;

const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];
const TEXT_AND_SCRIPT_EXTENSIONS: &[&str] = &[
    "txt", "csv", "md", "html", "htm", "eml", "json", "xml", "log", "bat", "cmd", "ps1", "vbs",
    "vbe", "js", "jse", "hta", "wsf",
];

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
    SuspiciousArchiveEntry {
        entry_name: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedPdfData {
    pub text: Option<String>,
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualFileScanResult {
    pub report: ScanReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_image_data_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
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
        // Watch recursively so archives extracted into subfolders inside Downloads are checked immediately.
        push_unique(downloads, true);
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
    drop(file);

    threats.extend(inspect_zip_spoofed_entries(path));

    Ok(threats)
}

/// Inspects a `.zip` file's Central Directory without decompressing any entries
/// (immune to zip bombs) to detect hidden double-extension or RLO-spoofed files.
#[must_use]
pub fn inspect_zip_spoofed_entries(path: &Path) -> Vec<InstantFileThreat> {
    let is_zip = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if !is_zip {
        return Vec::new();
    }

    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    let file_len = meta.len();
    if !(22..=MAX_ZIP_INSPECT_BYTES).contains(&file_len) {
        return Vec::new();
    }

    let mut sig = [0u8; 4];
    if file.read_exact(&mut sig).is_err() || (&sig != b"PK\x03\x04" && &sig != b"PK\x05\x06") {
        return Vec::new();
    }

    let tail_len_u64 = file_len.min(MAX_ZIP_EOCD_TAIL);
    let Ok(tail_len) = usize::try_from(tail_len_u64) else {
        return Vec::new();
    };
    if tail_len < 22 || file.seek(SeekFrom::Start(file_len - tail_len_u64)).is_err() {
        return Vec::new();
    }
    let mut tail = vec![0u8; tail_len];
    if file.read_exact(&mut tail).is_err() {
        return Vec::new();
    }

    let mut eocd_pos = None;
    for pos in (0..=tail.len() - 22).rev() {
        if &tail[pos..pos + 4] == b"PK\x05\x06" {
            let comment_len = usize::from(u16::from_le_bytes([tail[pos + 20], tail[pos + 21]]));
            if pos + 22 + comment_len == tail.len() {
                eocd_pos = Some(pos);
                break;
            }
        }
    }
    let Some(eocd) = eocd_pos else {
        return Vec::new();
    };

    let cd_size = u32::from_le_bytes([
        tail[eocd + 12],
        tail[eocd + 13],
        tail[eocd + 14],
        tail[eocd + 15],
    ]);
    let cd_offset = u32::from_le_bytes([
        tail[eocd + 16],
        tail[eocd + 17],
        tail[eocd + 18],
        tail[eocd + 19],
    ]);
    if cd_size == 0
        || u64::from(cd_size) > MAX_ZIP_CD_BYTES
        || u64::from(cd_offset).saturating_add(u64::from(cd_size)) > file_len
    {
        return Vec::new();
    }

    let Ok(cd_len) = usize::try_from(cd_size) else {
        return Vec::new();
    };
    if file.seek(SeekFrom::Start(u64::from(cd_offset))).is_err() {
        return Vec::new();
    }
    let mut cd = vec![0u8; cd_len];
    if file.read_exact(&mut cd).is_err() {
        return Vec::new();
    }

    let mut threats = Vec::new();
    let mut cursor = 0usize;
    let mut entries = 0usize;
    while entries < MAX_ZIP_ENTRIES && cursor + 46 <= cd.len() {
        if &cd[cursor..cursor + 4] != b"PK\x01\x02" {
            break;
        }
        entries += 1;

        let name_len = usize::from(u16::from_le_bytes([cd[cursor + 28], cd[cursor + 29]]));
        let extra_len = usize::from(u16::from_le_bytes([cd[cursor + 30], cd[cursor + 31]]));
        let comment_len = usize::from(u16::from_le_bytes([cd[cursor + 32], cd[cursor + 33]]));

        let Some(name_end) = cursor.checked_add(46).and_then(|v| v.checked_add(name_len)) else {
            break;
        };
        if name_end > cd.len() {
            break;
        }
        let Some(next_cursor) = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
        else {
            break;
        };

        let raw_name = String::from_utf8_lossy(&cd[cursor + 46..name_end]);
        if !raw_name.ends_with('/') && !raw_name.ends_with('\\') {
            let entry_name = raw_name.trim().to_owned();
            let leaf = entry_name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(entry_name.as_str());
            if has_unicode_rlo(leaf) {
                threats.push(InstantFileThreat::SuspiciousArchiveEntry {
                    entry_name: bounded_file_name(&entry_name),
                    detail: "chứa ký tự điều khiển ẩn Unicode (RLO) đảo ngược phần mở rộng"
                        .to_owned(),
                });
            } else if let Some((decoy, actual)) = detect_double_extension(leaf) {
                threats.push(InstantFileThreat::SuspiciousArchiveEntry {
                    entry_name: bounded_file_name(&entry_name),
                    detail: format!("đuôi kép giả mạo .{decoy}.{actual}"),
                });
            }
            if threats.len() >= MAX_ZIP_SUSPICIOUS_ENTRIES {
                break;
            }
        }

        if next_cursor > cd.len() {
            break;
        }
        cursor = next_cursor;
    }

    threats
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
            InstantFileThreat::SuspiciousArchiveEntry { entry_name, detail } => format!(
                "Tệp nén chứa tệp ngụy trang nguy hiểm bên trong: \"{entry_name}\" ({detail})."
            ),
        })
        .collect();

    let headline_vi = "Cảnh báo nguy hiểm: Phát hiện tệp giả mạo thực thi".to_owned();
    let explanation_vi = format!(
        "Tệp \"{preview}\" có dấu hiệu ngụy trang thành tài liệu/ảnh nhưng thực chất chứa mã thực thi hoặc ký tự đánh lừa. Không mở tệp này."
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
        agent_findings: Vec::new(),
        applied_skills: Vec::new(),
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

type HistoryStamp = (u64, Option<SystemTime>, u64, Option<SystemTime>);

struct TempSnapshotCleanup(Vec<PathBuf>);

impl Drop for TempSnapshotCleanup {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

fn sibling_with_suffix(path: &Path, suffix: &str) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    Some(path.with_file_name(format!("{name}{suffix}")))
}

#[must_use]
pub fn discover_chromium_history_files_in(roots: &[(PathBuf, bool)]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut push_if_file = |candidate: PathBuf| {
        if candidate.is_file() && !found.iter().any(|existing| existing == &candidate) {
            found.push(candidate);
        }
    };

    for (root, is_multi_profile) in roots {
        if !root.is_dir() {
            continue;
        }
        if *is_multi_profile {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let profile_dir = entry.path();
                if profile_dir.is_dir() {
                    push_if_file(profile_dir.join("History"));
                }
            }
        } else {
            push_if_file(root.join("History"));
        }
    }

    found
}

#[must_use]
pub fn resolve_chromium_history_files() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(local_app) = dirs::data_local_dir() {
        roots.push((
            local_app.join("Google").join("Chrome").join("User Data"),
            true,
        ));
        roots.push((
            local_app.join("Microsoft").join("Edge").join("User Data"),
            true,
        ));
        roots.push((
            local_app.join("CocCoc").join("Browser").join("User Data"),
            true,
        ));
        roots.push((
            local_app
                .join("BraveSoftware")
                .join("Brave-Browser")
                .join("User Data"),
            true,
        ));
        roots.push((local_app.join("Vivaldi").join("User Data"), true));
    }
    if let Some(roaming_app) = dirs::config_dir() {
        roots.push((
            roaming_app.join("Opera Software").join("Opera Stable"),
            false,
        ));
        roots.push((
            roaming_app.join("Opera Software").join("Opera GX Stable"),
            false,
        ));
    }
    discover_chromium_history_files_in(&roots)
}

fn history_change_stamp(history_path: &Path) -> Option<HistoryStamp> {
    let db_meta = fs::metadata(history_path).ok()?;
    let wal_meta = sibling_with_suffix(history_path, "-wal").and_then(|p| fs::metadata(p).ok());
    let (wal_len, wal_mod) = wal_meta.map_or((0, None), |m| (m.len(), m.modified().ok()));
    Some((db_meta.len(), db_meta.modified().ok(), wal_len, wal_mod))
}

pub fn read_chromium_downloads_snapshot(
    history_path: &Path,
    after_id: Option<i64>,
) -> Result<(i64, Vec<PathBuf>), String> {
    if !history_path.is_file() {
        return Err("History file does not exist".to_owned());
    }

    let tmp_db = std::env::temp_dir().join(format!("vergil_dl_snap_{}.db", Uuid::new_v4()));
    let mut cleanup_paths = vec![tmp_db.clone()];
    let tmp_wal = sibling_with_suffix(&tmp_db, "-wal");
    let tmp_shm = sibling_with_suffix(&tmp_db, "-shm");
    if let Some(p) = &tmp_wal {
        cleanup_paths.push(p.clone());
    }
    if let Some(p) = &tmp_shm {
        cleanup_paths.push(p.clone());
    }
    let _cleanup = TempSnapshotCleanup(cleanup_paths);

    fs::copy(history_path, &tmp_db).map_err(|e| format!("Failed copying History snapshot: {e}"))?;
    if let (Some(src_wal), Some(dst_wal)) = (sibling_with_suffix(history_path, "-wal"), &tmp_wal) {
        if src_wal.is_file() {
            let _ = fs::copy(src_wal, dst_wal);
        }
    }
    if let (Some(src_shm), Some(dst_shm)) = (sibling_with_suffix(history_path, "-shm"), &tmp_shm) {
        if src_shm.is_file() {
            let _ = fs::copy(src_shm, dst_shm);
        }
    }

    let conn = Connection::open_with_flags(
        &tmp_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("Failed opening History snapshot: {e}"))?;

    match after_id {
        None => {
            let max_id: i64 = conn
                .query_row("SELECT COALESCE(MAX(id), 0) FROM downloads", [], |r| {
                    r.get(0)
                })
                .map_err(|e| format!("Failed reading downloads baseline: {e}"))?;
            Ok((max_id, Vec::new()))
        }
        Some(prev_id) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, COALESCE(target_path, ''), COALESCE(current_path, '')
                     FROM downloads
                     WHERE state = 1 AND id > ?1
                     ORDER BY id ASC
                     LIMIT 32",
                )
                .map_err(|e| format!("Failed querying downloads snapshot: {e}"))?;
            let rows = stmt
                .query_map(params![prev_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|e| format!("Failed mapping downloads rows: {e}"))?;

            let mut max_id = prev_id;
            let mut paths = Vec::new();
            for row in rows {
                let (id, target_path, current_path) =
                    row.map_err(|e| format!("Failed reading downloads row: {e}"))?;
                if id > max_id {
                    max_id = id;
                }
                let chosen = if target_path.trim().is_empty() {
                    current_path.trim()
                } else {
                    target_path.trim()
                };
                if !chosen.is_empty() {
                    paths.push(PathBuf::from(chosen));
                }
            }
            Ok((max_id, paths))
        }
    }
}

fn spawn_browser_download_watcher(tx: mpsc::Sender<PathBuf>, state: Arc<DesktopRuntimeState>) {
    tauri::async_runtime::spawn(async move {
        let mut tracked: HashMap<PathBuf, (Option<HistoryStamp>, i64)> = HashMap::new();
        let mut last_discovery = Instant::now() - BROWSER_PROFILE_REDISCOVERY_INTERVAL;

        loop {
            if last_discovery.elapsed() >= BROWSER_PROFILE_REDISCOVERY_INTERVAL {
                last_discovery = Instant::now();
                let discovered = tokio::task::spawn_blocking(resolve_chromium_history_files)
                    .await
                    .unwrap_or_default();
                for hist_path in discovered {
                    if tracked.contains_key(&hist_path) {
                        continue;
                    }
                    let probe_path = hist_path.clone();
                    let stamp = history_change_stamp(&hist_path);
                    if let Ok(Ok((max_id, _))) = tokio::task::spawn_blocking(move || {
                        read_chromium_downloads_snapshot(&probe_path, None)
                    })
                    .await
                    {
                        tracked.insert(hist_path, (stamp, max_id));
                    }
                }
            }

            if state.is_protection_enabled() {
                let keys: Vec<PathBuf> = tracked.keys().cloned().collect();
                for hist_path in keys {
                    let Some(&(prev_stamp, prev_id)) = tracked.get(&hist_path) else {
                        continue;
                    };
                    let current_stamp = history_change_stamp(&hist_path);
                    if current_stamp.is_none() || current_stamp == prev_stamp {
                        continue;
                    }
                    let snap_path = hist_path.clone();
                    if let Ok(Ok((new_id, completed_paths))) =
                        tokio::task::spawn_blocking(move || {
                            read_chromium_downloads_snapshot(&snap_path, Some(prev_id))
                        })
                        .await
                    {
                        tracked.insert(hist_path, (current_stamp, new_id.max(prev_id)));
                        for file_path in completed_paths {
                            if file_path.is_file() {
                                let _ = tx.send(file_path).await;
                            }
                        }
                    } else {
                        tracked.insert(hist_path, (current_stamp, prev_id));
                    }
                }
            }

            tokio::time::sleep(BROWSER_DOWNLOAD_POLL_INTERVAL).await;
        }
    });
}

/// Starts the background read-only file guard watching `Downloads`, `Zalo Received Files`,
/// and completed Chromium browser downloads saved anywhere on disk.
/// Detects spoofed double extensions / Unicode RLO / `MZ` magic headers / spoofed `.zip` entries
/// locally in `< 10ms` and extracts PDF text + hidden URI links before sending to `POST /api/v1/scans`.
pub fn spawn_file_guard(app: AppHandle, state: Arc<DesktopRuntimeState>) {
    let watch_dirs = resolve_watch_directories();
    let (tx, mut rx) = mpsc::channel::<PathBuf>(64);
    let browser_dl_tx = tx.clone();

    let mut watcher = if watch_dirs.is_empty() {
        None
    } else {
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
            Ok(w) => Some(w),
            Err(err) => {
                eprintln!("Failed to initialize file_guard watcher: {err}");
                None
            }
        }
    };

    if let Some(w) = watcher.as_mut() {
        for (dir, recursive) in &watch_dirs {
            let mode = if *recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            if let Err(err) = w.watch(dir, mode) {
                eprintln!(
                    "file_guard could not watch directory {}: {err}",
                    dir.display()
                );
            }
        }
    }

    spawn_browser_download_watcher(browser_dl_tx, Arc::clone(&state));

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
                        let _ = crate::scan_client::scan_without_progress(
                            &state_bg,
                            &req,
                            Duration::from_secs(60),
                        )
                        .await;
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
                                "Mã băm tệp trùng khớp danh sách chặn của hệ thống Vergil."
                                    .to_owned()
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
                                    safe_answer_hint_vi: "Không mở tệp đã bị hệ thống Vergil gắn cờ mã độc.".to_owned(),
                                }],
                                agent_findings: Vec::new(),
                                applied_skills: Vec::new(),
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
                if let Ok(report) = post_file_scan(&app_bg, &state_bg, &scan_req).await {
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
    app: &AppHandle,
    state: &DesktopRuntimeState,
    req: &ScanRequest,
) -> Result<ScanReport, String> {
    crate::scan_client::scan_with_progress(app, state, req, Duration::from_secs(60))
        .await
        .map_err(|e| format!("File {e}"))
}

#[must_use]
pub(crate) fn is_supported_image_extension(file_name: &str) -> bool {
    Path::new(file_name.trim().trim_end_matches('.'))
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            SUPPORTED_IMAGE_EXTENSIONS.contains(&lower.as_str())
        })
}

#[must_use]
pub(crate) fn is_direct_executable_extension(file_name: &str) -> bool {
    Path::new(file_name.trim().trim_end_matches('.'))
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            DANGEROUS_EXEC_EXTENSIONS.contains(&lower.as_str())
        })
}

fn is_text_or_script_extension(file_name: &str) -> bool {
    Path::new(file_name.trim().trim_end_matches('.'))
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            TEXT_AND_SCRIPT_EXTENSIONS.contains(&lower.as_str())
        })
}

pub(crate) fn extract_text_file_data(path: &Path) -> Option<ExtractedPdfData> {
    let file_name = path.file_name()?.to_str()?;
    if !is_text_or_script_extension(file_name) {
        return None;
    }

    let mut file = File::open(path).ok()?;
    let mut buf = vec![0u8; MAX_TEXT_SCAN_BYTES];
    let mut total = 0;
    while total < buf.len() {
        let n = file.read(&mut buf[total..]).ok()?;
        if n == 0 {
            break;
        }
        total += n;
    }
    let slice = &buf[..total];
    if slice.contains(&0) {
        return None;
    }

    let raw_text = String::from_utf8_lossy(slice);
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Some(ExtractedPdfData {
            text: None,
            urls: Vec::new(),
        });
    }

    let mut urls = Vec::new();
    let mut seen_urls = HashSet::new();
    if let Some(re) = url_regex() {
        for m in re.find_iter(trimmed) {
            if urls.len() >= MAX_EXTRACTED_URLS {
                break;
            }
            push_valid_url(m.as_str(), &mut urls, &mut seen_urls);
        }
    }

    let bounded = truncate_utf8_bytes(trimmed, MAX_TEXT_LEN);
    Some(ExtractedPdfData {
        text: if bounded.is_empty() {
            None
        } else {
            Some(bounded)
        },
        urls,
    })
}

pub(crate) fn combine_optional_notes(
    user_note: Option<&str>,
    extracted_text: Option<&str>,
) -> Option<String> {
    let note_clean = user_note.map(str::trim).filter(|s| !s.is_empty());
    let text_clean = extracted_text.map(str::trim).filter(|s| !s.is_empty());
    let combined = match (note_clean, text_clean) {
        (Some(n), Some(t)) => format!("Ngữ cảnh người dùng: {n}\n\n{t}"),
        (Some(n), None) => format!("Ngữ cảnh người dùng: {n}"),
        (None, Some(t)) => t.to_owned(),
        (None, None) => return None,
    };
    Some(truncate_utf8_bytes(&combined, MAX_TEXT_LEN))
}

pub(crate) async fn inspect_and_scan_manual_file(
    state: &DesktopRuntimeState,
    path: &Path,
    note: Option<&str>,
) -> Result<ManualFileScanResult, String> {
    if path.is_dir() {
        return Err("Hiện chỉ hỗ trợ kiểm tra từng tệp, chưa hỗ trợ kéo cả thư mục.".to_owned());
    }
    if !path.is_file() {
        return Err("Không tìm thấy tệp hợp lệ trên máy.".to_owned());
    }

    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(bounded_file_name)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Tên tệp không hợp lệ.".to_owned())?;
    let path_str = path.to_string_lossy().into_owned();

    let inspect_start = Instant::now();
    let inspect_path = path.to_path_buf();
    let threats = tokio::task::spawn_blocking(move || inspect_file_instant(&inspect_path))
        .await
        .map_err(|e| format!("Không kiểm tra được tệp: {e}"))??;
    if !threats.is_empty() {
        let latency_ms = u32::try_from(inspect_start.elapsed().as_millis()).unwrap_or(1);
        let report = build_instant_file_threat_report(&file_name, &threats, latency_ms);
        state.record_local_scan(&report);
        state.remember_manual_scanned_file(path);
        return Ok(ManualFileScanResult {
            report,
            preview_image_data_url: None,
            file_path: Some(path_str),
        });
    }

    if is_supported_image_extension(&file_name) {
        let meta = fs::metadata(path).map_err(|e| format!("Không đọc được tệp ảnh: {e}"))?;
        if meta.len() > MAX_MANUAL_IMAGE_BYTES {
            return Err("Ảnh vượt quá giới hạn 20 MB.".to_owned());
        }
        let img_path = path.to_path_buf();
        let bytes = tokio::task::spawn_blocking(move || fs::read(&img_path))
            .await
            .map_err(|e| format!("Lỗi đọc ảnh: {e}"))?
            .map_err(|e| format!("Không đọc được tệp ảnh: {e}"))?;

        let started = Instant::now();
        let decode_bytes = bytes.clone();
        let (qr, encoded) = tokio::task::spawn_blocking(move || {
            let qr = crate::qr_decoder::decode_qr_from_image_bytes(&decode_bytes);
            let encoded = crate::qr_decoder::encode_image_bytes_for_vision(&decode_bytes, 1600);
            (qr, encoded)
        })
        .await
        .map_err(|e| format!("Lỗi xử lý ảnh: {e}"))?;
        let (b64, data_url) = encoded?;

        if let Some(local_block) = crate::qr_decoder::check_qr_urls_local_blacklist(
            &qr.extracted_urls,
            state.local_store().map(Arc::as_ref),
        ) {
            state.record_local_scan(&local_block);
            state.record_local_scan_image(local_block.scan_id, &b64);
            state.remember_manual_scanned_file(path);
            return Ok(ManualFileScanResult {
                report: local_block,
                preview_image_data_url: Some(data_url),
                file_path: Some(path_str),
            });
        }

        let client_latency_ms = u32::try_from(started.elapsed().as_millis()).ok();
        let note_with_qr = combine_optional_notes(note, qr.summary_text.as_deref());
        let req = ScanRequest {
            client_id: Some(state.client_id()),
            channel: ScanChannel::ChatImage,
            input: ScanInput::Chat {
                text: note_with_qr,
                extracted_urls: qr.extracted_urls,
                image_base64: Some(b64.clone()),
                source_app: Some("ManualDropzone".to_owned()),
            },
            client_latency_ms,
        };
        req.validate()
            .map_err(|v| format!("Yêu cầu kiểm tra ảnh không hợp lệ: {v:?}"))?;

        let report =
            crate::scan_client::scan_without_progress(state, &req, Duration::from_secs(60))
                .await
                .map_err(|e| e.to_string())?;
        state.record_local_scan(&report);
        state.record_local_scan_image(report.scan_id, &b64);
        state.remember_manual_scanned_file(path);
        return Ok(ManualFileScanResult {
            report,
            preview_image_data_url: Some(data_url),
            file_path: Some(path_str),
        });
    }

    let hash_path = path.to_path_buf();
    let sha256 = tokio::task::spawn_blocking(move || compute_file_sha256(&hash_path))
        .await
        .ok()
        .flatten();

    let hash_lookup_start = Instant::now();
    if let (Some(store), Some(hash)) = (state.local_store(), sha256.as_deref()) {
        if let Some(entry) = store.lookup_file_hash_threat(hash) {
            if entry.list_kind == ThreatListKind::Blacklist {
                let preview = build_safe_preview(&ScanInput::File {
                    file_name: file_name.clone(),
                    sha256: None,
                    extracted_urls: Vec::new(),
                    extracted_pdf_text: None,
                    is_double_extension: false,
                });
                let reason = entry.reason_vi.unwrap_or_else(|| {
                    "Mã băm tệp trùng khớp danh sách chặn của hệ thống Vergil.".to_owned()
                });
                let latency_ms =
                    u32::try_from(hash_lookup_start.elapsed().as_millis()).unwrap_or(u32::MAX);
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
                        safe_answer_hint_vi: "Không mở tệp đã bị hệ thống Vergil gắn cờ mã độc.".to_owned(),
                    }],
                    agent_findings: Vec::new(),
                    applied_skills: Vec::new(),
                    total_latency_ms: latency_ms,
                };
                state.record_local_scan(&report);
                state.remember_manual_scanned_file(path);
                return Ok(ManualFileScanResult {
                    report,
                    preview_image_data_url: None,
                    file_path: Some(path_str),
                });
            }
        }
    }

    let extract_start = Instant::now();
    let extract_path = path.to_path_buf();
    let extracted = tokio::task::spawn_blocking(move || {
        if is_pdf_file(&extract_path) {
            extract_pdf_data_from_path(&extract_path).ok()
        } else {
            extract_text_file_data(&extract_path)
        }
    })
    .await
    .ok()
    .flatten();

    let (extracted_urls, extracted_text) = match extracted {
        Some(data) => (data.urls, data.text),
        None => (Vec::new(), None),
    };
    let merged_text = combine_optional_notes(note, extracted_text.as_deref());

    if merged_text.is_some() || !extracted_urls.is_empty() {
        let client_latency_ms = u32::try_from(extract_start.elapsed().as_millis()).ok();
        let req = ScanRequest {
            client_id: Some(state.client_id()),
            channel: ScanChannel::FileDownload,
            input: ScanInput::File {
                file_name,
                sha256,
                extracted_urls,
                extracted_pdf_text: merged_text,
                is_double_extension: false,
            },
            client_latency_ms,
        };
        req.validate()
            .map_err(|v| format!("Yêu cầu kiểm tra tệp không hợp lệ: {v:?}"))?;
        let report =
            crate::scan_client::scan_without_progress(state, &req, Duration::from_secs(60))
                .await
                .map_err(|e| e.to_string())?;
        state.record_local_scan(&report);
        state.remember_manual_scanned_file(path);
        return Ok(ManualFileScanResult {
            report,
            preview_image_data_url: None,
            file_path: Some(path_str),
        });
    }

    let latency_ms = u32::try_from(inspect_start.elapsed().as_millis()).unwrap_or(1);
    let preview = build_safe_preview(&ScanInput::File {
        file_name: file_name.clone(),
        sha256: None,
        extracted_urls: Vec::new(),
        extracted_pdf_text: None,
        is_double_extension: false,
    });
    let sha_line = sha256.map_or_else(
        || "Tệp vượt giới hạn băm 25 MB để tính SHA-256 cục bộ.".to_owned(),
        |h| format!("SHA-256: {h}"),
    );

    let report = if is_direct_executable_extension(&file_name) {
        ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id: Uuid::new_v4(),
            created_at: Utc::now(),
            channel: ScanChannel::FileDownload,
            target_preview: preview.clone(),
            risk_level: RiskLevel::Medium,
            risk_score: 58,
            recommended_action: RecommendedAction::ToastWarn,
            headline_vi: format!(
                "Cần thận trọng: {preview} là tệp thực thi / cài đặt"
            ),
            explanation_vi: format!(
                "Tệp \"{preview}\" có phần mở rộng thực thi hoặc kịch bản hệ thống nên tiềm ẩn rủi ro nếu nhận từ nguồn lạ. Vergil chưa phát hiện giả mạo tên hay khớp mã băm chặn sẵn, hãy xác minh rõ nguồn gốc trước khi chạy."
            ),
            reasons_vi: vec![
                "Phần mở rộng thuộc nhóm tệp thực thi / cài đặt trực tiếp.".to_owned(),
                sha_line,
            ],
            verify_questions: vec![
                VerifyQuestion {
                    question_vi: "Bạn có chủ động tải tệp cài đặt này từ trang chủ chính thức không?".to_owned(),
                    safe_answer_hint_vi: "Không chạy tệp .exe, .msi, .apk, .lnk nhận từ tin nhắn lạ hoặc quảng cáo crack.".to_owned(),
                },
                VerifyQuestion {
                    question_vi: "Nếu người quen gửi tệp qua mạng xã hội, bạn đã gọi xác nhận trực tiếp chưa?".to_owned(),
                    safe_answer_hint_vi: "Tài khoản bị chiếm quyền thường gửi tệp giả mạo chứng từ để lây mã độc.".to_owned(),
                },
            ],
            agent_findings: Vec::new(),
            applied_skills: Vec::new(),
            total_latency_ms: latency_ms,
        }
    } else {
        ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id: Uuid::new_v4(),
            created_at: Utc::now(),
            channel: ScanChannel::FileDownload,
            target_preview: preview.clone(),
            risk_level: RiskLevel::Low,
            risk_score: 5,
            recommended_action: RecommendedAction::Allow,
            headline_vi: format!(
                "Kiểm tra sơ bộ an toàn: {preview}"
            ),
            explanation_vi: format!(
                "Tệp \"{preview}\" không có dấu hiệu ngụy trang đuôi kép, ký tự ẩn RLO, mã thực thi giả mạo hay trùng khớp mã băm chặn sẵn. Lưu ý: tệp nhị phân/nén/Office chưa hỗ trợ giải nén phân tích nội dung sâu bên trong."
            ),
            reasons_vi: vec![
                "Đã kiểm tra định dạng tên tệp, header thực thi và mã băm SHA-256 cục bộ.".to_owned(),
                sha_line,
            ],
            verify_questions: Vec::new(),
            agent_findings: Vec::new(),
            applied_skills: Vec::new(),
            total_latency_ms: latency_ms,
        }
    };

    state.record_local_scan(&report);
    state.remember_manual_scanned_file(path);
    Ok(ManualFileScanResult {
        report,
        preview_image_data_url: None,
        file_path: Some(path_str),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        build_instant_file_threat_report, detect_double_extension,
        discover_chromium_history_files_in, extract_pdf_data_from_bytes, extract_text_file_data,
        has_unicode_rlo, inspect_file_instant, is_direct_executable_extension,
        is_ignored_temp_file, is_supported_image_extension, read_chromium_downloads_snapshot,
        truncate_utf8_bytes, InstantFileThreat,
    };
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document, Object, Stream};
    use rusqlite::Connection;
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

    #[test]
    fn extracts_text_and_urls_from_text_and_script_files() {
        let path = temp_test_file(
            "huongdan.txt",
            b"Bam vao https://momo-vn.com/qua?ref=1 de nhan thuong ngay",
        );
        let extracted = extract_text_file_data(&path).expect("text file should be extracted");
        assert!(extracted
            .text
            .as_deref()
            .is_some_and(|t| t.contains("nhan thuong")));
        assert_eq!(extracted.urls, vec!["https://momo-vn.com/qua?ref=1"]);
        let _ = fs::remove_file(&path);
        if let Some(parent) = path.parent() {
            let _ = fs::remove_dir(parent);
        }

        assert!(is_supported_image_extension("HoaDon.WEBP"));
        assert!(!is_supported_image_extension("HoaDon.pdf"));
        assert!(is_direct_executable_extension("setup.exe"));
        assert!(is_direct_executable_extension("app.APK"));
        assert!(!is_direct_executable_extension("readme.txt"));
    }

    fn build_minimal_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in entries {
            let local_offset = u32::try_from(out.len()).expect("zip offset fits u32");
            let name_bytes = name.as_bytes();
            let name_len = u16::try_from(name_bytes.len()).expect("name len fits u16");
            let data_len = u32::try_from(data.len()).expect("data len fits u32");

            // Local file header (30 bytes + name + data)
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // compression (stored)
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unused by CD inspection)
            out.extend_from_slice(&data_len.to_le_bytes());
            out.extend_from_slice(&data_len.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            // Central directory header (46 bytes + name)
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
            cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
            cd.extend_from_slice(&0u16.to_le_bytes()); // flags
            cd.extend_from_slice(&0u16.to_le_bytes()); // method
            cd.extend_from_slice(&0u16.to_le_bytes()); // time
            cd.extend_from_slice(&0u16.to_le_bytes()); // date
            cd.extend_from_slice(&0u32.to_le_bytes()); // crc32
            cd.extend_from_slice(&data_len.to_le_bytes());
            cd.extend_from_slice(&data_len.to_le_bytes());
            cd.extend_from_slice(&name_len.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
            cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
            cd.extend_from_slice(&0u16.to_le_bytes()); // disk number start
            cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_offset = u32::try_from(out.len()).expect("cd offset fits u32");
        let cd_size = u32::try_from(cd.len()).expect("cd size fits u32");
        let count = u16::try_from(entries.len()).expect("entry count fits u16");
        out.extend_from_slice(&cd);

        // End of Central Directory (22 bytes)
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn inspects_zip_central_directory_for_spoofed_entries_without_flagging_clean_zip() {
        let clean_zip = build_minimal_zip(&[("HopDong.pdf", b"safe"), ("readme.txt", b"ok")]);
        let clean_path = temp_test_file("HopDong.zip", &clean_zip);
        let clean_threats = inspect_file_instant(&clean_path).expect("clean zip should inspect");
        assert!(clean_threats.is_empty());
        let _ = fs::remove_file(&clean_path);
        if let Some(p) = clean_path.parent() {
            let _ = fs::remove_dir(p);
        }

        let spoofed_zip = build_minimal_zip(&[
            ("ThuMuc/readme.txt", b"ok"),
            ("ThuMuc/HoaDon_Thang12.pdf.exe", b"decoy"),
        ]);
        let spoofed_path = temp_test_file("HoSo.zip", &spoofed_zip);
        let spoofed_threats =
            inspect_file_instant(&spoofed_path).expect("spoofed zip should inspect");
        assert_eq!(
            spoofed_threats,
            vec![InstantFileThreat::SuspiciousArchiveEntry {
                entry_name: "ThuMuc/HoaDon_Thang12.pdf.exe".to_owned(),
                detail: "đuôi kép giả mạo .pdf.exe".to_owned(),
            }]
        );
        let report = build_instant_file_threat_report("HoSo.zip", &spoofed_threats, 3);
        assert!(report
            .reasons_vi
            .iter()
            .any(|r| r.contains("HoaDon_Thang12.pdf.exe")));

        let _ = fs::remove_file(&spoofed_path);
        if let Some(p) = spoofed_path.parent() {
            let _ = fs::remove_dir(p);
        }
    }

    #[test]
    fn chromium_download_snapshot_baselines_existing_rows_and_emits_only_new_completed_downloads() {
        let root = std::env::temp_dir().join(format!("vergil_dl_watch_test_{}", Uuid::new_v4()));
        let profile_dir = root.join("User Data").join("Default");
        fs::create_dir_all(&profile_dir).expect("create mock browser profile dir");
        let history_path = profile_dir.join("History");

        let conn = Connection::open(&history_path).expect("create mock Chromium History db");
        conn.execute_batch(
            "CREATE TABLE downloads (
                id INTEGER PRIMARY KEY,
                current_path TEXT NOT NULL,
                target_path TEXT NOT NULL,
                state INTEGER NOT NULL
            );",
        )
        .expect("create downloads table");
        conn.execute(
            "INSERT INTO downloads (id, current_path, target_path, state) VALUES (1, 'C:\\Downloads\\old.pdf', 'C:\\Downloads\\old.pdf', 1)",
            [],
        )
        .expect("insert old row");

        let discovered = discover_chromium_history_files_in(&[(root.join("User Data"), true)]);
        assert_eq!(discovered, vec![history_path.clone()]);

        let (base_id, base_paths) =
            read_chromium_downloads_snapshot(&history_path, None).expect("baseline read");
        assert_eq!(base_id, 1);
        assert!(base_paths.is_empty());

        conn.execute(
            "INSERT INTO downloads (id, current_path, target_path, state) VALUES (2, 'D:\\Temp\\Unconfirmed.crdownload', 'D:\\Custom\\pending.pdf', 0)",
            [],
        )
        .expect("insert in-progress row");
        conn.execute(
            "INSERT INTO downloads (id, current_path, target_path, state) VALUES (3, 'D:\\Temp\\Unconfirmed2.crdownload', 'D:\\CustomFolder\\HoaDon.pdf.exe', 1)",
            [],
        )
        .expect("insert completed row");
        drop(conn);

        let (next_id, new_paths) =
            read_chromium_downloads_snapshot(&history_path, Some(base_id)).expect("delta read");
        assert_eq!(next_id, 3);
        assert_eq!(
            new_paths,
            vec![PathBuf::from("D:\\CustomFolder\\HoaDon.pdf.exe")]
        );

        let _ = fs::remove_dir_all(&root);
    }
}
