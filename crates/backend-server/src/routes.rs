use crate::error::{AppError, ValidatedJson, ValidatedQuery};
use crate::middleware::{
    api_key_auth_middleware, observability_and_security_middleware, rate_limit_middleware,
    RequestContext, HEADER_API_KEY, HEADER_ENTRY_POINT, HEADER_REQUEST_ID,
};
use crate::state::AppState;
use axum::extract::{DefaultBodyLimit, Extension, Path, State};
use axum::http::header::{HeaderName, HeaderValue, CONTENT_TYPE};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::from_fn;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use shared_contract::{
    ApiErrorCode, DbStatus, FeedbackRequest, FieldViolation, HealthResponse, LivenessResponse,
    ReadinessResponse, ScanHistoryQuery, ScanRequest, ThreatSyncQuery, SCHEMA_VERSION,
};
use std::time::Duration;
use tower_http::cors::CorsLayer;
use tower_http::timeout::TimeoutLayer;
use uuid::Uuid;

pub const HEADER_IDEMPOTENCY_KEY: &str = "idempotency-key";

pub fn build_router(state: AppState) -> Router {
    let cors = build_cors_layer(&state.config.cors_allowed_origins);
    let max_body_bytes = state.config.max_body_bytes;
    let timeout_secs = state.config.request_timeout_secs;

    Router::new()
        .route("/api/v1/health/live", get(health_live))
        .route("/api/v1/health/ready", get(health_ready))
        .route("/api/v1/health", get(health_summary))
        .route("/metrics", get(prometheus_metrics))
        .route("/api/v1/scans", post(create_scan).get(list_scans))
        .route("/api/v1/scans/{id}", get(get_scan))
        .route("/api/v1/feedback", post(submit_feedback))
        .route("/api/v1/threats", get(list_threats))
        .fallback(not_found_handler)
        .layer(DefaultBodyLimit::max(max_body_bytes))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::GATEWAY_TIMEOUT,
            Duration::from_secs(timeout_secs),
        ))
        .layer(from_fn_with_state(state.clone(), rate_limit_middleware))
        .layer(from_fn_with_state(state.clone(), api_key_auth_middleware))
        .layer(cors)
        .layer(from_fn(observability_and_security_middleware))
        .with_state(state)
}

fn build_cors_layer(allowed_origins: &[String]) -> CorsLayer {
    let origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect();

    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([
            CONTENT_TYPE,
            HeaderName::from_static(HEADER_REQUEST_ID),
            HeaderName::from_static(HEADER_ENTRY_POINT),
            HeaderName::from_static(HEADER_API_KEY),
            HeaderName::from_static(HEADER_IDEMPOTENCY_KEY),
        ])
        .expose_headers([HeaderName::from_static(HEADER_REQUEST_ID)])
}

async fn health_live() -> Json<LivenessResponse> {
    Json(LivenessResponse {
        status: "OK".to_owned(),
    })
}

async fn health_ready(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
) -> Result<Json<ReadinessResponse>, AppError> {
    let db_status = state.check_db_status().await;
    if db_status == DbStatus::Connected {
        Ok(Json(ReadinessResponse {
            status: "READY".to_owned(),
            db_status,
        }))
    } else {
        Err(AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ApiErrorCode::ServiceUnavailable,
            "Database is not ready",
            ctx.request_id,
        ))
    }
}

async fn health_summary(State(state): State<AppState>) -> Json<HealthResponse> {
    let db_status = state.check_db_status().await;
    let status = match db_status {
        DbStatus::Connected | DbStatus::NotConfigured => "OK",
        DbStatus::Disconnected => "DEGRADED",
    };
    Json(HealthResponse {
        schema_version: SCHEMA_VERSION.to_owned(),
        status: status.to_owned(),
        service: "vergil-backend".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        db_status,
        active_llm_backend: state.config.active_llm_backend.clone(),
        uptime_seconds: state.started_at.elapsed().as_secs(),
    })
}

async fn prometheus_metrics(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
) -> Result<impl IntoResponse, AppError> {
    let Some(handle) = &state.metrics_handle else {
        return Err(AppError::new(
            StatusCode::NOT_FOUND,
            ApiErrorCode::NotFound,
            "Metrics endpoint is disabled",
            ctx.request_id,
        ));
    };
    Ok((
        [(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
        )],
        handle.render(),
    ))
}

async fn create_scan(
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<ScanRequest>,
) -> Result<StatusCode, AppError> {
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;
    Err(AppError::not_implemented(
        ctx.request_id,
        "POST /api/v1/scans (scam-detectors)",
    ))
}

async fn list_scans(
    Extension(ctx): Extension<RequestContext>,
    ValidatedQuery(query): ValidatedQuery<ScanHistoryQuery>,
) -> Result<StatusCode, AppError> {
    query
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;
    Err(AppError::not_implemented(
        ctx.request_id,
        "GET /api/v1/scans (feedback-intel)",
    ))
}

async fn get_scan(
    Extension(ctx): Extension<RequestContext>,
    Path(_scan_id): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    Err(AppError::not_implemented(
        ctx.request_id,
        "GET /api/v1/scans/{id} (feedback-intel)",
    ))
}

async fn submit_feedback(
    Extension(ctx): Extension<RequestContext>,
    headers: HeaderMap,
    ValidatedJson(payload): ValidatedJson<FeedbackRequest>,
) -> Result<StatusCode, AppError> {
    let idempotency_key = headers
        .get(HEADER_IDEMPOTENCY_KEY)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut violations = payload.validate().err().unwrap_or_default();
    if idempotency_key.is_none() {
        violations.push(FieldViolation::new(
            "headers.idempotency-key",
            "REQUIRED",
            "Idempotency-Key header is required for POST /api/v1/feedback",
        ));
    }
    if !violations.is_empty() {
        return Err(AppError::validation(ctx.request_id, violations));
    }

    Err(AppError::not_implemented(
        ctx.request_id,
        "POST /api/v1/feedback (feedback-intel)",
    ))
}

async fn list_threats(
    Extension(ctx): Extension<RequestContext>,
    ValidatedQuery(query): ValidatedQuery<ThreatSyncQuery>,
) -> Result<StatusCode, AppError> {
    query
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;
    Err(AppError::not_implemented(
        ctx.request_id,
        "GET /api/v1/threats (feedback-intel)",
    ))
}

async fn not_found_handler(Extension(ctx): Extension<RequestContext>) -> AppError {
    AppError::new(
        StatusCode::NOT_FOUND,
        ApiErrorCode::NotFound,
        "Requested resource was not found",
        ctx.request_id,
    )
}
