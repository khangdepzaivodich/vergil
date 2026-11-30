use crate::brands_vn::is_official_domain;
use reqwest::Client;
#[cfg(test)]
use shared_contract::validate_http_url;
use shared_contract::{is_private_or_reserved_ip, validate_public_http_url};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OnceCell, RwLock, Semaphore};
use url::Url;

const DEFAULT_FETCH_TIMEOUT: Duration = Duration::from_millis(750);
const MIN_REMAINING_AFTER_FETCH: Duration = Duration::from_millis(850);
const MIN_FETCH_BUDGET: Duration = Duration::from_millis(120);
const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_HTML_FETCH_BYTES: usize = 48_000;
const MAX_VISIBLE_TEXT_CHARS: usize = 4_000;
const MAX_FORM_SNIPPET_CHARS: usize = 4_000;
const CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_CACHE_ENTRIES: usize = 512;
const MAX_CONCURRENT_FETCHES: usize = 8;

const ALLOWED_FORM_ATTRS: &[&str] = &[
    "action",
    "method",
    "type",
    "name",
    "id",
    "placeholder",
    "autocomplete",
    "maxlength",
    "aria-label",
    "pattern",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedPage {
    pub title: Option<String>,
    pub visible_text: String,
    pub form_html_snippet: Option<String>,
}

#[derive(Debug, Clone)]
struct CachedPage {
    page: Option<FetchedPage>,
    fetched_at: Instant,
}

type InFlightCell = Arc<OnceCell<Option<FetchedPage>>>;

/// SSRF-guarded, single-flight public HTML fetcher shared between `ContentAgent` and
/// `FormVisualAgent` so parallel URL scans trigger at most one bounded HTTP GET per page.
pub struct PageFetcher {
    http: Option<Client>,
    semaphore: Semaphore,
    cache: RwLock<HashMap<String, CachedPage>>,
    in_flight: Mutex<HashMap<String, InFlightCell>>,
    #[cfg(test)]
    allow_loopback: bool,
}

impl Default for PageFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl PageFetcher {
    #[must_use]
    pub fn new() -> Self {
        Self::build(false)
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn new_for_local_wiremock() -> Self {
        Self::build(true)
    }

    fn build(allow_loopback_flag: bool) -> Self {
        #[cfg(not(test))]
        let _ = allow_loopback_flag;

        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(DEFAULT_FETCH_TIMEOUT)
            .user_agent("VergilAntiScam/0.1")
            .build()
            .ok();

        Self {
            http,
            semaphore: Semaphore::new(MAX_CONCURRENT_FETCHES),
            cache: RwLock::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
            #[cfg(test)]
            allow_loopback: allow_loopback_flag,
        }
    }

    pub async fn fetch_public_page(
        &self,
        raw_url: &str,
        deadline_remaining: Duration,
    ) -> Option<FetchedPage> {
        let parsed = self.validate_target_url(raw_url)?;
        let fetch_budget = deadline_remaining
            .saturating_sub(MIN_REMAINING_AFTER_FETCH)
            .min(DEFAULT_FETCH_TIMEOUT);
        if fetch_budget < MIN_FETCH_BUDGET {
            return None;
        }

        let cache_key = normalize_cache_key(&parsed);
        {
            let guard = self.cache.read().await;
            if let Some(entry) = guard.get(&cache_key) {
                if entry.fetched_at.elapsed() < CACHE_TTL {
                    return entry.page.clone();
                }
            }
        }

        let (cell, is_leader) = {
            let mut guard = self.in_flight.lock().await;
            if let Some(existing) = guard.get(&cache_key) {
                (Arc::clone(existing), false)
            } else {
                let created: InFlightCell = Arc::new(OnceCell::new());
                guard.insert(cache_key.clone(), Arc::clone(&created));
                (created, true)
            }
        };

        let result = match tokio::time::timeout(
            fetch_budget.saturating_add(Duration::from_millis(100)),
            cell.get_or_init(|| async { self.execute_fetch(&parsed, fetch_budget).await }),
        )
        .await
        {
            Ok(res) => res.clone(),
            Err(_) => None,
        };

        if is_leader {
            {
                let mut guard = self.in_flight.lock().await;
                guard.remove(&cache_key);
            }
            let mut cache = self.cache.write().await;
            if cache.len() >= MAX_CACHE_ENTRIES {
                cache.retain(|_, v| v.fetched_at.elapsed() < CACHE_TTL);
            }
            cache.insert(
                cache_key,
                CachedPage {
                    page: result.clone(),
                    fetched_at: Instant::now(),
                },
            );
        }

        result
    }

    fn validate_target_url(&self, raw_url: &str) -> Option<Url> {
        #[cfg(test)]
        if self.allow_loopback {
            return validate_http_url(raw_url.trim(), "url").ok();
        }

        let parsed = validate_public_http_url(raw_url.trim(), "url").ok()?;
        if parsed.scheme() == "https"
            && parsed
                .host_str()
                .is_some_and(|host| is_official_domain(host).is_some())
        {
            return None;
        }
        Some(parsed)
    }

    async fn execute_fetch(&self, parsed: &Url, fetch_budget: Duration) -> Option<FetchedPage> {
        let client = self.http.as_ref()?;
        let started = Instant::now();

        let _permit = tokio::time::timeout(fetch_budget, self.semaphore.acquire())
            .await
            .ok()?
            .ok()?;

        if !self
            .verify_resolved_dns_is_public(parsed, fetch_budget.saturating_sub(started.elapsed()))
            .await
        {
            return None;
        }

        let remaining_for_req = fetch_budget.saturating_sub(started.elapsed());
        if remaining_for_req < Duration::from_millis(60) {
            return None;
        }

        let mut resp = tokio::time::timeout(
            remaining_for_req,
            client
                .get(parsed.as_str())
                .header("Accept", "text/html,application/xhtml+xml;q=0.9")
                .send(),
        )
        .await
        .ok()?
        .ok()?;

        if !resp.status().is_success() {
            return None;
        }

        let is_html = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|raw| {
                let mime = raw
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                matches!(mime.as_str(), "text/html" | "application/xhtml+xml")
            });
        if !is_html {
            return None;
        }

        let mut body = Vec::with_capacity(MAX_HTML_FETCH_BYTES.min(16_384));
        while body.len() < MAX_HTML_FETCH_BYTES {
            let chunk_budget = fetch_budget.saturating_sub(started.elapsed());
            if chunk_budget.is_zero() {
                break;
            }
            let chunk_res = tokio::time::timeout(chunk_budget, resp.chunk()).await;
            let Ok(Ok(Some(chunk))) = chunk_res else {
                break;
            };
            let space_left = MAX_HTML_FETCH_BYTES.saturating_sub(body.len());
            let take_len = chunk.len().min(space_left);
            body.extend_from_slice(&chunk[..take_len]);
            if chunk.len() >= space_left {
                break;
            }
        }

        if body.is_empty() {
            return None;
        }

        let html = String::from_utf8_lossy(&body);
        Some(extract_page_signals(&html))
    }

    async fn verify_resolved_dns_is_public(&self, parsed: &Url, remaining: Duration) -> bool {
        #[cfg(test)]
        if self.allow_loopback {
            return true;
        }

        let Some(host) = parsed.host_str() else {
            return false;
        };
        let Some(port) = parsed.port_or_known_default() else {
            return false;
        };

        let lookup_budget = remaining.min(DNS_LOOKUP_TIMEOUT);
        if lookup_budget.is_zero() {
            return false;
        }

        let Ok(Ok(addrs)) =
            tokio::time::timeout(lookup_budget, tokio::net::lookup_host((host, port))).await
        else {
            return false;
        };

        let resolved: Vec<_> = addrs.collect();
        !resolved.is_empty()
            && resolved
                .iter()
                .all(|addr| !is_private_or_reserved_ip(addr.ip()))
    }
}

fn normalize_cache_key(parsed: &Url) -> String {
    let mut normalized = parsed.clone();
    normalized.set_fragment(None);
    normalized.to_string()
}

/// Extracts sanitized page title, bounded visible text, and security-relevant form/input
/// HTML snippet from raw HTML without external parser dependencies.
#[must_use]
pub fn extract_page_signals(raw_html: &str) -> FetchedPage {
    let cleaned = strip_ignored_blocks(raw_html);
    let title = extract_title(&cleaned);
    let form_html_snippet = extract_form_snippet(&cleaned);
    let visible_text = extract_visible_text(&cleaned);

    FetchedPage {
        title,
        visible_text,
        form_html_snippet,
    }
}

fn strip_ignored_blocks(html: &str) -> String {
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len().min(MAX_HTML_FETCH_BYTES));
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if bytes[i..].starts_with(b"<!--") {
                if let Some(end_rel) = find_ascii_subslice(&bytes[i + 4..], b"-->") {
                    i += 4 + end_rel + 3;
                    out.push(' ');
                    continue;
                }
                break;
            }

            if let Some((tag_name, tag_end)) = parse_opening_tag_name(bytes, i) {
                if matches!(tag_name.as_str(), "script" | "style" | "svg" | "noscript") {
                    let close_end = find_closing_tag_end(bytes, tag_end, &tag_name);
                    i = close_end;
                    out.push(' ');
                    continue;
                }
            }
        }

        let ch_end = next_utf8_boundary(html, i);
        out.push_str(&html[i..ch_end]);
        i = ch_end;
    }

    out
}

