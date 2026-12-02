use serde::{de::DeserializeOwned, Serialize};
use shared_contract::{
    build_safe_preview, is_private_or_reserved_ip, mask_api_key_hint, redact_sensitive_text,
    redact_url_for_preview, validate_public_http_url, validate_skill_slug, ApiError,
    DesktopIpcState, FeedbackRequest, FeedbackResponse, HealthResponse, LearningOverviewResponse,
    LearningProposalView, LearningSkillDetail, PaginatedResult, PaginationQuery,
    ProviderSettingsResponse, ScanChannel, ScanInput, ScanProgressEvent, ScanReport, ScanRequest,
    ThreatEntry, SCHEMA_VERSION,
};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("contracts")
        .join(name)
}

fn assert_roundtrip<T>(fixture_name: &str) -> Result<T, Box<dyn std::error::Error>>
where
    T: Serialize + DeserializeOwned,
{
    let raw = fs::read_to_string(fixture_path(fixture_name))?;
    let expected: serde_json::Value = serde_json::from_str(&raw)?;
    let typed: T = serde_json::from_str(&raw)?;
    let serialized = serde_json::to_value(&typed)?;
    assert_eq!(
        serialized, expected,
        "JSON round-trip mismatch for fixture {fixture_name}"
    );
    Ok(typed)
}

#[test]
fn golden_fixtures_roundtrip_without_drift() -> TestResult {
    let url_req: ScanRequest = assert_roundtrip("scan_request_url.json")?;
    url_req.validate().map_err(|e| format!("{e:?}"))?;

    let chat_req: ScanRequest = assert_roundtrip("scan_request_chat.json")?;
    chat_req.validate().map_err(|e| format!("{e:?}"))?;

    let file_req: ScanRequest = assert_roundtrip("scan_request_file.json")?;
    file_req.validate().map_err(|e| format!("{e:?}"))?;

    let report: ScanReport = assert_roundtrip("scan_report.json")?;
    assert_eq!(report.schema_version, SCHEMA_VERSION);

    let _err: ApiError = assert_roundtrip("api_error.json")?;
    let fb_req: FeedbackRequest = assert_roundtrip("feedback_request.json")?;
    fb_req.validate().map_err(|e| format!("{e:?}"))?;

    let _fb_res: FeedbackResponse = assert_roundtrip("feedback_response.json")?;
    let _threats: PaginatedResult<ThreatEntry> = assert_roundtrip("threat_list_page.json")?;
    let _health: HealthResponse = assert_roundtrip("health_response.json")?;
    let _ipc: DesktopIpcState = assert_roundtrip("desktop_ipc_state.json")?;
    let _providers: ProviderSettingsResponse = assert_roundtrip("provider_settings.json")?;
    let _learning_overview: LearningOverviewResponse = assert_roundtrip("learning_overview.json")?;
    let _learning_proposal: LearningProposalView = assert_roundtrip("learning_proposal.json")?;
    let _learning_skill: LearningSkillDetail = assert_roundtrip("learning_skill.json")?;
    assert!(validate_skill_slug("vn-fake-authority-vneid-apk"));
    assert!(!validate_skill_slug("../evil"));
    assert!(!validate_skill_slug("UpperCase"));
    assert_eq!(
        mask_api_key_hint("sk-proj-12345678904f9a").as_deref(),
        Some("sk-...4f9a")
    );
    assert_eq!(mask_api_key_hint(""), None);
    Ok(())
}

#[test]
fn validation_rejects_disallowed_url_schemes_and_credentials() {
    let bad_scheme = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "javascript:alert(1)".to_owned(),
            page_title: None,
            html_snippet: None,
            extracted_text: None,
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };
    let errs = bad_scheme.validate().err().unwrap_or_default();
    assert!(errs.iter().any(|v| v.code == "INVALID_URL_SCHEME"));

    let with_creds = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://user:secret@example.com/login".to_owned(),
            page_title: None,
            html_snippet: None,
            extracted_text: None,
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };
    let errs = with_creds.validate().err().unwrap_or_default();
    assert!(errs.iter().any(|v| v.code == "URL_CREDENTIALS_FORBIDDEN"));
}

#[test]
fn validation_rejects_empty_chat_and_oversized_base64() {
    let empty_chat = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatText,
        input: ScanInput::Chat {
            text: Some("   ".to_owned()),
            extracted_urls: Vec::new(),
            image_base64: None,
            source_app: None,
        },
        client_latency_ms: None,
    };
    let errs = empty_chat.validate().err().unwrap_or_default();
    assert!(errs.iter().any(|v| v.code == "EMPTY_CHAT_INPUT"));

    let huge_image = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatImage,
        input: ScanInput::Chat {
            text: None,
            extracted_urls: Vec::new(),
            image_base64: Some("A".repeat(7_000_001)),
            source_app: Some("Zalo PC".to_owned()),
        },
        client_latency_ms: None,
    };
    let errs = huge_image.validate().err().unwrap_or_default();
    assert!(errs.iter().any(|v| v.field == "input.imageBase64"));
}

