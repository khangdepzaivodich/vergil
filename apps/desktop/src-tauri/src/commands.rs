use crate::local_store::{BlockedHostEntry, LocalStore, BLOCKED_HOST_TTL_SECS};
use base64::Engine;
use chrono::Utc;
use shared_contract::{
    ActiveBrowserSnapshot, AlertUserAction, BrowserActivityEvent, FeedbackRequest,
    FeedbackResponse, MonthlyStats, PaginatedResult, ProtectionMode, ProtectionStatus, ScanChannel,
    ScanHistoryQuery, ScanInput, ScanReport, ScanRequest,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

const MAX_ACTIVITY_HISTORY: usize = 50;
const MAX_PENDING_ALERTS: usize = 20;
const MAX_SCANNED_MANUAL_FILES: usize = 256;
const CONTINUE_ANYWAY_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone)]
pub struct PendingAlert {
    pub report: ScanReport,
    pub target_hwnd: Option<isize>,
    pub host: Option<String>,
    pub file_path: Option<PathBuf>,
    pub highlight_targets: Vec<crate::uia_elements::HighlightTargetRect>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingAlertQueueInfo {
    pub report: ScanReport,
    pub pending_count: usize,
    pub can_trash_file: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default)]
    pub highlight_targets: Vec<crate::uia_elements::HighlightTargetRect>,
    #[serde(default)]
    pub pinned_to_browser: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashFileResult {
    pub moved: bool,
    pub file_name: String,
    pub remaining_alerts: usize,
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
    blocked_hosts: Mutex<HashMap<String, BlockedHostEntry>>,
    scanned_manual_files: Mutex<HashSet<PathBuf>>,
    pending_alerts: Mutex<VecDeque<PendingAlert>>,
    pending_scan_error: Mutex<Option<ScanErrorEvent>>,
    browser_scan_cache_epoch: AtomicU64,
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
            .or_else(|| {
                option_env!("VERGIL_DEFAULT_BACKEND_URL")
                    .map(|s| s.trim().trim_end_matches('/').to_owned())
                    .filter(|s| !s.is_empty())
            })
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
            scanned_manual_files: Mutex::new(HashSet::new()),
            pending_alerts: Mutex::new(VecDeque::new()),
            pending_scan_error: Mutex::new(None),
            browser_scan_cache_epoch: AtomicU64::new(0),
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

    pub fn record_local_scan_image(&self, scan_id: Uuid, raw_base64: &str) {
        if let Some(store) = &self.local_store {
            let _ = store.save_scan_image(scan_id, raw_base64);
        }
    }

    pub fn get_local_scan_image(&self, scan_id: Uuid) -> Result<Option<String>, String> {
        let Some(store) = &self.local_store else {
            return Ok(None);
        };
        store.get_scan_image(scan_id)
    }

    pub fn delete_local_scan(&self, scan_id: Uuid) -> Result<bool, String> {
        let store = self
            .local_store()
            .ok_or_else(|| "Local SQLite store is unavailable".to_owned())?;
        store.delete_scan(scan_id)
    }

    pub fn clear_local_history(&self) -> Result<u64, String> {
        let store = self
            .local_store()
            .ok_or_else(|| "Local SQLite store is unavailable".to_owned())?;
        store.clear_scans()
    }

    #[must_use]
    pub fn browser_scan_cache_epoch(&self) -> u64 {
        self.browser_scan_cache_epoch.load(Ordering::SeqCst)
    }

    pub fn reset_scanned_websites(&self) -> Result<(), String> {
        self.browser_scan_cache_epoch.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.blocked_hosts.lock() {
            guard.clear();
        }
        if let Some(store) = &self.local_store {
            store.clear_blocked_hosts()?;
        }
        if let Ok(mut guard) = self.temp_allowed_hosts.lock() {
            guard.clear();
        }
        if let Ok(mut guard) = self.recent_activity.lock() {
            guard.clear();
        }
        Ok(())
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

    fn build_queue_info(front: &PendingAlert, pending_count: usize) -> PendingAlertQueueInfo {
        let can_trash_file = front.report.channel == ScanChannel::FileDownload
            && front.file_path.as_ref().is_some_and(|p| p.is_file());
        let file_name = front
            .file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .map(str::to_owned);
        PendingAlertQueueInfo {
            report: front.report.clone(),
            pending_count,
            can_trash_file,
            file_name,
            highlight_targets: front.highlight_targets.clone(),
            pinned_to_browser: front.target_hwnd.is_some_and(|h| h != 0),
        }
    }

    pub fn enqueue_pending_alert(&self, alert: PendingAlert) -> (PendingAlertQueueInfo, bool) {
        self.set_pending_scan_error(None);
        let Ok(mut guard) = self.pending_alerts.lock() else {
            return (Self::build_queue_info(&alert, 1), true);
        };
        let was_empty = guard.is_empty();
        let duplicate = guard.iter().any(|existing| {
            existing.report.scan_id == alert.report.scan_id
                || (existing.report.channel == alert.report.channel
                    && alert.file_path.is_some()
                    && existing.file_path == alert.file_path)
                || (existing.report.channel == alert.report.channel
                    && alert.file_path.is_none()
                    && alert.host.is_some()
                    && existing.host == alert.host)
        });
        if !duplicate {
            if guard.len() >= MAX_PENDING_ALERTS {
                guard.pop_front();
            }
            guard.push_back(alert.clone());
        }
        let info = guard.front().map_or_else(
            || Self::build_queue_info(&alert, 1),
            |front| Self::build_queue_info(front, guard.len()),
        );
        (info, was_empty)
    }

    pub fn set_pending_alert(&self, alert: Option<PendingAlert>) {
        match alert {
            Some(item) => {
                let _ = self.enqueue_pending_alert(item);
            }
            None => {
                if let Ok(mut guard) = self.pending_alerts.lock() {
                    guard.clear();
                }
            }
        }
    }

    #[must_use]
    pub fn pending_alert_report(&self) -> Option<ScanReport> {
        let Ok(guard) = self.pending_alerts.lock() else {
            return None;
        };
        guard.front().map(|a| a.report.clone())
    }

    #[must_use]
    pub fn pending_alert_queue_info(&self) -> Option<PendingAlertQueueInfo> {
        let Ok(guard) = self.pending_alerts.lock() else {
            return None;
        };
        guard
            .front()
            .map(|front| Self::build_queue_info(front, guard.len()))
    }

    #[must_use]
    pub fn current_pending_alert_hwnd(&self) -> Option<isize> {
        let Ok(guard) = self.pending_alerts.lock() else {
            return None;
        };
        guard.front().and_then(|front| front.target_hwnd)
    }

    #[must_use]
    pub fn current_pending_alert_host(&self) -> Option<String> {
        let Ok(guard) = self.pending_alerts.lock() else {
            return None;
        };
        guard.front().and_then(|front| front.host.clone())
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
        let normalized = host.to_ascii_lowercase();
        let entry = {
            let guard = self.blocked_hosts.lock().ok()?;
            guard.get(&normalized).cloned()
        }?;
        if (Utc::now() - entry.blocked_at).num_seconds() >= BLOCKED_HOST_TTL_SECS {
            if let Ok(mut guard) = self.blocked_hosts.lock() {
                guard.remove(&normalized);
            }
            if let Some(store) = &self.local_store {
                let _ = store.remove_blocked_host(&normalized);
            }
            return None;
        }
        Some(entry.report)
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
            blocked.insert(
                normalized.clone(),
                BlockedHostEntry {
                    report,
                    blocked_at: Utc::now(),
                },
            );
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
        let host_from_pending = self.pending_alerts.lock().ok().and_then(|queue| {
            queue
                .iter()
                .find(|a| a.report.scan_id.to_string() == scan_id)
                .and_then(|a| a.host.clone())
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

    fn take_pending_alert_by_scan_id(&self, scan_id: &str) -> Option<PendingAlert> {
        let mut guard = self.pending_alerts.lock().ok()?;
        if let Some(pos) = guard
            .iter()
            .position(|item| item.report.scan_id.to_string() == scan_id)
        {
            return guard.remove(pos);
        }
        None
    }

    pub fn resolve_alert_state(
        &self,
        scan_id: &str,
        action: AlertUserAction,
    ) -> (Option<isize>, Option<PendingAlertQueueInfo>) {
        let matching_pending = self.take_pending_alert_by_scan_id(scan_id);

        let target_hwnd = match action {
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
        };

        (target_hwnd, self.pending_alert_queue_info())
    }

    pub fn trash_pending_alert_file_with<F>(
        &self,
        scan_id: &str,
        confirmed: bool,
        trash_fn: F,
    ) -> Result<(TrashFileResult, Option<PendingAlertQueueInfo>), String>
    where
        F: FnOnce(&Path) -> Result<(), String>,
    {
        if !confirmed {
            return Err(
                "Cần xác nhận của người dùng trước khi chuyển tệp vào Thùng rác.".to_owned(),
            );
        }

        let target_path = {
            let guard = self
                .pending_alerts
                .lock()
                .map_err(|_| "Desktop state lock poisoned".to_owned())?;
            let pending = guard
                .iter()
                .find(|item| item.report.scan_id.to_string() == scan_id)
                .ok_or_else(|| "Không tìm thấy cảnh báo tương ứng trong hàng đợi.".to_owned())?;
            if pending.report.channel != ScanChannel::FileDownload {
                return Err("Chỉ hỗ trợ chuyển vào Thùng rác cho cảnh báo tệp tải về.".to_owned());
            }
            pending
                .file_path
                .clone()
                .ok_or_else(|| "Không có đường dẫn tệp hợp lệ cho cảnh báo này.".to_owned())?
        };

        if !target_path.is_file() {
            let _ = self.take_pending_alert_by_scan_id(scan_id);
            return Err("Tệp không còn tồn tại trên đĩa.".to_owned());
        }

        trash_fn(&target_path)?;
        let _ = self.take_pending_alert_by_scan_id(scan_id);

        let file_name = target_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_owned();
        let next_alert = self.pending_alert_queue_info();
        let remaining_alerts = next_alert.as_ref().map_or(0, |n| n.pending_count);
        Ok((
            TrashFileResult {
                moved: true,
                file_name,
                remaining_alerts,
            },
            next_alert,
        ))
    }

    pub fn remember_manual_scanned_file(&self, path: &Path) {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Ok(mut guard) = self.scanned_manual_files.lock() {
            if guard.len() >= MAX_SCANNED_MANUAL_FILES {
                guard.clear();
            }
            guard.insert(canonical);
        }
    }

    pub fn trash_manual_scanned_file_with<F>(
        &self,
        path_str: &str,
        confirmed: bool,
        trash_fn: F,
    ) -> Result<TrashFileResult, String>
    where
        F: FnOnce(&Path) -> Result<(), String>,
    {
        if !confirmed {
            return Err(
                "Cần xác nhận của người dùng trước khi chuyển tệp vào Thùng rác.".to_owned(),
            );
        }
        let raw_path = Path::new(path_str.trim());
        if !raw_path.is_file() {
            return Err("Tệp không còn tồn tại trên đĩa.".to_owned());
        }
        let canonical = std::fs::canonicalize(raw_path).unwrap_or_else(|_| raw_path.to_path_buf());

        {
            let guard = self
                .scanned_manual_files
                .lock()
                .map_err(|_| "Desktop state lock poisoned".to_owned())?;
            if !guard.contains(&canonical) {
                return Err(
                    "Chỉ được phép chuyển vào Thùng rác các tệp đã được kiểm tra trong phiên này."
                        .to_owned(),
                );
            }
        }

        trash_fn(&canonical)?;

        if let Ok(mut guard) = self.scanned_manual_files.lock() {
            guard.remove(&canonical);
        }

        let file_name = canonical
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_owned();
        Ok(TrashFileResult {
            moved: true,
            file_name,
            remaining_alerts: 0,
        })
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
    app: AppHandle,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<ScanReport, String> {
    request
        .validate()
        .map_err(|violations| format!("Invalid scan request: {violations:?}"))?;

    let report = crate::scan_client::scan_with_progress(
        &app,
        &state,
        &request,
        std::time::Duration::from_secs(60),
    )
    .await
    .map_err(|e| {
        if matches!(e, crate::scan_client::ScanCallError::Http { .. }) {
            state.set_backend_connected(false);
        }
        e.to_string()
    })?;
    state.set_backend_connected(true);
    state.record_local_scan(&report);
    match &request.input {
        ScanInput::Chat {
            image_base64: Some(b64),
            ..
        }
        | ScanInput::Url {
            screenshot_base64: Some(b64),
            ..
        } => {
            state.record_local_scan_image(report.scan_id, b64);
        }
        _ => {}
    }
    Ok(report)
}

#[tauri::command]
pub async fn scan_local_file_path(
    path: String,
    note: Option<String>,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<crate::file_guard::ManualFileScanResult, String> {
    crate::file_guard::inspect_and_scan_manual_file(&state, Path::new(&path), note.as_deref()).await
}

#[tauri::command]
pub async fn scan_manual_image_bytes(
    image_base64: String,
    file_name: Option<String>,
    note: Option<String>,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<ScanReport, String> {
    let trimmed = image_base64.trim();
    let pure_b64 = if let Some((_prefix, payload)) = trimmed.split_once(";base64,") {
        payload.trim()
    } else {
        trimmed
    };
    if pure_b64.is_empty() {
        return Err("Dữ liệu ảnh trống.".to_owned());
    }

    let raw_bytes = base64::engine::general_purpose::STANDARD
        .decode(pure_b64)
        .map_err(|e| format!("Dữ liệu ảnh Base64 không hợp lệ: {e}"))?;
    if raw_bytes.len() > 20 * 1024 * 1024 {
        return Err("Ảnh vượt quá giới hạn 20 MB.".to_owned());
    }

    let started = Instant::now();
    let (qr, encoded) = tokio::task::spawn_blocking(move || {
        let qr = crate::qr_decoder::decode_qr_from_image_bytes(&raw_bytes);
        let encoded = crate::qr_decoder::encode_image_bytes_for_vision(&raw_bytes, 1600);
        (qr, encoded)
    })
    .await
    .map_err(|e| format!("Lỗi xử lý ảnh: {e}"))?;
    let (b64, _data_url) = encoded?;

    if let Some(local_block) = crate::qr_decoder::check_qr_urls_local_blacklist(
        &qr.extracted_urls,
        state.local_store().map(Arc::as_ref),
    ) {
        state.record_local_scan(&local_block);
        state.record_local_scan_image(local_block.scan_id, &b64);
        return Ok(local_block);
    }

    let file_hint = file_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|name| format!("Tệp ảnh: {name}"));
    let context_note = match (
        file_hint.as_deref(),
        note.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(f), Some(n)) => Some(format!("{f} · {n}")),
        (Some(f), None) => Some(f.to_owned()),
        (None, Some(n)) => Some(n.to_owned()),
        (None, None) => None,
    };
    let text = crate::file_guard::combine_optional_notes(
        context_note.as_deref(),
        qr.summary_text.as_deref(),
    );

    let client_latency_ms = u32::try_from(started.elapsed().as_millis()).ok();
    let req = ScanRequest {
        client_id: Some(state.client_id()),
        channel: ScanChannel::ChatImage,
        input: ScanInput::Chat {
            text,
            extracted_urls: qr.extracted_urls,
            image_base64: Some(b64.clone()),
            source_app: Some("ManualDropzone".to_owned()),
        },
        client_latency_ms,
    };
    req.validate()
        .map_err(|v| format!("Yêu cầu kiểm tra ảnh không hợp lệ: {v:?}"))?;

    let report = crate::scan_client::scan_without_progress(&state, &req, Duration::from_secs(60))
        .await
        .map_err(|e| e.to_string())?;
    state.record_local_scan(&report);
    state.record_local_scan_image(report.scan_id, &b64);
    Ok(report)
}

#[tauri::command]
pub fn trash_local_file(
    path: String,
    confirmed: bool,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<TrashFileResult, String> {
    state.trash_manual_scanned_file_with(&path, confirmed, |target_path| {
        trash::delete(target_path).map_err(|e| format!("Không thể chuyển tệp vào Thùng rác: {e}"))
    })
}

#[tauri::command]
pub fn get_pending_alert(
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<Option<ScanReport>, String> {
    Ok(state.pending_alert_report())
}

#[tauri::command]
pub fn get_pending_alert_queue_info(
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<Option<PendingAlertQueueInfo>, String> {
    Ok(state.pending_alert_queue_info())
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
    let (target_hwnd, next_alert) = state.resolve_alert_state(&scan_id, action);
    if let Some(next) = next_alert {
        crate::window_manager::sync_overlay_bounds(
            &app,
            state.current_pending_alert_hwnd(),
            state.current_pending_alert_host(),
        );
        let _ = app.emit("vergil://alert-queue-updated", &next);
        let _ = app.emit("vergil://alert-updated", &next.report);
    } else {
        crate::window_manager::close_alert_windows(&app);
    }
    if action == AlertUserAction::CloseAndBlock {
        std::thread::spawn(move || {
            let _ = crate::window_manager::close_browser_tab_safely(target_hwnd);
        });
    }
    Ok(())
}

#[tauri::command]
pub fn move_alert_file_to_trash(
    scan_id: String,
    confirmed: bool,
    app: AppHandle,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<TrashFileResult, String> {
    let (result, next_alert) =
        state.trash_pending_alert_file_with(&scan_id, confirmed, |target_path| {
            trash::delete(target_path)
                .map_err(|e| format!("Không thể chuyển tệp vào Thùng rác: {e}"))
        })?;
    if let Some(next) = next_alert {
        crate::window_manager::sync_overlay_bounds(
            &app,
            state.current_pending_alert_hwnd(),
            state.current_pending_alert_host(),
        );
        let _ = app.emit("vergil://alert-queue-updated", &next);
        let _ = app.emit("vergil://alert-updated", &next.report);
    } else {
        crate::window_manager::close_alert_windows(&app);
    }
    Ok(result)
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
        Ok(resp) if resp.status().as_u16() == 503 => {
            state.set_backend_connected(true);
            if let Some(store) = state.local_store() {
                if let Ok(local_page) = store.list_scans(&query) {
                    return Ok(local_page);
                }
            }
            Err("Lịch sử quét được lưu cục bộ trên máy.".to_owned())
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
    mut request: FeedbackRequest,
    idempotency_key: String,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<FeedbackResponse, String> {
    if request.client_id.is_none() {
        request.client_id = Some(state.client_id());
    }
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
        .map_err(|e| format!("Không gửi được phản hồi: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        let parsed_msg = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned));
        return Err(parsed_msg.unwrap_or_else(|| format!("Máy chủ phản hồi lỗi HTTP {status}.")));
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

#[tauri::command]
pub fn get_local_scan_image(
    scan_id: String,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<Option<String>, String> {
    let parsed =
        Uuid::parse_str(scan_id.trim()).map_err(|e| format!("Invalid scanId '{scan_id}': {e}"))?;
    state.get_local_scan_image(parsed)
}

#[tauri::command]
pub fn delete_local_scan(
    scan_id: String,
    state: State<'_, Arc<DesktopRuntimeState>>,
) -> Result<bool, String> {
    let parsed =
        Uuid::parse_str(scan_id.trim()).map_err(|e| format!("Invalid scanId '{scan_id}': {e}"))?;
    state.delete_local_scan(parsed)
}

#[tauri::command]
pub fn clear_local_history(state: State<'_, Arc<DesktopRuntimeState>>) -> Result<u64, String> {
    state.clear_local_history()
}

#[tauri::command]
pub fn reset_scanned_websites(state: State<'_, Arc<DesktopRuntimeState>>) -> Result<(), String> {
    state.reset_scanned_websites()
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
            agent_findings: Vec::new(),
            applied_skills: Vec::new(),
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
            file_path: None,
            highlight_targets: Vec::new(),
        }));

        let (hwnd, next) =
            state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::CloseAndBlock);
        assert_eq!(hwnd, Some(4242));
        assert!(next.is_none());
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
            file_path: None,
            highlight_targets: Vec::new(),
        }));

        let (hwnd, next) =
            state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::ContinueAnyway);
        assert_eq!(hwnd, None);
        assert!(next.is_none());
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
            file_path: None,
            highlight_targets: Vec::new(),
        }));

        let (hwnd, next) =
            state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::Dismiss);
        assert_eq!(hwnd, None);
        assert!(next.is_none());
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
            target_preview: "[Ảnh chụp màn hình]".to_owned(),
            message: "Vision LLM chưa được cấu hình.".to_owned(),
        };
        state.set_pending_scan_error(Some(err_evt.clone()));
        assert_eq!(state.pending_scan_error(), Some(err_evt));

        let scan_id = Uuid::new_v4();
        state.set_pending_alert(Some(PendingAlert {
            report: sample_report(scan_id),
            target_hwnd: None,
            host: None,
            file_path: None,
            highlight_targets: Vec::new(),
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
            file_path: None,
            highlight_targets: Vec::new(),
        }));

        let (hwnd, _) =
            state.resolve_alert_state(&scan_id.to_string(), AlertUserAction::CloseAndBlock);
        assert_eq!(hwnd, Some(9001));
        assert!(state.blocked_report_for_host("www.momo.vn").is_none());
        assert!(store.load_blocked_hosts().is_empty());
    }

    #[test]
    fn pending_alerts_queue_preserves_order_and_advances_on_resolve() {
        let state = test_state();
        let id1 = Uuid::new_v4();
        let id2 = Uuid::new_v4();

        let (info1, was_empty1) = state.enqueue_pending_alert(PendingAlert {
            report: sample_report(id1),
            target_hwnd: None,
            host: Some("first.xyz".to_owned()),
            file_path: None,
            highlight_targets: Vec::new(),
        });
        assert!(was_empty1);
        assert_eq!(info1.pending_count, 1);
        assert_eq!(info1.report.scan_id, id1);

        let (info2, was_empty2) = state.enqueue_pending_alert(PendingAlert {
            report: sample_report(id2),
            target_hwnd: None,
            host: Some("second.xyz".to_owned()),
            file_path: None,
            highlight_targets: Vec::new(),
        });
        assert!(!was_empty2);
        assert_eq!(info2.pending_count, 2);
        assert_eq!(info2.report.scan_id, id1);

        let (_, next) = state.resolve_alert_state(&id1.to_string(), AlertUserAction::Dismiss);
        let next = next.expect("second alert should now be front");
        assert_eq!(next.pending_count, 1);
        assert_eq!(next.report.scan_id, id2);

        let (_, empty) = state.resolve_alert_state(&id2.to_string(), AlertUserAction::Dismiss);
        assert!(empty.is_none());
        assert!(state.pending_alert_report().is_none());
    }

    #[test]
    fn trash_pending_alert_file_requires_confirmation_and_moves_only_flagged_file() {
        let state = test_state();
        let temp_dir = std::env::temp_dir().join(format!("vergil_trash_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("temp dir should exist");
        let file_path = temp_dir.join("HoaDon.pdf.exe");
        std::fs::write(&file_path, b"MZ-test").expect("temp file should be written");

        let file_scan_id = Uuid::new_v4();
        let mut file_report = sample_report(file_scan_id);
        file_report.channel = ScanChannel::FileDownload;
        file_report.target_preview = "HoaDon.pdf.exe".to_owned();

        let (info, _) = state.enqueue_pending_alert(PendingAlert {
            report: file_report,
            target_hwnd: None,
            host: None,
            file_path: Some(file_path.clone()),
            highlight_targets: Vec::new(),
        });
        assert!(info.can_trash_file);
        assert_eq!(info.file_name.as_deref(), Some("HoaDon.pdf.exe"));

        assert!(state
            .trash_pending_alert_file_with(&file_scan_id.to_string(), false, |_| Ok(()))
            .is_err());

        let non_file_id = Uuid::new_v4();
        state.enqueue_pending_alert(PendingAlert {
            report: sample_report(non_file_id),
            target_hwnd: None,
            host: Some("scam.xyz".to_owned()),
            file_path: None,
            highlight_targets: Vec::new(),
        });
        assert!(state
            .trash_pending_alert_file_with(&non_file_id.to_string(), true, |_| Ok(()))
            .is_err());

        let mut trashed = None;
        let (res, next) = state
            .trash_pending_alert_file_with(&file_scan_id.to_string(), true, |p| {
                trashed = Some(p.to_path_buf());
                std::fs::remove_file(p).map_err(|e| e.to_string())
            })
            .expect("confirmed move should succeed");

        assert!(res.moved);
        assert_eq!(res.file_name, "HoaDon.pdf.exe");
        assert_eq!(res.remaining_alerts, 1);
        assert_eq!(trashed.as_deref(), Some(file_path.as_path()));
        assert!(!file_path.exists());
        assert_eq!(next.map(|n| n.report.scan_id), Some(non_file_id));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn trash_manual_scanned_file_enforces_confirmation_and_scanned_allowlist() {
        let state = test_state();
        let temp_dir =
            std::env::temp_dir().join(format!("vergil_manual_trash_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("temp dir should exist");
        let unscanned = temp_dir.join("unscanned.txt");
        let scanned = temp_dir.join("HoaDon.pdf.exe");
        std::fs::write(&unscanned, b"hello").expect("write unscanned");
        std::fs::write(&scanned, b"MZ-test").expect("write scanned");

        let scanned_str = scanned.to_string_lossy().into_owned();
        let unscanned_str = unscanned.to_string_lossy().into_owned();

        assert!(state
            .trash_manual_scanned_file_with(&scanned_str, false, |_| Ok(()))
            .is_err());
        assert!(state
            .trash_manual_scanned_file_with(&unscanned_str, true, |_| Ok(()))
            .is_err());

        state.remember_manual_scanned_file(&scanned);
        let res = state
            .trash_manual_scanned_file_with(&scanned_str, true, |p| {
                std::fs::remove_file(p).map_err(|e| e.to_string())
            })
            .expect("remembered scanned path should succeed");
        assert!(res.moved);
        assert_eq!(res.file_name, "HoaDon.pdf.exe");
        assert!(!scanned.exists());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn blocked_report_for_host_expires_after_24h_ttl() {
        let store = Arc::new(LocalStore::open_in_memory().expect("in-memory sqlite should open"));
        let state = DesktopRuntimeState::with_local_store(Arc::clone(&store));
        let report = sample_report(Uuid::new_v4());
        state.block_host("expired-scam.xyz", report.clone());
        assert!(state.blocked_report_for_host("expired-scam.xyz").is_some());

        {
            let mut guard = state.blocked_hosts.lock().expect("lock blocked hosts");
            guard.insert(
                "expired-scam.xyz".to_owned(),
                crate::local_store::BlockedHostEntry {
                    report,
                    blocked_at: chrono::Utc::now() - chrono::Duration::hours(25),
                },
            );
        }

        assert!(state.blocked_report_for_host("expired-scam.xyz").is_none());
        assert!(store.load_blocked_hosts().is_empty());
    }

    #[test]
    fn delete_and_clear_local_history_updates_sqlite_store() {
        let store = Arc::new(LocalStore::open_in_memory().expect("in-memory sqlite should open"));
        let state = DesktopRuntimeState::with_local_store(Arc::clone(&store));
        let r1 = sample_report(Uuid::new_v4());
        let r2 = sample_report(Uuid::new_v4());

        state.record_local_scan(&r1);
        state.record_local_scan(&r2);
        state.record_local_scan_image(r1.scan_id, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB");

        assert!(state.delete_local_scan(r1.scan_id).expect("delete r1"));
        assert!(!state.delete_local_scan(r1.scan_id).expect("repeat delete"));
        assert_eq!(state.get_local_scan_image(r1.scan_id).expect("img"), None);
        assert_eq!(state.clear_local_history().expect("clear remaining"), 1);
        assert_eq!(state.clear_local_history().expect("clear empty"), 0);
    }

    #[test]
    fn reset_scanned_websites_clears_caches_blocked_hosts_and_activity() {
        let store = Arc::new(LocalStore::open_in_memory().expect("in-memory sqlite should open"));
        let state = DesktopRuntimeState::with_local_store(Arc::clone(&store));
        let initial_epoch = state.browser_scan_cache_epoch();

        let report = sample_report(Uuid::new_v4());
        state.block_host("scam-reset.xyz", report.clone());
        state.allow_host("allowed-reset.xyz");
        state.push_activity(shared_contract::BrowserActivityEvent {
            id: Uuid::new_v4(),
            observed_at: chrono::Utc::now(),
            browser_name: "Microsoft Edge".to_owned(),
            window_title: "Test".to_owned(),
            url: "https://scam-reset.xyz/qua".to_owned(),
            host: "scam-reset.xyz".to_owned(),
            triage: shared_contract::TriageResponse {
                should_scan: true,
                decision: shared_contract::TriageDecision::ScanUntrustedUnknown,
                source: shared_contract::TriageSource::LocalGate,
                confidence: 0.9,
                reason_vi: "Test".to_owned(),
                latency_ms: 1,
            },
            scan_report: Some(report),
            scan_error: None,
        });

        assert!(state.blocked_report_for_host("scam-reset.xyz").is_some());
        assert!(state.is_host_temporarily_allowed("allowed-reset.xyz"));
        assert!(!state
            .recent_activity
            .lock()
            .expect("lock activity")
            .is_empty());

        state
            .reset_scanned_websites()
            .expect("reset scanned websites");

        assert!(state.browser_scan_cache_epoch() > initial_epoch);
        assert!(state.blocked_report_for_host("scam-reset.xyz").is_none());
        assert!(store.load_blocked_hosts().is_empty());
        assert!(!state.is_host_temporarily_allowed("allowed-reset.xyz"));
        assert!(state
            .recent_activity
            .lock()
            .expect("lock activity")
            .is_empty());
    }
}
