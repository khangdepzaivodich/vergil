use crate::commands::DesktopRuntimeState;
use chrono::Utc;
use shared_contract::{
    ActiveBrowserSnapshot, BrowserActivityEvent, ScanChannel, ScanInput, ScanReport, ScanRequest,
    ScanStartedEvent, TriageDecision, TriageRequest, TriageResponse, TriageSource,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;
use url::Url;
use uuid::Uuid;

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const REMOTE_GUARD_RECHECK_INTERVAL: Duration = Duration::from_millis(1_500);
const URL_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_URL_CACHE: usize = 512;

#[must_use]
pub fn should_retrigger_remote_guard(previous_tools: &[String], current_tools: &[String]) -> bool {
    !current_tools.is_empty() && current_tools != previous_tools
}

const BROWSER_EXECUTABLES: &[(&str, &str)] = &[
    ("chrome", "Google Chrome"),
    ("msedge", "Microsoft Edge"),
    ("brave", "Brave"),
    ("firefox", "Firefox"),
    ("opera", "Opera"),
    ("vivaldi", "Vivaldi"),
    ("arc", "Arc"),
    ("coccoc", "Cốc Cốc"),
];

const REMOTE_ACCESS_TOOLS: &[(&str, &str)] = &[
    ("anydesk", "AnyDesk"),
    ("ultraviewer", "UltraViewer"),
    ("teamviewer", "TeamViewer"),
    ("rustdesk", "RustDesk"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedBrowserTab {
    pub browser_name: String,
    pub window_title: String,
    pub url: String,
    pub host: String,
    pub window_hwnd: isize,
}

/// Captures the currently focused browser tab (or the top-most visible browser window in Z-order
/// when the foreground window is Vergil itself or empty). Returns `None` if no supported browser
/// window with a valid URL is found.
#[must_use]
pub fn capture_active_browser() -> Option<CapturedBrowserTab> {
    let win = resolve_target_browser_window()?;
    let browser_name = match_browser_name(&win.info.exec_name, &win.info.name)?;
    let raw_url = extract_browser_url(&win)?;
    let (url, host) = normalize_browser_url(&raw_url)?;
    Some(CapturedBrowserTab {
        browser_name: browser_name.to_owned(),
        window_title: win.title,
        url,
        host,
        window_hwnd: isize::try_from(win.id).unwrap_or(0),
    })
}

fn resolve_target_browser_window() -> Option<x_win::WindowInfo> {
    if let Ok(active) = x_win::get_active_window() {
        if active.id != 0 {
            if match_browser_name(&active.info.exec_name, &active.info.name).is_some() {
                return Some(active);
            }
            let exec_lower = active.info.exec_name.to_ascii_lowercase();
            let is_vergil = exec_lower.contains("vergil");
            if !is_vergil {
                return None;
            }
        }
    }

    // Foreground window is empty (e.g. taskbar/desktop/no focus) or Vergil itself:
    // inspect top-most visible browser window in Win32 Z-order.
    let windows = x_win::get_open_windows().ok()?;
    windows.into_iter().find(|w| {
        w.id != 0
            && !w.title.trim().is_empty()
            && match_browser_name(&w.info.exec_name, &w.info.name).is_some()
    })
}

fn extract_browser_url(win: &x_win::WindowInfo) -> Option<String> {
    #[cfg(target_os = "windows")]
    if let Some(url) = extract_windows_uia_url(win.id) {
        return Some(url);
    }

    let fallback = x_win::get_browser_url(win).ok()?;
    let trimmed = fallback.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

#[cfg(target_os = "windows")]
fn extract_windows_uia_url(hwnd_u32: u32) -> Option<String> {
    use uiautomation::patterns::UIValuePattern;
    use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::UIAutomation;

    if hwnd_u32 == 0 {
        return None;
    }

    let automation = UIAutomation::new()
        .or_else(|_| UIAutomation::new_direct())
        .ok()?;
    let root = automation
        .element_from_handle(Handle::from(hwnd_u32 as isize))
        .ok()?;

    // 1. Address bar Edit with Ctrl+L AccessKey (works across Chrome, Edge, CocCoc, Brave, Opera, any locale)
    if let (Ok(c_edit), Ok(c_key)) = (
        automation.create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::Edit as i32),
            None,
        ),
        automation.create_property_condition(UIProperty::AccessKey, Variant::from("Ctrl+L"), None),
    ) {
        if let Ok(cond) = automation.create_and_condition(c_edit, c_key) {
            if let Ok(el) = root.find_first(TreeScope::Descendants, &cond) {
                if let Ok(pat) = el.get_pattern::<UIValuePattern>() {
                    if let Ok(val) = pat.get_value() {
                        if normalize_browser_url(&val).is_some() {
                            return Some(val);
                        }
                    }
                }
            }
        }
    }

    // 2. Chromium Document root element (exposes canonical https://... URL regardless of address bar state)
    if let Ok(c_doc) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Document as i32),
        None,
    ) {
        if let Ok(el) = root.find_first(TreeScope::Descendants, &c_doc) {
            if let Ok(pat) = el.get_pattern::<UIValuePattern>() {
                if let Ok(val) = pat.get_value() {
                    if normalize_browser_url(&val).is_some() {
                        return Some(val);
                    }
                }
            }
        }
    }

    // 3. Firefox urlbar-input AutomationId
    if let Ok(c_ff) = automation.create_property_condition(
        UIProperty::AutomationId,
        Variant::from("urlbar-input"),
        None,
    ) {
        if let Ok(el) = root.find_first(TreeScope::Descendants, &c_ff) {
            if let Ok(pat) = el.get_pattern::<UIValuePattern>() {
                if let Ok(val) = pat.get_value() {
                    if normalize_browser_url(&val).is_some() {
                        return Some(val);
                    }
                }
            }
        }
    }

    // 4. General fallback: inspect visible Edit controls for the first URL-shaped value
    if let Ok(c_edit) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Edit as i32),
        None,
    ) {
        if let Ok(edits) = root.find_all(TreeScope::Descendants, &c_edit) {
            for el in edits.into_iter().take(12) {
                if let Ok(pat) = el.get_pattern::<UIValuePattern>() {
                    if let Ok(val) = pat.get_value() {
                        if normalize_browser_url(&val).is_some() {
                            return Some(val);
                        }
                    }
                }
            }
        }
    }

    None
}

