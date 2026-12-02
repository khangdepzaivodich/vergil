use crate::prefilter::detect_fast_vn_lookalike;
use crate::window_manager::{OverlayBounds, ScreenRect};
use serde::{Deserialize, Serialize};
use url::Url;

const MAX_UIA_GROUPS: usize = 60;
const MAX_UIA_EDITS: usize = 60;
const MAX_UIA_BUTTONS: usize = 40;
const MAX_UIA_LINKS: usize = 80;
const MAX_HIGHLIGHT_TARGETS: usize = 5;

const MAX_UIA_RAW_TEXT_CHARS: i32 = 6_000;
const MAX_UIA_EXTRACTED_TEXT_CHARS: usize = 4_000;
const MAX_UIA_PAGE_EXCERPT_CHARS: usize = 1_200;
const MAX_UIA_FORM_SNIPPET_CHARS: usize = 4_000;
const MIN_USEFUL_UIA_TEXT_CHARS: usize = 12;
const MAX_UIA_SNAPSHOT_TEXT_NODES: usize = 80;
const MAX_UIA_SNAPSHOT_FORM_CONTROLS: usize = 48;
const MAX_UIA_SNAPSHOT_INPUTS: usize = 16;
const MAX_UIA_SNAPSHOT_BUTTONS: usize = 8;
const MAX_UIA_SNAPSHOT_LINKS: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserPageSnapshot {
    pub page_excerpt: Option<String>,
    pub extracted_text: Option<String>,
    pub html_snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiaFormFieldSnapshot {
    pub label: String,
    pub is_password: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiaLinkSnapshot {
    pub label: String,
    pub href: String,
}

#[must_use]
pub fn normalize_uia_page_text(raw: &str, max_chars: usize) -> Option<String> {
    if max_chars == 0 {
        return None;
    }

    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\u{FFFC}' && (!c.is_control() || matches!(c, '\n' | '\r' | '\t')))
        .collect();

    let mut lines = Vec::new();
    for line in cleaned.lines() {
        let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            lines.push(collapsed);
        }
    }

    if lines.is_empty() {
        return None;
    }

    let joined = lines.join("\n");
    let non_ws_chars = joined.chars().filter(|c| !c.is_whitespace()).count();
    if non_ws_chars < MIN_USEFUL_UIA_TEXT_CHARS {
        return None;
    }

    Some(joined.chars().take(max_chars).collect())
}

fn escape_html_attr(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut escaped = String::with_capacity(collapsed.len());
    for ch in collapsed.chars().take(160) {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn sanitize_snapshot_href(raw: &str) -> Option<String> {
    let mut parsed = Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    let sanitized = parsed.to_string();
    Some(sanitized.chars().take(160).collect())
}

#[must_use]
pub fn build_safe_uia_form_snippet(
    inputs: &[UiaFormFieldSnapshot],
    buttons: &[String],
    links: &[UiaLinkSnapshot],
) -> Option<String> {
    let mut clean_buttons: Vec<String> = Vec::new();
    for btn in buttons {
        let label = escape_html_attr(btn);
        if label.is_empty() || clean_buttons.contains(&label) {
            continue;
        }
        clean_buttons.push(label);
        if clean_buttons.len() >= MAX_UIA_SNAPSHOT_BUTTONS {
            break;
        }
    }

    let mut clean_links: Vec<(String, String)> = Vec::new();
    for link in links {
        let Some(href) = sanitize_snapshot_href(&link.href) else {
            continue;
        };
        clean_links.push((escape_html_attr(&href), escape_html_attr(&link.label)));
        if clean_links.len() >= MAX_UIA_SNAPSHOT_LINKS {
            break;
        }
    }

    if inputs.is_empty() && clean_buttons.is_empty() && clean_links.is_empty() {
        return None;
    }

    let (open_tag, close_tag) = if inputs.is_empty() {
        (
            "<section data-source=\"browser-uia-controls\">\n",
            "</section>",
        )
    } else {
        ("<form data-source=\"browser-uia\">\n", "</form>")
    };

    let mut snippet = String::from(open_tag);

    for field in inputs.iter().take(MAX_UIA_SNAPSHOT_INPUTS) {
        let input_type = if field.is_password {
            "password"
        } else {
            "text"
        };
        let label = escape_html_attr(&field.label);
        if label.is_empty() {
            snippet.push_str(&format!("  <input type=\"{input_type}\" />\n"));
        } else {
            snippet.push_str(&format!(
                "  <input type=\"{input_type}\" aria-label=\"{label}\" />\n"
            ));
        }
    }

    for label in clean_buttons {
        snippet.push_str(&format!("  <button>{label}</button>\n"));
    }

    for (escaped_href, escaped_label) in clean_links {
        snippet.push_str(&format!(
            "  <a href=\"{escaped_href}\">{escaped_label}</a>\n"
        ));
    }

    snippet.push_str(close_tag);

    if snippet.chars().count() > MAX_UIA_FORM_SNIPPET_CHARS {
        let closing = format!("\n{close_tag}");
        let keep = MAX_UIA_FORM_SNIPPET_CHARS.saturating_sub(closing.chars().count());
        let mut truncated: String = snippet.chars().take(keep).collect();
        truncated.push_str(&closing);
        return Some(truncated);
    }

    Some(snippet)
}

#[must_use]
pub fn document_host_matches(doc_url: Option<&str>, expected_host: &str) -> bool {
    let Some(raw) = doc_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Ok(parsed) = Url::parse(raw) else {
        return true;
    };
    let Some(doc_host) = parsed
        .host_str()
        .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|h| !h.is_empty())
    else {
        return true;
    };
    let expected = expected_host
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if expected.is_empty() {
        return true;
    }

    doc_host == expected
        || doc_host.ends_with(&format!(".{expected}"))
        || expected.ends_with(&format!(".{doc_host}"))
}

#[must_use]
pub fn format_external_links_context(
    links: &[UiaLinkSnapshot],
    expected_host: &str,
) -> Option<String> {
    const MAX_EXTERNAL_HOSTS: usize = 12;
    const MAX_LINKS_CONTEXT_CHARS: usize = 700;

    let mut entries: Vec<(String, String)> = Vec::new();
    for link in links {
        let Some(clean_href) = sanitize_snapshot_href(&link.href) else {
            continue;
        };
        if document_host_matches(Some(&clean_href), expected_host) {
            continue;
        }
        let Ok(parsed) = Url::parse(&clean_href) else {
            continue;
        };
        let Some(host) = parsed
            .host_str()
            .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
            .filter(|h| !h.is_empty())
        else {
            continue;
        };
        if entries.iter().any(|(h, _)| h == &host) {
            continue;
        }
        let label = link
            .label
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(60)
            .collect::<String>();
        entries.push((host, label));
        if entries.len() >= MAX_EXTERNAL_HOSTS {
            break;
        }
    }

    if entries.is_empty() {
        return None;
    }

    let mut out = format!(
        "[Liên kết/Banner ngoài trang: {} tên miền ngoài]",
        entries.len()
    );
    for (host, label) in entries {
        let line = if label.is_empty() {
            format!("\n- {host}")
        } else {
            format!("\n- {host}: {label}")
        };
        if out.chars().count() + line.chars().count() > MAX_LINKS_CONTEXT_CHARS {
            break;
        }
        out.push_str(&line);
    }

    Some(out)
}

#[must_use]
pub fn append_external_links_to_text(
    base_text: Option<String>,
    links_context: Option<String>,
    max_chars: usize,
) -> Option<String> {
    if max_chars == 0 {
        return None;
    }

    match (base_text, links_context) {
        (Some(base), Some(ctx)) => {
            let ctx_chars = ctx.chars().count();
            if ctx_chars >= max_chars {
                return Some(ctx.chars().take(max_chars).collect());
            }
            let base_budget = max_chars.saturating_sub(ctx_chars + 1);
            let trimmed_base: String = base.chars().take(base_budget).collect();
            if trimmed_base.trim().is_empty() {
                Some(ctx)
            } else {
                Some(format!("{trimmed_base}\n{ctx}"))
            }
        }
        (Some(base), None) => Some(base.chars().take(max_chars).collect()),
        (None, Some(ctx)) => Some(ctx.chars().take(max_chars).collect()),
        (None, None) => None,
    }
}

const SENSITIVE_INPUT_CUES: &[&str] = &[
    "otp",
    "mật khẩu",
    "mat khau",
    "password",
    "pass",
    "pin",
    "cvv",
    "số thẻ",
    "so the",
    "card",
    "tài khoản",
    "tai khoan",
    "tên đăng nhập",
    "ten dang nhap",
    "username",
    "account",
    "điện thoại",
    "dien thoai",
    "phone",
    "email",
    "cccd",
    "cmnd",
    "đăng nhập",
    "dang nhap",
    "login",
    "xác nhận",
    "xác thực",
];

const SEARCH_INPUT_CUES: &[&str] = &[
    "tìm kiếm",
    "tim kiem",
    "search",
    "tra cứu",
    "tra cuu",
    "nhập link",
    "nhap link",
    "từ khóa",
    "tu khoa",
    "filter",
    "lọc",
];

const RISKY_LINK_TLDS: &[&str] = &[".xyz", ".top", ".vip", ".icu", ".click", ".tk"];
const RISKY_DOWNLOAD_EXTS: &[&str] = &[".apk", ".exe", ".scr", ".msi", ".zip"];
const PHISHING_ACTION_CUES: &[&str] = &[
    "nhận thưởng",
    "xác minh",
    "mở khóa",
    "cập nhật",
    "tải xuống",
    "đăng nhập ngay",
    "verify",
    "claim",
    "unlock",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighlightPolicy {
    pub allow_fallback_inputs: bool,
    pub form_label: &'static str,
    pub input_label: &'static str,
    pub link_label: &'static str,
}

impl Default for HighlightPolicy {
    fn default() -> Self {
        Self {
            allow_fallback_inputs: true,
            form_label: "Form lừa đảo bị chặn",
            input_label: "Ô nhập OTP / mật khẩu bị khóa",
            link_label: "Liên kết nghi ngờ bị chặn",
        }
    }
}

#[must_use]
pub fn highlight_policy_for_report(report: &shared_contract::ScanReport) -> HighlightPolicy {
    let signals: Vec<String> = report
        .agent_findings
        .iter()
        .filter(|f| !f.timed_out)
        .flat_map(|f| f.signals.iter().map(|s| s.trim().to_ascii_uppercase()))
        .collect();
    let has_sig = |target: &str| signals.iter().any(|s| s == target);
    let has_prefix = |prefix: &str| signals.iter().any(|s| s.starts_with(prefix));

    if has_prefix("OTP_") || has_prefix("CARD_") || has_sig("OTP_FORM_FIELD") {
        HighlightPolicy {
            allow_fallback_inputs: false,
            form_label: "Form thu thập OTP / thẻ bị chặn",
            input_label: "Ô nhập OTP / thẻ bị khóa",
            link_label: "Liên kết nghi ngờ bị chặn",
        }
    } else if has_sig("ILLEGAL_SERVICE_ORDER_FORM") {
        HighlightPolicy {
            allow_fallback_inputs: true,
            form_label: "Biểu mẫu dịch vụ trái phép bị chặn",
            input_label: "Ô nhập thông tin dịch vụ trái phép",
            link_label: "Liên kết nghi ngờ bị chặn",
        }
    } else if has_sig("ONLINE_GAMBLING_BETTING") || has_prefix("GAMBLING_POPUP_") {
        HighlightPolicy {
            allow_fallback_inputs: false,
            form_label: "Khu vực cá cược / nạp tiền bị chặn",
            input_label: "Ô nạp tiền / tài khoản cá cược",
            link_label: "Quảng cáo cá cược bị chặn",
        }
    } else if has_sig("IMPERSONATED_BRAND_UI")
        || has_prefix("LOOKALIKE_")
        || has_sig("THREAT_BLACKLIST_MATCH")
        || has_sig("REMOTE_ACCESS_BANK_COMBO")
        || has_prefix("CLOAKING_")
    {
        HighlightPolicy {
            allow_fallback_inputs: false,
            form_label: "Form đăng nhập nghi giả mạo",
            input_label: "Ô nhập mật khẩu / thông tin bị khóa",
            link_label: "Liên kết nghi ngờ bị chặn",
        }
    } else {
        HighlightPolicy {
            allow_fallback_inputs: false,
            form_label: "Form nghi ngờ bị chặn",
            input_label: "Ô nhập liệu nhạy cảm bị khóa",
            link_label: "Liên kết nghi ngờ bị chặn",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HighlightTargetKind {
    Form,
    SensitiveInput,
    SuspiciousLink,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightTargetRect {
    pub kind: HighlightTargetKind,
    pub label: String,
    pub left_pct: f64,
    pub top_pct: f64,
    pub width_pct: f64,
    pub height_pct: f64,
}

#[must_use]
pub fn is_sensitive_input(name: &str, is_password: bool) -> bool {
    if is_password {
        return true;
    }
    let lower = name.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    SENSITIVE_INPUT_CUES.iter().any(|cue| lower.contains(cue))
}

#[must_use]
pub fn is_search_input(name: &str, is_password: bool) -> bool {
    if is_password || is_sensitive_input(name, false) {
        return false;
    }
    let lower = name.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    SEARCH_INPUT_CUES.iter().any(|cue| lower.contains(cue))
}

#[must_use]
pub fn is_suspicious_link(name: &str, href: &str, flagged_host: Option<&str>) -> bool {
    let href_lower = href.trim().to_lowercase();
    if !href_lower.is_empty() {
        if let Ok(parsed) = url::Url::parse(&href_lower) {
            if let Some(host) = parsed.host_str() {
                if detect_fast_vn_lookalike(host).is_some()
                    || RISKY_LINK_TLDS.iter().any(|tld| host.ends_with(tld))
                {
                    return true;
                }
                if let Some(flagged) = flagged_host {
                    let flagged_norm = flagged.trim().trim_end_matches('.').to_ascii_lowercase();
                    if host == flagged_norm || host.ends_with(&format!(".{flagged_norm}")) {
                        let lower_name = name.trim().to_lowercase();
                        if PHISHING_ACTION_CUES
                            .iter()
                            .any(|cue| lower_name.contains(cue))
                        {
                            return true;
                        }
                    }
                }
            }
            if RISKY_DOWNLOAD_EXTS
                .iter()
                .any(|ext| parsed.path().ends_with(ext))
            {
                return true;
            }
        } else if RISKY_DOWNLOAD_EXTS
            .iter()
            .any(|ext| href_lower.contains(ext))
        {
            return true;
        }
    }

    false
}

/// Clusters detected browser UIA form controls/inputs/links and projects them into `[0.0, 1.0]`
/// fractions relative to `overlay_bounds`, clipped inside the page `doc_rect` viewport.
#[must_use]
pub fn cluster_and_project_targets(
    forms: &[ScreenRect],
    sensitive_inputs: &[(String, ScreenRect)],
    fallback_inputs: &[ScreenRect],
    buttons: &[ScreenRect],
    suspicious_links: &[(String, ScreenRect)],
    doc_rect: ScreenRect,
    overlay_bounds: OverlayBounds,
) -> Vec<HighlightTargetRect> {
    cluster_and_project_targets_with_policy(
        forms,
        sensitive_inputs,
        fallback_inputs,
        buttons,
        suspicious_links,
        doc_rect,
        overlay_bounds,
        HighlightPolicy::default(),
    )
}

/// Signal-aware variant of [`cluster_and_project_targets`] that absorbs nearby sibling fields
/// into a single form cluster and adapts highlight labels to the detected threat category.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn cluster_and_project_targets_with_policy(
    forms: &[ScreenRect],
    sensitive_inputs: &[(String, ScreenRect)],
    fallback_inputs: &[ScreenRect],
    buttons: &[ScreenRect],
    suspicious_links: &[(String, ScreenRect)],
    doc_rect: ScreenRect,
    overlay_bounds: OverlayBounds,
    policy: HighlightPolicy,
) -> Vec<HighlightTargetRect> {
    if overlay_bounds.width == 0 || overlay_bounds.height == 0 {
        return Vec::new();
    }
    let Some(doc_clipped) = intersect_rect(doc_rect, overlay_to_screen_rect(overlay_bounds)) else {
        return Vec::new();
    };
    let doc_area = rect_area(doc_clipped);
    if doc_area <= 0 {
        return Vec::new();
    }

    let mut active_inputs: Vec<(bool, ScreenRect)> = sensitive_inputs
        .iter()
        .map(|(_, rect)| (true, *rect))
        .collect();
    if active_inputs.is_empty() && policy.allow_fallback_inputs {
        for rect in fallback_inputs.iter().take(6) {
            active_inputs.push((false, *rect));
        }
    }

    let mut emitted_rects: Vec<ScreenRect> = Vec::new();
    let mut out: Vec<HighlightTargetRect> = Vec::new();

    // Step A: Explicit HTML <form> containers that contain/overlap at least one input
    for &form_rect in forms {
        if out.len() >= MAX_HIGHLIGHT_TARGETS {
            break;
        }
        let Some(clipped_form) = clip_and_validate(form_rect, doc_clipped) else {
            continue;
        };
        // Avoid highlighting a giant wrapper <form> covering virtually the entire page
        if rect_area(clipped_form) * 100 >= doc_area * 92 {
            continue;
        }
        let has_input = active_inputs
            .iter()
            .any(|(_, inp)| rects_overlap(expand_rect(clipped_form, 6), *inp));
        if !has_input {
            continue;
        }
        let padded = expand_rect(clipped_form, 10);
        if let Some(projected) = project_rect(
            HighlightTargetKind::Form,
            policy.form_label,
            padded,
            doc_clipped,
            overlay_bounds,
        ) {
            emitted_rects.push(padded);
            out.push(projected);
        }
    }

    // Step B: Cluster remaining inputs not covered by an emitted <form> container
    let remaining_inputs: Vec<(bool, ScreenRect)> = active_inputs
        .into_iter()
        .filter(|(_, inp)| !emitted_rects.iter().any(|form| rects_overlap(*form, *inp)))
        .collect();

    if !remaining_inputs.is_empty() && out.len() < MAX_HIGHLIGHT_TARGETS {
        let mut sorted = remaining_inputs;
        sorted.sort_by_key(|(_, r)| (r.top, r.left));

        let mut clusters: Vec<(ScreenRect, usize, bool)> = Vec::new();
        for (is_sens, rect) in sorted {
            let Some(clipped_inp) = clip_and_validate(rect, doc_clipped) else {
                continue;
            };
            if let Some((cluster_rect, count, any_sens)) = clusters
                .iter_mut()
                .find(|(cr, _, _)| inputs_belong_together(*cr, clipped_inp))
            {
                *cluster_rect = union_rect(*cluster_rect, clipped_inp);
                *count += 1;
                *any_sens |= is_sens;
            } else {
                clusters.push((clipped_inp, 1, is_sens));
            }
        }

        // Absorb sibling fallback inputs belonging to the same visual form (e.g. username above password)
        if !sensitive_inputs.is_empty() {
            for &fb_rect in fallback_inputs {
                if emitted_rects
                    .iter()
                    .any(|form| rects_overlap(*form, fb_rect))
                {
                    continue;
                }
                let Some(clipped_fb) = clip_and_validate(fb_rect, doc_clipped) else {
                    continue;
                };
                if let Some((cluster_rect, count, _)) = clusters
                    .iter_mut()
                    .find(|(cr, _, _)| inputs_belong_together(*cr, clipped_fb))
                {
                    *cluster_rect = union_rect(*cluster_rect, clipped_fb);
                    *count += 1;
                }
            }
        }

        for (mut cluster_rect, input_count, _any_sens) in clusters {
            if out.len() >= MAX_HIGHLIGHT_TARGETS {
                break;
            }
            let mut merged_button = false;
            for &btn in buttons {
                let Some(clipped_btn) = clip_and_validate(btn, doc_clipped) else {
                    continue;
                };
                if button_belongs_to_cluster(cluster_rect, clipped_btn) {
                    cluster_rect = union_rect(cluster_rect, clipped_btn);
                    merged_button = true;
                }
            }

            let is_form = input_count >= 2 || merged_button;
            let (kind, label) = if is_form {
                (HighlightTargetKind::Form, policy.form_label)
            } else {
                (HighlightTargetKind::SensitiveInput, policy.input_label)
            };
            let padded = expand_rect(cluster_rect, 12);
            if let Some(projected) = project_rect(kind, label, padded, doc_clipped, overlay_bounds)
            {
                emitted_rects.push(padded);
                out.push(projected);
            }
        }
    }

    // Step C: Standalone suspicious hyperlinks outside emitted form regions (max 3)
    let mut link_count = 0usize;
    for (_, link_rect) in suspicious_links {
        if out.len() >= MAX_HIGHLIGHT_TARGETS || link_count >= 3 {
            break;
        }
        let Some(clipped_link) = clip_and_validate(*link_rect, doc_clipped) else {
            continue;
        };
        if emitted_rects
            .iter()
            .any(|form| rects_overlap(*form, clipped_link))
        {
            continue;
        }
        let padded = expand_rect(clipped_link, 6);
        if let Some(projected) = project_rect(
            HighlightTargetKind::SuspiciousLink,
            policy.link_label,
            padded,
            doc_clipped,
            overlay_bounds,
        ) {
            emitted_rects.push(padded);
            out.push(projected);
            link_count += 1;
        }
    }

    out
}

fn inputs_belong_together(a: ScreenRect, b: ScreenRect) -> bool {
    let vert_gap = vertical_gap(a, b);
    let horiz_gap = horizontal_gap(a, b);
    vert_gap <= 180 && horiz_gap <= 120
}

fn button_belongs_to_cluster(cluster: ScreenRect, btn: ScreenRect) -> bool {
    let below_gap = btn.top.saturating_sub(cluster.bottom);
    let inside_or_close_below = btn.bottom >= cluster.top && below_gap <= 120;
    inside_or_close_below && horizontal_gap(cluster, btn) <= 80
}

fn vertical_gap(a: ScreenRect, b: ScreenRect) -> i32 {
    if b.top > a.bottom {
        b.top - a.bottom
    } else if a.top > b.bottom {
        a.top - b.bottom
    } else {
        0
    }
}

fn horizontal_gap(a: ScreenRect, b: ScreenRect) -> i32 {
    if b.left > a.right {
        b.left - a.right
    } else if a.left > b.right {
        a.left - b.right
    } else {
        0
    }
}

fn union_rect(a: ScreenRect, b: ScreenRect) -> ScreenRect {
    ScreenRect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

fn expand_rect(r: ScreenRect, pad: i32) -> ScreenRect {
    ScreenRect {
        left: r.left.saturating_sub(pad),
        top: r.top.saturating_sub(pad),
        right: r.right.saturating_add(pad),
        bottom: r.bottom.saturating_add(pad),
    }
}

fn intersect_rect(a: ScreenRect, b: ScreenRect) -> Option<ScreenRect> {
    let left = a.left.max(b.left);
    let top = a.top.max(b.top);
    let right = a.right.min(b.right);
    let bottom = a.bottom.min(b.bottom);
    if right <= left || bottom <= top {
        None
    } else {
        Some(ScreenRect {
            left,
            top,
            right,
            bottom,
        })
    }
}

fn rects_overlap(a: ScreenRect, b: ScreenRect) -> bool {
    intersect_rect(a, b).is_some()
}

fn overlay_to_screen_rect(bounds: OverlayBounds) -> ScreenRect {
    let w = i32::try_from(bounds.width).unwrap_or(i32::MAX);
    let h = i32::try_from(bounds.height).unwrap_or(i32::MAX);
    ScreenRect {
        left: bounds.x,
        top: bounds.y,
        right: bounds.x.saturating_add(w),
        bottom: bounds.y.saturating_add(h),
    }
}

fn rect_area(r: ScreenRect) -> i64 {
    let w = i64::from((r.right - r.left).max(0));
    let h = i64::from((r.bottom - r.top).max(0));
    w.saturating_mul(h)
}

fn clip_and_validate(raw: ScreenRect, viewport: ScreenRect) -> Option<ScreenRect> {
    let clipped = intersect_rect(raw, viewport)?;
    let w = clipped.right - clipped.left;
    let h = clipped.bottom - clipped.top;
    if w < 20 || h < 14 {
        None
    } else {
        Some(clipped)
    }
}

fn project_rect(
    kind: HighlightTargetKind,
    label: &str,
    raw: ScreenRect,
    doc_clipped: ScreenRect,
    overlay_bounds: OverlayBounds,
) -> Option<HighlightTargetRect> {
    let clipped = clip_and_validate(raw, doc_clipped)?;
    let total_w = f64::from(overlay_bounds.width);
    let total_h = f64::from(overlay_bounds.height);
    if total_w <= 0.0 || total_h <= 0.0 {
        return None;
    }

    let left_pct = (f64::from(clipped.left - overlay_bounds.x) / total_w).clamp(0.0, 1.0);
    let top_pct = (f64::from(clipped.top - overlay_bounds.y) / total_h).clamp(0.0, 1.0);
    let width_pct = (f64::from(clipped.right - clipped.left) / total_w).clamp(0.0, 1.0);
    let height_pct = (f64::from(clipped.bottom - clipped.top) / total_h).clamp(0.0, 1.0);

    Some(HighlightTargetRect {
        kind,
        label: label.to_owned(),
        left_pct,
        top_pct,
        width_pct,
        height_pct,
    })
}

#[cfg(target_os = "windows")]
#[must_use]
pub fn inspect_browser_page_targets(
    hwnd_val: isize,
    overlay_bounds: OverlayBounds,
    flagged_host: Option<&str>,
    policy: HighlightPolicy,
) -> Vec<HighlightTargetRect> {
    use uiautomation::patterns::UIValuePattern;
    use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::UIAutomation;

    if hwnd_val == 0 {
        return Vec::new();
    }

    let Ok(automation) = UIAutomation::new().or_else(|_| UIAutomation::new_direct()) else {
        return Vec::new();
    };
    let Ok(root) = automation.element_from_handle(Handle::from(hwnd_val)) else {
        return Vec::new();
    };

    let Ok(doc_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Document as i32),
        None,
    ) else {
        return Vec::new();
    };
    let Ok(doc) = root.find_first(TreeScope::Descendants, &doc_cond) else {
        return Vec::new();
    };
    let Ok(raw_doc_rect) = doc.get_bounding_rectangle() else {
        return Vec::new();
    };
    let doc_rect = ScreenRect {
        left: raw_doc_rect.get_left(),
        top: raw_doc_rect.get_top(),
        right: raw_doc_rect.get_right(),
        bottom: raw_doc_rect.get_bottom(),
    };

    let mut forms = Vec::new();
    if let Ok(cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Group as i32),
        None,
    ) {
        if let Ok(groups) = doc.find_all(TreeScope::Descendants, &cond) {
            for group in groups.into_iter().take(MAX_UIA_GROUPS) {
                let is_form = group
                    .get_localized_control_type()
                    .is_ok_and(|t| t.trim().eq_ignore_ascii_case("form"));
                if is_form {
                    if let Ok(r) = group.get_bounding_rectangle() {
                        forms.push(ScreenRect {
                            left: r.get_left(),
                            top: r.get_top(),
                            right: r.get_right(),
                            bottom: r.get_bottom(),
                        });
                    }
                }
            }
        }
    }

    let mut sensitive_inputs = Vec::new();
    let mut fallback_inputs = Vec::new();
    if let Ok(cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Edit as i32),
        None,
    ) {
        if let Ok(edits) = doc.find_all(TreeScope::Descendants, &cond) {
            for edit in edits.into_iter().take(MAX_UIA_EDITS) {
                let Ok(r) = edit.get_bounding_rectangle() else {
                    continue;
                };
                let rect = ScreenRect {
                    left: r.get_left(),
                    top: r.get_top(),
                    right: r.get_right(),
                    bottom: r.get_bottom(),
                };
                let is_pw = edit.is_password().unwrap_or(false);
                let name = edit.get_name().unwrap_or_default();
                if is_sensitive_input(&name, is_pw) {
                    sensitive_inputs.push((name, rect));
                } else if !is_search_input(&name, is_pw) {
                    fallback_inputs.push(rect);
                }
            }
        }
    }

    let mut buttons = Vec::new();
    if let Ok(cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Button as i32),
        None,
    ) {
        if let Ok(btns) = doc.find_all(TreeScope::Descendants, &cond) {
            for btn in btns.into_iter().take(MAX_UIA_BUTTONS) {
                if let Ok(r) = btn.get_bounding_rectangle() {
                    buttons.push(ScreenRect {
                        left: r.get_left(),
                        top: r.get_top(),
                        right: r.get_right(),
                        bottom: r.get_bottom(),
                    });
                }
            }
        }
    }

    let mut suspicious_links = Vec::new();
    if let Ok(cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Hyperlink as i32),
        None,
    ) {
        if let Ok(links) = doc.find_all(TreeScope::Descendants, &cond) {
            for link in links.into_iter().take(MAX_UIA_LINKS) {
                let Ok(r) = link.get_bounding_rectangle() else {
                    continue;
                };
                let name = link.get_name().unwrap_or_default();
                let href = link
                    .get_pattern::<UIValuePattern>()
                    .and_then(|vp| vp.get_value())
                    .unwrap_or_default();
                if is_suspicious_link(&name, &href, flagged_host) {
                    let rect = ScreenRect {
                        left: r.get_left(),
                        top: r.get_top(),
                        right: r.get_right(),
                        bottom: r.get_bottom(),
                    };
                    let display = if name.trim().is_empty() {
                        Url::parse(href.trim()).ok().map_or(href, |u| u.to_string())
                    } else {
                        name
                    };
                    suspicious_links.push((display, rect));
                }
            }
        }
    }

    cluster_and_project_targets_with_policy(
        &forms,
        &sensitive_inputs,
        &fallback_inputs,
        &buttons,
        &suspicious_links,
        doc_rect,
        overlay_bounds,
        policy,
    )
}

#[cfg(not(target_os = "windows"))]
#[must_use]
pub fn inspect_browser_page_targets(
    _hwnd_val: isize,
    _overlay_bounds: OverlayBounds,
    _flagged_host: Option<&str>,
    _policy: HighlightPolicy,
) -> Vec<HighlightTargetRect> {
    Vec::new()
}

#[cfg(target_os = "windows")]
fn read_doc_url_for_host_check(doc: &uiautomation::UIElement) -> Option<String> {
    use uiautomation::patterns::UIValuePattern;
    use uiautomation::types::UIProperty;

    if let Ok(pat) = doc.get_pattern::<UIValuePattern>() {
        if let Ok(val) = pat.get_value() {
            if !val.trim().is_empty() {
                return Some(val);
            }
        }
    }

    if let Ok(variant) = doc.get_property_value(UIProperty::ValueValue) {
        if let Ok(val) = variant.get_string() {
            if !val.trim().is_empty() {
                return Some(val);
            }
        }
    }

    None
}

#[cfg(target_os = "windows")]
fn extract_uia_document_text(
    automation: &uiautomation::UIAutomation,
    doc: &uiautomation::UIElement,
) -> Option<String> {
    use uiautomation::patterns::UITextPattern;
    use uiautomation::types::{ControlType, ElementMode, TreeScope, UIProperty};
    use uiautomation::variants::Variant;

    // 1. Primary path (Chromium 138+ native UIA & modern Edge/Firefox): single bulk IPC via TextPattern.
    if let Ok(text_pat) = doc.get_pattern::<UITextPattern>() {
        if let Ok(range) = text_pat.get_document_range() {
            if let Ok(raw) = range.get_text(MAX_UIA_RAW_TEXT_CHARS) {
                if let Some(normalized) =
                    normalize_uia_page_text(&raw, MAX_UIA_EXTRACTED_TEXT_CHARS)
                {
                    return Some(normalized);
                }
            }
        }
    }

    // 2. Cached fallback when TextPattern returns empty/unavailable: single batched IPC via CacheRequest.
    let Ok(text_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Text as i32),
        None,
    ) else {
        return None;
    };
    let Ok(cache) = automation.create_cache_request() else {
        return None;
    };
    if cache.set_element_mode(ElementMode::None).is_err()
        || cache.add_property(UIProperty::Name).is_err()
        || cache.add_property(UIProperty::IsOffscreen).is_err()
    {
        return None;
    }

    let Ok(nodes) = doc.find_all_build_cache(TreeScope::Descendants, &text_cond, &cache) else {
        return None;
    };

    let mut chunks = Vec::new();
    for node in nodes.into_iter().take(MAX_UIA_SNAPSHOT_TEXT_NODES) {
        if node.is_cached_offscreen().unwrap_or(false) {
            continue;
        }
        if let Ok(name) = node.get_cached_name() {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                chunks.push(trimmed.to_owned());
            }
        }
    }

    normalize_uia_page_text(&chunks.join("\n"), MAX_UIA_EXTRACTED_TEXT_CHARS)
}

