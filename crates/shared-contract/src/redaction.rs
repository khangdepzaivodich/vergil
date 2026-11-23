use crate::types::ScanInput;
use regex::Regex;
use std::sync::OnceLock;
use url::Url;

const MAX_PREVIEW_CHARS: usize = 160;
const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "key",
    "api_key",
    "apikey",
    "secret",
    "password",
    "passwd",
    "pwd",
    "otp",
    "code",
    "auth",
    "session",
    "sig",
    "signature",
];

fn card_number_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r"\b(?:\d[ -]?){13,19}\b").ok())
        .as_ref()
}

fn otp_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(
            r"(?i)(otp|mã\s*xác\s*thực|mã\s*xác\s*nhận|mã\s*bảo\s*mật|verification\s*code|passcode|pin)([\s:=-]{0,8})(\d{4,8})\b",
        )
        .ok()
    })
    .as_ref()
}

fn bearer_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r"(?i)\b(bearer\s+)([A-Za-z0-9\-._~+/]+=*)").ok())
        .as_ref()
}

/// Redacts payment card numbers, OTP codes near OTP keywords, and bearer tokens
/// before storing previews or emitting telemetry logs.
#[must_use]
pub fn redact_sensitive_text(input: &str) -> String {
    let mut output = input.to_owned();
    if let Some(re) = bearer_regex() {
        output = re.replace_all(&output, "${1}[REDACTED_TOKEN]").into_owned();
    }
    if let Some(re) = otp_regex() {
        output = re
            .replace_all(&output, "${1}${2}[REDACTED_OTP]")
            .into_owned();
    }
    if let Some(re) = card_number_regex() {
        output = re.replace_all(&output, "[REDACTED_CARD]").into_owned();
    }
    output
}

/// Strips credentials and redacts sensitive query parameter values in URLs while keeping
/// host and path intact for scam recognition.
#[must_use]
pub fn redact_url_for_preview(raw: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw) else {
        return truncate_chars(&redact_sensitive_text(raw), MAX_PREVIEW_CHARS);
    };
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);

    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| {
            let key_lower = k.to_ascii_lowercase();
            let is_sensitive = SENSITIVE_QUERY_KEYS
                .iter()
                .any(|s| key_lower == *s || key_lower.ends_with(s));
            if is_sensitive {
                (k.into_owned(), "REDACTED".to_owned())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();

    if pairs.is_empty() {
        parsed.set_query(None);
    } else {
        let mut serializer = parsed.query_pairs_mut();
        serializer.clear();
        for (k, v) in pairs {
            serializer.append_pair(&k, &v);
        }
    }

    truncate_chars(parsed.as_str(), MAX_PREVIEW_CHARS)
}

/// Builds a bounded, PII-redacted preview string suitable for scan history and logs.
#[must_use]
pub fn build_safe_preview(input: &ScanInput) -> String {
    match input {
        ScanInput::Url { url, .. } => redact_url_for_preview(url),
        ScanInput::Chat {
            text,
            extracted_urls,
            image_base64,
            ..
        } => {
            if let Some(t) = text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                truncate_chars(&redact_sensitive_text(t), MAX_PREVIEW_CHARS)
            } else if let Some(first_url) = extracted_urls.first() {
                redact_url_for_preview(first_url)
            } else if image_base64.is_some() {
                "[Ảnh chụp đoạn chat]".to_owned()
            } else {
                "[Nội dung chat trống]".to_owned()
            }
        }
        ScanInput::File { file_name, .. } => {
            truncate_chars(&redact_sensitive_text(file_name.trim()), MAX_PREVIEW_CHARS)
        }
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}
