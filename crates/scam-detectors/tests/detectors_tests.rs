use agent_harness::{
    DefaultThresholds, HarnessConfig, HarnessError, LayaMode, LayaTriageConfig, NoopThreatLookup,
    OpenAiCompatConfig, ProviderManager, ThreatLookup, TimeBudgets,
};
use async_trait::async_trait;
use scam_detectors::cloaking::compare_client_and_server_text;
use scam_detectors::{
    build_orchestrator, build_orchestrator_with_threats, detect_lookalike, is_official_domain,
    parse_bool_env, DetectorConfig, TriageEngine,
};
use serde_json::json;
use shared_contract::{
    AgentKind, RecommendedAction, RiskLevel, ScanChannel, ScanInput, ScanRequest, ThreatListKind,
    TriageDecision, TriageRequest, TriageSource,
};
use std::collections::HashMap;
use std::sync::Arc;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct MapThreatLookup(HashMap<String, ThreatListKind>);

#[async_trait]
impl ThreatLookup for MapThreatLookup {
    async fn lookup_host(&self, host: &str) -> Option<ThreatListKind> {
        self.0.get(&host.to_ascii_lowercase()).copied()
    }
}

fn build_with_base_url(
    base_url: String,
    threats: Arc<dyn ThreatLookup>,
) -> Result<agent_harness::Orchestrator, HarnessError> {
    let cfg = HarnessConfig {
        openai_compat: OpenAiCompatConfig {
            base_url,
            api_key: "test-key".to_owned(),
            model: "test-model".to_owned(),
            vision_model: Some("test-vision-model".to_owned()),
            use_json_schema_format: false,
            ..OpenAiCompatConfig::default()
        },
        ..HarnessConfig::default()
    };
    let providers = Arc::new(ProviderManager::new(cfg)?);
    Ok(build_orchestrator_with_threats(
        providers,
        Arc::new(DefaultThresholds),
        threats,
        TimeBudgets::default(),
        DetectorConfig {
            network_enrichment: false,
            cloaking_enabled: false,
            html_fetch_enabled: false,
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
async fn orchestrator_analyzes_url_zalo_chat_with_pii_redaction_and_vision_bill() -> TestResult {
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
                        "signals": ["OTP_CARD_HARVEST", "FAKE_TRANSFER_BILL"],
                        "summaryVi": "Phát hiện yêu cầu mã OTP hoặc biên lai chuyển khoản giả mạo.",
                        "headlineVi": "Cảnh báo nguy hiểm: Dấu hiệu lừa đảo chiếm đoạt tài khoản",
                        "explanationVi": "Nội dung có dấu hiệu thao túng tâm lý yêu cầu OTP/chuyển khoản gấp.",
                        "reasonsVi": ["Yêu cầu cung cấp mã OTP hoặc thông tin thẻ", "Giao diện/biên lai nghi giả mạo"],
                        "verifyQuestions": [{
                            "questionVi": "Người gửi có đang thúc giục bạn đọc mã OTP hoặc chuyển tiền gấp không?",
                            "safeAnswerHintVi": "Ngân hàng và ví điện tử không bao giờ yêu cầu mã OTP qua tin nhắn hay link lạ."
                        }]
                    }).to_string()
                }
            }]
        })))
        .mount(&server)
        .await;

    let orchestrator =
        build_with_base_url(format!("{}/v1", server.uri()), Arc::new(NoopThreatLookup))?;

    // 1. URL scan (US-10, US-11, US-16, US-19)
    let url_req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://momo-vn.com/qua".to_owned(),
            page_title: Some("Nhận thưởng MoMo".to_owned()),
            html_snippet: Some("<form><input name='otp' /></form>".to_owned()),
            extracted_text: Some("Nhập OTP ngay để nhận quà".to_owned()),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };
    let report = orchestrator.analyze(&url_req).await?;
    assert_eq!(report.risk_level, RiskLevel::Critical);
    assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
    assert_eq!(report.verify_questions.len(), 1);

    // 2. Zalo/WhatsApp chat + screenshot bill scan (US-11, US-12, US-17, US-18)
    let chat_req = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatImage,
        input: ScanInput::Chat {
            text: Some(
                "Anh chuyển khoản gấp giúp em và đọc mã OTP 482910 hoặc cài file vneid.apk ngay"
                    .to_owned(),
            ),
            extracted_urls: Vec::new(),
            image_base64: Some("iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB".to_owned()),
            source_app: Some("Zalo".to_owned()),
        },
        client_latency_ms: None,
    };
    let chat_report = orchestrator.analyze(&chat_req).await?;
    assert_eq!(chat_report.risk_level, RiskLevel::Critical);
    let content_finding = chat_report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::ContentChat);
    assert!(content_finding.is_some_and(|f| f.score >= 90));
    let visual_finding = chat_report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::FormVisual);
    assert!(visual_finding.is_some_and(|f| f.score >= 90));

    // Verify raw 6-digit OTP never left the backend unredacted.
    let received = server.received_requests().await.unwrap_or_default();
    for req in &received {
        let body = String::from_utf8_lossy(&req.body);
        assert!(
            !body.contains("482910"),
            "raw OTP digits must be redacted before LLM call"
        );
    }
    Ok(())
}