fn extract_title(cleaned_html: &str) -> Option<String> {
    let bytes = cleaned_html.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some((tag_name, content_start)) = parse_opening_tag_name(bytes, i) {
                if tag_name == "title" {
                    let close_end = find_closing_tag_end(bytes, content_start, "title");
                    let content_end =
                        find_closing_tag_start(bytes, content_start, "title").unwrap_or(close_end);
                    let raw_title = &cleaned_html[content_start..content_end];
                    let plain = collapse_whitespace(&decode_basic_entities(&strip_tags(raw_title)));
                    if plain.is_empty() {
                        return None;
                    }
                    return Some(truncate_chars(&plain, 240));
                }
            }
        }
        i = next_utf8_boundary(cleaned_html, i);
    }
    None
}

fn extract_form_snippet(cleaned_html: &str) -> Option<String> {
    let bytes = cleaned_html.as_bytes();
    let mut i = 0;
    let mut out = String::new();
    let mut has_form_or_input = false;
    let mut form_depth: usize = 0;
    let mut text_tag_depth: usize = 0;

    while i < bytes.len() && out.chars().count() < MAX_FORM_SNIPPET_CHARS {
        if bytes[i] == b'<' {
            if let Some(gt_rel) = bytes[i + 1..].iter().position(|&b| b == b'>') {
                let tag_end = i + 1 + gt_rel + 1;
                let inner = cleaned_html[i + 1..i + 1 + gt_rel].trim();
                let is_closing = inner.starts_with('/');
                let name_raw = inner
                    .trim_start_matches('/')
                    .split(|c: char| c.is_ascii_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();

                if is_closing {
                    if name_raw == "form" && form_depth > 0 {
                        form_depth -= 1;
                        out.push_str("</form>\n");
                    } else if matches!(name_raw.as_str(), "button" | "label" | "select")
                        && text_tag_depth > 0
                    {
                        text_tag_depth -= 1;
                        out.push_str("</");
                        out.push_str(&name_raw);
                        out.push('>');
                        if form_depth == 0 {
                            out.push('\n');
                        }
                    }
                } else {
                    let is_self_closing = inner.ends_with('/');
                    match name_raw.as_str() {
                        "form" => {
                            has_form_or_input = true;
                            if !is_self_closing {
                                form_depth += 1;
                            }
                            out.push_str(&format_sanitized_tag("form", inner, false));
                            out.push('\n');
                        }
                        "input" => {
                            has_form_or_input = true;
                            out.push_str(&format_sanitized_tag("input", inner, true));
                            out.push('\n');
                        }
                        "textarea" | "button" | "label" | "select" => {
                            let close_immediate = is_self_closing || name_raw == "textarea";
                            if !close_immediate {
                                text_tag_depth += 1;
                            }
                            out.push_str(&format_sanitized_tag(&name_raw, inner, is_self_closing));
                            if name_raw == "textarea" && !is_self_closing {
                                out.push_str("</textarea>");
                            }
                            if close_immediate {
                                out.push('\n');
                            }
                        }
                        _ => {}
                    }
                }

                i = tag_end;
                continue;
            }
        }

        if form_depth > 0 || text_tag_depth > 0 {
            let next_tag = bytes[i..]
                .iter()
                .position(|&b| b == b'<')
                .map_or(bytes.len(), |pos| i + pos);
            let segment = collapse_whitespace(&decode_basic_entities(&cleaned_html[i..next_tag]));
            if !segment.is_empty() {
                if !out.is_empty() && !out.ends_with(['\n', '>', ' ']) {
                    out.push(' ');
                }
                out.push_str(&truncate_chars(&segment, 180));
                if form_depth > 0 && text_tag_depth == 0 {
                    out.push('\n');
                }
            }
            i = next_tag;
        } else {
            i = next_utf8_boundary(cleaned_html, i);
        }
    }

    if !has_form_or_input {
        return None;
    }

    let trimmed = out.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(truncate_chars(trimmed, MAX_FORM_SNIPPET_CHARS))
    }
}