#[test]
fn validation_enforces_pagination_bounds() {
    let zero_page = PaginationQuery {
        page: Some(0),
        page_size: Some(20),
    };
    assert!(zero_page.validate().is_err());

    let huge_page_size = PaginationQuery {
        page: Some(1),
        page_size: Some(101),
    };
    assert!(huge_page_size.validate().is_err());

    let valid = PaginationQuery {
        page: None,
        page_size: None,
    };
    assert_eq!(valid.validate().ok(), Some((1, 20)));
}

#[test]
fn ssrf_guard_blocks_loopback_private_metadata_and_ipv4_mapped_v6() {
    let blocked = [
        "http://localhost/admin",
        "http://sub.localhost/test",
        "http://service.internal/secret",
        "http://127.0.0.1:8080/metrics",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.5/db",
        "http://192.168.1.1/",
        "http://100.64.0.1/",
        "http://[::1]/",
        "http://[fe80::1]/",
        "http://[fc00::1]/",
        "http://[::ffff:127.0.0.1]/",
    ];
    for url in blocked {
        assert!(
            validate_public_http_url(url, "url").is_err(),
            "expected SSRF guard to block {url}"
        );
    }

    assert!(validate_public_http_url("https://momo-vn.com/promo", "url").is_ok());
    assert!(is_private_or_reserved_ip(IpAddr::V4(Ipv4Addr::new(
        172, 16, 0, 1
    ))));
    assert!(!is_private_or_reserved_ip(IpAddr::V4(Ipv4Addr::new(
        1, 1, 1, 1
    ))));
    assert!(is_private_or_reserved_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
}

#[test]
fn redaction_strips_otp_cards_tokens_and_query_secrets() {
    let sensitive = "Gửi mã OTP: 482910 cho thẻ 4532-1234-5678-9012 kèm Bearer eyJhbGciOi.abc.def";
    let redacted = redact_sensitive_text(sensitive);
    assert!(!redacted.contains("482910"));
    assert!(!redacted.contains("4532-1234-5678-9012"));
    assert!(!redacted.contains("eyJhbGciOi"));
    assert!(redacted.contains("[REDACTED_OTP]"));
    assert!(redacted.contains("[REDACTED_CARD]"));
    assert!(redacted.contains("[REDACTED_TOKEN]"));

    let url = "https://user:pass@bank-fake.vn/verify?token=secret123&otp=998877&ref=zalo";
    let preview = redact_url_for_preview(url);
    assert!(!preview.contains("pass"));
    assert!(!preview.contains("secret123"));
    assert!(!preview.contains("998877"));
    assert!(preview.contains("ref=zalo"));

    let safe_chat = build_safe_preview(&ScanInput::Chat {
        text: Some("Mã xác thực 654321 của bạn".to_owned()),
        extracted_urls: Vec::new(),
        image_base64: None,
        source_app: Some("Zalo PC".to_owned()),
    });
    assert!(!safe_chat.contains("654321"));
    assert!(safe_chat.contains("[REDACTED_OTP]"));
}

#[test]
fn cli_connect_and_login_validation_enforces_cli_providers_and_safe_models() {
    use shared_contract::{CliLoginRequest, ConnectCliProviderRequest, ProviderKindDto};

    let bad_connect = ConnectCliProviderRequest {
        provider: ProviderKindDto::OpenaiCompatible,
        model: None,
    };
    assert!(bad_connect.validate().is_err());

    let bad_model = ConnectCliProviderRequest {
        provider: ProviderKindDto::CliAntigravity,
        model: Some("gemini;rm -rf /".to_owned()),
    };
    assert!(bad_model.validate().is_err());

    let ok_connect = ConnectCliProviderRequest {
        provider: ProviderKindDto::CliAntigravity,
        model: Some("gemini-3.8-flash-low".to_owned()),
    };
    assert!(ok_connect.validate().is_ok());

    let bad_login = CliLoginRequest {
        provider: ProviderKindDto::OpenaiCompatible,
    };
    assert!(bad_login.validate().is_err());

    let ok_login = CliLoginRequest {
        provider: ProviderKindDto::CliCodex,
    };
    assert!(ok_login.validate().is_ok());
}

#[test]
fn scan_progress_stream_fixture_roundtrips_and_marks_terminal_events() -> TestResult {
    let events: Vec<ScanProgressEvent> = assert_roundtrip("scan_progress_events.json")?;
    assert_eq!(events.len(), 9);
    let terminal: Vec<bool> = events.iter().map(ScanProgressEvent::is_terminal).collect();
    assert_eq!(
        terminal,
        [false, false, false, false, false, false, false, true, true]
    );
    Ok(())
}

#[test]
fn chat_triage_request_fixture_roundtrips_and_validates() -> TestResult {
    let req: shared_contract::ChatTriageRequest = assert_roundtrip("chat_triage_request.json")?;
    req.validate().map_err(|e| format!("{e:?}"))?;
    let blank = shared_contract::ChatTriageRequest {
        text: "  ".to_owned(),
        source_app: None,
    };
    assert!(blank.validate().is_err());
    let too_long = shared_contract::ChatTriageRequest {
        text: "a".repeat(shared_contract::MAX_CHAT_TRIAGE_TEXT_LEN + 1),
        source_app: None,
    };
    assert!(too_long.validate().is_err());
    Ok(())
}
