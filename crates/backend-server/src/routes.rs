use crate::error::{AppError, ValidatedJson, ValidatedQuery};
use crate::middleware::{
    api_key_auth_middleware, observability_and_security_middleware, rate_limit_middleware,
    RequestContext, HEADER_API_KEY, HEADER_ENTRY_POINT, HEADER_REQUEST_ID,
};
use crate::state::AppState;
use agent_harness::{HarnessError, ProgressSink};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::header::{HeaderName, HeaderValue, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use feedback_intel::IntelError;
use self_learning::LearningError;
use serde::Deserialize;
use shared_contract::{
    ApiErrorCode, ChatTriageRequest, CliLoginRequest, CliLoginResponse, ConnectCliProviderRequest,
    ConnectCliProviderResponse, DbStatus, EpisodeSearchResponse, FeedbackRequest, FeedbackResponse,
    FieldViolation, HealthResponse, LearningMemoriesResponse, LearningMemoryView,
    LearningOverviewResponse, LearningProposalView, LearningSettings, LearningSkillDetail,
    LearningSkillSummary, LearningTimelineEvent, ListProviderModelsRequest,
    ListProviderModelsResponse, LivenessResponse, ManualTeachRequest, ManualTeachResponse,
    MemoryKind, PaginatedResult, ProposalDecisionRequest, ProposalStatus, ProviderSettingsResponse,
    ReadinessResponse, RollbackResponse, ScanHistoryQuery, ScanProgressEvent, ScanReport,
    ScanRequest, TestLayaResponse, TestProviderRequest, TestProviderResponse, ThreatEntry,
    ThreatSyncQuery, TriageRequest, TriageResponse, TriggerReviewResponse,
    UpdateLearningSettingsRequest, UpdateMemoryRequest, UpdateProviderSettingsRequest,
    UpdateSkillRequest, SCHEMA_VERSION,
};
use std::time::Duration;
use tokio_stream::wrappers::UnboundedReceiverStream;
use tokio_stream::StreamExt;
use tower_http::cors::CorsLayer;
use tower_http::timeout::TimeoutLayer;
use uuid::Uuid;

pub const HEADER_IDEMPOTENCY_KEY: &str = "idempotency-key";

pub fn build_router(state: AppState) -> Router {
    let cors = build_cors_layer(&state.config.cors_allowed_origins);
    let max_body_bytes = state.config.max_body_bytes;
    let request_timeout = Duration::from_secs(state.config.request_timeout_secs)
        .max(state.providers.max_pipeline_budget() + Duration::from_secs(8));

    Router::new()
        .route("/api/v1/health/live", get(health_live))
        .route("/api/v1/health/ready", get(health_ready))
        .route("/api/v1/health", get(health_summary))
        .route("/metrics", get(prometheus_metrics))
        .route("/api/v1/scans", post(create_scan).get(list_scans))
        .route("/api/v1/scans/stream", post(create_scan_stream))
        .route("/api/v1/scans/{id}", get(get_scan))
        .route("/api/v1/triage", post(triage_url))
        .route("/api/v1/triage/chat", post(triage_chat))
        .route("/api/v1/triage/test", post(test_laya_connection))
        .route("/api/v1/feedback", post(submit_feedback))
        .route("/api/v1/threats", get(list_threats))
        .route(
            "/api/v1/providers",
            get(get_provider_settings).put(update_provider_settings),
        )
        .route("/api/v1/providers/test", post(test_provider_connection))
        .route("/api/v1/providers/models", post(list_provider_models))
        .route("/api/v1/providers/cli/connect", post(connect_cli_provider))
        .route("/api/v1/providers/cli/login", post(start_cli_login))
        .route("/api/v1/learning/overview", get(get_learning_overview))
        .route(
            "/api/v1/learning/settings",
            axum::routing::put(update_learning_settings),
        )
        .route("/api/v1/learning/skills", get(list_learning_skills))
        .route(
            "/api/v1/learning/skills/{slug}",
            get(get_learning_skill)
                .put(update_learning_skill)
                .delete(delete_learning_skill),
        )
        .route("/api/v1/learning/memory", get(get_learning_memories))
        .route(
            "/api/v1/learning/memory/{kind}",
            axum::routing::put(update_learning_memory),
        )
        .route("/api/v1/learning/proposals", get(list_learning_proposals))
        .route(
            "/api/v1/learning/proposals/{id}/approve",
            post(approve_learning_proposal),
        )
        .route(
            "/api/v1/learning/proposals/{id}/reject",
            post(reject_learning_proposal),
        )
        .route(
            "/api/v1/learning/revisions/{id}/rollback",
            post(rollback_learning_revision),
        )
        .route("/api/v1/learning/teach", post(teach_vergil))
        .route("/api/v1/learning/review", post(trigger_learning_review))
        .route("/api/v1/learning/timeline", get(list_learning_timeline))
        .route(
            "/api/v1/learning/episodes/search",
            get(search_learning_episodes),
        )
        .fallback(not_found_handler)
        .layer(DefaultBodyLimit::max(max_body_bytes))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::GATEWAY_TIMEOUT,
            request_timeout,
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
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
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
        active_llm_backend: state.providers.active_backend_label(),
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
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<ScanRequest>,
) -> Result<Json<ScanReport>, AppError> {
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;

    analyze_and_store(&state, &payload, ctx.request_id, None)
        .await
        .map(Json)
}

/// Runs the pipeline and persists the report. Shared by the plain and streaming scan routes so
/// both behave identically.
async fn analyze_and_store(
    state: &AppState,
    payload: &ScanRequest,
    request_id: Uuid,
    progress: Option<ProgressSink>,
) -> Result<ScanReport, AppError> {
    let report = state
        .orchestrator
        .analyze_with_progress(payload, progress)
        .await
        .map_err(|err| map_harness_error(err, request_id))?;

    if state.db_pool.is_some() {
        state
            .intel_store
            .save_scan(&report, payload.client_id)
            .await
            .map_err(|err| map_intel_error(err, request_id))?;
    }
    state
        .learning_engine
        .notify_scan_completed(payload, &report);
    Ok(report)
}

/// `POST /api/v1/scans/stream`: same input and result as `POST /api/v1/scans`, but returns
/// newline-delimited JSON `ScanProgressEvent`s so clients can show live progress. The last line
/// is always `COMPLETED` (with the report) or `FAILED`.
async fn create_scan_stream(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<ScanRequest>,
) -> Result<Response, AppError> {
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<ScanProgressEvent>();
    let request_id = ctx.request_id;
    tokio::spawn(async move {
        let terminal = match analyze_and_store(&state, &payload, request_id, Some(tx.clone())).await
        {
            Ok(report) => ScanProgressEvent::Completed {
                report: Box::new(report),
            },
            Err(err) => {
                let (code, message) = err.code_and_message();
                ScanProgressEvent::Failed { code, message }
            }
        };
        let _ = tx.send(terminal);
    });

    let lines = UnboundedReceiverStream::new(rx).map(|event| {
        let mut line = serde_json::to_vec(&event).unwrap_or_default();
        line.push(b'\n');
        Ok::<_, std::convert::Infallible>(Bytes::from(line))
    });

    let mut response = Response::new(Body::from_stream(lines));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(response)
}

async fn list_scans(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedQuery(query): ValidatedQuery<ScanHistoryQuery>,
) -> Result<Json<PaginatedResult<ScanReport>>, AppError> {
    let (page, page_size) = query
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;

    let result = state
        .intel_store
        .list_scans(&query, page, page_size)
        .await
        .map_err(|err| map_intel_error(err, ctx.request_id))?;

    Ok(Json(result))
}

async fn get_scan(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(scan_id): Path<Uuid>,
) -> Result<Json<ScanReport>, AppError> {
    let maybe = state
        .intel_store
        .get_scan(scan_id)
        .await
        .map_err(|err| map_intel_error(err, ctx.request_id))?;

    match maybe {
        Some(report) => Ok(Json(report)),
        None => Err(AppError::new(
            StatusCode::NOT_FOUND,
            ApiErrorCode::NotFound,
            "Scan report not found",
            ctx.request_id,
        )),
    }
}

async fn submit_feedback(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    headers: HeaderMap,
    ValidatedJson(payload): ValidatedJson<FeedbackRequest>,
) -> Result<(StatusCode, Json<FeedbackResponse>), AppError> {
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

    let key = idempotency_key.unwrap_or("");
    if state.db_pool.is_some() {
        match state.intel_store.submit_feedback(&payload, key).await {
            Ok(outcome) => {
                let status = if outcome.replayed {
                    StatusCode::OK
                } else {
                    let scan_opt = state
                        .intel_store
                        .get_scan(payload.scan_id)
                        .await
                        .ok()
                        .flatten();
                    state.learning_engine.notify_feedback_submitted(
                        payload.scan_id,
                        Some(outcome.response.feedback_id),
                        payload.verdict,
                        payload.note.clone(),
                        payload.client_id,
                        scan_opt.as_ref(),
                    );
                    StatusCode::CREATED
                };
                return Ok((status, Json(outcome.response)));
            }
            Err(IntelError::ScanNotFound) if state.learning_engine.has_episode(payload.scan_id) => {
            }
            Err(err) => return Err(map_intel_error(err, ctx.request_id)),
        }
    }

    let (response, replayed) = state
        .learning_engine
        .record_local_feedback(&payload, key)
        .map_err(|err| map_learning_error(err, ctx.request_id))?;

    if !replayed {
        state.learning_engine.notify_feedback_submitted(
            payload.scan_id,
            Some(response.feedback_id),
            payload.verdict,
            payload.note.clone(),
            payload.client_id,
            None,
        );
    }

    let status = if replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(response)))
}