fn format_sanitized_tag(tag_name: &str, raw_inner: &str, self_closing: bool) -> String {
    let mut out = String::with_capacity(64);
    out.push('<');
    out.push_str(tag_name);

    let after_name = raw_inner
        .trim_start_matches('/')
        .get(tag_name.len()..)
        .unwrap_or("")
        .trim_end_matches('/')
        .trim();

    for (attr_name, attr_val) in parse_attributes(after_name) {
        if ALLOWED_FORM_ATTRS.contains(&attr_name.as_str()) {
            let clean_val = truncate_chars(
                &collapse_whitespace(&decode_basic_entities(&attr_val)).replace('"', "'"),
                120,
            );
            out.push(' ');
            out.push_str(&attr_name);
            out.push_str("=\"");
            out.push_str(&clean_val);
            out.push('"');
        }
    }

    if self_closing {
        out.push_str(" />");
    } else {
        out.push('>');
    }
    out
}

fn parse_attributes(raw: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i = next_utf8_boundary(raw, i);
        }
        let name = raw[name_start..i].trim().to_ascii_lowercase();

        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            if !name.is_empty() {
                attrs.push((name, String::new()));
            }
            continue;
        }
        i += 1; // '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }

        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i = next_utf8_boundary(raw, i);
            }
            let val = raw[val_start..i].to_owned();
            if i < bytes.len() && bytes[i] == quote {
                i += 1;
            }
            val
        } else {
            let val_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i = next_utf8_boundary(raw, i);
            }
            raw[val_start..i].to_owned()
        };

        if !name.is_empty() {
            attrs.push((name, value));
        }
    }

    attrs
}

