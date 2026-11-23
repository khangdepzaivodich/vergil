use agent_harness::{HarnessConfig, OpenAiCompatConfig};
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use backend_server::{build_router, connect_db_with_retry, AppState, AuthMode, ServerConfig};
use http_body_util::BodyExt;
use scam_detectors::DetectorConfig;
use serde_json::json;
use shared_contract::{
    ApiError, ApiErrorCode, DbStatus, HealthResponse, LivenessResponse, ProviderKindDto,
    ProviderSettingsResponse, RecommendedAction, RiskLevel, ScanReport, TestLayaResponse,
    TestProviderResponse, TriageDecision, TriageResponse, TriageSource,
};
use std::time::{Duration, Instant};
use tower::ServiceExt;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn read_json<T: serde::de::DeserializeOwned>(
    body: Body,
) -> Result<T, Box<dyn std::error::Error>> {
    let bytes = body.collect().await?.to_bytes();
    Ok(serde_json::from_slice(&bytes)?)
}

fn test_app(config: ServerConfig) -> Result<axum::Router, Box<dyn std::error::Error>> {
    Ok(build_router(AppState::with_harness(
        config,
        None,
        HarnessConfig::default(),
        DetectorConfig::default(),
    )?))
}

#[tokio::test]
async fn health_live_and_summary_return_security_headers_and_request_id() -> TestResult {
    let app = test_app(ServerConfig::default())?;
    let req_id = Uuid::new_v4().to_string();

    let live_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health/live")
                .header("x-request-id", &req_id)
                .header("x-entry-point", "WEB_DEMO")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(live_res.status(), StatusCode::OK);
    assert_eq!(
        live_res
            .headers()
            .get("x-request-id")
            .and_then(|v| v.to_str().ok()),
        Some(req_id.as_str())
    );
    assert_eq!(
        live_res
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        live_res
            .headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    let live: LivenessResponse = read_json(live_res.into_body()).await?;
    assert_eq!(live.status, "OK");

    let summary_res = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(summary_res.status(), StatusCode::OK);
    let summary: HealthResponse = read_json(summary_res.into_body()).await?;
    assert_eq!(summary.db_status, DbStatus::NotConfigured);
    assert_eq!(summary.schema_version, "1.0");
    Ok(())
}

#[tokio::test]
async fn health_ready_and_db_routes_return_503_when_db_not_configured() -> TestResult {
    let app = test_app(ServerConfig::default())?;
    let ready = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health/ready")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);

    let list_scans = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_scans.status(), StatusCode::SERVICE_UNAVAILABLE);
    let err: ApiError = read_json(list_scans.into_body()).await?;
    assert_eq!(err.error.code, ApiErrorCode::ServiceUnavailable);
    Ok(())
}

#[tokio::test]
async fn scan_returns_503_without_provider_and_200_with_configured_openai_provider() -> TestResult {
    let unconfigured = test_app(ServerConfig::default())?;
    let res_503 = unconfigured
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/scans")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"channel":"WEB_URL","input":{"type":"URL","url":"https://momo-vn.com/qua"}}"#,
                ))?,
        )
        .await?;
    assert_eq!(res_503.status(), StatusCode::SERVICE_UNAVAILABLE);

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "gpt-4o-mini",
            "choices": [{
                "message": {
                    "content": json!({
                        "score": 94,
                        "confidence": 0.95,
                        "signals": ["OTP_REQUEST"],
                        "summaryVi": "Giả mạo MoMo đòi mã OTP.",
                        "headlineVi": "Cảnh báo nguy hiểm: Giả mạo MoMo",
                        "explanationVi": "Trang momo-vn.com giả mạo ví MoMo.",
                        "reasonsVi": ["Tên miền giả mạo MoMo"],
                        "verifyQuestions": [{
                            "questionVi": "Người gửi có thúc giục bạn nhập OTP không?",
                            "safeAnswerHintVi": "MoMo không yêu cầu OTP qua link lạ."
                        }],
                        "shareableSummaryVi": "[Vergil] Cảnh báo momo-vn.com"
                    }).to_string()
                }
            }]
        })))
        .mount(&server)
        .await;

    let harness_cfg = HarnessConfig {
        openai_compat: OpenAiCompatConfig {
            base_url: format!("{}/v1", server.uri()),
            api_key: "sk-test-key".to_owned(),
            model: "gpt-4o-mini".to_owned(),
            vision_model: None,
            use_json_schema_format: false,
        },
        ..HarnessConfig::default()
    };
    let configured = build_router(AppState::with_harness(
        ServerConfig::default(),
        None,
        harness_cfg,
        DetectorConfig::default(),
    )?);

    let scan_res = configured
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/scans")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"channel":"WEB_URL","input":{"type":"URL","url":"https://momo-vn.com/qua","extractedText":"Nhập OTP"}}"#,
                ))?,
        )
        .await?;
    assert_eq!(scan_res.status(), StatusCode::OK);
    let report: ScanReport = read_json(scan_res.into_body()).await?;
    assert_eq!(report.risk_level, RiskLevel::Critical);
    assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
    Ok(())
}