async fn list_threats(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedQuery(query): ValidatedQuery<ThreatSyncQuery>,
) -> Result<Json<PaginatedResult<ThreatEntry>>, AppError> {
    let (page, page_size) = query
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;

    let page_data = state
        .intel_store
        .list_threats(&query, page, page_size)
        .await
        .map_err(|err| map_intel_error(err, ctx.request_id))?;

    Ok(Json(page_data))
}

#[derive(Debug, Default, Deserialize)]
struct ProviderQuery {
    #[serde(default)]
    refresh: bool,
}

async fn get_provider_settings(
    State(state): State<AppState>,
    Query(query): Query<ProviderQuery>,
) -> Json<ProviderSettingsResponse> {
    if query.refresh {
        Json(state.providers.snapshot_async(true).await)
    } else {
        Json(state.providers.snapshot())
    }
}

async fn update_provider_settings(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<UpdateProviderSettingsRequest>,
) -> Result<Json<ProviderSettingsResponse>, AppError> {
    if !state.config.provider_admin_enabled {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Runtime provider administration is disabled on this instance",
            ctx.request_id,
        ));
    }
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;

    let updated = state.providers.update(&payload).map_err(|err| {
        AppError::validation(
            ctx.request_id,
            vec![FieldViolation::new(
                "providers",
                "INVALID_PROVIDER_CONFIG",
                err.to_string(),
            )],
        )
    })?;
    Ok(Json(updated))
}