#[tokio::test]
async fn threat_blacklist_and_official_whitelist_integrate_into_fusion() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "test-model",
            "choices": [{
                "message": {
                    "content": json!({
                        "score": 15,
                        "confidence": 0.8,
                        "signals": [],
                        "summaryVi": "Phân tích nội dung.",
                        "headlineVi": "Cảnh báo tên miền thuộc danh sách chặn Vergil",
                        "explanationVi": "Tên miền nằm trong danh sách chặn trên hệ thống Vergil.",
                        "reasonsVi": ["Khớp danh sách chặn máy chủ Vergil"],
                        "verifyQuestions": [{
                            "questionVi": "Bạn có nhận đường dẫn này từ nguồn lạ không?",
                            "safeAnswerHintVi": "Không nhập mật khẩu hay OTP trên trang thuộc danh sách chặn Vergil."
                        }]
                    }).to_string()
                }
            }]
        })))
        .mount(&server)
        .await;

    let mut map = HashMap::new();
    map.insert("scam-listed.example".to_owned(), ThreatListKind::Blacklist);
    let orchestrator = build_with_base_url(
        format!("{}/v1", server.uri()),
        Arc::new(MapThreatLookup(map)),
    )?;

    let blacklisted = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://scam-listed.example/login".to_owned(),
            page_title: None,
            html_snippet: None,
            extracted_text: None,
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };
    let report = orchestrator.analyze(&blacklisted).await?;
    assert_eq!(report.risk_level, RiskLevel::Critical);
    assert!(report.risk_score >= 85);
    Ok(())
}

#[tokio::test]
async fn triage_engine_filters_routine_sites_and_routes_ambiguous_tabs_to_laya() -> TestResult {
    let laya_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .and(body_string_contains("blog.rust-notes.dev"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "laya-v1",
            "answers": {
                "needs_scam_scan": { "type": "noul", "noul": 0.08 },
                "site_category": { "type": "choice", "choice": "benign_routine", "confidence": 0.94 }
            }
        })))
        .mount(&laya_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .and(body_string_contains("claim-bonus-now.org"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "laya-v1",
            "answers": {
                "needs_scam_scan": { "type": "noul", "noul": 0.91 },
                "site_category": { "type": "choice", "choice": "suspicious_unknown", "confidence": 0.92 }
            }
        })))
        .mount(&laya_server)
        .await;

    let cfg = HarnessConfig {
        laya_triage: LayaTriageConfig {
            enabled: true,
            mode: LayaMode::RemoteHttp,
            base_url: laya_server.uri(),
            model: Some("laya-v1".to_owned()),
            threshold: 0.45,
            ..LayaTriageConfig::default()
        },
        ..HarnessConfig::default()
    };
    let providers = Arc::new(ProviderManager::new(cfg)?);
    let engine = TriageEngine::new(providers, Arc::new(NoopThreatLookup));

    let internal = engine
        .evaluate(&TriageRequest {
            url: "chrome://settings".to_owned(),
            window_title: Some("Settings".to_owned()),
            browser_name: Some("Google Chrome".to_owned()),
            page_excerpt: None,
        })
        .await?;
    assert!(!internal.should_scan);
    assert_eq!(internal.decision, TriageDecision::SkipInternal);

    let trusted = engine
        .evaluate(&TriageRequest {
            url: "https://vietcombank.com.vn/".to_owned(),
            window_title: Some("Vietcombank".to_owned()),
            browser_name: Some("Microsoft Edge".to_owned()),
            page_excerpt: None,
        })
        .await?;
    assert!(!trusted.should_scan);
    assert_eq!(trusted.decision, TriageDecision::SkipOfficialWhitelist);

    let lookalike = engine
        .evaluate(&TriageRequest {
            url: "https://momo-vn.com/qua".to_owned(),
            window_title: Some("Nhận thưởng".to_owned()),
            browser_name: Some("Google Chrome".to_owned()),
            page_excerpt: None,
        })
        .await?;
    assert!(lookalike.should_scan);
    assert_eq!(lookalike.decision, TriageDecision::ScanLookalike);

    let benign_laya = engine
        .evaluate(&TriageRequest {
            url: "https://blog.rust-notes.dev/async".to_owned(),
            window_title: Some("Async Rust Notes".to_owned()),
            browser_name: Some("Google Chrome".to_owned()),
            page_excerpt: None,
        })
        .await?;
    assert!(!benign_laya.should_scan);
    assert_eq!(benign_laya.decision, TriageDecision::SkipLayaBenign);
    assert_eq!(benign_laya.source, TriageSource::LayaSystemOne);

    let suspicious_laya = engine
        .evaluate(&TriageRequest {
            url: "https://claim-bonus-now.org/otp".to_owned(),
            window_title: Some("Nhận thưởng tài khoản".to_owned()),
            browser_name: Some("Cốc Cốc".to_owned()),
            page_excerpt: None,
        })
        .await?;
    assert!(suspicious_laya.should_scan);
    assert_eq!(suspicious_laya.decision, TriageDecision::ScanLayaSuspicious);
    assert_eq!(suspicious_laya.source, TriageSource::LayaSystemOne);

    assert!(!scam_detectors::is_routine_trusted_domain("github.com"));
    assert!(!scam_detectors::is_routine_trusted_domain("gitlab.com"));
    Ok(())
}

