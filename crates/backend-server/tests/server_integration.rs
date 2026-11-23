use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use backend_server::{build_router, connect_db_with_retry, AppState, AuthMode, ServerConfig};
use http_body_util::BodyExt;
use shared_contract::{
    ApiError, ApiErrorCode, DbStatus, FeedbackResponse, HealthResponse, LivenessResponse,
    PaginatedResult, ProviderKindDto, ProviderSettingsResponse, RecommendedAction, RiskLevel,
    ScanReport, TestProviderResponse,
};
use std::time::{Duration, Instant};
use tower::ServiceExt;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn read_json<T: serde::de::DeserializeOwned>(
    body: Body,
) -> Result<T, Box<dyn std::error::Error>> {
    let bytes = body.collect().await?.to_bytes();
    Ok(serde_json::from_slice(&bytes)?)
}

fn test_app(config: ServerConfig) -> axum::Router {
    build_router(AppState::new(config, None))
}

#[tokio::test]
async fn health_live_and_summary_return_security_headers_and_request_id() -> TestResult {
    let app = test_app(ServerConfig::default());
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
async fn health_ready_returns_503_when_db_not_configured() -> TestResult {
    let app = test_app(ServerConfig::default());
    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health/ready")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let err: ApiError = read_json(res.into_body()).await?;
    assert_eq!(err.error.code, ApiErrorCode::ServiceUnavailable);
    Ok(())
}

#[tokio::test]
async fn live_scan_history_and_idempotent_feedback_work_end_to_end() -> TestResult {
    let app = test_app(ServerConfig::default());

    let scan_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/scans")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"channel":"WEB_URL","input":{"type":"URL","url":"https://momo-vn.com/qua","extractedText":"Nhập mã OTP ngay trong 5 phút"}}"#,
                ))?,
        )
        .await?;
    assert_eq!(scan_res.status(), StatusCode::OK);
    let report: ScanReport = read_json(scan_res.into_body()).await?;
    assert_eq!(report.risk_level, RiskLevel::Critical);
    assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
    assert!(!report.verify_questions.is_empty());

    let list_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_res.status(), StatusCode::OK);
    let page: PaginatedResult<ScanReport> = read_json(list_res.into_body()).await?;
    assert_eq!(page.data.len(), 1);
    assert_eq!(page.data[0].scan_id, report.scan_id);

    let get_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/scans/{}", report.scan_id))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(get_res.status(), StatusCode::OK);

    let fb_body = format!(
        r#"{{"scanId":"{}","verdict":"TRUE_POSITIVE"}}"#,
        report.scan_id
    );
    let fb_first = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/feedback")
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", "fb-e2e-1")
                .body(Body::from(fb_body.clone()))?,
        )
        .await?;
    assert_eq!(fb_first.status(), StatusCode::CREATED);
    let fb1: FeedbackResponse = read_json(fb_first.into_body()).await?;
    assert!(!fb1.replayed);

    let fb_replay = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/feedback")
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", "fb-e2e-1")
                .body(Body::from(fb_body))?,
        )
        .await?;
    assert_eq!(fb_replay.status(), StatusCode::OK);
    let fb2: FeedbackResponse = read_json(fb_replay.into_body()).await?;
    assert!(fb2.replayed);

    let fb_conflict = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/feedback")
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", "fb-e2e-1")
                .body(Body::from(format!(
                    r#"{{"scanId":"{}","verdict":"FALSE_POSITIVE"}}"#,
                    report.scan_id
                )))?,
        )
        .await?;
    assert_eq!(fb_conflict.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let err: ApiError = read_json(fb_conflict.into_body()).await?;
    assert_eq!(err.error.code, ApiErrorCode::IdempotencyKeyReused);
    Ok(())
}

#[tokio::test]
async fn provider_settings_update_masks_api_key_and_supports_cli_harnesses() -> TestResult {
    let app = test_app(ServerConfig::default());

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
    assert!(
        !raw_str.contains("super-secret-value"),
        "raw API key must never leak in response"
    );
    let settings: ProviderSettingsResponse = serde_json::from_str(&raw_str)?;
    assert_eq!(settings.default_provider, ProviderKindDto::OpenaiCompatible);
    assert!(settings.openai_compat.has_api_key);
    assert_eq!(
        settings.openai_compat.api_key_hint.as_deref(),
        Some("sk-...9999")
    );
    assert_eq!(settings.cli_harnesses.len(), 3);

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
    let app = test_app(cfg);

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
    let err: ApiError = read_json(malformed.into_body()).await?;
    assert_eq!(err.error.code, ApiErrorCode::MalformedJson);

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
    let err: ApiError = read_json(invalid_url.into_body()).await?;
    assert_eq!(err.error.code, ApiErrorCode::ValidationError);
    assert!(err.error.details.iter().any(|d| d.field == "input.url"));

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
    let err: ApiError = read_json(oversized.into_body()).await?;
    assert_eq!(err.error.code, ApiErrorCode::PayloadTooLarge);
    Ok(())
}

#[tokio::test]
async fn feedback_requires_idempotency_key_header() -> TestResult {
    let app = test_app(ServerConfig::default());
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
    let err: ApiError = read_json(res.into_body()).await?;
    assert!(err
        .error
        .details
        .iter()
        .any(|d| d.field == "headers.idempotency-key"));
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
    let app = test_app(cfg);

    let missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

    let wrong = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .header("x-api-key", "wrong-key-value-000000")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    let valid = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .header("x-api-key", secret)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(valid.status(), StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn rate_limiter_rejects_excess_requests_with_retry_after() -> TestResult {
    let cfg = ServerConfig {
        rate_limit_requests_per_minute: 60,
        rate_limit_burst: 2,
        ..ServerConfig::default()
    };
    let app = test_app(cfg);

    for _ in 0..2 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/scans")
                    .header("x-forwarded-for", "203.0.113.10")
                    .body(Body::empty())?,
            )
            .await?;
        assert_ne!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    let throttled = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/scans")
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.headers().get(header::RETRY_AFTER).is_some());
    let err: ApiError = read_json(throttled.into_body()).await?;
    assert_eq!(err.error.code, ApiErrorCode::RateLimited);
    Ok(())
}

#[tokio::test]
async fn metrics_endpoint_exposes_bounded_red_series() -> TestResult {
    let app = test_app(ServerConfig::default());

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
    assert!(
        start.elapsed() >= Duration::from_millis(55),
        "expected retry backoff between startup connection attempts"
    );
}