async fn test_provider_connection(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<TestProviderRequest>,
) -> Result<Json<TestProviderResponse>, AppError> {
    if !state.config.provider_admin_enabled {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Runtime provider administration is disabled on this instance",
            ctx.request_id,
        ));
    }
    let result = state.providers.test_connection(payload.provider).await;
    Ok(Json(result))
}

async fn list_provider_models(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<ListProviderModelsRequest>,
) -> Result<Json<ListProviderModelsResponse>, AppError> {
    if !state.config.provider_admin_enabled {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Runtime provider administration is disabled on this instance",
            ctx.request_id,
        ));
    }
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;
    Ok(Json(state.providers.list_remote_models(&payload).await))
}

async fn connect_cli_provider(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<ConnectCliProviderRequest>,
) -> Result<Json<ConnectCliProviderResponse>, AppError> {
    if !state.config.provider_admin_enabled {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Runtime provider administration is disabled on this instance",
            ctx.request_id,
        ));
    }
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;
    Ok(Json(state.providers.connect_cli(&payload).await))
}

async fn start_cli_login(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<CliLoginRequest>,
) -> Result<Json<CliLoginResponse>, AppError> {
    if !state.config.provider_admin_enabled {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Runtime provider administration is disabled on this instance",
            ctx.request_id,
        ));
    }
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;
    Ok(Json(state.providers.start_cli_login(&payload).await))
}

async fn triage_url(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<TriageRequest>,
) -> Result<Json<TriageResponse>, AppError> {
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;

    let decision = state
        .triage_engine
        .evaluate(&payload)
        .await
        .map_err(|err| map_harness_error(err, ctx.request_id))?;

    Ok(Json(decision))
}

async fn triage_chat(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<ChatTriageRequest>,
) -> Result<Json<TriageResponse>, AppError> {
    payload
        .validate()
        .map_err(|details| AppError::validation(ctx.request_id, details))?;

    let decision = state
        .triage_engine
        .evaluate_chat(&payload)
        .await
        .map_err(|err| map_harness_error(err, ctx.request_id))?;

    Ok(Json(decision))
}