/// Starts the background real-time active browser watcher (OS poller thread +
/// async Tokio triage & scan pipeline). Emits `vergil://active-browser`,
/// `vergil://scan-started`, `vergil://browser-activity`, and `vergil://scan-completed`.
pub fn spawn_browser_watcher(app: AppHandle, state: Arc<DesktopRuntimeState>) {
    let (tx, mut rx) = mpsc::channel::<CapturedBrowserTab>(32);

    let poll_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("vergil-browser-poller".to_owned())
        .spawn(move || {
            let mut last_sent: Option<(String, String)> = None;
            let mut poller_sys = System::new();
            let mut last_remote_check = Instant::now();
            let mut last_remote_tools: Vec<String> = Vec::new();
            loop {
                std::thread::sleep(POLL_INTERVAL);
                if !poll_state.is_protection_enabled() {
                    continue;
                }
                let Some(tab) = capture_active_browser() else {
                    continue;
                };
                let key = (tab.url.clone(), tab.window_title.clone());
                if last_sent.as_ref() == Some(&key) {
                    if crate::prefilter::is_vn_finance_or_gov_host(&tab.host)
                        && last_remote_check.elapsed() >= REMOTE_GUARD_RECHECK_INTERVAL
                    {
                        last_remote_check = Instant::now();
                        let current_tools = detect_active_remote_tools(&mut poller_sys);
                        let retrigger =
                            should_retrigger_remote_guard(&last_remote_tools, &current_tools);
                        last_remote_tools = current_tools;
                        if !retrigger {
                            continue;
                        }
                    } else {
                        continue;
                    }
                } else {
                    last_sent = Some(key);
                    last_remote_check = Instant::now();
                    last_remote_tools = if crate::prefilter::is_vn_finance_or_gov_host(&tab.host) {
                        detect_active_remote_tools(&mut poller_sys)
                    } else {
                        Vec::new()
                    };
                }
                if tx.blocking_send(tab).is_err() {
                    break;
                }
            }
        })
        .ok();

    tauri::async_runtime::spawn(async move {
        let mut seen_urls: HashMap<String, Instant> = HashMap::new();
        let mut sys = System::new();

        while let Some(tab) = rx.recv().await {
            if !state.is_protection_enabled() {
                continue;
            }

            let snapshot = ActiveBrowserSnapshot {
                browser_name: tab.browser_name.clone(),
                window_title: tab.window_title.clone(),
                url: Some(tab.url.clone()),
                host: Some(tab.host.clone()),
                observed_at: Utc::now(),
            };
            state.set_active_browser(snapshot.clone());
            let _ = app.emit("vergil://active-browser", &snapshot);

            if let Some(blocked_report) = state.blocked_report_for_host(&tab.host) {
                let _ = app.emit("vergil://scan-completed", &blocked_report);
                crate::window_manager::present_scan_alert(
                    &app,
                    &state,
                    &blocked_report,
                    Some(tab.window_hwnd),
                    Some(&tab.host),
                );
                continue;
            }

            if state.is_host_temporarily_allowed(&tab.host) {
                continue;
            }

            let early_remote_tools = if crate::prefilter::is_vn_finance_or_gov_host(&tab.host) {
                detect_active_remote_tools(&mut sys)
            } else {
                Vec::new()
            };

            if early_remote_tools.is_empty() {
                if let Some(last_seen) = seen_urls.get(&tab.url) {
                    if last_seen.elapsed() < URL_CACHE_TTL {
                        continue;
                    }
                }
            }
            if seen_urls.len() >= MAX_URL_CACHE {
                seen_urls.retain(|_, ts| ts.elapsed() < URL_CACHE_TTL);
            }
            seen_urls.insert(tab.url.clone(), Instant::now());

            let prefilter_start = Instant::now();
            let prefilter_outcome = crate::prefilter::evaluate_url_prefilter(
                &tab.url,
                &tab.host,
                &early_remote_tools,
                state.local_store().map(Arc::as_ref),
            );
            let prefilter_ms =
                u32::try_from(prefilter_start.elapsed().as_millis()).unwrap_or(u32::MAX);

            let triage = match prefilter_outcome {
                crate::prefilter::LocalPrefilterOutcome::RemoteAccessUrgent { report } => {
                    let remote_latency_ms = report.total_latency_ms.max(prefilter_ms);
                    state.record_local_scan(&report);
                    let _ = app.emit("vergil://scan-completed", &report);
                    crate::window_manager::present_scan_alert(
                        &app,
                        &state,
                        &report,
                        Some(tab.window_hwnd),
                        Some(&tab.host),
                    );
                    let event = BrowserActivityEvent {
                        id: Uuid::new_v4(),
                        observed_at: Utc::now(),
                        browser_name: tab.browser_name.clone(),
                        window_title: tab.window_title.clone(),
                        url: tab.url.clone(),
                        host: tab.host.clone(),
                        triage: TriageResponse {
                            should_scan: true,
                            decision: TriageDecision::ScanUntrustedUnknown,
                            source: TriageSource::LocalGate,
                            confidence: 1.0,
                            reason_vi: "Phát hiện điều khiển từ xa khi truy cập trang tài chính."
                                .to_owned(),
                            latency_ms: remote_latency_ms,
                        },
                        scan_report: Some(report),
                        scan_error: None,
                    };
                    state.push_activity(event.clone());
                    let _ = app.emit("vergil://browser-activity", &event);

                    let remote_req = ScanRequest {
                        client_id: Some(state.client_id()),
                        channel: ScanChannel::RemoteAccess,
                        input: ScanInput::Url {
                            url: tab.url,
                            page_title: Some(tab.window_title),
                            html_snippet: None,
                            extracted_text: None,
                            screenshot_base64: None,
                            active_remote_tools: early_remote_tools,
                        },
                        client_latency_ms: Some(remote_latency_ms),
                    };
                    let _ = call_backend_scan(&state, &remote_req).await;
                    continue;
                }
                crate::prefilter::LocalPrefilterOutcome::BlockBlacklisted { report } => {
                    let block_latency_ms = report.total_latency_ms.max(prefilter_ms);
                    state.record_local_scan(&report);
                    let _ = app.emit("vergil://scan-completed", &report);
                    crate::window_manager::present_scan_alert(
                        &app,
                        &state,
                        &report,
                        Some(tab.window_hwnd),
                        Some(&tab.host),
                    );
                    let event = BrowserActivityEvent {
                        id: Uuid::new_v4(),
                        observed_at: Utc::now(),
                        browser_name: tab.browser_name,
                        window_title: tab.window_title,
                        url: tab.url,
                        host: tab.host,
                        triage: TriageResponse {
                            should_scan: true,
                            decision: TriageDecision::ScanCommunityBlacklist,
                            source: TriageSource::CommunityList,
                            confidence: 0.99,
                            reason_vi: "Tên miền nằm trong danh sách chặn cộng đồng cục bộ."
                                .to_owned(),
                            latency_ms: block_latency_ms,
                        },
                        scan_report: Some(report),
                        scan_error: None,
                    };
                    state.push_activity(event.clone());
                    let _ = app.emit("vergil://browser-activity", &event);
                    continue;
                }
                crate::prefilter::LocalPrefilterOutcome::AllowWhitelisted { reason_vi } => {
                    let event = BrowserActivityEvent {
                        id: Uuid::new_v4(),
                        observed_at: Utc::now(),
                        browser_name: tab.browser_name,
                        window_title: tab.window_title,
                        url: tab.url,
                        host: tab.host,
                        triage: TriageResponse {
                            should_scan: false,
                            decision: TriageDecision::SkipCommunityWhitelist,
                            source: TriageSource::CommunityList,
                            confidence: 1.0,
                            reason_vi,
                            latency_ms: prefilter_ms,
                        },
                        scan_report: None,
                        scan_error: None,
                    };
                    state.push_activity(event.clone());
                    let _ = app.emit("vergil://browser-activity", &event);
                    continue;
                }
                crate::prefilter::LocalPrefilterOutcome::EscalateToScan { .. } => TriageResponse {
                    should_scan: true,
                    decision: TriageDecision::ScanLookalike,
                    source: TriageSource::LocalGate,
                    confidence: 0.9,
                    reason_vi: "Phát hiện tên miền có dấu hiệu giả mạo thương hiệu Việt Nam."
                        .to_owned(),
                    latency_ms: prefilter_ms,
                },
                crate::prefilter::LocalPrefilterOutcome::ContinueToTriage => {
                    let triage_req = TriageRequest {
                        url: tab.url.clone(),
                        window_title: Some(tab.window_title.clone()),
                        browser_name: Some(tab.browser_name.clone()),
                        page_excerpt: None,
                    };

                    match call_backend_triage(&state, &triage_req).await {
                        Ok(t) => {
                            state.set_backend_connected(true);
                            t
                        }
                        Err(err) => {
                            state.set_backend_connected(false);
                            let event = BrowserActivityEvent {
                                id: Uuid::new_v4(),
                                observed_at: Utc::now(),
                                browser_name: tab.browser_name,
                                window_title: tab.window_title,
                                url: tab.url,
                                host: tab.host,
                                triage: TriageResponse {
                                    should_scan: false,
                                    decision: TriageDecision::ScanUntrustedUnknown,
                                    source: TriageSource::LocalGate,
                                    confidence: 0.0,
                                    reason_vi: "Không thể gọi lớp lọc triage.".to_owned(),
                                    latency_ms: 0,
                                },
                                scan_report: None,
                                scan_error: Some(err),
                            };
                            state.push_activity(event.clone());
                            let _ = app.emit("vergil://browser-activity", &event);
                            continue;
                        }
                    }
                }
            };

            if !triage.should_scan {
                let event = BrowserActivityEvent {
                    id: Uuid::new_v4(),
                    observed_at: Utc::now(),
                    browser_name: tab.browser_name,
                    window_title: tab.window_title,
                    url: tab.url,
                    host: tab.host,
                    triage,
                    scan_report: None,
                    scan_error: None,
                };
                state.push_activity(event.clone());
                let _ = app.emit("vergil://browser-activity", &event);
                continue;
            }

            let started_evt = ScanStartedEvent {
                scan_id: Uuid::new_v4(),
                channel: ScanChannel::WebUrl,
                target_preview: tab.url.clone(),
            };
            let _ = app.emit("vergil://scan-started", &started_evt);

            let active_remote_tools = detect_active_remote_tools(&mut sys);
            let scan_req = ScanRequest {
                client_id: Some(state.client_id()),
                channel: ScanChannel::WebUrl,
                input: ScanInput::Url {
                    url: tab.url.clone(),
                    page_title: Some(tab.window_title.clone()),
                    html_snippet: None,
                    extracted_text: None,
                    screenshot_base64: None,
                    active_remote_tools,
                },
                client_latency_ms: Some(triage.latency_ms),
            };

            let (scan_report, scan_error) = match call_backend_scan(&state, &scan_req).await {
                Ok(report) => {
                    state.set_backend_connected(true);
                    state.record_local_scan(&report);
                    let _ = app.emit("vergil://scan-completed", &report);
                    crate::window_manager::present_scan_alert(
                        &app,
                        &state,
                        &report,
                        Some(tab.window_hwnd),
                        Some(&tab.host),
                    );
                    (Some(report), None)
                }
                Err(err) => {
                    state.set_backend_connected(false);
                    (None, Some(err))
                }
            };

            let event = BrowserActivityEvent {
                id: Uuid::new_v4(),
                observed_at: Utc::now(),
                browser_name: tab.browser_name,
                window_title: tab.window_title,
                url: tab.url,
                host: tab.host,
                triage,
                scan_report,
                scan_error,
            };
            state.push_activity(event.clone());
            let _ = app.emit("vergil://browser-activity", &event);
        }
    });
}

