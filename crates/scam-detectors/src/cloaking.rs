use reqwest::Client;
use shared_contract::validate_public_http_url;
use std::collections::HashSet;
use std::time::Duration;

const CLOAKING_FETCH_TIMEOUT: Duration = Duration::from_millis(650);
const MAX_FETCH_BYTES: usize = 32_768;

#[derive(Debug, Clone, PartialEq)]
pub struct CloakingReport {
    pub suspected: bool,
    pub overlap_ratio: f64,
    pub reason_vi: String,
}

/// SSRF-guarded cloaking detector (`US-09`): safely fetches a public URL with redirects disabled
/// and compares visible tokens against the text observed on the user's browser.
pub async fn check_cloaking(
    client: &Client,
    raw_url: &str,
    client_visible_text: &str,
) -> Option<CloakingReport> {
    if client_visible_text.trim().len() < 40 {
        return None;
    }
    validate_public_http_url(raw_url, "url").ok()?;

    let resp = tokio::time::timeout(
        CLOAKING_FETCH_TIMEOUT,
        client
            .get(raw_url)
            .header("User-Agent", "Mozilla/5.0 (compatible; VergilAuditBot/1.0)")
            .send(),
    )
    .await
    .ok()?
    .ok()?;

    if resp.status().is_redirection() {
        return Some(CloakingReport {
            suspected: true,
            overlap_ratio: 0.0,
            reason_vi: "Trang web chuyển hướng khác biệt giữa trình duyệt người dùng và bộ kiểm tra (nghi cloaking)."
                .to_owned(),
        });
    }

    let bytes = tokio::time::timeout(CLOAKING_FETCH_TIMEOUT, resp.bytes())
        .await
        .ok()?
        .ok()?;
    let slice = &bytes[..bytes.len().min(MAX_FETCH_BYTES)];
    let server_text = strip_html_tags(&String::from_utf8_lossy(slice));

    Some(compare_client_and_server_text(
        client_visible_text,
        &server_text,
    ))
}

#[must_use]
pub fn compare_client_and_server_text(client_text: &str, server_text: &str) -> CloakingReport {
    let client_tokens = tokenize(client_text);
    let server_tokens = tokenize(server_text);
    if client_tokens.len() < 6 {
        return CloakingReport {
            suspected: false,
            overlap_ratio: 1.0,
            reason_vi: "Không đủ văn bản để đánh giá cloaking.".to_owned(),
        };
    }

    let intersection = client_tokens.intersection(&server_tokens).count();
    let denom = client_tokens.len().max(1);
    #[allow(clippy::cast_precision_loss)]
    let overlap_ratio = intersection as f64 / denom as f64;
    let suspected = overlap_ratio < 0.15;

    let reason_vi = if suspected {
        "Nội dung hiển thị trên trình duyệt khác biệt rõ rệt so với phản hồi máy chủ (nghi kỹ thuật che giấu cloaking)."
            .to_owned()
    } else {
        "Nội dung nhất quán giữa trình duyệt và máy chủ.".to_owned()
    };

    CloakingReport {
        suspected,
        overlap_ratio,
        reason_vi,
    }
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn tokenize(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 3)
        .collect()
}