#[test]
fn cloaking_comparator_flags_divergent_client_and_server_text() {
    let client = "Đăng nhập Vietcombank xác nhận mã OTP nhận thưởng ngay trong 5 phút";
    let server = "Welcome to placeholder blog about gardening tomatoes and flowers";
    assert!(compare_client_and_server_text(client, server).suspected);
    assert!(!compare_client_and_server_text(client, client).suspected);
}

#[tokio::test]
async fn remote_access_tools_only_escalate_on_financial_or_phishing_pages() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "test-model",
            "choices": [{
                "message": {
                    "content": json!({
                        "score": 0,
                        "confidence": 0.9,
                        "signals": [],
                        "summaryVi": "Trang học thuật bình thường, không có dấu hiệu lừa đảo.",
                        "headlineVi": "Trang web học thuật an toàn",
                        "explanationVi": "Không phát hiện dấu hiệu giả mạo hay thao túng.",
                        "reasonsVi": ["Không có dấu hiệu lừa đảo"],
                        "verifyQuestions": [{
                            "questionVi": "Bạn có đang mở ngân hàng trong khi chia sẻ màn hình không?",
                            "safeAnswerHintVi": "Không đăng nhập ngân hàng khi đang mở phần mềm điều khiển từ xa."
                        }]
                    }).to_string()
                }
            }]
        })))
        .mount(&server)
        .await;

    let orchestrator =
        build_with_base_url(format!("{}/v1", server.uri()), Arc::new(NoopThreatLookup))?;

    // Benign academic paper with active remote tool MUST stay LOW (no false positive).
    let benign = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://ieeexplore.ieee.org/document/10000001".to_owned(),
            page_title: Some("IEEE Xplore Research Paper".to_owned()),
            html_snippet: None,
            extracted_text: None,
            screenshot_base64: None,
            active_remote_tools: vec!["UltraViewer".to_owned()],
        },
        client_latency_ms: None,
    };
    let benign_report = orchestrator.analyze(&benign).await?;
    assert_eq!(benign_report.risk_level, RiskLevel::Low);
    assert_eq!(benign_report.recommended_action, RecommendedAction::Allow);

    // Real bank site with active remote tool MUST escalate to CRITICAL (US-01 / US-04).
    let bank_combo = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://vcbdigibank.vietcombank.com.vn/login".to_owned(),
            page_title: Some("VCB Digibank".to_owned()),
            html_snippet: None,
            extracted_text: None,
            screenshot_base64: None,
            active_remote_tools: vec!["UltraViewer".to_owned()],
        },
        client_latency_ms: None,
    };
    let bank_report = orchestrator.analyze(&bank_combo).await?;
    assert_eq!(bank_report.risk_level, RiskLevel::Critical);
    assert_eq!(
        bank_report.recommended_action,
        RecommendedAction::OverlayBlock
    );
    Ok(())
}