async fn call_backend_triage(
    state: &DesktopRuntimeState,
    req: &TriageRequest,
) -> Result<TriageResponse, String> {
    let url = format!("{}/api/v1/triage", state.backend_base_url());
    let resp = state
        .http()
        .post(&url)
        .timeout(Duration::from_secs(8))
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .json(req)
        .send()
        .await
        .map_err(|e| format!("Triage request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("Triage HTTP {status}: {detail}"));
    }
    resp.json::<TriageResponse>()
        .await
        .map_err(|e| format!("Failed to decode TriageResponse: {e}"))
}

async fn call_backend_scan(
    state: &DesktopRuntimeState,
    req: &ScanRequest,
) -> Result<ScanReport, String> {
    let url = format!("{}/api/v1/scans", state.backend_base_url());
    let resp = state
        .http()
        .post(&url)
        .timeout(Duration::from_secs(48))
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .json(req)
        .send()
        .await
        .map_err(|e| format!("Scan request failed: {e}"))?;

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("Scan HTTP {status}: {detail}"));
    }
    resp.json::<ScanReport>()
        .await
        .map_err(|e| format!("Failed to decode ScanReport: {e}"))
}

fn detect_active_remote_tools(sys: &mut System) -> Vec<String> {
    // Prefer open desktop windows so idle Windows background daemons
    // (TeamViewer_Service, UltraViewer_Service, AnyDesk Session 0 service)
    // do not produce false positives when the user is not actively sharing their screen.
    let mut found = Vec::new();
    if let Ok(windows) = x_win::get_open_windows() {
        for win in windows {
            if win.id == 0 || win.title.trim().is_empty() {
                continue;
            }
            if let Some(label) = match_active_remote_tool(&win.info.exec_name, &win.info.name) {
                if !found.iter().any(|existing| existing == label) {
                    found.push(label.to_owned());
                }
            }
        }
        return found;
    }

    // Fallback if window enumeration is unavailable: inspect processes while excluding services.
    sys.refresh_processes(ProcessesToUpdate::All, true);
    for proc in sys.processes().values() {
        let name = proc.name().to_string_lossy();
        if let Some(label) = match_active_remote_tool(&name, "") {
            if !found.iter().any(|existing| existing == label) {
                found.push(label.to_owned());
            }
        }
    }
    found
}

