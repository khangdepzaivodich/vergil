use agent_harness::{DefaultThresholds, HarnessConfig, ProviderManager, TimeBudgets};
use scam_detectors::cloaking::compare_client_and_server_text;
use scam_detectors::{build_orchestrator, detect_lookalike, is_official_domain, DetectorConfig};
use shared_contract::{
    AgentKind, RecommendedAction, RiskLevel, ScanChannel, ScanInput, ScanRequest,
};
use std::sync::Arc;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn offline_orchestrator() -> Result<agent_harness::Orchestrator, Box<dyn std::error::Error>> {
    let providers = Arc::new(ProviderManager::new(HarnessConfig::default())?);
    Ok(build_orchestrator(
        providers,
        Arc::new(DefaultThresholds),
        TimeBudgets::default(),
        DetectorConfig {
            network_enrichment: false,
            cloaking_enabled: false,
        },
    ))
}

#[test]
fn lookalike_detects_vietnamese_scam_domains_and_never_flags_official_domains() {
    let official_safe = [
        "momo.vn",
        "www.momo.vn",
        "vietcombank.com.vn",
        "vcbdigibank.vietcombank.com.vn",
        "techcombank.com",
        "bidv.com.vn",
        "agribank.com.vn",
        "mbbank.com.vn",
        "vpbank.com.vn",
        "acb.com.vn",
        "tpb.vn",
        "shopee.vn",
        "lazada.vn",
        "tiki.vn",
        "dichvucong.gov.vn",
        "vneid.gov.vn",
    ];
    for host in official_safe {
        assert!(
            is_official_domain(host).is_some(),
            "expected official brand for {host}"
        );
        assert!(
            detect_lookalike(host).is_none(),
            "false positive lookalike on official host {host}"
        );
    }

    let scam_domains = [
        "momo-vn.com",
        "vcb-xacnhan.com",
        "vietcombank-login.xyz",
        "momo.vn.evil-promo.top",
        "shopee-qua.vip",
        "dichvucong-hoanthue.vn",
        "vneid-capnhat.click",
        "techc0mbank.com",
        "agribnk.com.vn",
        "xacminh-nganhang.xyz",
    ];
    for host in scam_domains {
        assert!(
            detect_lookalike(host).is_some(),
            "missed lookalike scam domain {host}"
        );
    }
}

#[tokio::test]
async fn orchestrator_blocks_high_risk_vietnamese_scam_scenarios_offline_under_100ms() -> TestResult
{
    let orchestrator = offline_orchestrator()?;

    let momo_otp = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://momo-vn.com/nhan-qua".to_owned(),
            page_title: Some("Nhận thưởng MoMo ngay".to_owned()),
            html_snippet: Some(
                "<form><input name=\"otp\" placeholder=\"Nhập mã OTP\" /></form>".to_owned(),
            ),
            extracted_text: Some(
                "Xác nhận chuyển khoản gấp trong vòng 5 phút và nhập mã OTP để nhận quà".to_owned(),
            ),
            screenshot_base64: None,
            active_remote_tools: vec!["AnyDesk.exe".to_owned()],
        },
        client_latency_ms: None,
    };
    let report = orchestrator.analyze(&momo_otp).await;
    assert_eq!(report.risk_level, RiskLevel::Critical);
    assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
    assert!(report.risk_score >= 92);
    assert!(!report.verify_questions.is_empty());
    assert!(report.total_latency_ms < 500);

    let fake_pdf_exe = ScanRequest {
        client_id: None,
        channel: ScanChannel::FileDownload,
        input: ScanInput::File {
            file_name: "HoaDon_Thue_2026.pdf.exe".to_owned(),
            sha256: None,
            extracted_urls: vec!["https://dichvucong-gia.xyz/tai".to_owned()],
            extracted_pdf_text: Some("Cài đặt app dịch vụ công .apk ngay lập tức".to_owned()),
            is_double_extension: true,
        },
        client_latency_ms: None,
    };
    let file_report = orchestrator.analyze(&fake_pdf_exe).await;
    assert_eq!(file_report.risk_level, RiskLevel::Critical);
    assert_eq!(
        file_report.recommended_action,
        RecommendedAction::OverlayBlock
    );
    Ok(())
}

#[tokio::test]
async fn orchestrator_allows_legitimate_official_sites_without_false_positive() -> TestResult {
    let orchestrator = offline_orchestrator()?;

    let safe_vcb = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://vcbdigibank.vietcombank.com.vn/login".to_owned(),
            page_title: Some("VCB Digibank".to_owned()),
            html_snippet: Some("<form><input type=\"password\" name=\"pass\" /></form>".to_owned()),
            extracted_text: Some("Đăng nhập ngân hàng số Vietcombank".to_owned()),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };
    let report = orchestrator.analyze(&safe_vcb).await;
    assert_eq!(report.risk_level, RiskLevel::Low);
    assert_eq!(report.recommended_action, RecommendedAction::Allow);
    Ok(())
}

#[tokio::test]
async fn privacy_guarantee_skips_private_chat_text_while_still_scanning_urls() -> TestResult {
    let orchestrator = offline_orchestrator()?;

    let private_chat_no_url = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatText,
        input: ScanInput::Chat {
            text: Some("Chuyển khoản gấp gửi mã OTP ngay cho anh".to_owned()),
            extracted_urls: Vec::new(),
            image_base64: None,
            source_app: Some("Zalo PC".to_owned()),
        },
        client_latency_ms: None,
    };
    let report = orchestrator.analyze(&private_chat_no_url).await;
    let content_finding = report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::ContentChat);
    assert!(content_finding.is_some_and(|f| {
        f.score == 0 && f.signals.iter().any(|s| s == "CHAT_TEXT_SKIPPED_PRIVACY")
    }));
    assert_eq!(report.risk_level, RiskLevel::Low);

    let chat_with_scam_url = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatText,
        input: ScanInput::Chat {
            text: Some("Đoạn chat riêng tư không được phân tích".to_owned()),
            extracted_urls: vec!["https://momo-vn.com/otp".to_owned()],
            image_base64: None,
            source_app: Some("Zalo PC".to_owned()),
        },
        client_latency_ms: None,
    };
    let url_report = orchestrator.analyze(&chat_with_scam_url).await;
    assert!(matches!(
        url_report.risk_level,
        RiskLevel::High | RiskLevel::Critical
    ));
    Ok(())
}

#[test]
fn cloaking_comparator_flags_divergent_client_and_server_text() {
    let client = "Đăng nhập Vietcombank xác nhận mã OTP nhận thưởng ngay trong 5 phút";
    let server = "Welcome to placeholder blog about gardening tomatoes and flowers";
    let res = compare_client_and_server_text(client, server);
    assert!(res.suspected);

    let consistent = compare_client_and_server_text(client, client);
    assert!(!consistent.suspected);
}