#[tokio::test]
async fn provider_settings_update_masks_api_key_and_supports_cli_harnesses() -> TestResult {
    let app = test_app(ServerConfig::default())?;

    let put_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/providers")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"defaultProvider":"OPENAI_COMPATIBLE","agentOverrides":{"EXPLAINER":"CLI_CLAUDE"},"openaiCompat":{"baseUrl":"https://api.example.com/v1","apiKey":"sk-super-secret-value-9999","model":"gpt-4o-mini"}}"#,
                ))?,
        )
        .await?;
    assert_eq!(put_res.status(), StatusCode::OK);
    let body_bytes = put_res.into_body().collect().await?.to_bytes();
    let raw_str = String::from_utf8(body_bytes.to_vec())?;
    assert!(!raw_str.contains("super-secret-value"));
    let settings: ProviderSettingsResponse = serde_json::from_str(&raw_str)?;
    assert_eq!(settings.default_provider, ProviderKindDto::OpenaiCompatible);
    assert!(settings.openai_compat.has_api_key);
    assert_eq!(
        settings.openai_compat.api_key_hint.as_deref(),
        Some("sk-...9999")
    );

    let test_res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/providers/test")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"provider":"CLI_CLAUDE"}"#))?,
        )
        .await?;
    assert_eq!(test_res.status(), StatusCode::OK);
    let ping: TestProviderResponse = read_json(test_res.into_body()).await?;
    assert_eq!(ping.provider, ProviderKindDto::CliClaude);
    Ok(())
}

#[tokio::test]
async fn scans_returns_unified_api_error_for_malformed_invalid_and_oversized_payloads() -> TestResult
{
    let cfg = ServerConfig {
        max_body_bytes: 512,
        ..ServerConfig::default()
    };
    let app = test_app(cfg)?;

    let malformed = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/scans")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{broken json"))?,
        )
        .await?;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

    let invalid_url = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/scans")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"channel":"WEB_URL","input":{"type":"URL","url":"javascript:alert(1)"}}"#,
                ))?,
        )
        .await?;
    assert_eq!(invalid_url.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let oversized = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/scans")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"channel":"CHAT_TEXT","input":{{"type":"CHAT","text":"{}"}}}}"#,
                    "x".repeat(1024)
                )))?,
        )
        .await?;
    assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
    Ok(())
}

#[tokio::test]
async fn feedback_requires_idempotency_key_header() -> TestResult {
    let app = test_app(ServerConfig::default())?;
    let body = format!(
        r#"{{"scanId":"{}","verdict":"TRUE_POSITIVE"}}"#,
        Uuid::new_v4()
    );
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/feedback")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body))?,
        )
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    Ok(())
}

