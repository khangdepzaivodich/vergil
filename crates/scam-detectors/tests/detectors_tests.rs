use agent_harness::{
    DefaultThresholds, HarnessConfig, HarnessError, OpenAiCompatConfig, ProviderManager,
    TimeBudgets,
};
use scam_detectors::cloaking::compare_client_and_server_text;
use scam_detectors::{build_orchestrator, detect_lookalike, is_official_domain, DetectorConfig};
use serde_json::json;
use shared_contract::{
    AgentKind, RecommendedAction, RiskLevel, ScanChannel, ScanInput, ScanRequest,
};
use std::sync::Arc;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn build_with_base_url(base_url: String) -> Result<agent_harness::Orchestrator, HarnessError> {
    let cfg = HarnessConfig {
        openai_compat: OpenAiCompatConfig {
            base_url,
            api_key: "test-key".to_owned(),
            model: "test-model".to_owned(),
            vision_model: None,
            use_json_schema_format: false,
        },
        ..HarnessConfig::default()
    };
    let providers = Arc::new(ProviderManager::new(cfg)?);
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
        assert!(is_official_domain(host).is_some());
        assert!(detect_lookalike(host).is_none());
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
        assert!(detect_lookalike(host).is_some(), "missed {host}");
    }
}

#[tokio::test]
async fn orchestrator_fails_honestly_when_llm_provider_is_unconfigured() -> TestResult {
    let providers = Arc::new(ProviderManager::new(HarnessConfig::default())?);
    let orchestrator = build_orchestrator(
        providers,
        Arc::new(DefaultThresholds),
        TimeBudgets::default(),
        DetectorConfig::default(),
    );

    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://momo-vn.com/qua".to_owned(),
            page_title: None,
            html_snippet: None,
            extracted_text: Some("Nhập mã OTP".to_owned()),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };

    let err = orchestrator.analyze(&req).await;
    assert!(matches!(err, Err(HarnessError::Config(_))));
    Ok(())
}

#[tokio::test]
async fn orchestrator_analyzes_url_via_live_llm_and_skips_private_chat_text() -> TestResult {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "test-model",
            "choices": [{
                "message": {
                    "content": json!({
                        "score": 93,
                        "confidence": 0.94,
                        "signals": ["OTP_REQUEST"],
                        "summaryVi": "Phát hiện trang giả mạo yêu cầu nhập mã OTP.",
                        "headlineVi": "Cảnh báo nguy hiểm: Trang giả mạo MoMo",
                        "explanationVi": "Tên miền momo-vn.com không phải tên miền chính thức của MoMo.",
                        "reasonsVi": ["Tên miền giả mạo thương hiệu MoMo"],
                        "verifyQuestions": [{
                            "questionVi": "Người gửi có đang thúc giục bạn nhập OTP gấp không?",
                            "safeAnswerHintVi": "MoMo không bao giờ yêu cầu OTP qua link lạ."
                        }],
                        "shareableSummaryVi": "[Vergil] Cảnh báo nguy hiểm cho momo-vn.com."
                    }).to_string()
                }
            }]
        })))
        .mount(&server)
        .await;

    let orchestrator = build_with_base_url(format!("{}/v1", server.uri()))?;

    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://momo-vn.com/qua".to_owned(),
            page_title: Some("Nhận thưởng MoMo".to_owned()),
            html_snippet: None,
            extracted_text: Some("Nhập OTP ngay".to_owned()),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };
    let report = orchestrator.analyze(&req).await?;
    assert_eq!(report.risk_level, RiskLevel::Critical);
    assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
    assert_eq!(report.verify_questions.len(), 1);

    // Privacy check: ScanInput::Chat skips private chat text in ContentAgent
    let chat_req = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatText,
        input: ScanInput::Chat {
            text: Some("Đoạn chat riêng tư tuyệt đối không gửi LLM".to_owned()),
            extracted_urls: Vec::new(),
            image_base64: None,
            source_app: Some("Zalo PC".to_owned()),
        },
        client_latency_ms: None,
    };
    let chat_report = orchestrator.analyze(&chat_req).await?;
    let content_finding = chat_report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::ContentChat);
    assert!(content_finding.is_some_and(|f| {
        f.score == 0 && f.signals.iter().any(|s| s == "CHAT_TEXT_SKIPPED_PRIVACY")
    }));
    Ok(())
}

#[test]
fn cloaking_comparator_flags_divergent_client_and_server_text() {
    let client = "Đăng nhập Vietcombank xác nhận mã OTP nhận thưởng ngay trong 5 phút";
    let server = "Welcome to placeholder blog about gardening tomatoes and flowers";
    assert!(compare_client_and_server_text(client, server).suspected);
    assert!(!compare_client_and_server_text(client, client).suspected);
}