#[test]
fn parse_bool_env_defaults_to_true_for_network_and_cloaking_flags() {
    assert!(parse_bool_env(None, true));
    assert!(!parse_bool_env(None, false));
    assert!(parse_bool_env(Some("true"), false));
    assert!(parse_bool_env(Some("1"), false));
    assert!(!parse_bool_env(Some("false"), true));
    assert!(!parse_bool_env(Some("0"), true));

    let default_cfg = DetectorConfig::default();
    assert!(!default_cfg.network_enrichment);
    assert!(!default_cfg.cloaking_enabled);
    assert!(!default_cfg.html_fetch_enabled);
}

/// Domains that appear in no fixture: the detector must flag them from brand rules, not lookup.
#[test]
fn lookalike_flags_unseen_spoofs_across_brands_and_techniques() {
    let must_flag = [
        ("techcombank-secure.xyz", "TECHCOMBANK"),
        ("shopee-vn-gift.top", "SHOPEE"),
        ("vnpay.vn.verify-login.top", "VNPAY"),
        ("vietcornbank.com", "VIETCOMBANK"),
        ("tpbanl.com.vn", "TPBANK"),
        ("m0m0.vn", "MOMO"),
        ("bhxh-capnhat.com", "BHXH"),
        ("paypa1.com", "PAYPAL"),
        ("paypal-secure-login.xyz", "PAYPAL"),
        ("facebook-login.cc", "FACEBOOK"),
        ("apple-id-verify.top", "APPLE"),
    ];
    for (host, brand) in must_flag {
        let found = scam_detectors::detect_lookalike(host);
        assert_eq!(
            found.as_ref().map(|m| m.brand_id),
            Some(brand),
            "{host} should be flagged as {brand}, got {found:?}"
        );
    }
}

#[test]
fn lookalike_does_not_flag_official_or_ordinary_word_domains() {
    let must_not_flag = [
        "momo.vn",
        "sub.momo.vn",
        "vietcombank.com.vn",
        "github.com",
        "google.com",
        "mail.google.com",
        "apple.com",
        "example.org",
        // Ordinary words that merely contain a global brand name.
        "applepie.com",
        "apple-recipes.com",
        "google-analytics.com",
        "googleapis.com",
        "amazonaws.com",
        "apply.com",
    ];
    for host in must_not_flag {
        let found = scam_detectors::detect_lookalike(host);
        assert!(found.is_none(), "{host} must not be flagged, got {found:?}");
    }
}

#[tokio::test]
async fn inverted_llm_safety_score_with_empty_signals_is_normalized_to_low_risk() -> TestResult {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "test-model",
            "choices": [{
                "message": {
                    "content": json!({
                        "score": 100,
                        "confidence": 0.95,
                        "signals": [],
                        "summaryVi": "Trang web này là một tổ chức chống lừa đảo, cung cấp công cụ kiểm tra link an toàn. Trang không có nội dung lừa đảo hoặc vi phạm pháp luật."
                    }).to_string()
                }
            }]
        })))
        .mount(&server)
        .await;

    let orchestrator =
        build_with_base_url(format!("{}/v1", server.uri()), Arc::new(NoopThreatLookup))?;

    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://chongluadao.vn/".to_owned(),
            page_title: Some("Bạn có đang lướt mạng an toàn?".to_owned()),
            html_snippet: Some(
                "<form><input name='q' placeholder='Nhập link kiểm tra...' /></form>".to_owned(),
            ),
            extracted_text: Some(
                "Tổ chức chống lừa đảo cung cấp công cụ bảo vệ bản thân ngay hôm nay.".to_owned(),
            ),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };

    let report = orchestrator.analyze(&req).await?;
    assert_eq!(report.risk_level, RiskLevel::Low);
    assert_eq!(report.recommended_action, RecommendedAction::Allow);
    assert!(
        report.risk_score <= 15,
        "expected normalized risk_score <= 15, got {}",
        report.risk_score
    );

    let content_finding = report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::ContentChat);
    assert!(
        content_finding.is_some_and(|f| f.score == 0 && f.signals.is_empty()),
        "expected CONTENT_CHAT score == 0 and empty signals, got {content_finding:?}"
    );

    let visual_finding = report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::FormVisual);
    assert!(
        visual_finding.is_some_and(|f| f.score == 0 && f.signals.is_empty()),
        "expected FORM_VISUAL score == 0 and empty signals, got {visual_finding:?}"
    );

    Ok(())
}

