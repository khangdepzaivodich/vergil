use crate::commands::DesktopRuntimeState;
use chrono::Utc;
use shared_contract::{
    ActiveBrowserSnapshot, BrowserActivityEvent, ProtectionMode, RecommendedAction, ScanChannel,
    ScanInput, ScanReport, ScanRequest, ScanStartedEvent, TriageDecision, TriageRequest,
    TriageResponse, TriageSource,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use url::Url;
use uuid::Uuid;

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const URL_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_URL_CACHE: usize = 512;

const BROWSER_EXECUTABLES: &[(&str, &str)] = &[
    ("chrome", "Google Chrome"),
    ("msedge", "Microsoft Edge"),
    ("browser", "Cốc Cốc"),
    ("coccoc", "Cốc Cốc"),
    ("brave", "Brave"),
    ("firefox", "Firefox"),
    ("opera", "Opera"),
    ("vivaldi", "Vivaldi"),
    ("arc", "Arc"),
];

const REMOTE_ACCESS_TOOLS: &[(&str, &str)] = &[
    ("anydesk", "AnyDesk"),
    ("ultraviewer", "UltraViewer"),
    ("teamviewer", "TeamViewer"),
    ("rustdesk", "RustDesk"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct RawBrowserObservation {
    browser_name: String,
    window_title: String,
    raw_url: String,
}

/// Starts the background real-time active browser watcher (`x-win` OS poller thread +
/// async Tokio triage & scan pipeline). Emits `vergil://active-browser`,
/// `vergil://browser-activity`, and `vergil://scan-completed` to the desktop webview.
pub fn spawn_browser_watcher(app: AppHandle, state: Arc<DesktopRuntimeState>) {
    let (tx, mut rx) = mpsc::channel::<RawBrowserObservation>(32);

    let poll_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("vergil-browser-poller".to_owned())
        .spawn(move || {
            let mut last_sent: Option<(String, String)> = None;
            loop {
                std::thread::sleep(POLL_INTERVAL);
                if !poll_state.is_protection_enabled() {
                    continue;
                }
                let Ok(win) = x_win::get_active_window() else {
                    continue;
                };
                let Some(browser_name) = match_browser_name(&win.info.exec_name, &win.info.name)
                else {
                    continue;
                };
                let raw_url = x_win::get_browser_url(&win).unwrap_or_default();
                let trimmed_url = raw_url.trim().to_owned();
                if trimmed_url.is_empty() {
                    continue;
                }
                let key = (trimmed_url.clone(), win.title.clone());
                if last_sent.as_ref() == Some(&key) {
                    continue;
                }
                last_sent = Some(key);

                let obs = RawBrowserObservation {
                    browser_name: browser_name.to_owned(),
                    window_title: win.title,
                    raw_url: trimmed_url,
                };
                if tx.blocking_send(obs).is_err() {
                    break;
                }
            }
        })
        .ok();

    tauri::async_runtime::spawn(async move {
        let mut seen_urls: HashMap<String, Instant> = HashMap::new();
        let mut sys = System::new();

        while let Some(obs) = rx.recv().await {
            if !state.is_protection_enabled() {
                continue;
            }
            let Some((normalized_url, host)) = normalize_browser_url(&obs.raw_url) else {
                continue;
            };

            let snapshot = ActiveBrowserSnapshot {
                browser_name: obs.browser_name.clone(),
                window_title: obs.window_title.clone(),
                url: Some(normalized_url.clone()),
                host: Some(host.clone()),
                observed_at: Utc::now(),
            };
            state.set_active_browser(snapshot.clone());
            let _ = app.emit("vergil://active-browser", &snapshot);

            if let Some(last_seen) = seen_urls.get(&normalized_url) {
                if last_seen.elapsed() < URL_CACHE_TTL {
                    continue;
                }
            }
            if state.is_host_temporarily_allowed(&host) {
                continue;
            }
            if seen_urls.len() >= MAX_URL_CACHE {
                seen_urls.retain(|_, ts| ts.elapsed() < URL_CACHE_TTL);
            }
            seen_urls.insert(normalized_url.clone(), Instant::now());

            let triage_req = TriageRequest {
                url: normalized_url.clone(),
                window_title: Some(obs.window_title.clone()),
                browser_name: Some(obs.browser_name.clone()),
                page_excerpt: None,
            };

            let triage = match call_backend_triage(&state, &triage_req).await {
                Ok(t) => t,
                Err(err) => {
                    let event = BrowserActivityEvent {
                        id: Uuid::new_v4(),
                        observed_at: Utc::now(),
                        browser_name: obs.browser_name,
                        window_title: obs.window_title,
                        url: normalized_url,
                        host,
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
            };

            if !triage.should_scan {
                let event = BrowserActivityEvent {
                    id: Uuid::new_v4(),
                    observed_at: Utc::now(),
                    browser_name: obs.browser_name,
                    window_title: obs.window_title,
                    url: normalized_url,
                    host,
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
                target_preview: normalized_url.clone(),
            };
            let _ = app.emit("vergil://scan-started", &started_evt);

            let active_remote_tools = detect_active_remote_tools(&mut sys);
            let scan_req = ScanRequest {
                client_id: Some(state.client_id()),
                channel: ScanChannel::WebUrl,
                input: ScanInput::Url {
                    url: normalized_url.clone(),
                    page_title: Some(obs.window_title.clone()),
                    html_snippet: None,
                    extracted_text: None,
                    screenshot_base64: None,
                    active_remote_tools,
                },
                client_latency_ms: Some(triage.latency_ms),
            };

            let (scan_report, scan_error) = match call_backend_scan(&state, &scan_req).await {
                Ok(report) => {
                    let _ = app.emit("vergil://scan-completed", &report);
                    if report.recommended_action == RecommendedAction::OverlayBlock
                        && state.protection_mode() == ProtectionMode::StrictGuard
                    {
                        bring_main_window_to_front(&app);
                    }
                    (Some(report), None)
                }
                Err(err) => (None, Some(err)),
            };

            let event = BrowserActivityEvent {
                id: Uuid::new_v4(),
                observed_at: Utc::now(),
                browser_name: obs.browser_name,
                window_title: obs.window_title,
                url: normalized_url,
                host,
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

fn bring_main_window_to_front(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn detect_active_remote_tools(sys: &mut System) -> Vec<String> {
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let mut found = Vec::new();
    for proc in sys.processes().values() {
        let name = proc.name().to_string_lossy().to_ascii_lowercase();
        for &(needle, label) in REMOTE_ACCESS_TOOLS {
            if name.contains(needle) && !found.iter().any(|existing| existing == label) {
                found.push(label.to_owned());
            }
        }
    }
    found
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
    use super::{match_browser_name, normalize_browser_url};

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
            match_browser_name("browser.exe", "Cốc Cốc"),
            Some("Cốc Cốc")
        );
        assert_eq!(match_browser_name("notepad.exe", "Notepad"), None);
    }
}
