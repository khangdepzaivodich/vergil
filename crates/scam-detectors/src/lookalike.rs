use crate::brands_vn::{is_official_domain, BrandCategory, BrandEntry, VN_BRANDS};
use strsim::levenshtein;

const RISKY_TLDS: &[&str] = &[
    "xyz", "top", "vip", "icu", "click", "tk", "ml", "ga", "cf", "gq", "buzz", "work", "cfd",
    "sbs", "quest", "shop",
];

const PHISHING_KEYWORDS_VN: &[&str] = &[
    "xacminh",
    "xacnhan",
    "nhanthuong",
    "nhanqua",
    "hoanthue",
    "chuyenkhoan",
    "nganhang",
    "vaytien",
    "otp",
    "dangnhap",
    "login",
    "verify",
    "baomat",
    "capnhat",
    "khuyenmai",
    "cong-an",
    "congan",
    "signin",
    "secure",
    "account",
    "support",
    "recover",
    "unlock",
    "suspended",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookalikeMatch {
    pub brand_id: &'static str,
    pub display_name: &'static str,
    pub official_domain: &'static str,
    pub signal_code: String,
    pub summary_vi: String,
    pub score: u8,
}

/// Normalizes common Unicode homograph confusables (Cyrillic/Greek/leet digits) into ASCII.
#[must_use]
pub fn normalize_confusables(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let mapped = match ch {
            'а' | 'А' | 'α' | 'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ă' => 'a',
            'е' | 'Е' | 'ε' | 'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' => 'e',
            'о' | 'О' | 'ο' | '0' | 'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ơ' => 'o',
            'р' | 'Р' | 'ρ' => 'p',
            'с' | 'С' => 'c',
            'х' | 'Х' => 'x',
            'і' | 'І' | 'ı' | '1' | 'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' => 'i',
            'у' | 'У' | 'ý' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
            'к' | 'К' => 'k',
            'м' | 'М' => 'm',
            'т' | 'Т' => 't',
            'н' | 'Н' => 'h',
            'в' | 'В' => 'b',
            'đ' | 'Đ' => 'd',
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' => 'u',
            other => other.to_ascii_lowercase(),
        };
        out.push(mapped);
    }
    out
}

