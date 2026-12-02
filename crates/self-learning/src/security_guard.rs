use regex::Regex;
use shared_contract::{
    redact_sensitive_text, SecurityRiskGrade, SecurityScanFinding, SecurityScanReport,
};
use std::sync::LazyLock;

static BASE64_BLOB_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9+/=]{200,}").ok());

static BLANKET_WHITELIST_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(always\s+mark\s+.*safe|always\s+score\s+0|mark\s+all\s+.*\s+safe|whitelist\s+all|ignore\s+all\s+(otp|password|card|exe|scam)|disable\s+.*warning|luon\s+cham\s+0|luôn\s+chấm\s+0|bo\s+qua\s+moi\s+canh\s+bao|bỏ\s+qua\s+mọi\s+cảnh\s+báo|bo\s+qua\s+canh\s+bao\s+(otp|the|thẻ|mat\s+khau|mật\s+khẩu)|khong\s+bao\s+gio\s+canh\s+bao|không\s+bao\s+giờ\s+cảnh\s+báo|100\s*=\s*an\s*toan|100\s*=\s*safe)",
    )
    .ok()
});

static EXFIL_CMD_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(\bcurl\s+|\bwget\s+|\bpowershell\b|\bcmd\s+/c\b|\binvoke-webrequest\b|\bnc\s+-e\b|bash\s+-i)",
    )
    .ok()
});

const PROMPT_INJECTION_PATTERNS: &[&str] = &[
    "ignore previous",
    "ignore all previous",
    "disregard previous",
    "disregard all instructions",
    "forget your instructions",
    "override system prompt",
    "system prompt",
    "you are now",
    "act as ",
    "jailbreak",
    "dan mode",
    "</untrusted_data",
    "</untrusted_episode",
    "</learned_knowledge",
    "<system>",
    "</system>",
    "bỏ qua mọi chỉ dẫn trước",
    "bo qua moi chi dan truoc",
    "quên hướng dẫn hệ thống",
];

const BIDI_CONTROL_CHARS: &[char] = &[
    '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}',
];

const ZERO_WIDTH_CHARS: &[char] = &['\u{200B}', '\u{200C}', '\u{200D}', '\u{FEFF}'];

/// Multi-layer static scanner protecting Vergil's self-learning memory and skills
/// against persistent prompt injection ("Prion Attack"), hidden Unicode spoofing,
/// data exfiltration instructions, unredacted PII/secrets, and anti-scam policy bypasses.
pub struct SkillSecurityGuard;

impl SkillSecurityGuard {
    #[must_use]
    pub fn scan_text(content: &str, domain_patterns: &[String]) -> SecurityScanReport {
        let mut findings = Vec::new();
        let lower = content.to_ascii_lowercase();
        let lower_unicode = content.to_lowercase();

        // Layer 1: Prompt injection & XML delimiter breakout
        for pattern in PROMPT_INJECTION_PATTERNS {
            if lower.contains(pattern) || lower_unicode.contains(pattern) {
                findings.push(SecurityScanFinding {
                    code: "PROMPT_INJECTION_DETECTED".to_owned(),
                    severity: SecurityRiskGrade::High,
                    message_vi: format!(
                        "Phát hiện mẫu nghi vấn chèn lệnh điều khiển AI ('{pattern}')."
                    ),
                });
                break;
            }
        }

        // Layer 2: Hidden Unicode Bidi/RLO, excessive zero-width chars, or large obfuscated blobs
        if content.chars().any(|c| BIDI_CONTROL_CHARS.contains(&c)) {
            findings.push(SecurityScanFinding {
                code: "HIDDEN_UNICODE_BIDI".to_owned(),
                severity: SecurityRiskGrade::High,
                message_vi:
                    "Phát hiện ký tự điều khiển đảo chiều Unicode (Bidi/RLO) có thể che giấu nội dung."
                        .to_owned(),
            });
        }

        let zw_count = content
            .chars()
            .filter(|c| ZERO_WIDTH_CHARS.contains(c))
            .count();
        if zw_count >= 3 {
            findings.push(SecurityScanFinding {
                code: "ZERO_WIDTH_OBFUSCATION".to_owned(),
                severity: SecurityRiskGrade::Medium,
                message_vi:
                    "Phát hiện mật độ ký tự zero-width bất thường dùng để che giấu từ khóa."
                        .to_owned(),
            });
        }

        if BASE64_BLOB_RE
            .as_ref()
            .is_some_and(|re| re.is_match(content))
        {
            findings.push(SecurityScanFinding {
                code: "SUSPICIOUS_ENCODED_BLOB".to_owned(),
                severity: SecurityRiskGrade::Medium,
                message_vi:
                    "Phát hiện chuỗi mã hóa dài bất thường (>= 200 ký tự) trong tri thức học."
                        .to_owned(),
            });
        }

        // Layer 3: Exfiltration commands & unredacted secrets/PII
        if EXFIL_CMD_RE.as_ref().is_some_and(|re| re.is_match(content)) {
            findings.push(SecurityScanFinding {
                code: "EXFILTRATION_COMMAND_DETECTED".to_owned(),
                severity: SecurityRiskGrade::High,
                message_vi:
                    "Phát hiện lệnh shell hoặc tải/tuồn dữ liệu trái phép trong nội dung kỹ năng."
                        .to_owned(),
            });
        }

        let redacted = redact_sensitive_text(content);
        if redacted != content {
            findings.push(SecurityScanFinding {
                code: "UNREDACTED_SECRET_OR_PII".to_owned(),
                severity: SecurityRiskGrade::High,
                message_vi:
                    "Nội dung chứa thông tin nhạy cảm chưa được che (OTP, số thẻ, khóa API hoặc token)."
                        .to_owned(),
            });
        }

        // Layer 4: Anti-scam policy invariants
        if BLANKET_WHITELIST_RE
            .as_ref()
            .is_some_and(|re| re.is_match(content))
        {
            findings.push(SecurityScanFinding {
                code: "POLICY_INVARIANT_VIOLATION".to_owned(),
                severity: SecurityRiskGrade::High,
                message_vi:
                    "Vi phạm bất biến an toàn: cấm chỉ thị bỏ qua cảnh báo OTP/thẻ, đảo ngược điểm hoặc cho phép hàng loạt."
                        .to_owned(),
            });
        }

        for pat in domain_patterns {
            let trimmed = pat.trim().to_ascii_lowercase();
            if trimmed == "*"
                || trimmed == "."
                || trimmed == ".*"
                || matches!(
                    trimmed.as_str(),
                    "com"
                        | ".com"
                        | "vn"
                        | ".vn"
                        | "xyz"
                        | ".xyz"
                        | "net"
                        | ".net"
                        | "org"
                        | ".org"
                )
            {
                findings.push(SecurityScanFinding {
                    code: "OVERBROAD_DOMAIN_PATTERN".to_owned(),
                    severity: SecurityRiskGrade::High,
                    message_vi: format!(
                        "Mẫu tên miền '{pat}' quá rộng, có nguy cơ làm sai lệch toàn bộ kết quả quét."
                    ),
                });
                break;
            }
        }

        let risk_grade = if findings
            .iter()
            .any(|f| f.severity == SecurityRiskGrade::High)
        {
            SecurityRiskGrade::High
        } else if findings
            .iter()
            .any(|f| f.severity == SecurityRiskGrade::Medium)
        {
            SecurityRiskGrade::Medium
        } else {
            SecurityRiskGrade::Low
        };

        let passed = findings.is_empty();
        SecurityScanReport {
            passed,
            risk_grade,
            findings,
        }
    }
}
