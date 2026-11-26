use crate::local_store::LocalStore;
use shared_contract::{
    ActiveBrowserSnapshot, AlertUserAction, BrowserActivityEvent, FeedbackRequest,
    FeedbackResponse, MonthlyStats, PaginatedResult, ProtectionMode, ProtectionStatus, ScanChannel,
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

#[derive(Debug, Clone)]
pub struct PendingAlert {
    pub report: ScanReport,
    pub target_hwnd: Option<isize>,
    pub host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanErrorEvent {
    pub channel: ScanChannel,
    pub target_preview: String,
    pub message: String,
}

pub struct DesktopRuntimeState {
    client_id: Uuid,
    status: Mutex<ProtectionStatus>,
    active_browser: Mutex<Option<ActiveBrowserSnapshot>>,
    recent_activity: Mutex<VecDeque<BrowserActivityEvent>>,
    temp_allowed_hosts: Mutex<HashMap<String, Instant>>,
    blocked_hosts: Mutex<HashMap<String, ScanReport>>,
    pending_alert: Mutex<Option<PendingAlert>>,
    pending_scan_error: Mutex<Option<ScanErrorEvent>>,
    local_store: Option<Arc<LocalStore>>,
    backend_base_url: String,
    http: reqwest::Client,
}

impl Default for DesktopRuntimeState {
    fn default() -> Self {
        let local_store = LocalStore::open_default().ok().map(Arc::new);
        Self::with_optional_store(local_store)
    }
}

impl DesktopRuntimeState {
    #[must_use]
    pub fn with_local_store(local_store: Arc<LocalStore>) -> Self {
        Self::with_optional_store(Some(local_store))
    }

    fn with_optional_store(local_store: Option<Arc<LocalStore>>) -> Self {
        let backend_base_url = env::var("VERGIL_BACKEND_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "http://127.0.0.1:8080".to_owned());

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(50))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let (saved_enabled, saved_mode, saved_blocked) = if let Some(ref store) = local_store {
            let (enabled, mode) = store.load_protection_prefs();
            let blocked = store.load_blocked_hosts();
            (enabled, mode, blocked)
        } else {
            (None, None, HashMap::new())
        };

        Self {
            client_id: Uuid::new_v4(),
            status: Mutex::new(ProtectionStatus {
                is_enabled: saved_enabled.unwrap_or(true),
                mode: saved_mode.unwrap_or(ProtectionMode::StrictGuard),
                backend_connected: false,
            }),
            active_browser: Mutex::new(None),
            recent_activity: Mutex::new(VecDeque::with_capacity(MAX_ACTIVITY_HISTORY)),
            temp_allowed_hosts: Mutex::new(HashMap::new()),
            blocked_hosts: Mutex::new(saved_blocked),
            pending_alert: Mutex::new(None),
            pending_scan_error: Mutex::new(None),
            local_store,
            backend_base_url,
            http,
        }
    }

    #[must_use]
    pub fn client_id(&self) -> Uuid {
        self.client_id
    }

    #[must_use]
    pub fn local_store(&self) -> Option<&Arc<LocalStore>> {
        self.local_store.as_ref()
    }

    pub fn record_local_scan(&self, report: &ScanReport) {
        if let Some(store) = &self.local_store {
            let _ = store.save_scan_report(report);
        }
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

    pub fn toggle_protection_enabled(&self) -> Result<ProtectionStatus, String> {
        let updated = {
            let mut guard = self
                .status
                .lock()
                .map_err(|_| "Desktop state lock poisoned".to_owned())?;
            guard.is_enabled = !guard.is_enabled;
            *guard
        };
        if let Some(store) = &self.local_store {
            let _ = store.save_protection_enabled(updated.is_enabled);
        }
        Ok(updated)
    }

    pub fn set_backend_connected(&self, connected: bool) {
        if let Ok(mut guard) = self.status.lock() {
            guard.backend_connected = connected;
        }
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

    pub fn set_pending_alert(&self, alert: Option<PendingAlert>) {
        if alert.is_some() {
            self.set_pending_scan_error(None);
        }
        if let Ok(mut guard) = self.pending_alert.lock() {
            *guard = alert;
        }
    }

    #[must_use]
    pub fn pending_alert_report(&self) -> Option<ScanReport> {
        let Ok(guard) = self.pending_alert.lock() else {
            return None;
        };
        guard.as_ref().map(|a| a.report.clone())
    }

    pub fn set_pending_scan_error(&self, err: Option<ScanErrorEvent>) {
        if let Ok(mut guard) = self.pending_scan_error.lock() {
            *guard = err;
        }
    }

    #[must_use]
    pub fn pending_scan_error(&self) -> Option<ScanErrorEvent> {
        self.pending_scan_error
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    #[must_use]
    pub fn blocked_report_for_host(&self, host: &str) -> Option<ScanReport> {
        if self.is_host_temporarily_allowed(host) {
            return None;
        }
        let Ok(guard) = self.blocked_hosts.lock() else {
            return None;
        };
        guard.get(&host.to_ascii_lowercase()).cloned()
    }

    pub fn block_host(&self, host: &str, report: ScanReport) {
        if report.channel == ScanChannel::RemoteAccess
            || crate::prefilter::is_vn_finance_or_gov_host(host)
        {
            return;
        }
        let normalized = host.to_ascii_lowercase();
        let report_for_db = report.clone();
        if let Ok(mut blocked) = self.blocked_hosts.lock() {
            blocked.insert(normalized.clone(), report);
        }
        if let Ok(mut allowed) = self.temp_allowed_hosts.lock() {
            allowed.remove(&normalized);
        }
        if let Some(store) = &self.local_store {
            let _ = store.save_blocked_host(&normalized, &report_for_db);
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

    fn allow_host(&self, host: &str) {
        let normalized = host.to_ascii_lowercase();
        if let Ok(mut map) = self.temp_allowed_hosts.lock() {
            map.insert(normalized.clone(), Instant::now());
        }
        if let Ok(mut blocked) = self.blocked_hosts.lock() {
            blocked.remove(&normalized);
        }
        if let Some(store) = &self.local_store {
            let _ = store.remove_blocked_host(&normalized);
        }
    }

    pub fn allow_host_for_scan(&self, scan_id: &str) {
        let host_from_pending = self.pending_alert.lock().ok().and_then(|opt| {
            opt.as_ref().and_then(|a| {
                if a.report.scan_id.to_string() == scan_id {
                    a.host.clone()
                } else {
                    None
                }
            })
        });
        let host = host_from_pending.or_else(|| {
            self.recent_activity.lock().ok().and_then(|list| {
                list.iter()
                    .find(|e| {
                        e.scan_report
                            .as_ref()
                            .is_some_and(|r| r.scan_id.to_string() == scan_id)
                    })
                    .map(|e| e.host.clone())
            })
        });
        if let Some(h) = host {
            self.allow_host(&h);
        }
    }

    pub fn resolve_alert_state(&self, scan_id: &str, action: AlertUserAction) -> Option<isize> {
        let pending = self
            .pending_alert
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());

        let matching_pending = pending.filter(|p| p.report.scan_id.to_string() == scan_id);

        match action {
            AlertUserAction::CloseAndBlock => {
                let target_hwnd = matching_pending.as_ref().and_then(|p| p.target_hwnd);
                let host_and_report = matching_pending
                    .and_then(|p| p.host.map(|h| (h, p.report)))
                    .or_else(|| {
                        self.recent_activity.lock().ok().and_then(|list| {
                            list.iter().find_map(|e| {
                                e.scan_report.as_ref().and_then(|r| {
                                    if r.scan_id.to_string() == scan_id {
                                        Some((e.host.clone(), r.clone()))
                                    } else {
                                        None
                                    }
                                })
                            })
                        })
                    });
                if let Some((host, report)) = host_and_report {
                    self.block_host(&host, report);
                }
                target_hwnd
            }
            AlertUserAction::ContinueAnyway => {
                if let Some(host) = matching_pending.and_then(|p| p.host) {
                    self.allow_host(&host);
                } else {
                    self.allow_host_for_scan(scan_id);
                }
                None
            }
            AlertUserAction::Dismiss => None,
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
    if let Some(store) = state.local_store() {
        let _ = store.save_protection_enabled(updated.is_enabled);
    }
    let _ = app.emit("vergil://protection-changed", &updated);
    crate::tray::sync_tray_status(&app, updated.is_enabled);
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
    if let Some(store) = state.local_store() {
        let _ = store.save_protection_mode(updated.mode);
    }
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
        state.set_backend_connected(false);
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("Backend returned HTTP {status}: {detail}"));
    }

    state.set_backend_connected(true);
    let report = resp
        .json::<ScanReport>()
        .await
        .map_err(|e| format!("Failed to decode ScanReport: {e}"))?;
    state.record_local_scan(&report);
    Ok(report)
}

#[tauri::command]
pub fn get_pending_alert(
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<Option<ScanReport>, String> {
    Ok(state.pending_alert_report())
}

#[tauri::command]
pub fn get_pending_scan_error(
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<Option<ScanErrorEvent>, String> {
    Ok(state.pending_scan_error())
}

#[tauri::command]
pub fn dismiss_scan_error(
    app: AppHandle,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<(), String> {
    state.set_pending_scan_error(None);
    crate::window_manager::close_alert_windows(&app);
    Ok(())
}

#[tauri::command]
pub fn open_providers_window(
    app: AppHandle,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<(), String> {
    state.set_pending_scan_error(None);
    crate::window_manager::close_alert_windows(&app);
    show_main_window(app.clone());
    let _ = app.emit("vergil://navigate-tab", "providers");
    Ok(())
}

#[tauri::command]
pub fn resolve_alert(
    scan_id: String,
    action: AlertUserAction,
    app: AppHandle,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<(), String> {
    let target_hwnd = state.resolve_alert_state(&scan_id, action);
    crate::window_manager::close_alert_windows(&app);
    if action == AlertUserAction::CloseAndBlock {
        std::thread::spawn(move || {
            let _ = crate::window_manager::close_browser_tab_safely(target_hwnd);
        });
    }
    Ok(())
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    if let Some(win) = tauri::Manager::get_webview_window(&app, "main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub async fn list_local_history(
    query: ScanHistoryQuery,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<PaginatedResult<ScanReport>, String> {
    let (page, page_size) = query
        .validate()
        .map_err(|violations| format!("Invalid history query: {violations:?}"))?;

    let url = format!("{}/api/v1/scans", state.backend_base_url);
    let mut req = state
        .http
        .get(&url)
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .query(&[
            ("page", page.to_string()),
            ("pageSize", page_size.to_string()),
        ]);

    if let Some(channel) = query.channel {
        if let Ok(serde_json::Value::String(ch)) = serde_json::to_value(channel) {
            req = req.query(&[("channel", ch)]);
        }
    }
    if let Some(risk_level) = query.risk_level {
        if let Ok(serde_json::Value::String(rl)) = serde_json::to_value(risk_level) {
            req = req.query(&[("riskLevel", rl)]);
        }
    }

    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            state.set_backend_connected(true);
            if let Ok(parsed) = resp.json::<PaginatedResult<ScanReport>>().await {
                return Ok(parsed);
            }
            if let Some(store) = state.local_store() {
                return store.list_scans(&query);
            }
            Err("Failed to decode history".to_owned())
        }
        Ok(resp) => {
            state.set_backend_connected(false);
            if let Some(store) = state.local_store() {
                if let Ok(local_page) = store.list_scans(&query) {
                    return Ok(local_page);
                }
            }
            Err(format!("Backend returned HTTP {}", resp.status().as_u16()))
        }
        Err(err) => {
            state.set_backend_connected(false);
            if let Some(store) = state.local_store() {
                if let Ok(local_page) = store.list_scans(&query) {
                    return Ok(local_page);
                }
            }
            Err(format!("Failed to load history: {err}"))
        }
    }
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
pub fn get_monthly_stats(
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<MonthlyStats, String> {
    let store = state
        .local_store()
        .ok_or_else(|| "Local SQLite store is unavailable".to_owned())?;
    let month = chrono::Utc::now().format("%Y-%m").to_string();
    store.get_monthly_stats(&month)
}

#[cfg(test)]
mod tests {
    use super::{DesktopRuntimeState, PendingAlert};
    use crate::local_store::LocalStore;
    use chrono::Utc;
    use shared_contract::{
        AlertUserAction, ProtectionMode, RecommendedAction, RiskLevel, ScanChannel, ScanReport,
        SCHEMA_VERSION,
    };
    use std::sync::Arc;
    use uuid::Uuid;

    fn test_state() -> DesktopRuntimeState {
        let store = Arc::new(LocalStore::open_in_memory().expect("in-memory sqlite should open"));
        DesktopRuntimeState::with_local_store(store)
    }

    fn sample_report(scan_id: Uuid) -> ScanReport {
        ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id,
            created_at: Utc::now(),
            channel: ScanChannel::WebUrl,
            target_preview: "https://momo-vn.com/qua".to_owned(),
            risk_level: RiskLevel::Critical,
            risk_score: 95,
            recommended_action: RecommendedAction::OverlayBlock,
            headline_vi: "Cảnh báo trang giả mạo MoMo".to_owned(),
            explanation_vi: "Tên miền giả mạo thương hiệu ví điện tử.".to_owned(),
            reasons_vi: vec!["Giả mạo tên miền momo.vn".to_owned()],
            verify_questions: Vec::new(),
            shareable_summary_vi: "Cảnh báo momo-vn.com".to_owned(),
            agent_findings: Vec::new(),
            total_latency_ms: 120,
        }
    }

    #[test]
    fn toggle_protection_flips_enabled_flag() {
        let state = test_state();
        assert!(state.is_protection_enabled());

        let off = state
            .toggle_protection_enabled()
            .expect("toggle off should succeed");
        assert!(!off.is_enabled);
        assert!(!state.is_protection_enabled());

        let on = state
            .toggle_protection_enabled()
            .expect("toggle on should succeed");
        assert!(on.is_enabled);
        assert!(state.is_protection_enabled());
    }

    #[test]
    fn persists_settings_and_blocked_hosts_across_restarts() {
        let store = Arc::new(LocalStore::open_in_memory().expect("in-memory sqlite should open"));
        let scan_id = Uuid::new_v4();
        let report = sample_report(scan_id);

        {
            let first = DesktopRuntimeState::with_local_store(Arc::clone(&store));
            let _ = first
                .toggle_protection_enabled()
                .expect("toggle protection");
            store
                .save_protection_mode(ProtectionMode::WarnOnly)
                .expect("persist mode");
            first.block_host("MoMo-VN.com", report);
        }

        let restarted = DesktopRuntimeState::with_local_store(store);
        assert!(!restarted.is_protection_enabled());
        assert_eq!(restarted.protection_mode(), ProtectionMode::WarnOnly);
        assert_eq!(
            restarted
                .blocked_report_for_host("momo-vn.com")
                .map(|r| r.scan_id),
            Some(scan_id)
        );
    }

    #[test]
    fn resolve_alert_close_and_block_caches_report_and_returns_target_hwnd() {
        let state = test_state();
        let scan_id = Uuid::new_v4();
        let report = sample_report(scan_id);

        state.set_pending_alert(Some(PendingAlert {
            report: report.clone(),
            target_hwnd: Some(4242),
            host: Some("MoMo-VN.com".to_owned()),
        }));

        let hwnd = state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::CloseAndBlock);
        assert_eq!(hwnd, Some(4242));
        assert!(state.pending_alert_report().is_none());

        let blocked = state.blocked_report_for_host("momo-vn.com");
        assert_eq!(blocked.map(|r| r.scan_id), Some(scan_id));
    }

    #[test]
    fn resolve_alert_continue_anyway_allows_host_and_clears_block() {
        let state = test_state();
        let scan_id = Uuid::new_v4();
        let report = sample_report(scan_id);

        state.block_host("momo-vn.com", report.clone());
        assert!(state.blocked_report_for_host("momo-vn.com").is_some());

        state.set_pending_alert(Some(PendingAlert {
            report,
            target_hwnd: Some(4242),
            host: Some("momo-vn.com".to_owned()),
        }));

        let hwnd = state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::ContinueAnyway);
        assert_eq!(hwnd, None);
        assert!(state.pending_alert_report().is_none());
        assert!(state.is_host_temporarily_allowed("momo-vn.com"));
        assert!(state.blocked_report_for_host("momo-vn.com").is_none());
    }

    #[test]
    fn resolve_alert_dismiss_clears_pending_alert_without_blocking() {
        let state = test_state();
        let scan_id = Uuid::new_v4();
        let report = sample_report(scan_id);

        state.set_pending_alert(Some(PendingAlert {
            report,
            target_hwnd: Some(777),
            host: Some("example.org".to_owned()),
        }));

        let hwnd = state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::Dismiss);
        assert_eq!(hwnd, None);
        assert!(state.pending_alert_report().is_none());
        assert!(state.blocked_report_for_host("example.org").is_none());
        assert!(!state.is_host_temporarily_allowed("example.org"));
    }

    #[test]
    fn pending_alert_and_pending_scan_error_are_mutually_exclusive() {
        use super::ScanErrorEvent;
        let state = test_state();
        let err_evt = ScanErrorEvent {
            channel: ScanChannel::ChatImage,
            target_preview: "[Ảnh chụp đoạn chat]".to_owned(),
            message: "Vision LLM chưa được cấu hình.".to_owned(),
        };
        state.set_pending_scan_error(Some(err_evt.clone()));
        assert_eq!(state.pending_scan_error(), Some(err_evt));

        let scan_id = Uuid::new_v4();
        state.set_pending_alert(Some(PendingAlert {
            report: sample_report(scan_id),
            target_hwnd: None,
            host: None,
        }));
        assert!(state.pending_scan_error().is_none());
        assert!(state.pending_alert_report().is_some());
    }

    #[test]
    fn resolve_alert_close_and_block_does_not_persist_remote_access_bank_host() {
        let store = Arc::new(LocalStore::open_in_memory().expect("in-memory sqlite should open"));
        let state = DesktopRuntimeState::with_local_store(Arc::clone(&store));
        let scan_id = Uuid::new_v4();
        let mut report = sample_report(scan_id);
        report.channel = ScanChannel::RemoteAccess;
        report.target_preview = "https://www.momo.vn/".to_owned();

        state.set_pending_alert(Some(PendingAlert {
            report,
            target_hwnd: Some(9001),
            host: Some("www.momo.vn".to_owned()),
        }));

        let hwnd = state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::CloseAndBlock);
        assert_eq!(hwnd, Some(9001));
        assert!(state.blocked_report_for_host("www.momo.vn").is_none());
        assert!(store.load_blocked_hosts().is_empty());
    }
}
