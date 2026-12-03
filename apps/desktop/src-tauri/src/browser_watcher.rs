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
use tokio::sync::watch;
use url::Url;
use uuid::Uuid;

const POLL_INTERVAL: Duration = Duration::from_millis(500);
const REMOTE_GUARD_RECHECK_INTERVAL: Duration = Duration::from_millis(1_500);
const URL_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_URL_CACHE: usize = 512;
const DEFAULT_URL_DWELL_MS: u64 = 800;
const MAX_URL_DWELL_MS: u64 = 10_000;
const VIEWPORT_CAPTURE_TIMEOUT: Duration = Duration::from_millis(400);
const DOM_SETTLE_RETRY_DELAY: Duration = Duration::from_millis(350);

/// Parses `VERGIL_WEB_VISION_CAPTURE` (default `true`; set `0`/`false`/`off`/`no` to disable).
#[must_use]
pub fn is_web_vision_capture_enabled(raw: Option<&str>) -> bool {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    !matches!(
        val.to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no"
    )
}

fn configured_web_vision_capture_enabled() -> bool {
    is_web_vision_capture_enabled(std::env::var("VERGIL_WEB_VISION_CAPTURE").ok().as_deref())
}

#[must_use]
pub fn should_capture_web_viewport(enabled: bool, host: &str) -> bool {
    let normalized = host.trim();
    enabled && !normalized.is_empty() && !crate::prefilter::is_vn_finance_or_gov_host(normalized)
}

/// Parses `VERGIL_URL_DWELL_MS` (default `800ms`, clamped to `0..=10_000ms`).
#[must_use]
pub fn parse_url_dwell_duration(raw: Option<&str>) -> Duration {
    let ms = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<u64>().ok())
        .map_or(DEFAULT_URL_DWELL_MS, |v| v.min(MAX_URL_DWELL_MS));
    Duration::from_millis(ms)
}

fn configured_url_dwell_duration() -> Duration {
    parse_url_dwell_duration(std::env::var("VERGIL_URL_DWELL_MS").ok().as_deref())
}

/// Tracks the currently focused browser URL until the user stays on it for `dwell`
/// before calling backend AI triage/scans, preventing burst scans across rapid clicks.
pub struct UrlDwellTracker {
    dwell: Duration,
    pending: Option<(CapturedBrowserTab, Instant)>,
}

impl UrlDwellTracker {
    #[must_use]
    pub const fn new(dwell: Duration) -> Self {
        Self {
            dwell,
            pending: None,
        }
    }

    pub fn observe(&mut self, tab: CapturedBrowserTab, now: Instant) {
        if let Some((existing, _)) = &mut self.pending {
            if existing.url == tab.url {
                existing.browser_name = tab.browser_name;
                existing.window_title = tab.window_title;
                existing.window_hwnd = tab.window_hwnd;
                return;
            }
        }
        self.pending = Some((tab, now + self.dwell));
    }

    pub fn clear(&mut self) {
        self.pending = None;
    }

    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|(_, deadline)| *deadline)
    }

    pub fn take_if_ready(&mut self, now: Instant) -> Option<CapturedBrowserTab> {
        let ready = self
            .pending
            .as_ref()
            .is_some_and(|(_, deadline)| now >= *deadline);
        if ready {
            self.pending.take().map(|(tab, _)| tab)
        } else {
            None
        }
    }
}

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

#[must_use]
pub fn is_new_tab_window_title(window_title: &str) -> bool {
    let lower = window_title.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }

    let earliest_sep = [" - ", " — ", " | "]
        .iter()
        .filter_map(|sep| lower.find(sep))
        .min();
    let page_title = match earliest_sep {
        Some(idx) => lower[..idx].trim(),
        None => lower.as_str(),
    };

    if matches!(
        page_title,
        "new tab"
            | "thẻ mới"
            | "tab mới"
            | "speed dial"
            | "quay số nhanh"
            | "start page"
            | "trang bắt đầu"
            | "about:blank"
            | "untitled"
            | "không có tiêu đề"
            | "google chrome"
            | "microsoft edge"
            | "mozilla firefox"
            | "brave"
            | "cốc cốc"
            | "opera"
            | "vivaldi"
            | "arc"
    ) {
        return true;
    }

    page_title.starts_with("new tab and ")
        || page_title.starts_with("tab mới và ")
        || page_title.starts_with("thẻ mới và ")
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_address_bar_control_metadata(access_key: &str, automation_id: &str, name: &str) -> bool {
    if access_key.trim().eq_ignore_ascii_case("ctrl+l") {
        return true;
    }

    let id_lower = automation_id.trim().to_ascii_lowercase();
    if matches!(
        id_lower.as_str(),
        "urlbar-input" | "view_1022" | "view_1020"
    ) {
        return true;
    }

    let name_lower = name.trim().to_lowercase();
    [
        "address and search",
        "address bar",
        "thanh địa chỉ",
        "địa chỉ và tìm kiếm",
        "omnibox",
    ]
    .iter()
    .any(|needle| name_lower.contains(needle))
}

