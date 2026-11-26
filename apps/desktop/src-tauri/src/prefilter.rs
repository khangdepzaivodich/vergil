use crate::local_store::LocalStore;
use chrono::Utc;
use shared_contract::{
    redact_url_for_preview, RecommendedAction, RiskLevel, ScanChannel, ScanReport, ThreatListKind,
    VerifyQuestion, SCHEMA_VERSION,
};
use uuid::Uuid;

const VN_FINANCE_DOMAINS: &[&str] = &[
    "momo.vn",
    "zalopay.vn",
    "vnpay.vn",
    "viettelmoney.vn",
    "shopeepay.vn",
    "vietcombank.com.vn",
    "techcombank.com",
    "techcombank.com.vn",
    "bidv.com.vn",
    "agribank.com.vn",
    "mbbank.com.vn",
    "vpbank.com.vn",
    "acb.com.vn",
    "tpb.vn",
    "sacombank.com.vn",
    "vietinbank.vn",
    "vib.com.vn",
    "shb.com.vn",
    "ocb.com.vn",
    "hdbank.com.vn",
    "dichvucong.gov.vn",
    "gdt.gov.vn",
    "vneid.gov.vn",
    "baohiemxahoi.gov.vn",
];

const FAST_LOOKALIKE_BRANDS: &[(&str, &str, &str)] = &[
    ("momo", "MoMo", "momo.vn"),
    ("vietcombank", "Vietcombank", "vietcombank.com.vn"),
    ("techcombank", "Techcombank", "techcombank.com.vn"),
    ("bidv", "BIDV", "bidv.com.vn"),
    ("agribank", "Agribank", "agribank.com.vn"),
    ("mbbank", "MB Bank", "mbbank.com.vn"),
    ("vpbank", "VPBank", "vpbank.com.vn"),
    ("zalopay", "ZaloPay", "zalopay.vn"),
    ("vnpay", "VNPay", "vnpay.vn"),
    ("vietinbank", "VietinBank", "vietinbank.vn"),
    ("sacombank", "Sacombank", "sacombank.com.vn"),
    (
        "dichvucong",
        "Cổng Dịch vụ công Quốc gia",
        "dichvucong.gov.vn",
    ),
    ("vneid", "VNeID", "vneid.gov.vn"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalLookalikeHit {
    pub brand_name: &'static str,
    pub official_domain: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LocalPrefilterOutcome {
    RemoteAccessUrgent { report: ScanReport },
    BlockBlacklisted { report: ScanReport },
    AllowWhitelisted { reason_vi: String },
    EscalateToScan { reason: &'static str },
    ContinueToTriage,
}

#[must_use]
pub fn is_vn_finance_or_gov_host(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    VN_FINANCE_DOMAINS
        .iter()
        .any(|&domain| normalized == domain || normalized.ends_with(&format!(".{domain}")))
}

#[must_use]
pub fn detect_fast_vn_lookalike(host: &str) -> Option<LocalLookalikeHit> {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() || is_vn_finance_or_gov_host(&normalized) {
        return None;
    }

    let labels: Vec<&str> = normalized.split('.').filter(|s| !s.is_empty()).collect();
    if labels.iter().any(|lbl| lbl.starts_with("xn--")) {
        return Some(LocalLookalikeHit {
            brand_name: "Punycode/IDN",
            official_domain: "idn",
        });
    }

    for &(token, brand_name, official_domain) in FAST_LOOKALIKE_BRANDS {
        let matched = labels.iter().any(|lbl| {
            *lbl == token
                || lbl.contains(&format!("{token}-"))
                || lbl.contains(&format!("-{token}"))
                || (token.len() >= 5 && lbl.contains(token))
        });
        if matched {
            return Some(LocalLookalikeHit {
                brand_name,
                official_domain,
            });
        }
    }

    None
}

#[must_use]
pub fn evaluate_url_prefilter(
    url: &str,
    host: &str,
    active_remote_tools: &[String],
    local_store: Option<&LocalStore>,
) -> LocalPrefilterOutcome {
    let started = std::time::Instant::now();
    if is_vn_finance_or_gov_host(host) && !active_remote_tools.is_empty() {
        let preview = redact_url_for_preview(url);
        let tools_label = active_remote_tools.join(", ");
        let elapsed_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
        let report = ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id: Uuid::new_v4(),
            created_at: Utc::now(),
            channel: ScanChannel::RemoteAccess,
            target_preview: preview,
            risk_level: RiskLevel::Critical,
            risk_score: 99,
            recommended_action: RecommendedAction::OverlayBlock,
            headline_vi: format!(
                "Cảnh báo khẩn cấp: Đang mở {tools_label} khi truy cập {host}"
            ),
            explanation_vi: format!(
                "Phát hiện phần mềm điều khiển màn hình từ xa ({tools_label}) đang chạy song song trong lúc bạn mở trang tài chính/dịch vụ công ({host}). Kẻ gian có thể chiếm quyền thao tác hoặc đọc trộm mã OTP."
            ),
            reasons_vi: vec![
                format!("Phần mềm điều khiển từ xa đang hoạt động: {tools_label}."),
                format!("Trang đang mở liên quan tới ngân hàng/ví/dịch vụ công: {host}."),
            ],
            verify_questions: vec![
                VerifyQuestion {
                    question_vi: "Có ai tự xưng nhân viên ngân hàng, công an hoặc hỗ trợ kỹ thuật yêu cầu bạn bật phần mềm điều khiển từ xa không?".to_owned(),
                    safe_answer_hint_vi: "Ngân hàng và cơ quan nhà nước KHÔNG BAO GIỜ yêu cầu cài AnyDesk, UltraViewer hay TeamViewer để hỗ trợ.".to_owned(),
                },
                VerifyQuestion {
                    question_vi: "Bạn có đang chuẩn bị đăng nhập, nhập mã OTP hoặc xác nhận chuyển tiền khi người khác xem màn hình không?".to_owned(),
                    safe_answer_hint_vi: "Hãy tắt ngay phần mềm điều khiển từ xa trước khi thực hiện mọi giao dịch tài chính.".to_owned(),
                },
            ],
            shareable_summary_vi: format!(
                "[Vergil] CẢNH BÁO KHẨN (99/100): Phát hiện {tools_label} đang chạy cùng lúc với trang {host}. Khuyến nghị tắt ngay điều khiển từ xa và không nhập OTP/mật khẩu."
            ),
            agent_findings: Vec::new(),
            total_latency_ms: elapsed_ms,
        };
        return LocalPrefilterOutcome::RemoteAccessUrgent { report };
    }

    if let Some(entry) = local_store.and_then(|store| store.lookup_domain_threat(host)) {
        match entry.list_kind {
            ThreatListKind::Blacklist => {
                let preview = redact_url_for_preview(url);
                let reason = entry.reason_vi.clone().unwrap_or_else(|| {
                    "Tên miền nằm trong danh sách cảnh báo lừa đảo cộng đồng.".to_owned()
                });
                let elapsed_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
                let report = ScanReport {
                    schema_version: SCHEMA_VERSION.to_owned(),
                    scan_id: Uuid::new_v4(),
                    created_at: Utc::now(),
                    channel: ScanChannel::WebUrl,
                    target_preview: preview,
                    risk_level: RiskLevel::Critical,
                    risk_score: 95,
                    recommended_action: RecommendedAction::OverlayBlock,
                    headline_vi: format!(
                        "Cảnh báo nguy hiểm: {} thuộc danh sách chặn cộng đồng",
                        entry.indicator_value
                    ),
                    explanation_vi: format!(
                        "Tên miền {} đã bị cộng đồng cảnh báo và đồng bộ cục bộ: {reason}",
                        entry.indicator_value
                    ),
                    reasons_vi: vec![
                        reason,
                        format!("Chỉ báo trùng khớp trong bộ nhớ cục bộ: {}", entry.indicator_value),
                    ],
                    verify_questions: vec![
                        VerifyQuestion {
                            question_vi: "Bạn nhận được đường link này từ tin nhắn lạ hay lời mời nhận thưởng/xác minh gấp?".to_owned(),
                            safe_answer_hint_vi: "Không đăng nhập hoặc nhập OTP trên các tên miền đã bị cộng đồng gắn cờ.".to_owned(),
                        },
                        VerifyQuestion {
                            question_vi: "Bạn đã kiểm tra lại địa chỉ chính thức bằng cách tự mở ứng dụng/trang chủ thay vì bấm link chưa?".to_owned(),
                            safe_answer_hint_vi: "Luôn truy cập trực tiếp từ ứng dụng chính thức hoặc bookmark tin cậy.".to_owned(),
                        },
                    ],
                    shareable_summary_vi: format!(
                        "[Vergil] Cảnh báo NGUY HIỂM (95/100) với {}: tên miền nằm trong danh sách chặn cộng đồng. Tuyệt đối KHÔNG nhập thông tin.",
                        entry.indicator_value
                    ),
                    agent_findings: Vec::new(),
                    total_latency_ms: elapsed_ms,
                };
                return LocalPrefilterOutcome::BlockBlacklisted { report };
            }
            ThreatListKind::Whitelist => {
                let reason_vi = entry.reason_vi.unwrap_or_else(|| {
                    "Tên miền nằm trong danh sách an toàn cộng đồng.".to_owned()
                });
                return LocalPrefilterOutcome::AllowWhitelisted { reason_vi };
            }
        }
    }

    if detect_fast_vn_lookalike(host).is_some() {
        return LocalPrefilterOutcome::EscalateToScan {
            reason: "LOCAL_LOOKALIKE_HIT",
        };
    }

    LocalPrefilterOutcome::ContinueToTriage
}

#[cfg(test)]
mod tests {
    use super::{
        detect_fast_vn_lookalike, evaluate_url_prefilter, is_vn_finance_or_gov_host,
        LocalPrefilterOutcome,
    };
    use crate::local_store::LocalStore;
    use chrono::Utc;
    use shared_contract::{
        RecommendedAction, RiskLevel, ScanChannel, ThreatEntry, ThreatIndicatorType, ThreatListKind,
    };
    use uuid::Uuid;

    #[test]
    fn remote_access_guard_triggers_immediately_on_official_vn_bank_with_anydesk() {
        assert!(is_vn_finance_or_gov_host("vcbdigibank.vietcombank.com.vn"));
        assert!(is_vn_finance_or_gov_host("momo.vn"));
        assert!(!is_vn_finance_or_gov_host("momo-vn.com"));

        let outcome = evaluate_url_prefilter(
            "https://vcbdigibank.vietcombank.com.vn/login",
            "vcbdigibank.vietcombank.com.vn",
            &["AnyDesk".to_owned()],
            None,
        );
        match outcome {
            LocalPrefilterOutcome::RemoteAccessUrgent { report } => {
                assert_eq!(report.channel, ScanChannel::RemoteAccess);
                assert_eq!(report.risk_level, RiskLevel::Critical);
                assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
                assert!(report.headline_vi.contains("AnyDesk"));
                assert_eq!(report.verify_questions.len(), 2);
            }
            other => panic!("expected RemoteAccessUrgent, got {other:?}"),
        }
    }

    #[test]
    fn prefilter_blocks_sqlite_blacklisted_domain_and_allows_whitelisted_domain() {
        let store = LocalStore::open_in_memory().expect("sqlite should open");
        let now = Utc::now();
        store
            .upsert_threats(&[
                ThreatEntry {
                    threat_id: Uuid::new_v4(),
                    list_kind: ThreatListKind::Blacklist,
                    indicator_type: ThreatIndicatorType::Domain,
                    indicator_value: "scam-momo-qua.xyz".to_owned(),
                    reason_vi: Some("Trang giả mạo tặng quà MoMo".to_owned()),
                    confidence: 0.99,
                    updated_at: now,
                    is_active: true,
                },
                ThreatEntry {
                    threat_id: Uuid::new_v4(),
                    list_kind: ThreatListKind::Whitelist,
                    indicator_type: ThreatIndicatorType::Domain,
                    indicator_value: "trusted-partner.vn".to_owned(),
                    reason_vi: Some("Đối tác chính thức".to_owned()),
                    confidence: 1.0,
                    updated_at: now,
                    is_active: true,
                },
            ])
            .expect("upsert threats");

        let blocked = evaluate_url_prefilter(
            "https://login.scam-momo-qua.xyz/otp",
            "login.scam-momo-qua.xyz",
            &[],
            Some(&store),
        );
        assert!(matches!(
            blocked,
            LocalPrefilterOutcome::BlockBlacklisted { .. }
        ));

        let allowed = evaluate_url_prefilter(
            "https://trusted-partner.vn/home",
            "trusted-partner.vn",
            &[],
            Some(&store),
        );
        assert!(matches!(
            allowed,
            LocalPrefilterOutcome::AllowWhitelisted { .. }
        ));
    }

    #[test]
    fn fast_lookalike_flags_brand_spoofs_without_flagging_official_domains() {
        assert!(detect_fast_vn_lookalike("momo.vn").is_none());
        assert!(detect_fast_vn_lookalike("pay.momo.vn").is_none());
        assert!(detect_fast_vn_lookalike("vcbdigibank.vietcombank.com.vn").is_none());
        assert!(detect_fast_vn_lookalike("github.com").is_none());

        assert!(detect_fast_vn_lookalike("momo-vn.com").is_some());
        assert!(detect_fast_vn_lookalike("vietcombank.com.vn.evil.top").is_some());
        assert!(detect_fast_vn_lookalike("vneid-xacminh.xyz").is_some());
        assert!(detect_fast_vn_lookalike("xn--mmo-1na.vn").is_some());
    }

    #[test]
    fn prefilter_completes_under_10ms_budget() {
        let store = LocalStore::open_in_memory().expect("sqlite should open");
        let now = Utc::now();
        let entries: Vec<ThreatEntry> = (0..100)
            .map(|idx| ThreatEntry {
                threat_id: Uuid::new_v4(),
                list_kind: ThreatListKind::Blacklist,
                indicator_type: ThreatIndicatorType::Domain,
                indicator_value: format!("scam-site-{idx}.xyz"),
                reason_vi: Some("Test entry".to_owned()),
                confidence: 0.95,
                updated_at: now,
                is_active: true,
            })
            .collect();
        store.upsert_threats(&entries).expect("seed threats");

        let cases = [
            (
                "https://login.scam-site-50.xyz/otp",
                "login.scam-site-50.xyz",
            ),
            ("https://momo-vn.com/login", "momo-vn.com"),
            ("https://example.org/docs", "example.org"),
            (
                "https://vcbdigibank.vietcombank.com.vn/",
                "vcbdigibank.vietcombank.com.vn",
            ),
        ];

        let started = std::time::Instant::now();
        let iterations = 40u32;
        for idx in 0..iterations {
            let (url, host) = cases[(idx as usize) % cases.len()];
            let _ = evaluate_url_prefilter(url, host, &[], Some(&store));
        }
        let avg = started.elapsed() / iterations;
        assert!(
            avg < std::time::Duration::from_millis(10),
            "expected < 10ms average prefilter latency, got {avg:?}"
        );
    }
}