#[cfg(target_os = "windows")]
fn extract_uia_form_controls(
    automation: &uiautomation::UIAutomation,
    doc: &uiautomation::UIElement,
) -> (Vec<UiaFormFieldSnapshot>, Vec<String>) {
    use uiautomation::types::{ControlType, ElementMode, TreeScope, UIProperty};
    use uiautomation::variants::Variant;

    let (Ok(edit_cond), Ok(btn_cond)) = (
        automation.create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::Edit as i32),
            None,
        ),
        automation.create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::Button as i32),
            None,
        ),
    ) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(form_cond) = automation.create_or_condition(edit_cond, btn_cond) else {
        return (Vec::new(), Vec::new());
    };

    let Ok(cache) = automation.create_cache_request() else {
        return (Vec::new(), Vec::new());
    };
    // Privacy invariant: intentionally omit UIProperty::ValueValue so typed passwords/OTP are never fetched.
    if cache.set_element_mode(ElementMode::None).is_err()
        || cache.add_property(UIProperty::ControlType).is_err()
        || cache.add_property(UIProperty::Name).is_err()
        || cache.add_property(UIProperty::IsPassword).is_err()
        || cache.add_property(UIProperty::IsOffscreen).is_err()
    {
        return (Vec::new(), Vec::new());
    }

    let Ok(controls) = doc.find_all_build_cache(TreeScope::Descendants, &form_cond, &cache) else {
        return (Vec::new(), Vec::new());
    };

    let mut inputs = Vec::new();
    let mut buttons = Vec::new();
    for ctrl in controls.into_iter().take(MAX_UIA_SNAPSHOT_FORM_CONTROLS) {
        if ctrl.is_cached_offscreen().unwrap_or(false) {
            continue;
        }
        let Ok(ctrl_type) = ctrl.get_cached_control_type() else {
            continue;
        };
        let label = ctrl.get_cached_name().unwrap_or_default().trim().to_owned();
        match ctrl_type {
            ControlType::Edit if inputs.len() < MAX_UIA_SNAPSHOT_INPUTS => {
                let is_password = ctrl.is_cached_password().unwrap_or(false);
                inputs.push(UiaFormFieldSnapshot { label, is_password });
            }
            ControlType::Button
                if !label.is_empty() && buttons.len() < MAX_UIA_SNAPSHOT_BUTTONS =>
            {
                buttons.push(label);
            }
            _ => {}
        }
    }

    (inputs, buttons)
}