#[tokio::test]
async fn url_scan_survives_bedrock_vision_content_filter() -> TestResult {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bedrock-runtime.mock/model/test-model/converse"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "output": {
                "message": {
                    "content": [{
                        "text": json!({
                            "riskScore": 50,
                            "confidence": 0.85,
                            "signals": ["PIRATED_CRACKED_SOFTWARE"],
                            "summaryVi": "Trang web chia sẻ game crack có nguy cơ mã độc.",
                            "headlineVi": "Cảnh báo: Trang web chia sẻ game crack",
                            "explanationVi": "Trang cung cấp bản game Việt hóa kèm crack có nguy cơ mã độc.",
                            "reasonsVi": ["Chia sẻ game crack / repack không chính chủ"],
                            "verifyQuestions": [{
                                "questionVi": "Bạn có định tải tệp cài đặt không chính chủ từ trang này không?",
                                "safeAnswerHintVi": "Tránh tắt phần mềm diệt virus hoặc chạy tệp crack."
                            }]
                        }).to_string()
                    }]
                }
            },
            "stopReason": "end_turn"
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path(
            "/bedrock-runtime.mock/model/test-vision-model/converse",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "output": {
                "message": {
                    "content": [{
                        "text": "The generated output has been blocked by content filters."
                    }]
                }
            },
            "stopReason": "content_filtered"
        })))
        .mount(&server)
        .await;

    let cfg = HarnessConfig {
        openai_compat: OpenAiCompatConfig {
            base_url: format!("{}/bedrock-runtime.mock", server.uri()),
            api_key: "bedrock-api-key-test".to_owned(),
            model: "test-model".to_owned(),
            vision_model: Some("test-vision-model".to_owned()),
            use_json_schema_format: false,
            ..OpenAiCompatConfig::default()
        },
        ..HarnessConfig::default()
    };
    let providers = Arc::new(ProviderManager::new(cfg)?);
    let orchestrator = build_orchestrator_with_threats(
        providers,
        Arc::new(DefaultThresholds),
        Arc::new(NoopThreatLookup),
        TimeBudgets::default(),
        DetectorConfig {
            network_enrichment: false,
            cloaking_enabled: false,
            html_fetch_enabled: false,
        },
    );

    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://khogamevh.com/".to_owned(),
            page_title: Some("KhoGameVH".to_owned()),
            html_snippet: None,
            extracted_text: Some("KhoGameVH chia se game Viet hoa Full Crack.".to_owned()),
            screenshot_base64: Some("/9j/4AAQSkZJRg==".to_owned()),
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };

    let report = orchestrator.analyze(&req).await?;
    assert_eq!(report.risk_level, RiskLevel::Medium);
    assert_eq!(report.recommended_action, RecommendedAction::ToastWarn);
    let visual = report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::FormVisual)
        .ok_or("missing FORM_VISUAL finding")?;
    assert_eq!(visual.score, 0);
    assert!(visual.summary_vi.contains("Bộ lọc an toàn AI"));
    Ok(())
}