fn extract_tab_from_window(win: x_win::WindowInfo) -> Option<CapturedBrowserTab> {
    let browser_name = match_browser_name(&win.info.exec_name, &win.info.name)?;
    if is_new_tab_window_title(&win.title) {
        return None;
    }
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

/// Captures the currently focused browser tab (or the top-most visible browser window in Z-order
/// when the foreground window is Vergil itself or empty). Returns `None` if no supported browser
/// window with a valid URL is found.
#[must_use]
pub fn capture_active_browser() -> Option<CapturedBrowserTab> {
    let win = resolve_target_browser_window()?;
    extract_tab_from_window(win)
}

/// Captures ONLY when the active foreground window itself is a supported browser tab.
#[must_use]
pub fn capture_foreground_browser() -> Option<CapturedBrowserTab> {
    let active = x_win::get_active_window().ok()?;
    if active.id == 0 {
        return None;
    }
    extract_tab_from_window(active)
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

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum UiaUrlLookup {
    Found(String),
    EditingAddressBar,
    Unavailable,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_usable_document_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("devtools://") {
        return false;
    }
    normalize_browser_url(trimmed).is_some()
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn resolve_uia_url_lookup(
    document_url: Option<&str>,
    address_bar: Option<(&str, bool)>,
) -> UiaUrlLookup {
    if let Some(doc) = document_url {
        if is_usable_document_url(doc) {
            return UiaUrlLookup::Found(doc.trim().to_owned());
        }
    }

    if let Some((raw, has_keyboard_focus)) = address_bar {
        if has_keyboard_focus {
            return UiaUrlLookup::EditingAddressBar;
        }
        let trimmed = raw.trim();
        if normalize_browser_url(trimmed).is_some() {
            return UiaUrlLookup::Found(trimmed.to_owned());
        }
    }

    UiaUrlLookup::Unavailable
}

#[must_use]
pub fn extract_host_for_hwnd(hwnd_val: isize) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let hwnd_u32 = u32::try_from(hwnd_val).ok()?;
        match extract_windows_uia_url(hwnd_u32) {
            UiaUrlLookup::Found(raw) => normalize_browser_url(&raw).map(|(_, host)| host),
            UiaUrlLookup::EditingAddressBar | UiaUrlLookup::Unavailable => None,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd_val;
        None
    }
}

fn extract_browser_url(win: &x_win::WindowInfo) -> Option<String> {
    #[cfg(target_os = "windows")]
    match extract_windows_uia_url(win.id) {
        UiaUrlLookup::Found(url) => return Some(url),
        UiaUrlLookup::EditingAddressBar => return None,
        UiaUrlLookup::Unavailable => {}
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
fn read_uia_value_string(el: &uiautomation::UIElement) -> Option<String> {
    use uiautomation::patterns::UIValuePattern;
    use uiautomation::types::UIProperty;

    if let Ok(pat) = el.get_pattern::<UIValuePattern>() {
        if let Ok(val) = pat.get_value() {
            if !val.trim().is_empty() {
                return Some(val);
            }
        }
    }

    if let Ok(variant) = el.get_property_value(UIProperty::ValueValue) {
        if let Ok(val) = variant.get_string() {
            if !val.trim().is_empty() {
                return Some(val);
            }
        }
    }

    None
}

#[cfg(target_os = "windows")]
fn is_browser_address_bar_focused(
    automation: &uiautomation::UIAutomation,
    root: &uiautomation::UIElement,
) -> bool {
    use uiautomation::types::ControlType;

    let (Ok(focused), Ok(root_pid)) = (automation.get_focused_element(), root.get_process_id())
    else {
        return false;
    };
    let Ok(focused_pid) = focused.get_process_id() else {
        return false;
    };
    if focused_pid != root_pid {
        return false;
    }

    let Ok(ctrl_type) = focused.get_control_type() else {
        return false;
    };
    if !matches!(ctrl_type, ControlType::Edit | ControlType::ComboBox) {
        return false;
    }

    let access_key = focused.get_access_key().unwrap_or_default();
    let automation_id = focused.get_automation_id().unwrap_or_default();
    let name = focused.get_name().unwrap_or_default();
    is_address_bar_control_metadata(&access_key, &automation_id, &name)
}

#[cfg(target_os = "windows")]
fn read_address_bar_element(el: &uiautomation::UIElement) -> UiaUrlLookup {
    let focused = el.has_keyboard_focus().unwrap_or(false);
    let val = read_uia_value_string(el).unwrap_or_default();
    resolve_uia_url_lookup(None, Some((&val, focused)))
}

#[cfg(target_os = "windows")]
fn extract_windows_uia_url(hwnd_u32: u32) -> UiaUrlLookup {
    use uiautomation::types::{ControlType, Handle, PropertyConditionFlags, TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::UIAutomation;

    if hwnd_u32 == 0 {
        return UiaUrlLookup::Unavailable;
    }

    let Ok(automation) = UIAutomation::new().or_else(|_| UIAutomation::new_direct()) else {
        return UiaUrlLookup::Unavailable;
    };
    let Ok(root) = automation.element_from_handle(Handle::from(hwnd_u32 as isize)) else {
        return UiaUrlLookup::Unavailable;
    };

    // 1. Chromium Document root element first (exposes canonical loaded URL regardless of unsubmitted address bar text)
    if let Ok(c_doc) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Document as i32),
        None,
    ) {
        if let Ok(el) = root.find_first(TreeScope::Descendants, &c_doc) {
            if let Some(val) = read_uia_value_string(&el) {
                if let result @ UiaUrlLookup::Found(_) = resolve_uia_url_lookup(Some(&val), None) {
                    return result;
                }
            }
        }
    }

    // 1.5 Check global UIA focused element before any address-bar fallback or x_win fallback
    if is_browser_address_bar_focused(&automation, &root) {
        return UiaUrlLookup::EditingAddressBar;
    }

    // 2. Address bar Edit with Ctrl+L AccessKey (skip when user is actively typing/focused)
    if let (Ok(c_edit), Ok(c_key)) = (
        automation.create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::Edit as i32),
            None,
        ),
        automation.create_property_condition(
            UIProperty::AccessKey,
            Variant::from("Ctrl+L"),
            Some(PropertyConditionFlags::IgnoreCase),
        ),
    ) {
        if let Ok(cond) = automation.create_and_condition(c_edit, c_key) {
            if let Ok(el) = root.find_first(TreeScope::Descendants, &cond) {
                let lookup = read_address_bar_element(&el);
                if lookup != UiaUrlLookup::Unavailable {
                    return lookup;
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
            let lookup = read_address_bar_element(&el);
            if lookup != UiaUrlLookup::Unavailable {
                return lookup;
            }
        }
    }

    // 4. General fallback: inspect visible Edit controls for the first unfocused URL-shaped value
    let mut saw_focused_url_edit = false;
    if let Ok(c_edit) = automation.create_property_condition(
        UIProperty::ControlType,
        Variant::from(ControlType::Edit as i32),
        None,
    ) {
        if let Ok(edits) = root.find_all(TreeScope::Descendants, &c_edit) {
            for el in edits.into_iter().take(12) {
                if let Some(val) = read_uia_value_string(&el) {
                    if normalize_browser_url(&val).is_some() {
                        if el.has_keyboard_focus().unwrap_or(false) {
                            saw_focused_url_edit = true;
                            continue;
                        }
                        return UiaUrlLookup::Found(val);
                    }
                }
            }
        }
    }

    if saw_focused_url_edit {
        UiaUrlLookup::EditingAddressBar
    } else {
        UiaUrlLookup::Unavailable
    }
}

pub(crate) fn should_cancel_active_scan(
    active: &CapturedBrowserTab,
    latest: &Option<CapturedBrowserTab>,
) -> bool {
    match latest {
        Some(next) => next.url != active.url,
        None => true,
    }
}

async fn wait_until_tab_superseded(
    rx: &mut watch::Receiver<Option<CapturedBrowserTab>>,
    active: &CapturedBrowserTab,
) {
    loop {
        if should_cancel_active_scan(active, &rx.borrow()) {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Starts the background real-time active browser watcher (OS poller thread +
/// async Tokio triage & scan pipeline). Uses a latest-only `watch` channel so
/// closing or switching away from a tab immediately supersedes stale scans.
pub fn spawn_browser_watcher(app: AppHandle, state: Arc<DesktopRuntimeState>) {
    let (tx, mut rx) = watch::channel::<Option<CapturedBrowserTab>>(None);

    let poll_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("vergil-browser-poller".to_owned())
        .spawn(move || {
            let mut last_sent: Option<(String, String)> = None;
            let mut was_active = false;
            let mut poller_sys = System::new();
            let mut last_remote_check = Instant::now();
            let mut last_remote_tools: Vec<String> = Vec::new();
            let mut last_reset_epoch = poll_state.browser_scan_cache_epoch();
            loop {
                std::thread::sleep(POLL_INTERVAL);
                let current_epoch = poll_state.browser_scan_cache_epoch();
                if current_epoch != last_reset_epoch {
                    last_reset_epoch = current_epoch;
                    last_sent = None;
                    last_remote_tools.clear();
                }
                if !poll_state.is_protection_enabled() {
                    if was_active {
                        if tx.send(None).is_err() {
                            break;
                        }
                        was_active = false;
                        last_sent = None;
                        last_remote_tools.clear();
                    }
                    continue;
                }
                let Some(tab) = capture_active_browser() else {
                    if was_active {
                        if tx.send(None).is_err() {
                            break;
                        }
                        was_active = false;
                        last_sent = None;
                        last_remote_tools.clear();
                    }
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
                was_active = true;
                if tx.send(Some(tab)).is_err() {
                    break;
                }
            }
        })
        .ok();

    tauri::async_runtime::spawn(async move {
        let mut seen_urls: HashMap<String, Instant> = HashMap::new();
        let mut sys = System::new();
        let mut dwell_tracker = UrlDwellTracker::new(configured_url_dwell_duration());
        let mut last_reset_epoch = state.browser_scan_cache_epoch();

        loop {
            let current_epoch = state.browser_scan_cache_epoch();
            if current_epoch != last_reset_epoch {
                last_reset_epoch = current_epoch;
                seen_urls.clear();
                dwell_tracker.clear();
            }
            let mut pending_next: Option<Option<CapturedBrowserTab>> = None;

            if let Some(deadline) = dwell_tracker.next_deadline() {
                tokio::select! {
                    biased;
                    changed = rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        pending_next = Some(rx.borrow_and_update().clone());
                    }
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                        if let Some(settled_tab) = dwell_tracker.take_if_ready(Instant::now()) {
                            let active_url = settled_tab.url.clone();
                            let cancelled = tokio::select! {
                                biased;
                                () = wait_until_tab_superseded(&mut rx, &settled_tab) => true,
                                should_cache = process_settled_tab(
                                    &app,
                                    &state,
                                    &mut sys,
                                    &seen_urls,
                                    settled_tab.clone(),
                                ) => {
                                    if should_cache && state.browser_scan_cache_epoch() == last_reset_epoch {
                                        record_seen_url(&mut seen_urls, &active_url);
                                    }
                                    false
                                }
                            };
                            if cancelled {
                                pending_next = Some(rx.borrow_and_update().clone());
                            }
                        }
                    }
                }
            } else {
                if rx.changed().await.is_err() {
                    break;
                }
                pending_next = Some(rx.borrow_and_update().clone());
            }

            while let Some(next_opt) = pending_next.take() {
                let current_epoch = state.browser_scan_cache_epoch();
                if current_epoch != last_reset_epoch {
                    last_reset_epoch = current_epoch;
                    seen_urls.clear();
                    dwell_tracker.clear();
                }
                match next_opt {
                    Some(tab) => {
                        handle_observed_tab(
                            &app,
                            &state,
                            &mut sys,
                            &mut seen_urls,
                            &mut dwell_tracker,
                            tab,
                        )
                        .await;
                    }
                    None => dwell_tracker.clear(),
                }
                if rx.has_changed().unwrap_or(false) {
                    pending_next = Some(rx.borrow_and_update().clone());
                }
            }
        }
    });
}

async fn handle_observed_tab(
    app: &AppHandle,
    state: &Arc<DesktopRuntimeState>,
    sys: &mut System,
    seen_urls: &mut HashMap<String, Instant>,
    dwell_tracker: &mut UrlDwellTracker,
    tab: CapturedBrowserTab,
) {
    if !state.is_protection_enabled() {
        dwell_tracker.clear();
        return;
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
        dwell_tracker.clear();
        let _ = app.emit("vergil://scan-completed", &blocked_report);
        crate::window_manager::present_scan_alert(
            app,
            state,
            &blocked_report,
            Some(tab.window_hwnd),
            Some(&tab.host),
        );
        return;
    }

    if state.is_host_temporarily_allowed(&tab.host) {
        dwell_tracker.clear();
        return;
    }

    let early_remote_tools = if crate::prefilter::is_vn_finance_or_gov_host(&tab.host) {
        detect_active_remote_tools(sys)
    } else {
        Vec::new()
    };

    if early_remote_tools.is_empty()
        && seen_urls
            .get(&tab.url)
            .is_some_and(|last_seen| last_seen.elapsed() < URL_CACHE_TTL)
    {
        dwell_tracker.clear();
        return;
    }

    let prefilter_start = Instant::now();
    let prefilter_outcome = crate::prefilter::evaluate_url_prefilter(
        &tab.url,
        &tab.host,
        &early_remote_tools,
        state.local_store().map(Arc::as_ref),
    );
    let prefilter_ms = u32::try_from(prefilter_start.elapsed().as_millis()).unwrap_or(u32::MAX);

    match prefilter_outcome {
        crate::prefilter::LocalPrefilterOutcome::RemoteAccessUrgent { report } => {
            dwell_tracker.clear();
            record_seen_url(seen_urls, &tab.url);
            let remote_latency_ms = report.total_latency_ms.max(prefilter_ms);
            state.record_local_scan(&report);
            let _ = app.emit("vergil://scan-completed", &report);
            crate::window_manager::present_scan_alert(
                app,
                state,
                &report,
                Some(tab.window_hwnd),
                Some(&tab.host),
            );
            let event = BrowserActivityEvent {
                id: Uuid::new_v4(),
                observed_at: Utc::now(),
                browser_name: tab.browser_name,
                window_title: tab.window_title,
                url: tab.url.clone(),
                host: tab.host,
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
                    page_title: Some(event.window_title),
                    html_snippet: None,
                    extracted_text: None,
                    screenshot_base64: None,
                    active_remote_tools: early_remote_tools,
                },
                client_latency_ms: Some(remote_latency_ms),
            };
            let _ = crate::scan_client::scan_without_progress(
                state,
                &remote_req,
                Duration::from_secs(48),
            )
            .await;
        }
        crate::prefilter::LocalPrefilterOutcome::BlockBlacklisted { report } => {
            dwell_tracker.clear();
            record_seen_url(seen_urls, &tab.url);
            let block_latency_ms = report.total_latency_ms.max(prefilter_ms);
            state.record_local_scan(&report);
            let _ = app.emit("vergil://scan-completed", &report);
            crate::window_manager::present_scan_alert(
                app,
                state,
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
                    decision: TriageDecision::ScanThreatBlacklist,
                    source: TriageSource::ThreatList,
                    confidence: 0.99,
                    reason_vi: "Tên miền nằm trong danh sách chặn cục bộ của Vergil.".to_owned(),
                    latency_ms: block_latency_ms,
                },
                scan_report: Some(report),
                scan_error: None,
            };
            state.push_activity(event.clone());
            let _ = app.emit("vergil://browser-activity", &event);
        }
        crate::prefilter::LocalPrefilterOutcome::AllowWhitelisted { reason_vi } => {
            dwell_tracker.clear();
            record_seen_url(seen_urls, &tab.url);
            let event = BrowserActivityEvent {
                id: Uuid::new_v4(),
                observed_at: Utc::now(),
                browser_name: tab.browser_name,
                window_title: tab.window_title,
                url: tab.url,
                host: tab.host,
                triage: TriageResponse {
                    should_scan: false,
                    decision: TriageDecision::SkipThreatWhitelist,
                    source: TriageSource::ThreatList,
                    confidence: 1.0,
                    reason_vi,
                    latency_ms: prefilter_ms,
                },
                scan_report: None,
                scan_error: None,
            };
            state.push_activity(event.clone());
            let _ = app.emit("vergil://browser-activity", &event);
        }
        crate::prefilter::LocalPrefilterOutcome::EscalateToScan { .. }
        | crate::prefilter::LocalPrefilterOutcome::ContinueToTriage => {
            dwell_tracker.observe(tab, Instant::now());
        }
    }
}

const UIA_SNAPSHOT_TIMEOUT: Duration = Duration::from_millis(350);

async fn capture_page_snapshot_bounded(
    window_hwnd: isize,
    expected_host: String,
) -> crate::uia_elements::BrowserPageSnapshot {
    if window_hwnd == 0 {
        return crate::uia_elements::BrowserPageSnapshot::default();
    }
    let handle = tokio::task::spawn_blocking(move || {
        crate::uia_elements::extract_browser_page_snapshot(window_hwnd, &expected_host)
    });
    match tokio::time::timeout(UIA_SNAPSHOT_TIMEOUT, handle).await {
        Ok(Ok(snapshot)) => snapshot,
        _ => crate::uia_elements::BrowserPageSnapshot::default(),
    }
}

async fn capture_viewport_screenshot_bounded(
    window_hwnd: isize,
    expected_host: String,
) -> Option<String> {
    if window_hwnd == 0 {
        return None;
    }
    let handle = tokio::task::spawn_blocking(move || {
        crate::snip_capture::capture_browser_viewport_jpeg(window_hwnd, &expected_host)
    });
    match tokio::time::timeout(VIEWPORT_CAPTURE_TIMEOUT, handle).await {
        Ok(Ok(img)) => img,
        _ => None,
    }
}

async fn process_settled_tab(
    app: &AppHandle,
    state: &Arc<DesktopRuntimeState>,
    sys: &mut System,
    seen_urls: &HashMap<String, Instant>,
    tab: CapturedBrowserTab,
) -> bool {
    if !state.is_protection_enabled() || state.is_host_temporarily_allowed(&tab.host) {
        return false;
    }

    let early_remote_tools = if crate::prefilter::is_vn_finance_or_gov_host(&tab.host) {
        detect_active_remote_tools(sys)
    } else {
        Vec::new()
    };

    if early_remote_tools.is_empty()
        && seen_urls
            .get(&tab.url)
            .is_some_and(|last_seen| last_seen.elapsed() < URL_CACHE_TTL)
    {
        return false;
    }

    let prefilter_start = Instant::now();
    let prefilter_outcome = crate::prefilter::evaluate_url_prefilter(
        &tab.url,
        &tab.host,
        &early_remote_tools,
        state.local_store().map(Arc::as_ref),
    );
    let prefilter_ms = u32::try_from(prefilter_start.elapsed().as_millis()).unwrap_or(u32::MAX);

    let mut page_snapshot = if matches!(
        prefilter_outcome,
        crate::prefilter::LocalPrefilterOutcome::EscalateToScan { .. }
            | crate::prefilter::LocalPrefilterOutcome::ContinueToTriage
    ) {
        capture_page_snapshot_bounded(tab.window_hwnd, tab.host.clone()).await
    } else {
        crate::uia_elements::BrowserPageSnapshot::default()
    };

    let triage = match prefilter_outcome {
        crate::prefilter::LocalPrefilterOutcome::EscalateToScan { .. } => TriageResponse {
            should_scan: true,
            decision: TriageDecision::ScanLookalike,
            source: TriageSource::LocalGate,
            confidence: 0.9,
            reason_vi: "Phát hiện tên miền có dấu hiệu giả mạo thương hiệu Việt Nam.".to_owned(),
            latency_ms: prefilter_ms,
        },
        crate::prefilter::LocalPrefilterOutcome::ContinueToTriage => {
            let triage_req = TriageRequest {
                url: tab.url.clone(),
                window_title: Some(tab.window_title.clone()),
                browser_name: Some(tab.browser_name.clone()),
                page_excerpt: page_snapshot.page_excerpt.clone(),
            };

            match call_backend_triage(state, &triage_req).await {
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
                    return false;
                }
            }
        }
        crate::prefilter::LocalPrefilterOutcome::RemoteAccessUrgent { .. }
        | crate::prefilter::LocalPrefilterOutcome::BlockBlacklisted { .. }
        | crate::prefilter::LocalPrefilterOutcome::AllowWhitelisted { .. } => return false,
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
        return true;
    }

    if page_snapshot.extracted_text.is_none()
        && page_snapshot.html_snippet.is_none()
        && tab.window_hwnd != 0
    {
        tokio::time::sleep(DOM_SETTLE_RETRY_DELAY).await;
        page_snapshot = capture_page_snapshot_bounded(tab.window_hwnd, tab.host.clone()).await;
    }

    let screenshot_base64 =
        if should_capture_web_viewport(configured_web_vision_capture_enabled(), &tab.host) {
            capture_viewport_screenshot_bounded(tab.window_hwnd, tab.host.clone()).await
        } else {
            None
        };

    let started_evt = ScanStartedEvent {
        scan_id: Uuid::new_v4(),
        channel: ScanChannel::WebUrl,
        target_preview: tab.url.clone(),
    };
    let _ = app.emit("vergil://scan-started", &started_evt);

    let active_remote_tools = detect_active_remote_tools(sys);
    let scan_req = ScanRequest {
        client_id: Some(state.client_id()),
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: tab.url.clone(),
            page_title: Some(tab.window_title.clone()),
            html_snippet: page_snapshot.html_snippet,
            extracted_text: page_snapshot.extracted_text,
            screenshot_base64: screenshot_base64.clone(),
            active_remote_tools,
        },
        client_latency_ms: Some(triage.latency_ms),
    };

    let (scan_report, scan_error) = match call_backend_scan(app, state, &scan_req).await {
        Ok(report) => {
            state.set_backend_connected(true);
            state.record_local_scan(&report);
            if let Some(b64) = screenshot_base64.as_deref() {
                state.record_local_scan_image(report.scan_id, b64);
            }
            let _ = app.emit("vergil://scan-completed", &report);
            crate::window_manager::present_scan_alert(
                app,
                state,
                &report,
                Some(tab.window_hwnd),
                Some(&tab.host),
            );
            (Some(report), None)
        }
        Err(err) => {
            state.set_backend_connected(scan_error_keeps_backend_connected(&err));
            (None, Some(err.user_message()))
        }
    };

    let should_cache = scan_report.is_some();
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
    should_cache
}

fn record_seen_url(seen_urls: &mut HashMap<String, Instant>, url: &str) {
    if seen_urls.len() >= MAX_URL_CACHE {
        seen_urls.retain(|_, ts| ts.elapsed() < URL_CACHE_TTL);
    }
    seen_urls.insert(url.to_owned(), Instant::now());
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

fn scan_error_keeps_backend_connected(err: &crate::scan_client::ScanCallError) -> bool {
    !matches!(err, crate::scan_client::ScanCallError::Transport(_))
}

async fn call_backend_scan(
    app: &AppHandle,
    state: &DesktopRuntimeState,
    req: &ScanRequest,
) -> Result<ScanReport, crate::scan_client::ScanCallError> {
    crate::scan_client::scan_with_progress(app, state, req, Duration::from_secs(48)).await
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

    #[test]
    fn parse_url_dwell_duration_defaults_to_800ms_and_clamps_bounds() {
        use super::parse_url_dwell_duration;
        use std::time::Duration;

        assert_eq!(parse_url_dwell_duration(None), Duration::from_millis(800));
        assert_eq!(
            parse_url_dwell_duration(Some("")),
            Duration::from_millis(800)
        );
        assert_eq!(
            parse_url_dwell_duration(Some("invalid")),
            Duration::from_millis(800)
        );
        assert_eq!(
            parse_url_dwell_duration(Some("0")),
            Duration::from_millis(0)
        );
        assert_eq!(
            parse_url_dwell_duration(Some("2500")),
            Duration::from_millis(2_500)
        );
        assert_eq!(
            parse_url_dwell_duration(Some("3000")),
            Duration::from_millis(3_000)
        );
        assert_eq!(
            parse_url_dwell_duration(Some("99999")),
            Duration::from_millis(10_000)
        );
    }

    #[test]
    fn should_cancel_active_scan_ignores_same_url_title_update_and_cancels_on_switch_or_close() {
        use super::{should_cancel_active_scan, CapturedBrowserTab};

        let active = CapturedBrowserTab {
            browser_name: "Google Chrome".to_owned(),
            window_title: "Loading...".to_owned(),
            url: "https://example.org/page".to_owned(),
            host: "example.org".to_owned(),
            window_hwnd: 100,
        };
        let same_url_new_title = CapturedBrowserTab {
            window_title: "Loaded Title - Google Chrome".to_owned(),
            ..active.clone()
        };
        let switched_url = CapturedBrowserTab {
            url: "https://other.example/next".to_owned(),
            host: "other.example".to_owned(),
            ..active.clone()
        };

        assert!(!should_cancel_active_scan(
            &active,
            &Some(same_url_new_title)
        ));
        assert!(should_cancel_active_scan(&active, &Some(switched_url)));
        assert!(should_cancel_active_scan(&active, &None));
    }

    #[test]
    fn watch_channel_drops_intermediate_burst_urls_and_keeps_only_latest() {
        use super::CapturedBrowserTab;
        use tokio::sync::watch;

        let (tx, mut rx) = watch::channel::<Option<CapturedBrowserTab>>(None);
        for i in 1..=100 {
            let tab = CapturedBrowserTab {
                browser_name: "Google Chrome".to_owned(),
                window_title: format!("Site {i}"),
                url: format!("https://site-{i}.example/"),
                host: format!("site-{i}.example"),
                window_hwnd: 100,
            };
            assert!(tx.send(Some(tab)).is_ok());
        }

        assert!(rx.has_changed().unwrap_or(false));
        let latest = rx
            .borrow_and_update()
            .clone()
            .expect("latest tab should be present");
        assert_eq!(latest.url, "https://site-100.example/");
        assert!(!rx.has_changed().unwrap_or(true));
    }

    #[test]
    fn url_dwell_tracker_drops_rapid_intermediate_urls_and_keeps_deadline_on_title_update() {
        use super::{CapturedBrowserTab, UrlDwellTracker};
        use std::time::{Duration, Instant};

        let mut tracker = UrlDwellTracker::new(Duration::from_millis(2_500));
        let t0 = Instant::now();

        let make_tab = |url: &str, title: &str| CapturedBrowserTab {
            browser_name: "Microsoft Edge".to_owned(),
            window_title: title.to_owned(),
            url: url.to_owned(),
            host: "example.com".to_owned(),
            window_hwnd: 42,
        };

        tracker.observe(make_tab("https://example.com/step-1", "Step 1"), t0);
        assert!(tracker
            .take_if_ready(t0 + Duration::from_millis(1_000))
            .is_none());

        // Rapid click to step-2 cancels step-1 and starts fresh 2500ms countdown
        let t1 = t0 + Duration::from_millis(1_000);
        tracker.observe(make_tab("https://example.com/step-2", "Loading..."), t1);
        assert_eq!(
            tracker.next_deadline(),
            Some(t1 + Duration::from_millis(2_500))
        );

        // Page finishes loading title for same URL -> preserves original t1 + 2500ms deadline
        let t2 = t1 + Duration::from_millis(800);
        tracker.observe(make_tab("https://example.com/step-2", "Step 2 Loaded"), t2);
        assert_eq!(
            tracker.next_deadline(),
            Some(t1 + Duration::from_millis(2_500))
        );
        assert!(tracker
            .take_if_ready(t2 + Duration::from_millis(1_000))
            .is_none());

        let settled = tracker
            .take_if_ready(t1 + Duration::from_millis(2_500))
            .expect("settled URL should fire once dwell completes");
        assert_eq!(settled.url, "https://example.com/step-2");
        assert_eq!(settled.window_title, "Step 2 Loaded");
        assert_eq!(tracker.next_deadline(), None);
    }

    #[test]
    fn document_url_takes_precedence_over_unsubmitted_address_bar() {
        use super::{resolve_uia_url_lookup, UiaUrlLookup};

        assert_eq!(
            resolve_uia_url_lookup(
                Some("chrome://newtab/"),
                Some(("https://weworkremotely.com", false))
            ),
            UiaUrlLookup::Found("chrome://newtab/".to_owned())
        );
        assert_eq!(
            resolve_uia_url_lookup(
                Some("https://example.com/"),
                Some(("https://weworkremotely.com", true))
            ),
            UiaUrlLookup::Found("https://example.com/".to_owned())
        );
        assert_eq!(
            resolve_uia_url_lookup(
                Some("devtools://devtools/bundled/inspector.html"),
                Some(("https://example.com/", false))
            ),
            UiaUrlLookup::Found("https://example.com/".to_owned())
        );
    }

    #[test]
    fn focused_address_bar_suppresses_scan_when_document_url_missing() {
        use super::{resolve_uia_url_lookup, UiaUrlLookup};

        assert_eq!(
            resolve_uia_url_lookup(None, Some(("https://weworkremotely.com", true))),
            UiaUrlLookup::EditingAddressBar
        );
        assert_eq!(
            resolve_uia_url_lookup(Some(""), Some(("https://weworkremotely.com", true))),
            UiaUrlLookup::EditingAddressBar
        );
        assert_eq!(
            resolve_uia_url_lookup(None, Some(("https://weworkremotely.com", false))),
            UiaUrlLookup::Found("https://weworkremotely.com".to_owned())
        );
        assert_eq!(
            resolve_uia_url_lookup(None, Some(("just searching", false))),
            UiaUrlLookup::Unavailable
        );
    }

    #[test]
    fn recognizes_new_tab_and_start_page_window_titles() {
        use super::is_new_tab_window_title;

        for title in [
            "New Tab - Google Chrome",
            "Thẻ mới - Google Chrome",
            "Tab mới - Cốc Cốc",
            "New tab - Personal - Microsoft Edge",
            "New tab and 4 more pages - Work - Microsoft Edge",
            "New Tab — Mozilla Firefox",
            "Speed Dial - Opera",
            "Google Chrome",
        ] {
            assert!(is_new_tab_window_title(title), "expected true for {title}");
        }

        for title in [
            "animevietsub.zone - Google Chrome",
            "AnimeVietSub - Xem phim - Google Chrome",
            "Facebook - Google Chrome",
            "https://weworkremotely.com - Google Chrome",
        ] {
            assert!(
                !is_new_tab_window_title(title),
                "expected false for {title}"
            );
        }
    }

    #[test]
    fn identifies_address_bar_uia_metadata() {
        use super::is_address_bar_control_metadata;

        assert!(is_address_bar_control_metadata("Ctrl+L", "", ""));
        assert!(is_address_bar_control_metadata("ctrl+l", "", ""));
        assert!(is_address_bar_control_metadata("", "urlbar-input", ""));
        assert!(is_address_bar_control_metadata("", "view_1022", ""));
        assert!(is_address_bar_control_metadata(
            "",
            "",
            "Address and search bar"
        ));
        assert!(is_address_bar_control_metadata(
            "",
            "",
            "Thanh địa chỉ và tìm kiếm"
        ));
        assert!(!is_address_bar_control_metadata(
            "",
            "username",
            "Email or phone"
        ));
        assert!(!is_address_bar_control_metadata("", "search", "Search"));
    }

    #[test]
    fn parses_web_vision_capture_flag_and_skips_vn_finance_or_gov_hosts() {
        use super::{is_web_vision_capture_enabled, should_capture_web_viewport};

        assert!(is_web_vision_capture_enabled(None));
        assert!(is_web_vision_capture_enabled(Some("")));
        assert!(is_web_vision_capture_enabled(Some("true")));
        assert!(is_web_vision_capture_enabled(Some("1")));
        assert!(!is_web_vision_capture_enabled(Some("false")));
        assert!(!is_web_vision_capture_enabled(Some("0")));
        assert!(!is_web_vision_capture_enabled(Some("OFF")));
        assert!(!is_web_vision_capture_enabled(Some("no")));

        assert!(!should_capture_web_viewport(false, "bet88vip.top"));
        assert!(!should_capture_web_viewport(true, ""));
        assert!(!should_capture_web_viewport(true, "momo.vn"));
        assert!(!should_capture_web_viewport(
            true,
            "online.vietcombank.com.vn"
        ));
        assert!(!should_capture_web_viewport(true, "vneid.gov.vn"));
        assert!(should_capture_web_viewport(true, "bet88vip.top"));
        assert!(should_capture_web_viewport(true, "qfsgolden.info"));
    }

    #[test]
    fn scan_error_keeps_backend_connected_for_http_and_decode_only() {
        use super::scan_error_keeps_backend_connected;
        use crate::scan_client::ScanCallError;

        assert!(!scan_error_keeps_backend_connected(
            &ScanCallError::Transport("connection refused".to_owned())
        ));
        assert!(scan_error_keeps_backend_connected(&ScanCallError::Http {
            status: 503,
            detail: r#"{"error":{"code":"SERVICE_UNAVAILABLE","message":"content_filtered"}}"#
                .to_owned(),
        }));
        assert!(scan_error_keeps_backend_connected(&ScanCallError::Decode(
            "invalid json".to_owned()
        )));
    }
}
