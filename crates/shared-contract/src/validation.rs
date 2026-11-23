use crate::error::FieldViolation;
use crate::types::{
    FeedbackRequest, PaginationQuery, ScanHistoryQuery, ScanInput, ScanRequest, ThreatSyncQuery,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

pub const MAX_URL_LEN: usize = 2048;
pub const MAX_TEXT_LEN: usize = 20_000;
pub const MAX_HTML_SNIPPET_LEN: usize = 30_000;
pub const MAX_BASE64_LEN: usize = 7_000_000;
pub const MAX_EXTRACTED_URLS: usize = 20;
pub const MAX_NOTE_LEN: usize = 1000;
pub const DEFAULT_PAGE_SIZE: u32 = 20;
pub const MAX_PAGE_SIZE: u32 = 100;

/// Validates an external HTTP(S) URL at the API boundary without blocking private IPs
/// (useful when recording user-facing input before outbound fetch checks).
pub fn validate_http_url(raw: &str, field: &str) -> Result<Url, FieldViolation> {
    if raw.trim().is_empty() {
        return Err(FieldViolation::new(
            field,
            "REQUIRED",
            "URL must not be empty",
        ));
    }
    if raw.len() > MAX_URL_LEN {
        return Err(FieldViolation::new(
            field,
            "MAX_LENGTH_EXCEEDED",
            format!("URL length must not exceed {MAX_URL_LEN} bytes"),
        ));
    }
    let parsed = Url::parse(raw)
        .map_err(|_| FieldViolation::new(field, "INVALID_URL", "URL could not be parsed"))?;

    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(FieldViolation::new(
            field,
            "INVALID_URL_SCHEME",
            "URL must use http or https scheme",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(FieldViolation::new(
            field,
            "URL_CREDENTIALS_FORBIDDEN",
            "URL must not embed username or password credentials",
        ));
    }
    if parsed.host().is_none() {
        return Err(FieldViolation::new(
            field,
            "MISSING_HOST",
            "URL must specify a host",
        ));
    }
    Ok(parsed)
}

/// Strict SSRF guard for any server-side outbound HTTP fetch.
/// Rejects loopback, private RFC1918, link-local (including cloud metadata 169.254.169.254),
/// CGNAT, unique-local IPv6, IPv4-mapped private IPv6, and local-only hostnames.
pub fn validate_public_http_url(raw: &str, field: &str) -> Result<Url, FieldViolation> {
    let parsed = validate_http_url(raw, field)?;
    match parsed.host() {
        Some(Host::Domain(domain)) => {
            let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
            if normalized == "localhost"
                || normalized.ends_with(".localhost")
                || normalized.ends_with(".local")
                || normalized.ends_with(".internal")
                || normalized.ends_with(".home.arpa")
            {
                return Err(FieldViolation::new(
                    field,
                    "SSRF_BLOCKED_HOST",
                    "Local or internal hostnames are not permitted",
                ));
            }
        }
        Some(Host::Ipv4(v4)) => {
            if is_private_or_reserved_ip(IpAddr::V4(v4)) {
                return Err(FieldViolation::new(
                    field,
                    "SSRF_BLOCKED_IP",
                    "Private, loopback, or reserved IP addresses are not permitted",
                ));
            }
        }
        Some(Host::Ipv6(v6)) => {
            if is_private_or_reserved_ip(IpAddr::V6(v6)) {
                return Err(FieldViolation::new(
                    field,
                    "SSRF_BLOCKED_IP",
                    "Private, loopback, or reserved IP addresses are not permitted",
                ));
            }
        }
        None => {
            return Err(FieldViolation::new(
                field,
                "MISSING_HOST",
                "URL must specify a host",
            ));
        }
    }
    Ok(parsed)
}

#[must_use]
pub fn is_private_or_reserved_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_or_reserved_v4(v4),
        IpAddr::V6(v6) => is_private_or_reserved_v6(v6),
    }
}

fn is_private_or_reserved_v4(v4: Ipv4Addr) -> bool {
    let octets = v4.octets();
    let is_cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    let is_this_network = octets[0] == 0;
    let is_benchmark = octets[0] == 198 && (18..=19).contains(&octets[1]);
    v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_documentation()
        || v4.is_multicast()
        || v4.is_unspecified()
        || is_cgnat
        || is_this_network
        || is_benchmark
}