fn extract_visible_text(cleaned_html: &str) -> String {
    let stripped = strip_tags(cleaned_html);
    let decoded = decode_basic_entities(&stripped);
    let collapsed = collapse_whitespace(&decoded);
    truncate_chars(&collapsed, MAX_VISIBLE_TEXT_CHARS)
}

fn strip_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_basic_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in input.chars().enumerate() {
        if idx >= max_chars {
            break;
        }
        out.push(ch);
    }
    out
}

fn next_utf8_boundary(s: &str, idx: usize) -> usize {
    s.get(idx..)
        .and_then(|tail| tail.chars().next())
        .map_or(s.len(), |ch| idx + ch.len_utf8())
}

fn find_ascii_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_opening_tag_name(bytes: &[u8], tag_start: usize) -> Option<(String, usize)> {
    let rest = bytes.get(tag_start + 1..)?;
    let gt_rel = rest.iter().position(|&b| b == b'>')?;
    let mut idx = 0;
    while idx < gt_rel && rest[idx].is_ascii_whitespace() {
        idx += 1;
    }
    if idx >= gt_rel || rest[idx] == b'/' || rest[idx] == b'!' || rest[idx] == b'?' {
        return None;
    }
    let name_start = idx;
    while idx < gt_rel && rest[idx].is_ascii_alphanumeric() {
        idx += 1;
    }
    if name_start == idx {
        return None;
    }
    let tag_name = std::str::from_utf8(&rest[name_start..idx])
        .ok()?
        .to_ascii_lowercase();
    Some((tag_name, tag_start + 1 + gt_rel + 1))
}