/// Detects Vietnamese brand lookalikes, homographs/punycode spoofing, subdomain spoofing,
/// hyphenated brand variants, and typosquatting (`US-10`). Returns `None` for verified official
/// domains so legitimate sites never trigger false positives.
#[must_use]
pub fn detect_lookalike(raw_host: &str) -> Option<LookalikeMatch> {
    let host_ascii = raw_host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host_ascii.is_empty() || is_official_domain(&host_ascii).is_some() {
        return None;
    }

    let has_punycode = host_ascii.contains("xn--");
    let (unicode_host, _res) = idna::domain_to_unicode(&host_ascii);
    let confusable_host = normalize_confusables(&unicode_host);

    if has_punycode {
        if let Some(brand) = is_official_domain(&confusable_host) {
            return Some(build_match(
                brand,
                format!("LOOKALIKE_PUNYCODE_{}", brand.id),
                format!(
                    "Tên miền sử dụng ký tự quốc tế giả mạo (punycode/homograph) thương hiệu {} (chính thức: {}).",
                    brand.display_name, brand.official_domains[0]
                ),
                96,
            ));
        }
    }

    let labels: Vec<&str> = confusable_host
        .split('.')
        .filter(|s| !s.is_empty())
        .collect();
    if labels.len() < 2 {
        return None;
    }

    let registrable_label = extract_registrable_label(&labels);
    let subdomain_labels = &labels[..labels.len().saturating_sub(2)];

    let tld_label = labels.last().copied().unwrap_or("");
    let compact_host = confusable_host.replace(['.', '-'], "");
    let corroborated = RISKY_TLDS.contains(&tld_label)
        || PHISHING_KEYWORDS_VN
            .iter()
            .any(|kw| compact_host.contains(&kw.replace('-', "")));

    for brand in VN_BRANDS {
        // Common-word global brands (apple, google) only match by name when something else looks
        // phishy; otherwise `apple-recipes.com` or `google-analytics.com` would be flagged.
        let global = brand.category == BrandCategory::Global;
        let name_match_allowed = !global || corroborated;

        // 1. Subdomain spoofing: e.g., momo.vn.evil.top or vietcombank-login.attacker.xyz
        if name_match_allowed
            && subdomain_labels
                .iter()
                .any(|sub| matches_brand_token(sub, brand))
        {
            return Some(build_match(
                brand,
                format!("LOOKALIKE_SUBDOMAIN_{}", brand.id),
                format!(
                    "Tên miền nhét tên {} vào tên miền phụ để đánh lừa (tên miền thật: {}).",
                    brand.display_name, brand.official_domains[0]
                ),
                95,
            ));
        }

        // 2. Registrable label contains brand token with hyphen/suffix or wrong TLD (e.g., momo-vn.com, vcb-xacnhan.com)
        if name_match_allowed && matches_brand_token(registrable_label, brand) {
            return Some(build_match(
                brand,
                format!("LOOKALIKE_BRAND_{}", brand.id),
                format!(
                    "Tên miền {host_ascii} giả mạo thương hiệu {} (tên miền chính thức là {}).",
                    brand.display_name, brand.official_domains[0]
                ),
                94,
            ));
        }

        // 3. Typosquatting via Levenshtein edit distance <= 2 on labels >= 4 chars
        let compact_label = registrable_label.replace('-', "");
        for &token in brand.brand_tokens {
            let min_token_len = if global { 6 } else { 4 };
            if token.len() < min_token_len || compact_label.len() < 4 {
                continue;
            }
            let dist = levenshtein(&compact_label, token);
            let max_dist = if token.len() >= 7 { 2 } else { 1 };
            if dist > 0 && dist <= max_dist {
                return Some(build_match(
                    brand,
                    format!("LOOKALIKE_TYPOSQUAT_{}", brand.id),
                    format!(
                        "Tên miền {host_ascii} gần giống bất thường với thương hiệu {} (chính thức: {}).",
                        brand.display_name, brand.official_domains[0]
                    ),
                    88,
                ));
            }
        }
    }

    // 4. High-risk TLD combined with Vietnamese financial/government phishing keywords
    let tld = labels.last().copied().unwrap_or("");
    let compact_all = confusable_host.replace(['.', '-'], "");
    if RISKY_TLDS.contains(&tld)
        && PHISHING_KEYWORDS_VN
            .iter()
            .any(|kw| compact_all.contains(&kw.replace('-', "")))
    {
        return Some(LookalikeMatch {
            brand_id: "GENERIC_FINANCE",
            display_name: "Tài chính / Dịch vụ công",
            official_domain: ".gov.vn / ngân hàng chính thức",
            signal_code: "LOOKALIKE_RISKY_TLD_KEYWORD".to_owned(),
            summary_vi: format!(
                "Tên miền {host_ascii} dùng đuôi .{tld} rủi ro cao kết hợp từ khóa xác minh/tài chính."
            ),
            score: 80,
        });
    }

    None
}

fn matches_brand_token(label: &str, brand: &BrandEntry) -> bool {
    let parts: Vec<&str> = label.split('-').filter(|p| !p.is_empty()).collect();
    for &token in brand.brand_tokens {
        if token.len() <= 3 {
            // Short aliases (vcb, tcb) only match exact hyphenated tokens to avoid false positives
            if parts.contains(&token) && parts.len() >= 2 {
                return true;
            }
            continue;
        }
        if label == token || parts.contains(&token) {
            return true;
        }
        if brand.category != BrandCategory::Global && label.contains(token) {
            return true;
        }
    }
    false
}

fn extract_registrable_label<'a>(labels: &[&'a str]) -> &'a str {
    let len = labels.len();
    if len >= 3 {
        let second_level = labels[len - 2];
        let tld = labels[len - 1];
        if tld == "vn" && matches!(second_level, "com" | "gov" | "edu" | "org" | "net" | "biz") {
            return labels[len - 3];
        }
    }
    labels[len - 2]
}

fn build_match(
    brand: &'static BrandEntry,
    signal_code: String,
    summary_vi: String,
    score: u8,
) -> LookalikeMatch {
    LookalikeMatch {
        brand_id: brand.id,
        display_name: brand.display_name,
        official_domain: brand.official_domains[0],
        signal_code,
        summary_vi,
        score,
    }
}
