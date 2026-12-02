use crate::brands_vn::is_official_domain;
use crate::page_fetcher::extract_page_signals;
use reqwest::Client;
use shared_contract::validate_public_http_url;
use std::collections::HashSet;
use std::time::Duration;
use url::Url;

const CLOAKING_FETCH_TIMEOUT: Duration = Duration::from_millis(650);
const MAX_FETCH_BYTES: usize = 65_536;
const BOT_USER_AGENT: &str =
    "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
const ACCEPT_LANGUAGE: &str = "vi-VN,vi;q=0.9,en;q=0.8";
const MIN_COMPARISON_TOKENS: usize = 8;

const TRUSTED_SSO_HOSTS: &[&str] = &[
    "accounts.google.com",
    "login.microsoftonline.com",
    "login.live.com",
    "appleid.apple.com",
    "id.apple.com",
    "auth0.com",
    "okta.com",
    "github.com",
    "sso.vietnam.gov.vn",
    "dangnhap.dichvucong.gov.vn",
    "cloudflareaccess.com",
];

const INTERSTITIAL_MARKERS: &[&str] = &[
    "just a moment",
    "checking your browser",
    "enable javascript",
    "you need to enable javascript",
    "javascript is disabled",
    "verify you are human",
    "attention required",
    "cf-browser-verification",
    "ddos protection by",
    "please enable cookies",
    "access denied",
    "captcha",
    "turnstile",
    "please wait while we redirect",
];