fn find_closing_tag_start(bytes: &[u8], from: usize, tag_name: &str) -> Option<usize> {
    let tag_bytes = tag_name.as_bytes();
    let mut i = from;
    while i + 2 + tag_bytes.len() <= bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'/' {
            let candidate = &bytes[i + 2..i + 2 + tag_bytes.len()];
            if candidate.eq_ignore_ascii_case(tag_bytes) {
                let after = bytes.get(i + 2 + tag_bytes.len()).copied();
                if matches!(after, Some(b'>' | b' ' | b'\t' | b'\r' | b'\n')) {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn find_closing_tag_end(bytes: &[u8], from: usize, tag_name: &str) -> usize {
    let Some(close_start) = find_closing_tag_start(bytes, from, tag_name) else {
        return bytes.len();
    };
    bytes[close_start..]
        .iter()
        .position(|&b| b == b'>')
        .map_or(bytes.len(), |pos| close_start + pos + 1)
}

#[cfg(test)]
mod tests {
    use super::{extract_page_signals, PageFetcher};
    use crate::content_agent::ContentAgent;
    use crate::form_visual_agent::FormVisualAgent;
    use agent_harness::{
        AgentContext, HarnessConfig, OpenAiCompatConfig, ProviderManager, ScamAgent,
    };
    use serde_json::json;
    use shared_contract::{ScanChannel, ScanInput, ScanRequest};
    use std::sync::Arc;
    use std::time::Duration;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn extract_page_signals_parses_vietnamese_otp_form_and_strips_scripts(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let html = r#"
            <!doctype html>
            <html>
            <head>
                <title>Xác nhận ví MoMo &amp; Hoàn tiền</title>
                <style>.hidden { display: none; }</style>
                <script>alert("ignore this script otp");</script>
            </head>
            <body>
                <div class="banner">Tài khoản sắp bị khóa, vui lòng xác nhận ngay!</div>
                <form action="/steal-otp" method="post" class="big-css-class" data-track="1">
                    <label for="phone">Số điện thoại</label>
                    <input id="phone" name="phone" type="tel" placeholder="Nhập SĐT" />
                    <input id="otp" name="otp" type="password" maxlength="6" placeholder="Nhập mã OTP" />
                    <button type="submit">Xác nhận ngay</button>
                </form>
            </body>
            </html>
        "#;

        let extracted = extract_page_signals(html);
        assert_eq!(
            extracted.title.as_deref(),
            Some("Xác nhận ví MoMo & Hoàn tiền")
        );
        assert!(!extracted.visible_text.contains("ignore this script otp"));
        assert!(!extracted.visible_text.contains("display: none"));
        assert!(extracted
            .visible_text
            .contains("Tài khoản sắp bị khóa, vui lòng xác nhận ngay!"));

        let snippet = extracted
            .form_html_snippet
            .ok_or("OTP form snippet should be extracted")?;
        assert!(snippet.contains("<form action=\"/steal-otp\" method=\"post\">"));
        assert!(!snippet.contains("big-css-class"));
        assert!(!snippet.contains("data-track"));
        assert!(snippet.contains("type=\"password\""));
        assert!(snippet.contains("placeholder=\"Nhập mã OTP\""));
        assert!(snippet.contains("<button type=\"submit\">Xác nhận ngay</button>"));
        Ok(())
    }

    #[test]
    fn extract_page_signals_returns_none_form_for_plain_article() {
        let html = r#"
            <html>
            <head><title>Tin công nghệ buổi sáng</title></head>
            <body>
                <article>
                    <h1>Hướng dẫn bảo mật tài khoản</h1>
                    <p>Người dùng nên bật xác thực hai lớp cho ví điện tử.</p>
                </article>
            </body>
            </html>
        "#;

        let extracted = extract_page_signals(html);
        assert_eq!(extracted.title.as_deref(), Some("Tin công nghệ buổi sáng"));
        assert!(extracted
            .visible_text
            .contains("Người dùng nên bật xác thực hai lớp"));
        assert_eq!(extracted.form_html_snippet, None);
    }

    #[tokio::test]
    async fn rejects_ssrf_private_and_loopback_urls_in_default_mode() {
        let fetcher = PageFetcher::new();
        let budget = Duration::from_secs(2);

        for blocked_url in [
            "http://127.0.0.1/admin",
            "http://localhost:8080/health",
            "http://169.254.169.254/latest/meta-data",
            "http://10.0.0.1/internal",
            "https://momo.vn/login",
        ] {
            assert_eq!(
                fetcher.fetch_public_page(blocked_url, budget).await,
                None,
                "expected {blocked_url} to be skipped/blocked"
            );
        }
    }

    #[tokio::test]
    async fn wiremock_blocks_redirects_non_html_and_truncates_large_body(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/redirect"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", format!("{}/target", server.uri())),
            )
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/target"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<html>ok</html>"))
            .expect(0)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/doc.pdf"))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(b"%PDF-1.4".to_vec(), "application/pdf"),
            )
            .expect(1)
            .mount(&server)
            .await;

        let large_html = format!(
            "<html><head><title>Large Page</title></head><body><p>{}</p></body></html>",
            "a ".repeat(40_000)
        );
        Mock::given(method("GET"))
            .and(path("/huge"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(large_html.into_bytes(), "text/html; charset=utf-8"),
            )
            .expect(1)
            .mount(&server)
            .await;

        let fetcher = PageFetcher::new_for_local_wiremock();
        let budget = Duration::from_secs(3);

        assert_eq!(
            fetcher
                .fetch_public_page(&format!("{}/redirect", server.uri()), budget)
                .await,
            None
        );
        assert_eq!(
            fetcher
                .fetch_public_page(&format!("{}/doc.pdf", server.uri()), budget)
                .await,
            None
        );

        let huge = fetcher
            .fetch_public_page(&format!("{}/huge", server.uri()), budget)
            .await
            .ok_or("large HTML should still succeed with truncation")?;
        assert_eq!(huge.title.as_deref(), Some("Large Page"));
        assert!(huge.visible_text.chars().count() <= 4_000);
        Ok(())
    }

    #[tokio::test]
    async fn wiremock_single_flight_coalesces_content_and_form_agents(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let page_server = MockServer::start().await;
        let llm_server = MockServer::start().await;

        let phishing_html = r#"
            <html>
            <head><title>Cổng xác nhận nhận thưởng</title></head>
            <body>
                <p>Chúc mừng bạn trúng thưởng, hãy nhập mật khẩu và OTP ngay trong 5 phút!</p>
                <form action="/claim" method="post">
                    <input type="password" name="otp" placeholder="Nhập mã OTP 6 số" />
                    <button type="submit">Nhận thưởng</button>
                </form>
            </body>
            </html>
        "#;
        Mock::given(method("GET"))
            .and(path("/otp-login"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(
                phishing_html.as_bytes().to_vec(),
                "text/html; charset=utf-8",
            ))
            .expect(1)
            .mount(&page_server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "choices": [{
                    "message": {
                        "content": json!({
                            "score": 88,
                            "confidence": 0.94,
                            "signals": ["OTP_FORM_FIELD"],
                            "summaryVi": "Phát hiện biểu mẫu yêu cầu nhập mã OTP đáng ngờ."
                        }).to_string()
                    }
                }]
            })))
            .expect(2)
            .mount(&llm_server)
            .await;

        let cfg = HarnessConfig {
            openai_compat: OpenAiCompatConfig {
                base_url: format!("{}/v1", llm_server.uri()),
                api_key: "test-key".to_owned(),
                model: "test-model".to_owned(),
                vision_model: Some("test-vision".to_owned()),
                use_json_schema_format: false,
            },
            ..HarnessConfig::default()
        };
        let providers = Arc::new(ProviderManager::new(cfg)?);
        let shared_fetcher = Arc::new(PageFetcher::new_for_local_wiremock());

        let content_agent = ContentAgent::with_page_fetcher(
            Arc::clone(&providers),
            Some(Arc::clone(&shared_fetcher)),
        );
        let form_agent =
            FormVisualAgent::with_page_fetcher(Arc::clone(&providers), Some(shared_fetcher));

        let url = format!("{}/otp-login", page_server.uri());
        let req = ScanRequest {
            client_id: None,
            channel: ScanChannel::WebUrl,
            input: ScanInput::Url {
                url: url.clone(),
                page_title: None,
                html_snippet: None,
                extracted_text: None,
                screenshot_base64: None,
                active_remote_tools: Vec::new(),
            },
            client_latency_ms: None,
        };
        let ctx = AgentContext {
            request: &req,
            sanitized_preview: &url,
            deadline_remaining: Duration::from_secs(3),
        };

        let (content_res, form_res) =
            tokio::join!(content_agent.analyze(&ctx), form_agent.analyze(&ctx));
        let content_finding = content_res?;
        let form_finding = form_res?;

        assert!(content_finding.score >= 80);
        assert!(form_finding.score >= 80);
        assert!(form_finding.signals.iter().any(|s| s == "OTP_FORM_FIELD"));
        Ok(())
    }
}