#[must_use]
pub fn match_active_remote_tool(exec_name: &str, app_name: &str) -> Option<&'static str> {
    let exec = exec_name
        .trim()
        .trim_end_matches(".exe")
        .to_ascii_lowercase();
    let app = app_name.trim().to_ascii_lowercase();
    if exec.contains("service")
        || exec.ends_with("svc")
        || exec.contains("daemon")
        || exec.contains("updater")
        || exec.contains("crash")
        || exec.contains("installer")
    {
        return None;
    }
    for &(needle, label) in REMOTE_ACCESS_TOOLS {
        if exec.contains(needle) || app.contains(needle) {
            return Some(label);
        }
    }
    None
}

#[must_use]
pub fn match_browser_name(exec_name: &str, app_name: &str) -> Option<&'static str> {
    let exec = exec_name
        .trim()
        .trim_end_matches(".exe")
        .to_ascii_lowercase();
    let app = app_name.trim().to_ascii_lowercase();
    for &(key, display) in BROWSER_EXECUTABLES {
        if exec == key || app.contains(key) {
            return Some(display);
        }
    }
    if exec == "browser" || app.contains("cốc cốc") || app.contains("coc coc") {
        return Some("Cốc Cốc");
    }
    None
}

/// Normalizes an address-bar string from Chrome/Edge/Firefox/Cốc Cốc into `(full_url, host)`.
/// Rejects bare search queries containing spaces or invalid tokens.
#[must_use]
pub fn normalize_browser_url(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }

    let candidate = if trimmed.contains("://") || trimmed.starts_with("about:") {
        trimmed.to_owned()
    } else if trimmed.contains('.') && !trimmed.starts_with('/') {
        format!("https://{trimmed}")
    } else {
        return None;
    };

    let parsed = Url::parse(&candidate).ok()?;
    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| parsed.scheme().to_owned());
    Some((parsed.to_string(), host))
}