fn is_private_or_reserved_v6(v6: Ipv6Addr) -> bool {
    if let Some(mapped_v4) = v6.to_ipv4_mapped() {
        return is_private_or_reserved_v4(mapped_v4);
    }
    let seg0 = v6.segments()[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || is_unique_local || is_link_local
}

impl ScanRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        match &self.input {
            ScanInput::Url {
                url,
                page_title,
                html_snippet,
                extracted_text,
                screenshot_base64,
                active_remote_tools,
            } => {
                if let Err(err) = validate_http_url(url, "input.url") {
                    violations.push(err);
                }
                if let Some(title) = page_title {
                    if title.chars().count() > 512 {
                        violations.push(FieldViolation::new(
                            "input.pageTitle",
                            "MAX_LENGTH_EXCEEDED",
                            "pageTitle must not exceed 512 characters",
                        ));
                    }
                }
                check_optional_len(
                    html_snippet.as_deref(),
                    MAX_HTML_SNIPPET_LEN,
                    "input.htmlSnippet",
                    &mut violations,
                );
                check_optional_len(
                    extracted_text.as_deref(),
                    MAX_TEXT_LEN,
                    "input.extractedText",
                    &mut violations,
                );
                check_optional_len(
                    screenshot_base64.as_deref(),
                    MAX_BASE64_LEN,
                    "input.screenshotBase64",
                    &mut violations,
                );
                if active_remote_tools.len() > 20 {
                    violations.push(FieldViolation::new(
                        "input.activeRemoteTools",
                        "MAX_ITEMS_EXCEEDED",
                        "activeRemoteTools must not exceed 20 items",
                    ));
                }
            }
            ScanInput::Chat {
                text,
                extracted_urls,
                image_base64,
                source_app,
            } => {
                let has_text = text.as_deref().is_some_and(|s| !s.trim().is_empty());
                let has_image = image_base64
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
                let has_urls = !extracted_urls.is_empty();
                if !has_text && !has_image && !has_urls {
                    violations.push(FieldViolation::new(
                        "input",
                        "EMPTY_CHAT_INPUT",
                        "Chat scan requires at least one of text, extractedUrls, or imageBase64",
                    ));
                }
                check_optional_len(text.as_deref(), MAX_TEXT_LEN, "input.text", &mut violations);
                check_optional_len(
                    image_base64.as_deref(),
                    MAX_BASE64_LEN,
                    "input.imageBase64",
                    &mut violations,
                );
                if let Some(app) = source_app {
                    if app.chars().count() > 128 {
                        violations.push(FieldViolation::new(
                            "input.sourceApp",
                            "MAX_LENGTH_EXCEEDED",
                            "sourceApp must not exceed 128 characters",
                        ));
                    }
                }
                validate_url_list(extracted_urls, "input.extractedUrls", &mut violations);
            }
            ScanInput::File {
                file_name,
                sha256,
                extracted_urls,
                extracted_pdf_text,
                is_double_extension: _,
            } => {
                if file_name.trim().is_empty() {
                    violations.push(FieldViolation::new(
                        "input.fileName",
                        "REQUIRED",
                        "fileName must not be empty",
                    ));
                } else if file_name.chars().count() > 255 {
                    violations.push(FieldViolation::new(
                        "input.fileName",
                        "MAX_LENGTH_EXCEEDED",
                        "fileName must not exceed 255 characters",
                    ));
                }
                if let Some(hash) = sha256 {
                    let valid_sha256 =
                        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
                    if !valid_sha256 {
                        violations.push(FieldViolation::new(
                            "input.sha256",
                            "INVALID_SHA256",
                            "sha256 must be a 64-character hexadecimal string",
                        ));
                    }
                }
                check_optional_len(
                    extracted_pdf_text.as_deref(),
                    MAX_TEXT_LEN,
                    "input.extractedPdfText",
                    &mut violations,
                );
                validate_url_list(extracted_urls, "input.extractedUrls", &mut violations);
            }
        }

        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

impl FeedbackRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        if let Some(note) = &self.note {
            if note.chars().count() > MAX_NOTE_LEN {
                violations.push(FieldViolation::new(
                    "note",
                    "MAX_LENGTH_EXCEEDED",
                    format!("note must not exceed {MAX_NOTE_LEN} characters"),
                ));
            }
        }
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

impl PaginationQuery {
    pub fn validate(&self) -> Result<(u32, u32), Vec<FieldViolation>> {
        validate_pagination_bounds(self.page, self.page_size)
    }
}

impl ScanHistoryQuery {
    pub fn validate(&self) -> Result<(u32, u32), Vec<FieldViolation>> {
        validate_pagination_bounds(self.page, self.page_size)
    }
}

impl ThreatSyncQuery {
    pub fn validate(&self) -> Result<(u32, u32), Vec<FieldViolation>> {
        validate_pagination_bounds(self.page, self.page_size)
    }
}

fn validate_pagination_bounds(
    page: Option<u32>,
    page_size: Option<u32>,
) -> Result<(u32, u32), Vec<FieldViolation>> {
    let mut violations = Vec::new();
    let resolved_page = page.unwrap_or(1);
    let resolved_size = page_size.unwrap_or(DEFAULT_PAGE_SIZE);
    if resolved_page < 1 {
        violations.push(FieldViolation::new(
            "page",
            "OUT_OF_RANGE",
            "page must be >= 1",
        ));
    }
    if !(1..=MAX_PAGE_SIZE).contains(&resolved_size) {
        violations.push(FieldViolation::new(
            "pageSize",
            "OUT_OF_RANGE",
            format!("pageSize must be between 1 and {MAX_PAGE_SIZE}"),
        ));
    }
    if violations.is_empty() {
        Ok((resolved_page, resolved_size))
    } else {
        Err(violations)
    }
}

fn check_optional_len(
    value: Option<&str>,
    max_len: usize,
    field: &str,
    violations: &mut Vec<FieldViolation>,
) {
    if let Some(s) = value {
        if s.len() > max_len {
            violations.push(FieldViolation::new(
                field,
                "MAX_LENGTH_EXCEEDED",
                format!("{field} must not exceed {max_len} bytes"),
            ));
        }
    }
}

fn validate_url_list(urls: &[String], field: &str, violations: &mut Vec<FieldViolation>) {
    if urls.len() > MAX_EXTRACTED_URLS {
        violations.push(FieldViolation::new(
            field,
            "MAX_ITEMS_EXCEEDED",
            format!("{field} must not exceed {MAX_EXTRACTED_URLS} items"),
        ));
        return;
    }
    for (idx, item) in urls.iter().enumerate() {
        if let Err(err) = validate_http_url(item, &format!("{field}[{idx}]")) {
            violations.push(err);
        }
    }
}
