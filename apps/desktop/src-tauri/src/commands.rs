use shared_contract::{
    ActiveBrowserSnapshot, AlertUserAction, BrowserActivityEvent, FeedbackRequest,
    FeedbackResponse, MonthlyStats, PaginatedResult, ProtectionMode, ProtectionStatus,
    ScanHistoryQuery, ScanReport, ScanRequest,
};
use std::collections::{HashMap, VecDeque};
use std::env;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

const MAX_ACTIVITY_HISTORY: usize = 50;
const CONTINUE_ANYWAY_TTL: Duration = Duration::from_secs(15 * 60);

pub struct DesktopRuntimeState {
    client_id: Uuid,
    status: Mutex<ProtectionStatus>,
    active_browser: Mutex<Option<ActiveBrowserSnapshot>>,
    recent_activity: Mutex<VecDeque<BrowserActivityEvent>>,
    temp_allowed_hosts: Mutex<HashMap<String, Instant>>,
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
            .timeout(Duration::from_secs(50))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            client_id: Uuid::new_v4(),
            status: Mutex::new(ProtectionStatus {
                is_enabled: true,
                mode: ProtectionMode::StrictGuard,
                backend_connected: false,
            }),
            active_browser: Mutex::new(None),
            recent_activity: Mutex::new(VecDeque::with_capacity(MAX_ACTIVITY_HISTORY)),
            temp_allowed_hosts: Mutex::new(HashMap::new()),
            backend_base_url,
            http,
        }
    }
}

impl DesktopRuntimeState {
    #[must_use]
    pub fn client_id(&self) -> Uuid {
        self.client_id
    }

    #[must_use]
    pub fn backend_base_url(&self) -> &str {
        &self.backend_base_url
    }

    #[must_use]
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    #[must_use]
    pub fn is_protection_enabled(&self) -> bool {
        self.status.lock().map(|g| g.is_enabled).unwrap_or(false)
    }

    #[must_use]
    pub fn protection_mode(&self) -> ProtectionMode {
        self.status
            .lock()
            .map(|g| g.mode)
            .unwrap_or(ProtectionMode::StrictGuard)
    }

    pub fn set_active_browser(&self, snapshot: ActiveBrowserSnapshot) {
        if let Ok(mut guard) = self.active_browser.lock() {
            *guard = Some(snapshot);
        }
    }

    pub fn push_activity(&self, event: BrowserActivityEvent) {
        if let Ok(mut guard) = self.recent_activity.lock() {
            if guard.len() >= MAX_ACTIVITY_HISTORY {
                guard.pop_back();
            }
            guard.push_front(event);
        }
    }

    #[must_use]
    pub fn is_host_temporarily_allowed(&self, host: &str) -> bool {
        let Ok(guard) = self.temp_allowed_hosts.lock() else {
            return false;
        };
        guard
            .get(&host.to_ascii_lowercase())
            .is_some_and(|ts| ts.elapsed() < CONTINUE_ANYWAY_TTL)
    }

    pub fn allow_host_for_scan(&self, scan_id: &str) {
        let host = self.recent_activity.lock().ok().and_then(|list| {
            list.iter()
                .find(|e| {
                    e.scan_report
                        .as_ref()
                        .is_some_and(|r| r.scan_id.to_string() == scan_id)
                })
                .map(|e| e.host.clone())
        });
        if let Some(h) = host {
            if let Ok(mut map) = self.temp_allowed_hosts.lock() {
                map.insert(h.to_ascii_lowercase(), Instant::now());
            }
        }
    }
}

#[tauri::command]
pub fn get_protection_status(
    state: State<'_, Arc<DesktopRuntimeState>>,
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
    app: AppHandle,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<ProtectionStatus, String> {
    let updated = {
        let mut guard = state
            .status
            .lock()
            .map_err(|_| "Desktop state lock poisoned".to_owned())?;
        guard.is_enabled = enabled;
        *guard
    };
    let _ = app.emit("vergil://protection-changed", &updated);
    Ok(updated)
}

#[tauri::command]
pub fn set_protection_mode(
    mode: ProtectionMode,
    app: AppHandle,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<ProtectionStatus, String> {
    let updated = {
        let mut guard = state
            .status
            .lock()
            .map_err(|_| "Desktop state lock poisoned".to_owned())?;
        guard.mode = mode;
        *guard
    };
    let _ = app.emit("vergil://protection-changed", &updated);
    Ok(updated)
}

#[tauri::command]
pub fn get_active_browser(
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<Option<ActiveBrowserSnapshot>, String> {
    let guard = state
        .active_browser
        .lock()
        .map_err(|_| "Desktop state lock poisoned".to_owned())?;
    Ok(guard.clone())
}

#[tauri::command]
pub fn get_recent_activity(
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<Vec<BrowserActivityEvent>, String> {
    let guard = state
        .recent_activity
        .lock()
        .map_err(|_| "Desktop state lock poisoned".to_owned())?;
    Ok(guard.iter().cloned().collect())
}

#[tauri::command]
pub async fn trigger_manual_scan(
    request: ScanRequest,
    state: State<'_, Arc<DesktopRuntimeState>>,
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
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("Backend returned HTTP {status}: {detail}"));
    }

    resp.json::<ScanReport>()
        .await
        .map_err(|e| format!("Failed to decode ScanReport: {e}"))
}

#[tauri::command]
pub fn resolve_alert(
    scan_id: String,
    action: AlertUserAction,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<(), String> {
    if action == AlertUserAction::ContinueAnyway {
        state.allow_host_for_scan(&scan_id);
    }
    Ok(())
}

#[tauri::command]
pub async fn list_local_history(
    query: ScanHistoryQuery,
    state: State<'_, Arc<DesktopRuntimeState>>,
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
    state: State<'_, Arc<DesktopRuntimeState>>,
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
pub fn get_monthly_stats() -> Result<MonthlyStats, String> {
    Err("Monthly statistics are not yet implemented (desktop-watcher US-27)".to_owned())
}