async fn test_laya_connection(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
) -> Result<Json<TestLayaResponse>, AppError> {
    if !state.config.provider_admin_enabled {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Runtime provider administration is disabled on this instance",
            ctx.request_id,
        ));
    }
    Ok(Json(state.providers.test_laya_connection().await))
}

fn require_admin_enabled(state: &AppState, request_id: Uuid) -> Result<(), AppError> {
    if !state.config.provider_admin_enabled {
        return Err(AppError::new(
            StatusCode::UNAUTHORIZED,
            ApiErrorCode::Unauthorized,
            "Runtime learning/provider administration is disabled on this instance",
            request_id,
        ));
    }
    Ok(())
}

async fn get_learning_overview(State(state): State<AppState>) -> Json<LearningOverviewResponse> {
    Json(state.learning_engine.overview())
}

async fn update_learning_settings(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<UpdateLearningSettingsRequest>,
) -> Result<Json<LearningSettings>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let updated = state
        .learning_engine
        .update_settings(&payload)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(updated))
}

async fn list_learning_skills(State(state): State<AppState>) -> Json<Vec<LearningSkillSummary>> {
    Json(state.learning_engine.list_skills())
}

async fn get_learning_skill(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(slug): Path<String>,
) -> Result<Json<LearningSkillDetail>, AppError> {
    let detail = state
        .learning_engine
        .get_skill(&slug)
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(detail))
}

async fn update_learning_skill(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(slug): Path<String>,
    ValidatedJson(payload): ValidatedJson<UpdateSkillRequest>,
) -> Result<Json<LearningSkillDetail>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let detail = state
        .learning_engine
        .update_skill(&slug, &payload)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(detail))
}

async fn delete_learning_skill(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(slug): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let _ = state
        .learning_engine
        .delete_skill(&slug)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(serde_json::json!({
        "deleted": true,
        "skillId": slug,
    })))
}

async fn get_learning_memories(State(state): State<AppState>) -> Json<LearningMemoriesResponse> {
    Json(state.learning_engine.get_memories())
}

async fn update_learning_memory(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(kind_raw): Path<String>,
    ValidatedJson(payload): ValidatedJson<UpdateMemoryRequest>,
) -> Result<Json<LearningMemoryView>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let kind = match kind_raw.trim().to_ascii_uppercase().as_str() {
        "GLOBAL_MEMORY" | "MEMORY.MD" => MemoryKind::GlobalMemory,
        "USER_PROFILE" | "USER.MD" => MemoryKind::UserProfile,
        _ => {
            return Err(AppError::validation(
                ctx.request_id,
                vec![FieldViolation::new(
                    "kind",
                    "INVALID_MEMORY_KIND",
                    "Memory kind must be GLOBAL_MEMORY or USER_PROFILE",
                )],
            ));
        }
    };
    let view = state
        .learning_engine
        .update_memory(kind, &payload)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(view))
}

#[derive(Debug, Default, Deserialize)]
struct LearningProposalQuery {
    #[serde(default)]
    status: Option<ProposalStatus>,
}

async fn list_learning_proposals(
    State(state): State<AppState>,
    ValidatedQuery(query): ValidatedQuery<LearningProposalQuery>,
) -> Json<Vec<LearningProposalView>> {
    Json(state.learning_engine.list_proposals(query.status))
}

async fn approve_learning_proposal(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(proposal_id): Path<Uuid>,
    ValidatedJson(payload): ValidatedJson<ProposalDecisionRequest>,
) -> Result<Json<LearningProposalView>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let view = state
        .learning_engine
        .approve_proposal(proposal_id, &payload)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(view))
}

async fn reject_learning_proposal(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(proposal_id): Path<Uuid>,
    ValidatedJson(payload): ValidatedJson<ProposalDecisionRequest>,
) -> Result<Json<LearningProposalView>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let view = state
        .learning_engine
        .reject_proposal(proposal_id, &payload)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(view))
}

async fn rollback_learning_revision(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    Path(revision_id): Path<Uuid>,
) -> Result<Json<RollbackResponse>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let res = state
        .learning_engine
        .rollback_revision(revision_id)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(res))
}

async fn teach_vergil(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedJson(payload): ValidatedJson<ManualTeachRequest>,
) -> Result<Json<ManualTeachResponse>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let res = state
        .learning_engine
        .teach_manual(&payload)
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(res))
}

async fn trigger_learning_review(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
) -> Result<Json<TriggerReviewResponse>, AppError> {
    require_admin_enabled(&state, ctx.request_id)?;
    let res = state
        .learning_engine
        .trigger_review_now()
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(res))
}

