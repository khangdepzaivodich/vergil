use crate::config::AuthMode;
use crate::error::AppError;
use crate::metrics::record_http_request;
use crate::state::AppState;
use axum::extract::{ConnectInfo, MatchedPath, Request, State};
use axum::http::header::{HeaderName, HeaderValue, CACHE_CONTROL};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use shared_contract::{ApiErrorCode, EntryPoint};
use std::net::SocketAddr;
use std::time::Instant;
use subtle::ConstantTimeEq;
use tracing::Instrument;
use uuid::Uuid;

pub const HEADER_REQUEST_ID: &str = "x-request-id";
pub const HEADER_ENTRY_POINT: &str = "x-entry-point";
pub const HEADER_API_KEY: &str = "x-api-key";

#[derive(Debug, Clone, Copy)]
pub struct RequestContext {
    pub request_id: Uuid,
    pub entry_point: EntryPoint,
}

fn is_probe_or_metrics_path(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/health/live" | "/api/v1/health/ready" | "/api/v1/health" | "/metrics"
    )
}

/// Outermost middleware: propagates `X-Request-Id` and `X-Entry-Point`, attaches security headers,
/// records bounded-cardinality Prometheus RED metrics, and emits structured JSON/pretty request logs.
pub async fn observability_and_security_middleware(mut req: Request, next: Next) -> Response {
    let start = Instant::now();

    let request_id = req
        .headers()
        .get(HEADER_REQUEST_ID)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| Uuid::parse_str(s.trim()).ok())
        .unwrap_or_else(Uuid::new_v4);

    let entry_point = req
        .headers()
        .get(HEADER_ENTRY_POINT)
        .and_then(|v| v.to_str().ok())
        .and_then(EntryPoint::parse_header)
        .unwrap_or(EntryPoint::ApiClient);

    let method = req.method().as_str().to_owned();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |p| p.as_str().to_owned());

    req.extensions_mut().insert(RequestContext {
        request_id,
        entry_point,
    });

    let span = tracing::info_span!(
        "http_request",
        request_id = %request_id,
        entry_point = entry_point.as_str(),
        method = %method,
        route = %route
    );

    let mut response = next.run(req).instrument(span.clone()).await;

    let status = response.status().as_u16();
    let duration = start.elapsed();
    let latency_ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);

    attach_standard_headers(&mut response, request_id);
    record_http_request(&method, &route, status, duration.as_secs_f64());

    let _guard = span.enter();
    if status >= 500 {
        tracing::error!(
            event = "http_request_completed",
            status,
            latency_ms,
            "request failed with server error"
        );
    } else if status >= 400 {
        tracing::warn!(
            event = "http_request_completed",
            status,
            latency_ms,
            "request rejected with client error"
        );
    } else {
        tracing::info!(
            event = "http_request_completed",
            status,
            latency_ms,
            "request completed"
        );
    }

    response
}

fn attach_standard_headers(response: &mut Response, request_id: Uuid) {
    let headers = response.headers_mut();
    if let Ok(val) = HeaderValue::from_str(&request_id.to_string()) {
        headers.insert(HeaderName::from_static(HEADER_REQUEST_ID), val);
    }
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    headers.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
}

/// Optional API key authentication middleware using constant-time digest comparison
/// so neither byte content nor key length leaks timing signals.
pub async fn api_key_auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if state.config.auth_mode != AuthMode::ApiKey || is_probe_or_metrics_path(req.uri().path()) {
        return next.run(req).await;
    }

    let request_id = req
        .extensions()
        .get::<RequestContext>()
        .map_or_else(Uuid::new_v4, |ctx| ctx.request_id);

    let Some(expected_key) = state.config.api_key.as_deref() else {
        return AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ApiErrorCode::InternalError,
            "Server authentication configuration error",
            request_id,
        )
        .into_response();
    };

    let provided_key = req
        .headers()
        .get(HEADER_API_KEY)
        .and_then(|v| v.to_str().ok());

    let is_valid = provided_key.is_some_and(|provided| constant_time_eq(provided, expected_key));
    if !is_valid {
        return AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Missing or invalid X-API-Key header",
            request_id,
        )
        .into_response();
    }

    next.run(req).await
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let hash_a = Sha256::digest(a.as_bytes());
    let hash_b = Sha256::digest(b.as_bytes());
    bool::from(hash_a.ct_eq(&hash_b))
}

/// Per-IP token-bucket rate limiter middleware.
pub async fn rate_limit_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if is_probe_or_metrics_path(req.uri().path()) {
        return next.run(req).await;
    }

    let request_id = req
        .extensions()
        .get::<RequestContext>()
        .map_or_else(Uuid::new_v4, |ctx| ctx.request_id);

    let client_key = extract_client_key(&req);
    if let Err(retry_after) = state.rate_limiter.check(&client_key).await {
        return AppError::rate_limited(request_id, retry_after).into_response();
    }

    next.run(req).await
}

fn extract_client_key(req: &Request) -> String {
    if let Some(connect_info) = req.extensions().get::<ConnectInfo<SocketAddr>>() {
        return connect_info.0.ip().to_string();
    }
    if let Some(forwarded) = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
    {
        if let Some(first_ip) = forwarded.split(',').next().map(str::trim) {
            if !first_ip.is_empty() {
                return first_ip.to_owned();
            }
        }
    }
    "local".to_owned()
}