#[tokio::test]
async fn chat_image_explainer_prompt_includes_chat_image_channel_context() -> TestResult {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "test-model",
            "choices": [{
                "message": {
                    "content": json!({
                        "riskScore": 82,
                        "confidence": 0.9,
                        "signals": ["FAKE_TRANSFER_BILL"],
                        "summaryVi": "Phát hiện dấu hiệu biên lai chuyển khoản bất thường trong ảnh.",
                        "headlineVi": "Cảnh báo: Ảnh chụp đoạn chat nghi vấn biên lai giả",
                        "explanationVi": "Ảnh chụp đoạn chat có dấu hiệu biên lai chuyển tiền bị chỉnh sửa.",
                        "reasonsVi": ["Biên lai báo đã chuyển khoản có dấu hiệu bất thường"],
                        "verifyQuestions": [{
                            "questionVi": "Tiền đã thực sự vào tài khoản ngân hàng của bạn chưa?",
                            "safeAnswerHintVi": "Luôn mở app ngân hàng kiểm tra số dư thực tế."
                        }]
                    }).to_string()
                }
            }]
        })))
        .mount(&server)
        .await;

    let orchestrator =
        build_with_base_url(format!("{}/v1", server.uri()), Arc::new(NoopThreatLookup))?;

    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatImage,
        input: ScanInput::Chat {
            text: Some("00020101021138570010A00000072701270006970436".to_owned()),
            extracted_urls: Vec::new(),
            image_base64: Some("iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB".to_owned()),
            source_app: Some("Zalo".to_owned()),
        },
        client_latency_ms: None,
    };

    let report = orchestrator.analyze(&req).await?;
    assert_eq!(report.channel, ScanChannel::ChatImage);

    let received = server.received_requests().await.unwrap_or_default();
    let bodies: Vec<String> = received
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("ảnh chụp màn hình / đoạn chat")),
        "explainer prompt must include ChatImage subject label"
    );
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("chat_context") && b.contains("Ảnh chụp màn hình (Zalo)")),
        "form/visual prompt must include chat_context for QR payload"
    );

    Ok(())
}

fn bedrock_converse_ok(payload: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "output": {
            "message": {
                "content": [{
                    "text": payload.to_string()
                }]
            }
        },
        "stopReason": "end_turn"
    }))
}

fn bedrock_converse_filtered() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "output": {
            "message": {
                "content": [{
                    "text": "The generated output has been blocked by content filters."
                }]
            }
        },
        "stopReason": "content_filtered"
    }))
}

fn build_bedrock_orchestrator(
    base_url: String,
) -> Result<agent_harness::Orchestrator, HarnessError> {
    let cfg = HarnessConfig {
        openai_compat: OpenAiCompatConfig {
            base_url,
            api_key: "bedrock-api-key-test".to_owned(),
            model: "test-model".to_owned(),
            vision_model: Some("test-vision-model".to_owned()),
            use_json_schema_format: false,
            ..OpenAiCompatConfig::default()
        },
        ..HarnessConfig::default()
    };
    let providers = Arc::new(ProviderManager::new(cfg)?);
    Ok(build_orchestrator_with_threats(
        providers,
        Arc::new(DefaultThresholds),
        Arc::new(NoopThreatLookup),
        TimeBudgets::default(),
        DetectorConfig {
            network_enrichment: false,
            cloaking_enabled: false,
            html_fetch_enabled: false,
        },
    ))
}