#[cfg(target_os = "windows")]
fn extract_uia_links(
    automation: &uiautomation::UIAutomation,
    doc: &uiautomation::UIElement,
) -> Vec<UiaLinkSnapshot> {
    use uiautomation::types::{ControlType, ElementMode, TreeScope, UIProperty};
    use uiautomation::variants::Variant;

    let Ok(link_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Hyperlink as i32),
        None,
    ) else {
        return Vec::new();
    };
    let Ok(cache) = automation.create_cache_request() else {
        return Vec::new();
    };
    if cache.set_element_mode(ElementMode::None).is_err()
        || cache.add_property(UIProperty::Name).is_err()
        || cache.add_property(UIProperty::IsOffscreen).is_err()
        || cache.add_property(UIProperty::ValueValue).is_err()
    {
        return Vec::new();
    }

    let Ok(nodes) = doc.find_all_build_cache(TreeScope::Descendants, &link_cond, &cache) else {
        return Vec::new();
    };

    let mut links = Vec::new();
    for node in nodes.into_iter().take(48) {
        if node.is_cached_offscreen().unwrap_or(false) {
            continue;
        }
        let href = node
            .get_cached_property_value(UIProperty::ValueValue)
            .and_then(|v| v.get_string())
            .unwrap_or_default();
        if href.trim().is_empty() {
            continue;
        }
        let label = node.get_cached_name().unwrap_or_default().trim().to_owned();
        links.push(UiaLinkSnapshot { label, href });
        if links.len() >= 16 {
            break;
        }
    }
    links
}

