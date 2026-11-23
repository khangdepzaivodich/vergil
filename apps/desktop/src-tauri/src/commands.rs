use shared_contract::{
    AlertUserAction, FeedbackRequest, FeedbackResponse, MonthlyStats, PaginatedResult,
    ProtectionMode, ProtectionStatus, ScanHistoryQuery, ScanReport, ScanRequest,
};
use std::env;
use std::sync::Mutex;
use std::time::Duration;
use tauri::State;
use uuid::Uuid;

pub struct DesktopRuntimeState {
    status: Mutex<ProtectionStatus>,
    backend_base_url: String,
    http: reqwest::Client,
}

impl Default for DesktopRuntimeState {
    fn default() -> Self {
        let backend_base_url = env::var("VERGIL_BACKEND_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "http://127.0.0.1:8080".to_owned());

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            status: Mutex::new(ProtectionStatus {
                is_enabled: true,
                mode: ProtectionMode::StrictGuard,
                backend_connected: false,
            }),
            backend_base_url,
            http,
        }
    }
}

#[tauri::command]
pub fn get_protection_status(
    state: State<'_, DesktopRuntimeState>,
) -> Result<ProtectionStatus, String> {
    let guard = state
        .status
        .lock()
        .map_err(|_| "Desktop state lock poisoned".to_owned())?;
    Ok(*guard)
}

#[tauri::command]
pub fn set_protection_enabled(
    enabled: bool,
    state: State<'_, DesktopRuntimeState>,
) -> Result<ProtectionStatus, String> {
    let mut guard = state
        .status
        .lock()
        .map_err(|_| "Desktop state lock poisoned".to_owned())?;
    guard.is_enabled = enabled;
    Ok(*guard)
}

#[tauri::command]
pub fn set_protection_mode(
    mode: ProtectionMode,
    state: State<'_, DesktopRuntimeState>,
) -> Result<ProtectionStatus, String> {
    let mut guard = state
        .status
        .lock()
        .map_err(|_| "Desktop state lock poisoned".to_owned())?;
    guard.mode = mode;
    Ok(*guard)
}

#[tauri::command]
pub async fn trigger_manual_scan(
    request: ScanRequest,
    state: State<'_, DesktopRuntimeState>,
) -> Result<ScanReport, String> {
    request
        .validate()
        .map_err(|violations| format!("Invalid scan request: {violations:?}"))?;

    let url = format!("{}/api/v1/scans", state.backend_base_url);
    let resp = state
        .http
        .post(&url)
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .json(&request)
        .send()
        .await
        .map_err(|e| format!("Failed to reach backend: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Backend returned HTTP {}", resp.status().as_u16()));
    }

    resp.json::<ScanReport>()
        .await
        .map_err(|e| format!("Failed to decode ScanReport: {e}"))
}

#[tauri::command]
pub fn resolve_alert(_scan_id: String, _action: AlertUserAction) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
pub async fn list_local_history(
    query: ScanHistoryQuery,
    state: State<'_, DesktopRuntimeState>,
) -> Result<PaginatedResult<ScanReport>, String> {
    let (page, page_size) = query
        .validate()
        .map_err(|violations| format!("Invalid history query: {violations:?}"))?;

    let url = format!(
        "{}/api/v1/scans?page={page}&pageSize={page_size}",
        state.backend_base_url
    );
    let resp = state
        .http
        .get(&url)
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .send()
        .await
        .map_err(|e| format!("Failed to load history: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Backend returned HTTP {}", resp.status().as_u16()));
    }

    resp.json::<PaginatedResult<ScanReport>>()
        .await
        .map_err(|e| format!("Failed to decode history: {e}"))
}

#[tauri::command]
pub async fn submit_feedback(
    request: FeedbackRequest,
    idempotency_key: String,
    state: State<'_, DesktopRuntimeState>,
) -> Result<FeedbackResponse, String> {
    request
        .validate()
        .map_err(|violations| format!("Invalid feedback request: {violations:?}"))?;
    if idempotency_key.trim().is_empty() {
        return Err("idempotencyKey must not be empty".to_owned());
    }

    let url = format!("{}/api/v1/feedback", state.backend_base_url);
    let resp = state
        .http
        .post(&url)
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .header("Idempotency-Key", idempotency_key)
        .json(&request)
        .send()
        .await
        .map_err(|e| format!("Failed to submit feedback: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Backend returned HTTP {}", resp.status().as_u16()));
    }

    resp.json::<FeedbackResponse>()
        .await
        .map_err(|e| format!("Failed to decode FeedbackResponse: {e}"))
}

#[tauri::command]
pub fn get_monthly_stats() -> MonthlyStats {
    MonthlyStats {
        month: "2026-11".to_owned(),
        total_blocked: 0,
        web_blocked: 0,
        chat_blocked: 0,
        file_blocked: 0,
    }
}
