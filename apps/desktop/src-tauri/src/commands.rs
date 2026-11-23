use shared_contract::{
    AlertUserAction, FeedbackRequest, FeedbackResponse, MonthlyStats, PaginatedResult,
    PaginationMeta, ProtectionMode, ProtectionStatus, ScanHistoryQuery, ScanReport, ScanRequest,
};
use std::sync::Mutex;
use tauri::State;

pub struct DesktopRuntimeState {
    status: Mutex<ProtectionStatus>,
}

impl Default for DesktopRuntimeState {
    fn default() -> Self {
        Self {
            status: Mutex::new(ProtectionStatus {
                is_enabled: true,
                mode: ProtectionMode::StrictGuard,
                backend_connected: false,
            }),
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
pub fn trigger_manual_scan(request: ScanRequest) -> Result<ScanReport, String> {
    request
        .validate()
        .map_err(|violations| format!("Invalid scan request: {violations:?}"))?;
    Err("trigger_manual_scan will be implemented in module desktop-watcher".to_owned())
}

#[tauri::command]
pub fn resolve_alert(_scan_id: String, _action: AlertUserAction) -> Result<(), String> {
    Ok(())
}

#[tauri::command]
pub fn list_local_history(query: ScanHistoryQuery) -> Result<PaginatedResult<ScanReport>, String> {
    let (page, page_size) = query
        .validate()
        .map_err(|violations| format!("Invalid history query: {violations:?}"))?;
    Ok(PaginatedResult {
        data: Vec::new(),
        pagination: PaginationMeta::from_totals(page, page_size, 0),
    })
}

#[tauri::command]
pub fn submit_feedback(
    request: FeedbackRequest,
    idempotency_key: String,
) -> Result<FeedbackResponse, String> {
    request
        .validate()
        .map_err(|violations| format!("Invalid feedback request: {violations:?}"))?;
    if idempotency_key.trim().is_empty() {
        return Err("idempotencyKey must not be empty".to_owned());
    }
    Err("submit_feedback will be implemented in module desktop-watcher".to_owned())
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