const SENSITIVE_FORM_CUES: &[&str] = &[
    "otp",
    "mật khẩu",
    "mat khau",
    "password",
    "cvv",
    "số thẻ",
    "so the",
    "pin",
    "nạp tiền",
    "nap tien",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloakingKind {
    None,
    ClientServerMismatch,
    CrossDomainRedirect,
    HiddenSensitiveForm,
    DualUaDivergence,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CloakingReport {
    pub kind: CloakingKind,
    pub suspected: bool,
    pub overlap_ratio: f64,
    pub reason_vi: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProbeOutcome {
    Redirect {
        trusted: bool,
    },
    Html {
        title: Option<String>,
        visible_text: String,
        has_form: bool,
    },
    OtherStatus(u16),
    Failed,
}

#[must_use]
pub fn is_same_site_redirect(request_url: &str, location_header: &str) -> bool {
    let Ok(base) = Url::parse(request_url) else {
        return false;
    };
    let Ok(target) = base.join(location_header.trim()) else {
        return false;
    };
    let Some(base_host) = normalized_host(&base) else {
        return false;
    };
    let Some(target_host) = normalized_host(&target) else {
        return false;
    };

    host_or_subdomain(&base_host, &target_host) || host_or_subdomain(&target_host, &base_host)
}

#[must_use]
pub fn is_trusted_sso_or_official_redirect(request_url: &str, location_header: &str) -> bool {
    if is_same_site_redirect(request_url, location_header) {
        return true;
    }

    let Ok(base) = Url::parse(request_url) else {
        return false;
    };
    let Ok(target) = base.join(location_header.trim()) else {
        return false;
    };
    let Some(target_host) = normalized_host(&target) else {
        return false;
    };

    if is_official_domain(&target_host).is_some() {
        return true;
    }

    TRUSTED_SSO_HOSTS
        .iter()
        .any(|sso| host_or_subdomain(&target_host, sso))
}

#[must_use]
pub fn is_benign_interstitial_or_shell(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    INTERSTITIAL_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

#[must_use]
pub fn titles_or_brand_overlap(
    client_title: Option<&str>,
    server_title: Option<&str>,
    host: &str,
) -> bool {
    let server_norm = server_title
        .map(normalize_alnum_compact)
        .unwrap_or_default();
    if server_norm.is_empty() {
        return false;
    }
    let client_norm = client_title
        .map(normalize_alnum_compact)
        .unwrap_or_default();

    let stem = extract_host_brand_stem(host);
    if !stem.is_empty() {
        if client_norm.is_empty() && server_norm.contains(&stem) {
            return true;
        }
        if client_norm.contains(&stem) && server_norm.contains(&stem) {
            return true;
        }
    }

    let Some((c_title, s_title)) = client_title.zip(server_title) else {
        return false;
    };
    let c_tokens: HashSet<String> = tokenize(c_title)
        .into_iter()
        .filter(|t| t.chars().count() >= 4)
        .collect();
    let s_tokens: HashSet<String> = tokenize(s_title)
        .into_iter()
        .filter(|t| t.chars().count() >= 4)
        .collect();

    c_tokens.intersection(&s_tokens).next().is_some()
}

#[must_use]
pub fn client_snippet_has_sensitive_form(html_snippet: Option<&str>) -> bool {
    let Some(raw) = html_snippet.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = raw.to_lowercase();
    if lower.contains("type=\"password\"") || lower.contains("type='password'") {
        return true;
    }
    lower.contains("<input") && SENSITIVE_FORM_CUES.iter().any(|cue| lower.contains(cue))
}

/// SSRF-guarded cloaking detector (`US-09`): runs parallel Dual-UA (`Googlebot` vs `Chrome`)
/// checks with redirects disabled, WAF/JS-shell exclusions, and client-server comparison.
pub async fn check_cloaking(
    client: &Client,
    raw_url: &str,
    client_visible_text: &str,
    client_page_title: Option<&str>,
    client_html_snippet: Option<&str>,
) -> Option<CloakingReport> {
    check_cloaking_inner(
        client,
        raw_url,
        client_visible_text,
        client_page_title,
        client_html_snippet,
        false,
    )
    .await
}

async fn check_cloaking_inner(
    client: &Client,
    raw_url: &str,
    client_visible_text: &str,
    client_page_title: Option<&str>,
    client_html_snippet: Option<&str>,
    allow_loopback: bool,
) -> Option<CloakingReport> {
    if client_visible_text.trim().len() < 40 {
        return None;
    }

    #[cfg(not(test))]
    let _ = allow_loopback;

    #[cfg(test)]
    if allow_loopback {
        shared_contract::validate_http_url(raw_url, "url").ok()?;
    } else {
        validate_public_http_url(raw_url, "url").ok()?;
    }

    #[cfg(not(test))]
    validate_public_http_url(raw_url, "url").ok()?;

    let host = Url::parse(raw_url)
        .ok()
        .and_then(|u| normalized_host(&u))
        .unwrap_or_default();

    let (bot_outcome, browser_outcome) = tokio::join!(
        fetch_probe(client, raw_url, BOT_USER_AGENT),
        fetch_probe(client, raw_url, BROWSER_USER_AGENT),
    );

    evaluate_dual_ua_probes(
        &host,
        client_visible_text,
        client_page_title,
        client_html_snippet,
        bot_outcome,
        browser_outcome,
    )
}

async fn fetch_probe(client: &Client, raw_url: &str, user_agent: &str) -> ProbeOutcome {
    let Ok(Ok(resp)) = tokio::time::timeout(
        CLOAKING_FETCH_TIMEOUT,
        client
            .get(raw_url)
            .header(reqwest::header::USER_AGENT, user_agent)
            .header(
                reqwest::header::ACCEPT,
                "text/html,application/xhtml+xml;q=0.9",
            )
            .header(reqwest::header::ACCEPT_LANGUAGE, ACCEPT_LANGUAGE)
            .send(),
    )
    .await
    else {
        return ProbeOutcome::Failed;
    };

    if resp.status().is_redirection() {
        let trusted = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|val| val.to_str().ok())
            .is_some_and(|loc| is_trusted_sso_or_official_redirect(raw_url, loc));
        return ProbeOutcome::Redirect { trusted };
    }

    if !resp.status().is_success() {
        return ProbeOutcome::OtherStatus(resp.status().as_u16());
    }

    let Ok(Ok(bytes)) = tokio::time::timeout(CLOAKING_FETCH_TIMEOUT, resp.bytes()).await else {
        return ProbeOutcome::Failed;
    };

    let slice = &bytes[..bytes.len().min(MAX_FETCH_BYTES)];
    let signals = extract_page_signals(&String::from_utf8_lossy(slice));
    ProbeOutcome::Html {
        title: signals.title,
        visible_text: signals.visible_text,
        has_form: signals.form_html_snippet.is_some(),
    }
}

fn evaluate_dual_ua_probes(
    host: &str,
    client_visible_text: &str,
    client_page_title: Option<&str>,
    client_html_snippet: Option<&str>,
    bot_outcome: ProbeOutcome,
    browser_outcome: ProbeOutcome,
) -> Option<CloakingReport> {
    // 1. Bot sees benign/error page while Browser UA redirects to untrusted third-party domain
    if let (
        ProbeOutcome::Html { .. } | ProbeOutcome::OtherStatus(403 | 404),
        ProbeOutcome::Redirect { trusted: false },
    ) = (&bot_outcome, &browser_outcome)
    {
        if match &bot_outcome {
            ProbeOutcome::Html { visible_text, .. } => {
                !is_benign_interstitial_or_shell(visible_text)
            }
            _ => true,
        } {
            return Some(CloakingReport {
                kind: CloakingKind::DualUaDivergence,
                suspected: true,
                overlap_ratio: 0.0,
                reason_vi: "Máy chủ chuyển hướng trình duyệt người dùng sang tên miền lạ trong khi trả nội dung khác cho công cụ kiểm duyệt (dấu hiệu cloaking rõ rệt)."
                    .to_owned(),
            });
        }
    }

    // 2. Both Bot UA and Browser UA return HTML — compare them directly for cloaking evasion
    if let (
        ProbeOutcome::Html {
            title: bot_title,
            visible_text: bot_text,
            ..
        },
        ProbeOutcome::Html {
            title: browser_title,
            visible_text: browser_text,
            ..
        },
    ) = (&bot_outcome, &browser_outcome)
    {
        if !is_benign_interstitial_or_shell(bot_text)
            && !is_benign_interstitial_or_shell(browser_text)
        {
            let bot_vs_browser = compare_client_and_server_text(browser_text, bot_text);
            let same_brand_title =
                titles_or_brand_overlap(browser_title.as_deref(), bot_title.as_deref(), host);
            if bot_vs_browser.suspected && !same_brand_title {
                return Some(CloakingReport {
                    kind: CloakingKind::DualUaDivergence,
                    suspected: true,
                    overlap_ratio: bot_vs_browser.overlap_ratio,
                    reason_vi: "Máy chủ trả hai nội dung hoàn toàn khác nhau cho trình duyệt người dùng và công cụ kiểm duyệt (kỹ thuật che giấu cloaking)."
                        .to_owned(),
                });
            }
        }
    }

    // 3. Single-sided or symmetric redirect
    match (&browser_outcome, &bot_outcome) {
        (ProbeOutcome::Redirect { trusted: true }, _)
        | (ProbeOutcome::Failed, ProbeOutcome::Redirect { trusted: true }) => return None,
        (ProbeOutcome::Redirect { trusted: false }, _)
        | (ProbeOutcome::Failed, ProbeOutcome::Redirect { trusted: false }) => {
            return Some(CloakingReport {
                kind: CloakingKind::CrossDomainRedirect,
                suspected: true,
                overlap_ratio: 0.0,
                reason_vi:
                    "Trang web chuyển hướng sang tên miền khác không thuộc danh sách tin cậy."
                        .to_owned(),
            });
        }
        _ => {}
    }

    // 4. Client UIA vs Server HTML comparison (prefer browser probe, fall back to bot probe)
    let (server_title, server_text, server_has_form) = match (&browser_outcome, &bot_outcome) {
        (
            ProbeOutcome::Html {
                title,
                visible_text,
                has_form,
            },
            _,
        )
        | (
            _,
            ProbeOutcome::Html {
                title,
                visible_text,
                has_form,
            },
        ) => (title.as_deref(), visible_text.as_str(), *has_form),
        _ => return None,
    };

    if is_benign_interstitial_or_shell(server_text) {
        return None;
    }

    let server_tokens = tokenize(server_text);
    if server_tokens.len() < MIN_COMPARISON_TOKENS {
        return None;
    }

    if titles_or_brand_overlap(client_page_title, server_title, host) {
        return None;
    }

    let comparison = compare_client_and_server_text(client_visible_text, server_text);
    if client_snippet_has_sensitive_form(client_html_snippet)
        && !server_has_form
        && comparison.suspected
    {
        return Some(CloakingReport {
            kind: CloakingKind::HiddenSensitiveForm,
            suspected: true,
            overlap_ratio: comparison.overlap_ratio,
            reason_vi: "Máy chủ trả trang bình phong khác biệt hoàn toàn không có biểu mẫu, trong khi trình duyệt hiển thị biểu mẫu nhập mật khẩu/OTP."
                .to_owned(),
        });
    }

    Some(comparison)
}

#[must_use]
pub fn compare_client_and_server_text(client_text: &str, server_text: &str) -> CloakingReport {
    if is_benign_interstitial_or_shell(server_text) {
        return CloakingReport {
            kind: CloakingKind::None,
            suspected: false,
            overlap_ratio: 1.0,
            reason_vi: "Máy chủ trả trang chờ bảo mật (WAF/JS) nên bỏ qua đánh giá cloaking."
                .to_owned(),
        };
    }

    let client_tokens = tokenize(client_text);
    let server_tokens = tokenize(server_text);
    if client_tokens.len() < MIN_COMPARISON_TOKENS || server_tokens.len() < MIN_COMPARISON_TOKENS {
        return CloakingReport {
            kind: CloakingKind::None,
            suspected: false,
            overlap_ratio: 1.0,
            reason_vi: "Trang tải nội dung động hoặc không đủ văn bản tĩnh để kết luận cloaking."
                .to_owned(),
        };
    }

    let intersection = client_tokens.intersection(&server_tokens).count();
    let denom = client_tokens.len().min(server_tokens.len()).max(1);
    #[allow(clippy::cast_precision_loss)]
    let overlap_ratio = intersection as f64 / denom as f64;
    let suspected = overlap_ratio < 0.15;

    let (kind, reason_vi) = if suspected {
        (
            CloakingKind::ClientServerMismatch,
            "Nội dung hiển thị trên trình duyệt khác biệt rõ rệt so với phản hồi máy chủ (nghi kỹ thuật che giấu cloaking)."
                .to_owned(),
        )
    } else {
        (
            CloakingKind::None,
            "Nội dung nhất quán giữa trình duyệt và máy chủ.".to_owned(),
        )
    };

    CloakingReport {
        kind,
        suspected,
        overlap_ratio,
        reason_vi,
    }
}

fn normalized_host(url: &Url) -> Option<String> {
    url.host_str()
        .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|h| !h.is_empty())
}

fn host_or_subdomain(candidate: &str, root: &str) -> bool {
    candidate == root || candidate.ends_with(&format!(".{root}"))
}

fn extract_host_brand_stem(host: &str) -> String {
    let trimmed = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let without_prefix = trimmed
        .strip_prefix("www.")
        .or_else(|| trimmed.strip_prefix("m."))
        .unwrap_or(&trimmed);
    let stem = without_prefix.split('.').next().unwrap_or("");
    let cleaned = normalize_alnum_compact(stem);
    if cleaned.chars().count() >= 4 {
        cleaned
    } else {
        String::new()
    }
}

fn normalize_alnum_compact(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn tokenize(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 3)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        check_cloaking_inner, client_snippet_has_sensitive_form, compare_client_and_server_text,
        is_benign_interstitial_or_shell, is_same_site_redirect,
        is_trusted_sso_or_official_redirect, titles_or_brand_overlap, CloakingKind,
    };
    use reqwest::Client;
    use wiremock::matchers::{header, header_regex, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn spa_empty_or_minimal_server_shell_and_waf_are_not_flagged_as_cloaking() {
        let client = "Chống Lừa Đảo kiểm tra an toàn liên kết trang web tại Việt Nam";
        assert!(!compare_client_and_server_text(client, "").suspected);
        assert!(!compare_client_and_server_text(client, "Loading app...").suspected);
        assert!(!compare_client_and_server_text(
            client,
            "Just a moment... Checking your browser before accessing Cloudflare protected content."
        )
        .suspected);
        assert!(is_benign_interstitial_or_shell(
            "You need to enable JavaScript to run this app."
        ));
    }

    #[test]
    fn overlap_coefficient_avoids_false_positive_when_client_text_is_much_longer() {
        let mut client_words: Vec<String> = (0..12)
            .map(|i| format!("chongluadao_header_token_{i}"))
            .collect();
        client_words.extend((0..300).map(|i| format!("dynamic_feed_item_{i}")));
        let client_text = client_words.join(" ");

        let server_words: Vec<String> = (0..12)
            .map(|i| format!("chongluadao_header_token_{i}"))
            .collect();
        let server_text = server_words.join(" ");

        let report = compare_client_and_server_text(&client_text, &server_text);
        assert!(!report.suspected);
        assert_eq!(report.kind, CloakingKind::None);
        assert!((report.overlap_ratio - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn distinguishes_same_site_and_trusted_sso_redirects_from_untrusted_redirects() {
        assert!(is_same_site_redirect(
            "https://chongluadao.vn/",
            "https://www.chongluadao.vn/vi"
        ));
        assert!(is_same_site_redirect("https://chongluadao.vn/", "/vi"));
        assert!(!is_same_site_redirect(
            "https://chongluadao.vn/",
            "https://evil-phish.xyz/login"
        ));

        assert!(is_trusted_sso_or_official_redirect(
            "https://portal.example.org/login",
            "https://accounts.google.com/o/oauth2/auth"
        ));
        assert!(is_trusted_sso_or_official_redirect(
            "https://portal.example.org/login",
            "https://login.microsoftonline.com/common/oauth2"
        ));
        assert!(is_trusted_sso_or_official_redirect(
            "https://partner.example.org/pay",
            "https://momo.vn/pay"
        ));
        assert!(!is_trusted_sso_or_official_redirect(
            "https://portal.example.org/login",
            "https://bet88-promo.top/register"
        ));
    }

    #[test]
    fn detects_title_or_brand_overlap_across_languages_and_sensitive_form_asymmetry() {
        assert!(titles_or_brand_overlap(
            Some("Chống Lừa Đảo - chongluadao.vn"),
            Some("ChongLuaDao — Anti-Phishing Community"),
            "chongluadao.vn",
        ));
        assert!(titles_or_brand_overlap(
            Some("Verification Portal — Example"),
            Some("Trang chủ Verification chính thức"),
            "example.org",
        ));
        assert!(!titles_or_brand_overlap(
            Some("Đăng nhập nhận quà"),
            Some("Gardening Blog Tomatoes"),
            "promo-site.xyz",
        ));

        assert!(client_snippet_has_sensitive_form(Some(
            "<form><input type=\"password\" aria-label=\"Mật khẩu\" /></form>"
        )));
        assert!(!client_snippet_has_sensitive_form(Some(
            "<section><button>Tìm kiếm</button></section>"
        )));
    }

    #[test]
    fn spa_login_shell_and_same_brand_title_are_not_flagged_as_hidden_form() {
        use super::{evaluate_dual_ua_probes, CloakingReport, ProbeOutcome};

        let spa_shell = ProbeOutcome::Html {
            title: Some("HCMUE Portal".to_owned()),
            visible_text: "Loading".to_owned(),
            has_form: false,
        };
        let client_login_html =
            Some("<form><input type=\"password\" aria-label=\"Mật khẩu\" /></form>");
        assert!(evaluate_dual_ua_probes(
            "online.hcmue.edu.vn",
            "Trường Đại học Sư phạm TP. Hồ Chí Minh Đăng nhập Tên đăng nhập Mật khẩu Quên mật khẩu",
            Some("Đăng nhập - Cổng thông tin đào tạo HCMUE"),
            client_login_html,
            spa_shell.clone(),
            spa_shell,
        )
        .is_none());

        let same_brand_server = ProbeOutcome::Html {
            title: Some("Cổng thông tin đào tạo Trường Đại học Sư phạm TP. Hồ Chí Minh".to_owned()),
            visible_text: "Cổng thông tin đào tạo Trường Đại học Sư phạm TP. Hồ Chí Minh thông báo lịch thi học kỳ".to_owned(),
            has_form: false,
        };
        assert!(evaluate_dual_ua_probes(
            "online.hcmue.edu.vn",
            "Đăng nhập tài khoản sinh viên phòng đào tạo",
            Some("Cổng thông tin đào tạo"),
            client_login_html,
            same_brand_server.clone(),
            same_brand_server,
        )
        .is_none());

        let decoy_blog = ProbeOutcome::Html {
            title: Some("Organic Tomato Gardening Tips".to_owned()),
            visible_text: "Fresh soil watering sunlight tomato plants harvest autumn garden organic compost guide".to_owned(),
            has_form: false,
        };
        let otp_html = Some("<form><input type=\"password\" aria-label=\"Mã OTP\" /></form>");
        let cloaked = evaluate_dual_ua_probes(
            "promo-xacnhan.xyz",
            "Đăng nhập Vietcombank nhập mã OTP xác thực giao dịch khẩn cấp ngay lập tức",
            Some("Xác thực giao dịch"),
            otp_html,
            decoy_blog.clone(),
            decoy_blog,
        );
        assert!(matches!(
            cloaked,
            Some(CloakingReport {
                kind: CloakingKind::HiddenSensitiveForm,
                suspected: true,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn dual_ua_probe_catches_evasion_and_ignores_consistent_spa_shell() -> TestResult {
        let server = MockServer::start().await;

        // 1. Real cloaking evasion: Googlebot sees clean blog, Chrome sees totally different phishing page
        Mock::given(method("GET"))
            .and(path("/cloaked"))
            .and(header("user-agent", super::BOT_USER_AGENT))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><head><title>Fresh Organic Gardening Blog</title></head><body>Grow tomatoes carrots spinach lettuce herbs in your backyard garden every spring.</body></html>",
            ))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/cloaked"))
            .and(header_regex("user-agent", "Chrome/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><head><title>Xác nhận tài khoản</title></head><body>Đăng nhập ngân hàng nhập mã OTP khẩn cấp nhận tiền thưởng ngay lập tức.</body></html>",
            ))
            .mount(&server)
            .await;

        // 2. Hidden sensitive form asymmetry: Chrome UIA saw password input while server HTML has no form
        Mock::given(method("GET"))
            .and(path("/hidden-form"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><head><title>Tin tức thời sự</title></head><body>Bài viết tin tức cộng đồng hướng dẫn phòng tránh lừa đảo trực tuyến an toàn.</body></html>",
            ))
            .mount(&server)
            .await;

        // 3. Normal modern SPA returning identical bilingual/minimal shell to both UAs
        Mock::given(method("GET"))
            .and(path("/modern-spa"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "<html><head><title>ChongLuaDao Portal</title></head><body>Loading application please wait...</body></html>",
            ))
            .mount(&server)
            .await;

        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;

        let cloaked_url = format!("{}/cloaked", server.uri());
        let evasion = check_cloaking_inner(
            &client,
            &cloaked_url,
            "Đăng nhập ngân hàng nhập mã OTP khẩn cấp nhận tiền thưởng ngay lập tức",
            Some("Xác nhận tài khoản"),
            None,
            true,
        )
        .await
        .ok_or("expected DualUaDivergence report")?;
        assert!(evasion.suspected);
        assert_eq!(evasion.kind, CloakingKind::DualUaDivergence);

        let hidden_url = format!("{}/hidden-form", server.uri());
        let hidden = check_cloaking_inner(
            &client,
            &hidden_url,
            "Nhập mật khẩu và mã OTP để hoàn tất xác minh tài khoản ngay",
            Some("Đăng nhập khẩn"),
            Some("<form><input type=\"password\" aria-label=\"Mật khẩu\" /></form>"),
            true,
        )
        .await
        .ok_or("expected HiddenSensitiveForm report")?;
        assert!(hidden.suspected);
        assert_eq!(hidden.kind, CloakingKind::HiddenSensitiveForm);

        let spa_url = format!("{}/modern-spa", server.uri());
        let spa = check_cloaking_inner(
            &client,
            &spa_url,
            "Trang web cung cấp công cụ kiểm tra liên kết an toàn tại Việt Nam cho người dùng",
            Some("Chống Lừa Đảo Portal"),
            None,
            true,
        )
        .await;
        assert!(
            spa.as_ref().is_none_or(|r| !r.suspected),
            "modern SPA should not be flagged: {spa:?}"
        );

        Ok(())
    }
}