#[cfg(target_os = "windows")]
#[must_use]
pub fn query_browser_document_rect(hwnd_val: isize) -> Option<ScreenRect> {
    use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::UIAutomation;

    if hwnd_val == 0 {
        return None;
    }

    let automation = UIAutomation::new()
        .or_else(|_| UIAutomation::new_direct())
        .ok()?;
    let root = automation
        .element_from_handle(Handle::from(hwnd_val))
        .ok()?;
    let doc_cond = automation
        .create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::Document as i32),
            None,
        )
        .ok()?;
    let doc = root.find_first(TreeScope::Descendants, &doc_cond).ok()?;
    let r = doc.get_bounding_rectangle().ok()?;
    let rect = ScreenRect {
        left: r.get_left(),
        top: r.get_top(),
        right: r.get_right(),
        bottom: r.get_bottom(),
    };
    if rect.right > rect.left && rect.bottom > rect.top {
        Some(rect)
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
#[must_use]
pub fn query_browser_document_rect(_hwnd_val: isize) -> Option<ScreenRect> {
    None
}

#[cfg(target_os = "windows")]
#[must_use]
pub fn extract_browser_page_snapshot(hwnd_val: isize, expected_host: &str) -> BrowserPageSnapshot {
    use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::UIAutomation;

    if hwnd_val == 0 {
        return BrowserPageSnapshot::default();
    }

    let Ok(automation) = UIAutomation::new().or_else(|_| UIAutomation::new_direct()) else {
        return BrowserPageSnapshot::default();
    };
    let Ok(root) = automation.element_from_handle(Handle::from(hwnd_val)) else {
        return BrowserPageSnapshot::default();
    };
    let Ok(doc_cond) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Document as i32),
        None,
    ) else {
        return BrowserPageSnapshot::default();
    };
    let Ok(doc) = root.find_first(TreeScope::Descendants, &doc_cond) else {
        return BrowserPageSnapshot::default();
    };

    let doc_url = read_doc_url_for_host_check(&doc);
    if !document_host_matches(doc_url.as_deref(), expected_host) {
        return BrowserPageSnapshot::default();
    }

    let raw_text = extract_uia_document_text(&automation, &doc);
    let page_excerpt = raw_text
        .as_deref()
        .and_then(|txt| normalize_uia_page_text(txt, MAX_UIA_PAGE_EXCERPT_CHARS));

    let links = extract_uia_links(&automation, &doc);
    let external_links_ctx = format_external_links_context(&links, expected_host);
    let extracted_text =
        append_external_links_to_text(raw_text, external_links_ctx, MAX_UIA_EXTRACTED_TEXT_CHARS);

    let (inputs, buttons) = extract_uia_form_controls(&automation, &doc);
    let html_snippet = build_safe_uia_form_snippet(&inputs, &buttons, &links);

    BrowserPageSnapshot {
        page_excerpt,
        extracted_text,
        html_snippet,
    }
}