#[cfg(test)]
mod tests {
    use super::{
        match_active_remote_tool, match_browser_name, normalize_browser_url,
        should_retrigger_remote_guard,
    };

    #[test]
    fn normalizes_omnibox_urls_and_skips_search_queries() {
        assert_eq!(
            normalize_browser_url("momo-vn.com/login"),
            Some((
                "https://momo-vn.com/login".to_owned(),
                "momo-vn.com".to_owned()
            ))
        );
        assert_eq!(
            normalize_browser_url("http://192.168.1.1/admin"),
            Some((
                "http://192.168.1.1/admin".to_owned(),
                "192.168.1.1".to_owned()
            ))
        );
        assert_eq!(
            normalize_browser_url("chrome://settings"),
            Some(("chrome://settings".to_owned(), "settings".to_owned()))
        );
        assert_eq!(normalize_browser_url("how to cook pho"), None);
        assert_eq!(normalize_browser_url("localhost"), None);
    }

    #[test]
    fn recognizes_vietnamese_and_major_browsers() {
        assert_eq!(
            match_browser_name("chrome.exe", "Google Chrome"),
            Some("Google Chrome")
        );
        assert_eq!(
            match_browser_name("msedge", "Microsoft Edge"),
            Some("Microsoft Edge")
        );
        assert_eq!(
            match_browser_name("brave.exe", "Brave Browser"),
            Some("Brave")
        );
        assert_eq!(
            match_browser_name("browser.exe", "Cốc Cốc"),
            Some("Cốc Cốc")
        );
        assert_eq!(match_browser_name("notepad.exe", "Notepad"), None);
    }