#[tokio::test]
async fn api_key_auth_mode_enforces_constant_time_key_check() -> TestResult {
    let secret = "vergil-prod-test-key-0123456789";
    let cfg = ServerConfig {
        auth_mode: AuthMode::ApiKey,
        api_key: Some(secret.to_owned()),
        ..ServerConfig::default()
    };
    cfg.validate()?;
    let app = test_app(cfg)?;

    let missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

    let valid = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .header("x-api-key", secret)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(valid.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn rate_limiter_rejects_excess_requests_with_retry_after() -> TestResult {
    let cfg = ServerConfig {
        rate_limit_requests_per_minute: 60,
        rate_limit_burst: 2,
        ..ServerConfig::default()
    };
    let app = test_app(cfg)?;

    for _ in 0..2 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/providers")
                    .header("x-forwarded-for", "203.0.113.10")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(res.status(), StatusCode::OK);
    }

    let throttled = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/providers")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.headers().get(header::RETRY_AFTER).is_some());
    Ok(())
}

#[tokio::test]
async fn metrics_endpoint_exposes_bounded_red_series() -> TestResult {
    let app = test_app(ServerConfig::default())?;
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/health/live")
                .body(Body::empty())?,
        )
        .await?;

    let metrics_res = app
        .oneshot(Request::builder().uri("/metrics").body(Body::empty())?)
        .await?;
    assert_eq!(metrics_res.status(), StatusCode::OK);
    let text = String::from_utf8(metrics_res.into_body().collect().await?.to_bytes().to_vec())?;
    assert!(text.contains("vergil_http_requests_total"));
    assert!(text.contains("vergil_http_request_duration_seconds"));
    Ok(())
}

#[test]
fn config_rejects_wildcard_cors_and_missing_api_key() {
    let wildcard = ServerConfig {
        cors_allowed_origins: vec!["*".to_owned()],
        ..ServerConfig::default()
    };
    assert!(wildcard.validate().is_err());

    let missing_key = ServerConfig {
        auth_mode: AuthMode::ApiKey,
        api_key: Some("short".to_owned()),
        ..ServerConfig::default()
    };
    assert!(missing_key.validate().is_err());
}

#[tokio::test]
async fn triage_endpoint_filters_benign_sites_and_integrates_laya_system_one() -> TestResult {
    let laya_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/systemone"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "laya-local",
            "answers": {
                "needs_scam_scan": { "type": "noul", "noul": 0.12 },
                "site_category": { "type": "choice", "choice": "benign_routine", "confidence": 0.91 }
            }
        })))
        .mount(&laya_server)
        .await;

    let app = test_app(ServerConfig::default())?;

    let skip_github = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/triage")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"url":"https://github.com/rust-lang/rust","windowTitle":"GitHub"}"#,
                ))?,
        )
        .await?;
    assert_eq!(skip_github.status(), StatusCode::OK);
    let github_triage: TriageResponse = read_json(skip_github.into_body()).await?;
    assert!(!github_triage.should_scan);
    assert_eq!(
        github_triage.decision,
        TriageDecision::SkipOfficialWhitelist
    );

    let update_laya = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/v1/providers")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "layaTriage": {
                            "enabled": true,
                            "mode": "REMOTE_HTTP",
                            "baseUrl": laya_server.uri(),
                            "model": "laya-local",
                            "threshold": 0.45
                        }
                    })
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(update_laya.status(), StatusCode::OK);

    let test_laya = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/triage/test")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(test_laya.status(), StatusCode::OK);
    let test_res: TestLayaResponse = read_json(test_laya.into_body()).await?;
    assert!(test_res.ok);
    assert_eq!(test_res.model.as_deref(), Some("laya-local"));

    let laya_triage_res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/triage")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"url":"https://unfamiliar-docs.example/guide","windowTitle":"Guide"}"#,
                ))?,
        )
        .await?;
    assert_eq!(laya_triage_res.status(), StatusCode::OK);
    let laya_triage: TriageResponse = read_json(laya_triage_res.into_body()).await?;
    assert!(!laya_triage.should_scan);
    assert_eq!(laya_triage.decision, TriageDecision::SkipLayaBenign);
    assert_eq!(laya_triage.source, TriageSource::LayaSystemOne);
    Ok(())
}

#[tokio::test]
async fn connect_db_with_retry_attempts_multiple_times_before_failing() {
    let start = Instant::now();
    let result = connect_db_with_retry(
        "postgres://vergil:wrong@127.0.0.1:1/vergil",
        1,
        Duration::from_millis(100),
        2,
        Duration::from_millis(60),
    )
    .await;
    assert!(result.is_err());
    assert!(start.elapsed() >= Duration::from_millis(55));
}