#[cfg(not(target_os = "windows"))]
#[must_use]
pub fn extract_browser_page_snapshot(
    _hwnd_val: isize,
    _expected_host: &str,
) -> BrowserPageSnapshot {
    BrowserPageSnapshot::default()
}

#[cfg(test)]
mod tests {
    use super::{
        build_safe_uia_form_snippet, cluster_and_project_targets, document_host_matches,
        is_sensitive_input, is_suspicious_link, normalize_uia_page_text, HighlightTargetKind,
        UiaFormFieldSnapshot, UiaLinkSnapshot,
    };
    use crate::window_manager::{OverlayBounds, ScreenRect};

    #[test]
    fn clusters_sensitive_inputs_and_submit_button_into_normalized_overlay_box() {
        let overlay = OverlayBounds {
            x: 100,
            y: 50,
            width: 1000,
            height: 800,
        };
        let doc = ScreenRect {
            left: 100,
            top: 130,
            right: 1100,
            bottom: 850,
        };
        let sensitive_inputs = vec![
            (
                "Số điện thoại".to_owned(),
                ScreenRect {
                    left: 200,
                    top: 250,
                    right: 500,
                    bottom: 290,
                },
            ),
            (
                "Mã OTP".to_owned(),
                ScreenRect {
                    left: 200,
                    top: 310,
                    right: 500,
                    bottom: 350,
                },
            ),
        ];
        let buttons = vec![ScreenRect {
            left: 200,
            top: 370,
            right: 360,
            bottom: 410,
        }];

        let targets =
            cluster_and_project_targets(&[], &sensitive_inputs, &[], &buttons, &[], doc, overlay);

        assert_eq!(targets.len(), 1);
        let form = &targets[0];
        assert_eq!(form.kind, HighlightTargetKind::Form);
        assert_eq!(form.label, "Form lừa đảo bị chặn");
        // Cluster spanned (200,250)-(500,410), padded +12 -> (188,238)-(512,422) relative to (100,50)
        assert!((form.left_pct - 0.088).abs() < 0.002);
        assert!((form.top_pct - 0.235).abs() < 0.002);
        assert!((form.width_pct - 0.324).abs() < 0.002);
        assert!((form.height_pct - 0.230).abs() < 0.002);
    }