#[tokio::test]
async fn url_scan_survives_bedrock_content_filter_on_vision_and_html_snippet() -> TestResult {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bedrock-runtime.mock/model/test-model/converse"))
        .and(body_string_contains("html_snippet"))
        .respond_with(bedrock_converse_filtered())
        .with_priority(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/bedrock-runtime.mock/model/test-model/converse"))
        .respond_with(bedrock_converse_ok(json!({
            "riskScore": 50,
            "confidence": 0.85,
            "signals": ["PIRATED_CRACKED_SOFTWARE"],
            "summaryVi": "Trang web chia sẻ game crack có nguy cơ mã độc.",
            "headlineVi": "Cảnh báo: Trang web chia sẻ game crack",
            "explanationVi": "Trang cung cấp bản game Việt hóa kèm crack có nguy cơ mã độc.",
            "reasonsVi": ["Chia sẻ game crack / repack không chính chủ"],
            "verifyQuestions": [{
                "questionVi": "Bạn có định tải tệp cài đặt không chính chủ từ trang này không?",
                "safeAnswerHintVi": "Tránh tắt phần mềm diệt virus hoặc chạy tệp crack."
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path(
            "/bedrock-runtime.mock/model/test-vision-model/converse",
        ))
        .respond_with(bedrock_converse_filtered())
        .mount(&server)
        .await;

    let orchestrator =
        build_bedrock_orchestrator(format!("{}/bedrock-runtime.mock", server.uri()))?;
    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://khogamevh.com/".to_owned(),
            page_title: Some("KhoGameVH".to_owned()),
            html_snippet: Some("<button>Tai Game Crack</button>".to_owned()),
            extracted_text: Some("KhoGameVH chia se game Viet hoa Full Crack.".to_owned()),
            screenshot_base64: Some("/9j/4AAQSkZJRg==".to_owned()),
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };

    let report = orchestrator.analyze(&req).await?;
    assert_eq!(report.risk_level, RiskLevel::Medium);
    let visual = report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::FormVisual)
        .ok_or("missing FORM_VISUAL finding")?;
    assert_eq!(visual.score, 0);
    assert_eq!(visual.confidence, 0.0);
    assert!(visual.summary_vi.contains("Bộ lọc an toàn AI"));
    Ok(())
}

#[tokio::test]
async fn url_scan_content_agent_retries_minimal_prompt_and_degrades_if_still_filtered() -> TestResult
{
    // Case A: Full body triggers content_filtered, minimal URL+title retry succeeds.
    {
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/bedrock-runtime.mock/model/test-model/converse"))
            .and(body_string_contains("SENSITIVE_BODY_TRIGGER"))
            .respond_with(bedrock_converse_filtered())
            .with_priority(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/bedrock-runtime.mock/model/test-model/converse"))
            .respond_with(bedrock_converse_ok(json!({
                "riskScore": 52,
                "confidence": 0.85,
                "signals": ["PIRATED_CRACKED_SOFTWARE"],
                "summaryVi": "Tên miền chia sẻ game crack có nguy cơ mã độc.",
                "headlineVi": "Cảnh báo: Trang web chia sẻ game crack",
                "explanationVi": "Trang web có dấu hiệu chia sẻ game crack không chính chủ.",
                "reasonsVi": ["Tên miền và tiêu đề liên quan đến game crack"],
                "verifyQuestions": [{
                    "questionVi": "Bạn có định tải tệp cài đặt không chính chủ từ trang này không?",
                    "safeAnswerHintVi": "Chỉ tải game từ nền tảng phát hành chính thức."
                }]
            })))
            .mount(&server)
            .await;

        let orchestrator =
            build_bedrock_orchestrator(format!("{}/bedrock-runtime.mock", server.uri()))?;
        let req = ScanRequest {
            client_id: None,
            channel: ScanChannel::WebUrl,
            input: ScanInput::Url {
                url: "https://khogamevh.com/".to_owned(),
                page_title: Some("KhoGameVH".to_owned()),
                html_snippet: None,
                extracted_text: Some("SENSITIVE_BODY_TRIGGER noi dung game".to_owned()),
                screenshot_base64: None,
                active_remote_tools: Vec::new(),
            },
            client_latency_ms: None,
        };

        let report = orchestrator.analyze(&req).await?;
        let content = report
            .agent_findings
            .iter()
            .find(|f| f.agent == AgentKind::ContentChat)
            .ok_or("missing CONTENT_CHAT finding")?;
        assert_eq!(content.score, 52);
        assert!(content
            .signals
            .contains(&"PIRATED_CRACKED_SOFTWARE".to_owned()));
    }

    // Case B: Both full body and minimal URL+title trigger content_filtered -> degrades cleanly.
    {
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/bedrock-runtime.mock/model/test-model/converse"))
            .and(body_string_contains("web_page_content"))
            .respond_with(bedrock_converse_filtered())
            .with_priority(1)
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/bedrock-runtime.mock/model/test-model/converse"))
            .respond_with(bedrock_converse_ok(json!({
                "riskScore": 0,
                "confidence": 0.9,
                "signals": [],
                "summaryVi": "Không phát hiện rủi ro rõ rệt từ dữ liệu hiện có."
            })))
            .mount(&server)
            .await;

        let orchestrator =
            build_bedrock_orchestrator(format!("{}/bedrock-runtime.mock", server.uri()))?;
        let req = ScanRequest {
            client_id: None,
            channel: ScanChannel::WebUrl,
            input: ScanInput::Url {
                url: "https://khogamevh.com/".to_owned(),
                page_title: Some("KhoGameVH".to_owned()),
                html_snippet: None,
                extracted_text: Some("SENSITIVE_BODY_TRIGGER noi dung game".to_owned()),
                screenshot_base64: None,
                active_remote_tools: Vec::new(),
            },
            client_latency_ms: None,
        };

        let report = orchestrator.analyze(&req).await?;
        let content = report
            .agent_findings
            .iter()
            .find(|f| f.agent == AgentKind::ContentChat)
            .ok_or("missing CONTENT_CHAT finding")?;
        assert_eq!(content.score, 0);
        assert_eq!(content.confidence, 0.0);
        assert!(content.summary_vi.contains("Bộ lọc an toàn AI"));
    }

    Ok(())
}

#[tokio::test]
async fn explainer_retries_without_specialist_summaries_on_content_filter() -> TestResult {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bedrock-runtime.mock/model/test-model/converse"))
        .and(body_string_contains("agent_evidence"))
        .and(body_string_contains("SUMMARY_TRIGGER_FILTER"))
        .respond_with(bedrock_converse_filtered())
        .with_priority(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/bedrock-runtime.mock/model/test-model/converse"))
        .respond_with(bedrock_converse_ok(json!({
            "riskScore": 55,
            "confidence": 0.9,
            "signals": ["PIRATED_CRACKED_SOFTWARE"],
            "summaryVi": "SUMMARY_TRIGGER_FILTER trang chia sẻ game crack.",
            "headlineVi": "Cảnh báo: Trang web có dấu hiệu chia sẻ game crack",
            "explanationVi": "Trang web có dấu hiệu phân phối phần mềm hoặc game crack không chính chủ.",
            "reasonsVi": ["Phát hiện tín hiệu phần mềm/game crack"],
            "verifyQuestions": [{
                "questionVi": "Bạn có định tải tệp cài đặt từ trang này không?",
                "safeAnswerHintVi": "Tránh cài đặt phần mềm hoặc game không rõ nguồn gốc."
            }]
        })))
        .mount(&server)
        .await;

    let orchestrator =
        build_bedrock_orchestrator(format!("{}/bedrock-runtime.mock", server.uri()))?;
    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://khogamevh.com/".to_owned(),
            page_title: Some("KhoGameVH".to_owned()),
            html_snippet: None,
            extracted_text: Some("KhoGameVH tai game crack".to_owned()),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };

    let report = orchestrator.analyze(&req).await?;
    assert_eq!(report.risk_level, RiskLevel::Medium);
    assert!(report.headline_vi.contains("game crack"));
    let received = server.received_requests().await.unwrap_or_default();
    let bodies: Vec<String> = received
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("agent_evidence") && b.contains("SUMMARY_TRIGGER_FILTER")),
        "expected initial explainer request containing specialist summary"
    );
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("agent_evidence") && !b.contains("SUMMARY_TRIGGER_FILTER")),
        "expected sanitized explainer retry without specialist summary"
    );
    Ok(())
}

#[tokio::test]
async fn explainer_parses_bedrock_prefill_continuation_with_nested_verify_questions() -> TestResult
{
    let server = MockServer::start().await;

    let specialist_continuation = r#""riskScore":52,"confidence":0.85,"signals":["PIRATED_CRACKED_SOFTWARE"],"summaryVi":"Trang web chia sẻ game crack có nguy cơ mã độc."}"#;
    let explainer_continuation = r#""headlineVi":"Cảnh báo: Trang web chia sẻ game crack","explanationVi":"Trang web có dấu hiệu chia sẻ game crack không chính chủ.","reasonsVi":["Chia sẻ game crack / repack"],"verifyQuestions":[{"questionVi":"Bạn có định tải tệp cài đặt không chính chủ từ trang này không?","safeAnswerHintVi":"Tránh tải hoặc chạy tệp crack không rõ nguồn gốc."}]}"#;

    Mock::given(method("POST"))
        .and(path("/bedrock-runtime.mock/model/test-model/converse"))
        .and(body_string_contains("agent_evidence"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "output": {
                "message": {
                    "content": [{ "text": explainer_continuation }]
                }
            },
            "stopReason": "end_turn"
        })))
        .with_priority(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/bedrock-runtime.mock/model/test-model/converse"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "output": {
                "message": {
                    "content": [{ "text": specialist_continuation }]
                }
            },
            "stopReason": "end_turn"
        })))
        .mount(&server)
        .await;

    let orchestrator =
        build_bedrock_orchestrator(format!("{}/bedrock-runtime.mock", server.uri()))?;
    let req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://tamhongame.com/".to_owned(),
            page_title: Some("TamHonGame".to_owned()),
            html_snippet: None,
            extracted_text: Some("TamHonGame chia se game Viet hoa Full Crack.".to_owned()),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };

    let report = orchestrator.analyze(&req).await?;
    assert_eq!(report.risk_level, RiskLevel::Medium);
    assert!(!report.headline_vi.is_empty());
    assert!(!report.verify_questions.is_empty());
    Ok(())
}
