use crate::middleware::RequestContext;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::de::DeserializeOwned;
use shared_contract::{ApiError, ApiErrorCode, FieldViolation};
use uuid::Uuid;

pub struct AppError {
    status: StatusCode,
    body: ApiError,
    retry_after_secs: Option<u64>,
}

impl AppError {
    #[must_use]
    pub fn new(
        status: StatusCode,
        code: ApiErrorCode,
        message: impl Into<String>,
        request_id: Uuid,
    ) -> Self {
        Self {
            status,
            body: ApiError::new(code, message, request_id),
            retry_after_secs: None,
        }
    }

    /// Machine-readable code and user-facing message, for reporting this error inside a stream.
    #[must_use]
    pub fn code_and_message(&self) -> (ApiErrorCode, String) {
        (self.body.error.code, self.body.error.message.clone())
    }

    #[must_use]
    pub fn validation(request_id: Uuid, details: Vec<FieldViolation>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            body: ApiError::validation(request_id, details),
            retry_after_secs: None,
        }
    }

    #[must_use]
    pub fn rate_limited(request_id: Uuid, retry_after_secs: u64) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            body: ApiError::new(
                ApiErrorCode::RateLimited,
                "Rate limit exceeded. Please retry later.",
                request_id,
            ),
            retry_after_secs: Some(retry_after_secs),
        }
    }

    #[must_use]
    pub fn not_implemented(request_id: Uuid, feature: &str) -> Self {
        Self::new(
            StatusCode::NOT_IMPLEMENTED,
            ApiErrorCode::NotImplemented,
            format!("{feature} is not yet implemented in this foundation milestone"),
            request_id,
        )
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let mut response = (self.status, Json(self.body)).into_response();
        if let Some(secs) = self.retry_after_secs {
            if let Ok(val) = HeaderValue::from_str(&secs.to_string()) {
                response
                    .headers_mut()
                    .insert(axum::http::header::RETRY_AFTER, val);
            }
        }
        response
    }
}

/// Custom JSON extractor that always returns the unified `ApiError` envelope
/// for malformed JSON (`400`) and oversized payloads (`413`).
pub struct ValidatedJson<T>(pub T);

impl<S, T> FromRequest<S> for ValidatedJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let request_id = req
            .extensions()
            .get::<RequestContext>()
            .map_or_else(Uuid::new_v4, |ctx| ctx.request_id);

        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(JsonRejection::BytesRejection(bytes_err))
                if bytes_err.status() == StatusCode::PAYLOAD_TOO_LARGE =>
            {
                Err(AppError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    ApiErrorCode::PayloadTooLarge,
                    "Request payload exceeds the maximum allowed size",
                    request_id,
                ))
            }
            Err(JsonRejection::MissingJsonContentType(_)) => Err(AppError::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::MalformedJson,
                "Expected Content-Type: application/json",
                request_id,
            )),
            Err(_) => Err(AppError::new(
                StatusCode::BAD_REQUEST,
                ApiErrorCode::MalformedJson,
                "Malformed JSON request body",
                request_id,
            )),
        }
    }
}

/// Custom Query extractor that always returns `422 VALIDATION_ERROR` in the unified `ApiError` envelope.
pub struct ValidatedQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ValidatedQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let request_id = parts
            .extensions
            .get::<RequestContext>()
            .map_or_else(Uuid::new_v4, |ctx| ctx.request_id);

        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(value)) => Ok(Self(value)),
            Err(QueryRejection::FailedToDeserializeQueryString(_)) => Err(AppError::validation(
                request_id,
                vec![FieldViolation::new(
                    "query",
                    "INVALID_QUERY_PARAMS",
                    "One or more query parameters have invalid format",
                )],
            )),
            Err(_) => Err(AppError::validation(
                request_id,
                vec![FieldViolation::new(
                    "query",
                    "INVALID_QUERY_PARAMS",
                    "Failed to parse query parameters",
                )],
            )),
        }
    }
}