    #[test]
    fn clips_targets_to_document_viewport_and_filters_offscreen_elements() {
        let overlay = OverlayBounds {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        };
        let doc = ScreenRect {
            left: 0,
            top: 100,
            right: 1000,
            bottom: 800,
        };
        let sensitive_inputs = vec![
            (
                "OTP".to_owned(),
                // Above top of Document (under browser toolbar) -> ignored
                ScreenRect {
                    left: 100,
                    top: 20,
                    right: 400,
                    bottom: 60,
                },
            ),
            (
                "Mật khẩu".to_owned(),
                // Partially scrolled near bottom edge of Document -> clipped cleanly
                ScreenRect {
                    left: 100,
                    top: 760,
                    right: 400,
                    bottom: 820,
                },
            ),
        ];

        let targets =
            cluster_and_project_targets(&[], &sensitive_inputs, &[], &[], &[], doc, overlay);

        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].kind, HighlightTargetKind::SensitiveInput);
        // Bottom clipped to doc.bottom = 800 -> top ~ (760-12)/800, bottom = 800/800
        assert!(targets[0].top_pct >= 0.9);
        assert!(targets[0].top_pct + targets[0].height_pct <= 1.0001);
    }

    #[test]
    fn detects_sensitive_inputs_and_suspicious_links_accurately() {
        assert!(is_sensitive_input("Anything", true));
        assert!(is_sensitive_input("Nhập mã OTP 6 số", false));
        assert!(is_sensitive_input("Mật khẩu ví", false));
        assert!(!is_sensitive_input("Tìm kiếm sản phẩm", false));

        assert!(is_suspicious_link(
            "Nhận quà",
            "https://momo-vn.com/qua",
            Some("example.com")
        ));
        assert!(is_suspicious_link(
            "Tải app",
            "https://download.site/app.apk",
            None
        ));
        assert!(is_suspicious_link(
            "Xác minh tài khoản ngay",
            "https://weird-host.com/auth",
            Some("weird-host.com")
        ));
        assert!(!is_suspicious_link(
            "Trang chủ",
            "https://www.momo.vn/",
            Some("momo-vn.com")
        ));
    }

    #[test]
    fn normalizes_uia_document_text_and_strips_object_replacement_chars() {
        assert_eq!(normalize_uia_page_text("   \u{FFFC}  ", 1000), None);
        assert_eq!(normalize_uia_page_text("Loading...", 1000), None);

        let raw =
            "  \u{FFFC}  Thông   báo   nhận\tquà   \n\n  \x07 Vui lòng   xác   thực OTP ngay  \n";
        assert_eq!(
            normalize_uia_page_text(raw, 1000),
            Some("Thông báo nhận quà\nVui lòng xác thực OTP ngay".to_owned())
        );

        let truncated =
            normalize_uia_page_text("Cảnh báo xác thực tài khoản ngân hàng ngay lập tức", 16)
                .expect("should keep valid UTF-8 prefix");
        assert_eq!(truncated, "Cảnh báo xác thự");
    }

    #[test]
    fn builds_safe_form_snippet_only_when_inputs_exist_and_strips_link_queries() {
        assert_eq!(build_safe_uia_form_snippet(&[], &[], &[]), None);

        let inputs = vec![
            UiaFormFieldSnapshot {
                label: "Số điện thoại <script>alert(1)</script>".to_owned(),
                is_password: false,
            },
            UiaFormFieldSnapshot {
                label: "Mật khẩu \"ví\"".to_owned(),
                is_password: true,
            },
        ];
        let buttons = vec!["Đăng nhập".to_owned(), "Đăng nhập".to_owned()];
        let links = vec![
            UiaLinkSnapshot {
                label: "Nhận thưởng".to_owned(),
                href: "https://evil.xyz/claim?token=secret#frag".to_owned(),
            },
            UiaLinkSnapshot {
                label: "Bad script link".to_owned(),
                href: "javascript:alert(1)".to_owned(),
            },
        ];

        let snippet =
            build_safe_uia_form_snippet(&inputs, &buttons, &links).expect("snippet should exist");
        assert!(snippet.contains("<form data-source=\"browser-uia\">"));
        assert!(snippet.contains(
            "type=\"text\" aria-label=\"Số điện thoại &lt;script&gt;alert(1)&lt;/script&gt;\""
        ));
        assert!(snippet.contains("type=\"password\" aria-label=\"Mật khẩu &quot;ví&quot;\""));
        assert!(!snippet.contains("<script>"));
        assert_eq!(snippet.matches("<button>Đăng nhập</button>").count(), 1);
        assert!(snippet.contains("href=\"https://evil.xyz/claim\""));
        assert!(!snippet.contains("token=secret"));
        assert!(!snippet.contains("javascript:"));
    }

    #[test]
    fn builds_controls_section_snippet_without_inputs_when_buttons_or_links_exist() {
        assert_eq!(
            build_safe_uia_form_snippet(
                &[],
                &[],
                &[UiaLinkSnapshot {
                    label: "Ignored JS".to_owned(),
                    href: "javascript:void(0)".to_owned(),
                }],
            ),
            None
        );

        let snippet = build_safe_uia_form_snippet(
            &[],
            &["Nạp tiền ngay".to_owned(), "Nạp tiền ngay".to_owned()],
            &[UiaLinkSnapshot {
                label: "Nhận 888K".to_owned(),
                href: "https://bet88vip.top/promo?aff=9".to_owned(),
            }],
        )
        .expect("controls snippet should exist");
        assert!(snippet.starts_with("<section data-source=\"browser-uia-controls\">"));
        assert!(snippet.ends_with("</section>"));
        assert!(!snippet.contains("<form"));
        assert_eq!(snippet.matches("<button>Nạp tiền ngay</button>").count(), 1);
        assert!(snippet.contains("href=\"https://bet88vip.top/promo\""));
        assert!(!snippet.contains("aff=9"));
    }

    #[test]
    fn document_host_matches_allows_subdomains_and_rejects_different_hosts() {
        assert!(document_host_matches(None, "example.com"));
        assert!(document_host_matches(Some(""), "example.com"));
        assert!(document_host_matches(
            Some("https://example.com/login"),
            "example.com"
        ));
        assert!(document_host_matches(
            Some("https://www.example.com/login"),
            "example.com"
        ));
        assert!(document_host_matches(
            Some("https://example.com/login"),
            "m.example.com"
        ));
        assert!(!document_host_matches(
            Some("https://other.com/login"),
            "example.com"
        ));
    }

    #[test]
    fn formats_external_banner_links_and_preserves_them_within_text_budget() {
        use super::{append_external_links_to_text, format_external_links_context};

        let links = vec![
            UiaLinkSnapshot {
                label: "Trang chủ".to_owned(),
                href: "https://phimhay.example/moi".to_owned(),
            },
            UiaLinkSnapshot {
                label: "Nhà cái uy tín thưởng 100%".to_owned(),
                href: "https://bet88vip.top/km?ref=abc".to_owned(),
            },
        ];

        let ctx = format_external_links_context(&links, "phimhay.example")
            .expect("external link context should be produced");
        assert!(ctx.contains("bet88vip.top"));
        assert!(!ctx.contains("phimhay.example"));
        assert!(!ctx.contains("ref=abc"));

        let combined = append_external_links_to_text(
            Some("Nội dung bài viết rất dài ".repeat(10)),
            Some(ctx.clone()),
            140,
        )
        .expect("combined text should exist");
        assert!(combined.chars().count() <= 140);
        assert!(combined.contains("bet88vip.top"));
    }

    #[test]
    fn excludes_search_inputs_and_absorbs_sibling_login_inputs_into_one_form() {
        use super::{cluster_and_project_targets_with_policy, is_search_input, HighlightPolicy};

        assert!(is_search_input("Tìm kiếm bài viết", false));
        assert!(is_search_input("Nhập link, SĐT, STK cần tra cứu", false));
        assert!(!is_search_input("Mật khẩu", true));
        assert!(is_sensitive_input("Tên đăng nhập", false));

        let overlay = OverlayBounds {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        };
        let doc = ScreenRect {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        // Sibling input with generic label sits 60px above password input, plus an action button 55px below.
        let sensitive = vec![(
            "Mật khẩu".to_owned(),
            ScreenRect {
                left: 600,
                top: 300,
                right: 900,
                bottom: 340,
            },
        )];
        let fallback = vec![
            ScreenRect {
                left: 600,
                top: 230,
                right: 900,
                bottom: 270,
            },
            // Distant unrelated input on far left should not be merged
            ScreenRect {
                left: 50,
                top: 230,
                right: 300,
                bottom: 270,
            },
        ];
        let buttons = vec![ScreenRect {
            left: 600,
            top: 375,
            right: 900,
            bottom: 415,
        }];
        let policy = HighlightPolicy {
            allow_fallback_inputs: false,
            form_label: "Form đăng nhập nghi giả mạo",
            input_label: "Ô nhập mật khẩu / thông tin bị khóa",
            link_label: "Liên kết nghi ngờ bị chặn",
        };

        let targets = cluster_and_project_targets_with_policy(
            &[],
            &sensitive,
            &fallback,
            &buttons,
            &[],
            doc,
            overlay,
            policy,
        );
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].kind, HighlightTargetKind::Form);
        assert_eq!(targets[0].label, "Form đăng nhập nghi giả mạo");
        // Merged box includes sibling field top (230 - 12 = 218 -> top_pct 0.2725) and button bottom (415 + 12 = 427)
        assert!(targets[0].top_pct < 0.29);
        assert!(targets[0].top_pct + targets[0].height_pct > 0.52);
    }

    #[test]
    fn highlight_policy_adapts_labels_and_skips_unrelated_fallback_inputs() {
        use super::{cluster_and_project_targets_with_policy, highlight_policy_for_report};
        use chrono::Utc;
        use shared_contract::{
            AgentFinding, AgentKind, RecommendedAction, RiskLevel, ScanChannel, ScanReport,
            SCHEMA_VERSION,
        };
        use uuid::Uuid;

        let make_report = |signal: &str| ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id: Uuid::new_v4(),
            created_at: Utc::now(),
            channel: ScanChannel::WebUrl,
            target_preview: "https://example.invalid/".to_owned(),
            risk_level: RiskLevel::High,
            risk_score: 80,
            recommended_action: RecommendedAction::OverlayBlock,
            headline_vi: "Cảnh báo".to_owned(),
            explanation_vi: "Chi tiết".to_owned(),
            reasons_vi: Vec::new(),
            verify_questions: Vec::new(),
            agent_findings: vec![AgentFinding {
                agent: AgentKind::ContentChat,
                score: 80,
                confidence: 0.9,
                signals: vec![signal.to_owned()],
                summary_vi: "Phát hiện".to_owned(),
                latency_ms: 100,
                timed_out: false,
            }],
            applied_skills: Vec::new(),
            total_latency_ms: 100,
        };

        let otp_policy = highlight_policy_for_report(&make_report("OTP_CARD_HARVEST"));
        assert!(!otp_policy.allow_fallback_inputs);
        assert_eq!(otp_policy.form_label, "Form thu thập OTP / thẻ bị chặn");

        let gambling_policy = highlight_policy_for_report(&make_report("ONLINE_GAMBLING_BETTING"));
        assert!(!gambling_policy.allow_fallback_inputs);
        assert_eq!(gambling_policy.link_label, "Quảng cáo cá cược bị chặn");

        // When no sensitive input exists and allow_fallback_inputs is false, generic inputs must not be highlighted.
        let overlay = OverlayBounds {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        };
        let doc = ScreenRect {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 800,
        };
        let generic_only = vec![ScreenRect {
            left: 200,
            top: 200,
            right: 500,
            bottom: 240,
        }];
        let targets = cluster_and_project_targets_with_policy(
            &[],
            &[],
            &generic_only,
            &[],
            &[],
            doc,
            overlay,
            otp_policy,
        );
        assert!(targets.is_empty());
    }
}