#[derive(Debug, Default, Deserialize)]
struct TimelineQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn list_learning_timeline(
    State(state): State<AppState>,
    ValidatedQuery(query): ValidatedQuery<TimelineQuery>,
) -> Json<Vec<LearningTimelineEvent>> {
    Json(
        state
            .learning_engine
            .list_timeline(query.limit.unwrap_or(60)),
    )
}

#[derive(Debug, Default, Deserialize)]
struct EpisodeSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    limit: Option<usize>,
}

async fn search_learning_episodes(
    State(state): State<AppState>,
    Extension(ctx): Extension<RequestContext>,
    ValidatedQuery(query): ValidatedQuery<EpisodeSearchQuery>,
) -> Result<Json<EpisodeSearchResponse>, AppError> {
    let res = state
        .learning_engine
        .search_episodes(&query.q, query.limit.unwrap_or(20))
        .await
        .map_err(|err| map_learning_error(err, ctx.request_id))?;
    Ok(Json(res))
}

fn map_learning_error(err: LearningError, request_id: Uuid) -> AppError {
    match err {
        LearningError::NotFound(msg) => AppError::new(
            StatusCode::NOT_FOUND,
            ApiErrorCode::NotFound,
            msg,
            request_id,
        ),
        LearningError::Validation(details) => AppError::validation(request_id, details),
        LearningError::SecurityBlocked(msg) => AppError::validation(
            request_id,
            vec![FieldViolation::new(
                "securityGuard",
                "SECURITY_BLOCKED",
                msg,
            )],
        ),
        LearningError::InvalidState(msg) => AppError::new(
            StatusCode::CONFLICT,
            ApiErrorCode::Conflict,
            msg,
            request_id,
        ),
        LearningError::IdempotencyConflict => AppError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            ApiErrorCode::IdempotencyKeyReused,
            "Idempotency-Key was already used with a different payload",
            request_id,
        ),
        LearningError::RateLimited => AppError::rate_limited(request_id, 60),
        LearningError::Provider(harness_err) => map_harness_error(harness_err, request_id),
        LearningError::Storage(msg) | LearningError::Database(msg) => AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ApiErrorCode::InternalError,
            format!("Learning storage error: {msg}"),
            request_id,
        ),
    }
}

fn map_harness_error(err: HarnessError, request_id: Uuid) -> AppError {
    match err {
        HarnessError::Config(msg) => AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ApiErrorCode::ServiceUnavailable,
            format!("AI provider is not configured: {msg}"),
            request_id,
        ),
        HarnessError::Timeout(ms) => AppError::new(
            StatusCode::GATEWAY_TIMEOUT,
            ApiErrorCode::AgentTimeout,
            format!("AI analysis exceeded time budget ({ms}ms)"),
            request_id,
        ),
        HarnessError::RateLimited => AppError::rate_limited(request_id, 5),
        HarnessError::CircuitOpen => AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ApiErrorCode::ServiceUnavailable,
            "AI provider circuit breaker is open due to upstream failures",
            request_id,
        ),
        HarnessError::InvalidJson(_)
        | HarnessError::SchemaViolation(_)
        | HarnessError::Provider { .. }
        | HarnessError::DisallowedCliBinary(_) => AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ApiErrorCode::ServiceUnavailable,
            format!("AI provider failed: {err}"),
            request_id,
        ),
    }
}

fn map_intel_error(err: IntelError, request_id: Uuid) -> AppError {
    match err {
        IntelError::DatabaseNotConfigured => AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ApiErrorCode::ServiceUnavailable,
            "PostgreSQL database is not configured",
            request_id,
        ),
        IntelError::ScanNotFound => AppError::new(
            StatusCode::NOT_FOUND,
            ApiErrorCode::NotFound,
            "Referenced scan report was not found",
            request_id,
        ),
        IntelError::IdempotencyKeyReused => AppError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            ApiErrorCode::IdempotencyKeyReused,
            "Idempotency-Key was already used with a different payload",
            request_id,
        ),
        IntelError::Database(_) => AppError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ApiErrorCode::InternalError,
            "Database storage operation failed",
            request_id,
        ),
    }
}

async fn not_found_handler(Extension(ctx): Extension<RequestContext>) -> AppError {
    AppError::new(
        StatusCode::NOT_FOUND,
        ApiErrorCode::NotFound,
        "Requested resource was not found",
        ctx.request_id,
    )
}