    #[test]
    fn ignores_idle_remote_access_background_services() {
        assert_eq!(match_active_remote_tool("TeamViewer_Service.exe", ""), None);
        assert_eq!(
            match_active_remote_tool("UltraViewer_Service.exe", ""),
            None
        );
        assert_eq!(match_active_remote_tool("AnyDeskService.exe", ""), None);
        assert_eq!(match_active_remote_tool("RustDesk_svc.exe", ""), None);
        assert_eq!(match_active_remote_tool("AnyDeskUpdater.exe", ""), None);
        assert_eq!(
            match_active_remote_tool("UltraViewer_Installer.exe", ""),
            None
        );
        assert_eq!(
            match_active_remote_tool("UltraViewer_Desktop.exe", "UltraViewer"),
            Some("UltraViewer")
        );
        assert_eq!(
            match_active_remote_tool("TeamViewer.exe", "TeamViewer"),
            Some("TeamViewer")
        );
        assert_eq!(
            match_active_remote_tool("AnyDesk.exe", "AnyDesk"),
            Some("AnyDesk")
        );
        assert_eq!(
            match_active_remote_tool("rustdesk.exe", ""),
            Some("RustDesk")
        );
    }

    #[test]
    fn remote_guard_retriggers_when_tool_opens_on_same_bank_tab() {
        let none: Vec<String> = Vec::new();
        let ultraviewer = vec!["UltraViewer".to_owned()];
        let anydesk = vec!["AnyDesk".to_owned()];

        assert!(!should_retrigger_remote_guard(&none, &none));
        assert!(should_retrigger_remote_guard(&none, &ultraviewer));
        assert!(!should_retrigger_remote_guard(&ultraviewer, &ultraviewer));
        assert!(!should_retrigger_remote_guard(&ultraviewer, &none));
        assert!(should_retrigger_remote_guard(&none, &anydesk));
    }
}
