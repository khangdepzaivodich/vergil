//! Single entry point for every desktop scan (browser, clipboard, file, snip, manual).
//!
//! It calls `POST /api/v1/scans/stream`, turns the NDJSON progress events into a
//! [`ScanProgressSnapshot`], and drives the small "scan progress" window so the user can see
//! which agent is running. Older backends without the stream route fall back to
//! `POST /api/v1/scans`.

use crate::commands::DesktopRuntimeState;
use serde::Serialize;
use shared_contract::{
    build_safe_preview, AgentKind, AgentRunStatus, ApiErrorCode, RiskLevel, ScanChannel,
    ScanProgressEvent, ScanReport, ScanRequest,
};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

pub const PROGRESS_EVENT: &str = "vergil://scan-progress";

/// How long a finished, safe scan stays on screen before the progress window closes.
const SAFE_RESULT_LINGER: Duration = Duration::from_millis(1800);

/// A failed scan produces no verdict and no other alert for background scans, so the reason
/// stays on screen long enough to read.
const FAILURE_LINGER: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StepState {
    Pending,
    Running,
    Ok,
    Failed,
    TimedOut,
    Skipped,
}

impl From<AgentRunStatus> for StepState {
    fn from(status: AgentRunStatus) -> Self {
        match status {
            AgentRunStatus::Ok => Self::Ok,
            AgentRunStatus::Failed => Self::Failed,
            AgentRunStatus::TimedOut => Self::TimedOut,
            AgentRunStatus::Skipped => Self::Skipped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProgressPhase {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressStep {
    pub agent: AgentKind,
    pub state: StepState,
    pub latency_ms: Option<u32>,
    pub score: Option<u8>,
    pub summary_vi: Option<String>,
}

/// Everything the progress window needs to render. Sent whole on every change so the window
/// never depends on having seen earlier events.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgressSnapshot {
    pub progress_id: Uuid,
    pub channel: ScanChannel,
    pub target_preview: String,
    pub started_at_ms: i64,
    pub phase: ProgressPhase,
    pub steps: Vec<ProgressStep>,
    pub risk_score: Option<u8>,
    pub risk_level: Option<RiskLevel>,
    pub message: Option<String>,
}

impl ScanProgressSnapshot {
    #[must_use]
    pub fn new(channel: ScanChannel, target_preview: String) -> Self {
        let steps = [
            AgentKind::Domain,
            AgentKind::ContentChat,
            AgentKind::FormVisual,
            AgentKind::Explainer,
        ]
        .into_iter()
        .map(|agent| ProgressStep {
            agent,
            state: StepState::Pending,
            latency_ms: None,
            score: None,
            summary_vi: None,
        })
        .collect();
        Self {
            progress_id: Uuid::new_v4(),
            channel,
            target_preview,
            started_at_ms: chrono::Utc::now().timestamp_millis(),
            phase: ProgressPhase::Running,
            steps,
            risk_score: None,
            risk_level: None,
            message: None,
        }
    }

    fn step_mut(&mut self, agent: AgentKind) -> Option<&mut ProgressStep> {
        self.steps.iter_mut().find(|s| s.agent == agent)
    }

    /// Folds one backend event into the snapshot.
    pub fn apply(&mut self, event: &ScanProgressEvent) {
        match event {
            ScanProgressEvent::Started {
                channel,
                target_preview,
            } => {
                self.channel = *channel;
                self.target_preview.clone_from(target_preview);
            }
            ScanProgressEvent::AgentStarted { agent } => {
                if let Some(step) = self.step_mut(*agent) {
                    step.state = StepState::Running;
                }
            }
            ScanProgressEvent::AgentFinished {
                agent,
                status,
                score,
                latency_ms,
                summary_vi,
                ..
            } => {
                if let Some(step) = self.step_mut(*agent) {
                    step.state = StepState::from(*status);
                    step.latency_ms = Some(*latency_ms);
                    step.score = Some(*score);
                    step.summary_vi = Some(summary_vi.clone());
                }
            }
            ScanProgressEvent::Fused {
                risk_score,
                risk_level,
            } => {
                self.risk_score = Some(*risk_score);
                self.risk_level = Some(*risk_level);
            }
            ScanProgressEvent::Completed { report } => {
                self.phase = ProgressPhase::Done;
                self.risk_score = Some(report.risk_score);
                self.risk_level = Some(report.risk_level);
            }
            ScanProgressEvent::Failed { message, .. } => {
                self.phase = ProgressPhase::Failed;
                self.message = Some(message.clone());
            }
        }
    }
}

/// Splits a byte stream into NDJSON lines. Buffers raw bytes so a multi-byte UTF-8 character cut
/// across two network chunks is never corrupted.
#[derive(Default)]
pub struct NdjsonBuffer {
    pending: Vec<u8>,
}

impl NdjsonBuffer {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<ScanProgressEvent, String>> {
        self.pending.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(pos) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=pos).collect();
            if let Some(parsed) = parse_line(&line) {
                out.push(parsed);
            }
        }
        out
    }

    /// Parses a final line that had no trailing newline.
    pub fn finish(&mut self) -> Option<Result<ScanProgressEvent, String>> {
        let line = std::mem::take(&mut self.pending);
        parse_line(&line)
    }
}

fn parse_line(line: &[u8]) -> Option<Result<ScanProgressEvent, String>> {
    let text = String::from_utf8_lossy(line);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        serde_json::from_str::<ScanProgressEvent>(trimmed)
            .map_err(|e| format!("Invalid progress event: {e}")),
    )
}

/// Why a scan request failed, with enough detail for each caller to keep its own wording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanCallError {
    /// The backend could not be reached.
    Transport(String),
    /// The backend answered with an error. `detail` is the JSON error body.
    Http { status: u16, detail: String },
    /// The response could not be understood.
    Decode(String),
}

impl std::fmt::Display for ScanCallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(msg) => write!(f, "Scan request failed: {msg}"),
            Self::Http { status, detail } => write!(f, "Scan HTTP {status}: {detail}"),
            Self::Decode(msg) => write!(f, "Failed to decode scan result: {msg}"),
        }
    }
}

/// How long the progress window stays after the scan ends.
fn linger_for(snapshot: &ScanProgressSnapshot) -> Duration {
    match snapshot.phase {
        ProgressPhase::Failed => FAILURE_LINGER,
        ProgressPhase::Done if snapshot.risk_level == Some(RiskLevel::Low) => SAFE_RESULT_LINGER,
        // A flagged result opens its own alert window straight away.
        _ => Duration::ZERO,
    }
}

impl ScanCallError {
    /// Readable reason for the UI: the server's `error.message` when there is one, never a
    /// raw JSON body.
    #[must_use]
    pub fn user_message(&self) -> String {
        match self {
            Self::Transport(_) => "Không kết nối được máy chủ phân tích Vergil.".to_owned(),
            Self::Http { status, detail } => serde_json::from_str::<serde_json::Value>(detail)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
                .map(|msg| {
                    let lower = msg.to_ascii_lowercase();
                    if lower.contains("content_filtered") || lower.contains("guardrail_intervened")
                    {
                        "Bộ lọc an toàn AI từ chối phân tích nội dung này.".to_owned()
                    } else {
                        msg
                    }
                })
                .unwrap_or_else(|| format!("Máy chủ phân tích trả lỗi HTTP {status}.")),
            Self::Decode(_) => "Không đọc được kết quả từ máy chủ phân tích.".to_owned(),
        }
    }
}

const fn status_for_code(code: ApiErrorCode) -> u16 {
    match code {
        ApiErrorCode::ValidationError => 422,
        ApiErrorCode::MalformedJson => 400,
        ApiErrorCode::Unauthorized => 401,
        ApiErrorCode::NotFound => 404,
        ApiErrorCode::RateLimited => 429,
        ApiErrorCode::ServiceUnavailable => 503,
        ApiErrorCode::AgentTimeout => 504,
        _ => 500,
    }
}

fn failed_event_to_error(code: ApiErrorCode, message: &str) -> ScanCallError {
    let detail = serde_json::json!({ "error": { "code": code, "message": message } }).to_string();
    ScanCallError::Http {
        status: status_for_code(code),
        detail,
    }
}

#[derive(Default)]
struct ProgressHub {
    active: usize,
    current: Option<ScanProgressSnapshot>,
}

fn hub() -> &'static Mutex<ProgressHub> {
    static HUB: OnceLock<Mutex<ProgressHub>> = OnceLock::new();
    HUB.get_or_init(|| Mutex::new(ProgressHub::default()))
}

fn with_hub<R>(f: impl FnOnce(&mut ProgressHub) -> R) -> R {
    let mut guard = match hub().lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

/// The snapshot the progress window should render right now, if a scan is running or just ended.
#[must_use]
pub fn current_progress() -> Option<ScanProgressSnapshot> {
    with_hub(|h| h.current.clone())
}

fn publish(app: &AppHandle, snapshot: &ScanProgressSnapshot) {
    with_hub(|h| h.current = Some(snapshot.clone()));
    let _ = app.emit(PROGRESS_EVENT, snapshot);
}

/// Shows a failed progress window when a check could not run at all (for example Laya triage
/// was unavailable), so the user knows the content was not checked.
pub fn report_failure(
    app: &AppHandle,
    channel: ScanChannel,
    target_preview: String,
    message: String,
) {
    let mut snapshot = ScanProgressSnapshot::new(channel, target_preview);
    snapshot.phase = ProgressPhase::Failed;
    snapshot.message = Some(message);
    with_hub(|h| h.active += 1);
    publish(app, &snapshot);
    crate::window_manager::show_progress_window(app);
    finish_progress(app, &snapshot);
}

struct ProgressGuard {
    app: AppHandle,
    progress_id: Uuid,
    finished: bool,
}

impl Drop for ProgressGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let close_window = with_hub(|h| {
            h.active = h.active.saturating_sub(1);
            let is_current = h
                .current
                .as_ref()
                .is_some_and(|c| c.progress_id == self.progress_id);
            if is_current {
                h.current = None;
            }
            h.active == 0 && is_current
        });
        if close_window {
            crate::window_manager::close_progress_window(&self.app);
        }
    }
}

/// Runs one scan with live progress. Shows the progress window while it runs.
pub async fn scan_with_progress(
    app: &AppHandle,
    state: &DesktopRuntimeState,
    req: &ScanRequest,
    timeout: Duration,
) -> Result<ScanReport, ScanCallError> {
    let mut snapshot = ScanProgressSnapshot::new(req.channel, build_safe_preview(&req.input));
    with_hub(|h| h.active += 1);
    let mut progress_guard = ProgressGuard {
        app: app.clone(),
        progress_id: snapshot.progress_id,
        finished: false,
    };
    publish(app, &snapshot);
    crate::window_manager::show_progress_window(app);

    let result = match stream_scan(app, state, req, timeout, &mut snapshot).await {
        Err(StreamOutcome::Unsupported) => scan_without_progress(state, req, timeout).await,
        Err(StreamOutcome::Failed(err)) => Err(err),
        Ok(report) => Ok(report),
    };

    match &result {
        Ok(report) => {
            snapshot.apply(&ScanProgressEvent::Completed {
                report: Box::new(report.clone()),
            });
        }
        Err(err) => {
            if snapshot.phase == ProgressPhase::Running {
                snapshot.phase = ProgressPhase::Failed;
                snapshot.message = Some(err.user_message());
            }
        }
    }
    progress_guard.finished = true;
    publish(app, &snapshot);
    finish_progress(app, &snapshot);
    result
}

fn finish_progress(app: &AppHandle, snapshot: &ScanProgressSnapshot) {
    let remaining = with_hub(|h| {
        h.active = h.active.saturating_sub(1);
        h.active
    });
    if remaining > 0 {
        return;
    }
    // A flagged result or an error opens its own alert window straight away, so close at once.
    // A clean result has no alert, so leave "done" on screen briefly.
    let linger = linger_for(snapshot);
    let app = app.clone();
    let progress_id = snapshot.progress_id;
    tauri::async_runtime::spawn(async move {
        if !linger.is_zero() {
            tokio::time::sleep(linger).await;
        }
        let still_idle = with_hub(|h| {
            h.active == 0
                && h.current
                    .as_ref()
                    .is_none_or(|c| c.progress_id == progress_id)
        });
        if still_idle {
            crate::window_manager::close_progress_window(&app);
        }
    });
}

enum StreamOutcome {
    /// The backend has no stream route (older build): use the plain endpoint.
    Unsupported,
    Failed(ScanCallError),
}

async fn stream_scan(
    app: &AppHandle,
    state: &DesktopRuntimeState,
    req: &ScanRequest,
    timeout: Duration,
    snapshot: &mut ScanProgressSnapshot,
) -> Result<ScanReport, StreamOutcome> {
    let url = format!("{}/api/v1/scans/stream", state.backend_base_url());
    let mut resp = state
        .http()
        .post(&url)
        .timeout(timeout)
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .json(req)
        .send()
        .await
        .map_err(|e| {
            state.set_backend_connected(false);
            StreamOutcome::Failed(ScanCallError::Transport(e.to_string()))
        })?;

    state.set_backend_connected(true);
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
    {
        return Err(StreamOutcome::Unsupported);
    }
    if !status.is_success() {
        let detail = resp.text().await.unwrap_or_default();
        return Err(StreamOutcome::Failed(ScanCallError::Http {
            status: status.as_u16(),
            detail,
        }));
    }

    let mut buffer = NdjsonBuffer::default();
    loop {
        let chunk = resp.chunk().await.map_err(|e| {
            StreamOutcome::Failed(ScanCallError::Transport(format!("stream interrupted: {e}")))
        })?;
        let last = chunk.is_none();
        let parsed = match chunk {
            Some(bytes) => buffer.push(&bytes),
            None => buffer.finish().into_iter().collect(),
        };
        for item in parsed {
            let event = item.map_err(|e| StreamOutcome::Failed(ScanCallError::Decode(e)))?;
            snapshot.apply(&event);
            publish(app, snapshot);
            match event {
                ScanProgressEvent::Completed { report } => return Ok(*report),
                ScanProgressEvent::Failed { code, message } => {
                    return Err(StreamOutcome::Failed(failed_event_to_error(code, &message)));
                }
                _ => {}
            }
        }
        if last {
            break;
        }
    }
    Err(StreamOutcome::Failed(ScanCallError::Transport(
        "stream ended before a result".to_owned(),
    )))
}

/// Plain `POST /api/v1/scans` with no progress window. Used for silent background submissions
/// (the user already received a local alert) and as the fallback for older backends.
pub async fn scan_without_progress(
    state: &DesktopRuntimeState,
    req: &ScanRequest,
    timeout: Duration,
) -> Result<ScanReport, ScanCallError> {
    let url = format!("{}/api/v1/scans", state.backend_base_url());
    let resp = state
        .http()
        .post(&url)
        .timeout(timeout)
        .header("X-Entry-Point", "DESKTOP_APP")
        .header("X-Request-Id", Uuid::new_v4().to_string())
        .json(req)
        .send()
        .await
        .map_err(|e| {
            state.set_backend_connected(false);
            ScanCallError::Transport(e.to_string())
        })?;
    state.set_backend_connected(true);
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(ScanCallError::Http { status, detail });
    }
    resp.json::<ScanReport>()
        .await
        .map_err(|e| ScanCallError::Decode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> ScanProgressSnapshot {
        ScanProgressSnapshot::new(ScanChannel::WebUrl, "https://example.org/".to_owned())
    }

    fn state_of(s: &ScanProgressSnapshot, agent: AgentKind) -> StepState {
        s.steps
            .iter()
            .find(|step| step.agent == agent)
            .map(|step| step.state)
            .unwrap_or(StepState::Pending)
    }

    #[test]
    fn snapshot_starts_with_all_four_stages_pending() {
        let s = fresh();
        assert_eq!(s.phase, ProgressPhase::Running);
        assert_eq!(s.steps.len(), 4);
        assert!(s.steps.iter().all(|st| st.state == StepState::Pending));
    }

    #[test]
    fn snapshot_tracks_agent_lifecycle_and_preliminary_risk() {
        let mut s = fresh();
        s.apply(&ScanProgressEvent::AgentStarted {
            agent: AgentKind::Domain,
        });
        assert_eq!(state_of(&s, AgentKind::Domain), StepState::Running);

        s.apply(&ScanProgressEvent::AgentFinished {
            agent: AgentKind::Domain,
            status: AgentRunStatus::Ok,
            score: 94,
            confidence: 0.95,
            latency_ms: 12,
            summary_vi: "giả mạo".to_owned(),
        });
        s.apply(&ScanProgressEvent::AgentFinished {
            agent: AgentKind::ContentChat,
            status: AgentRunStatus::TimedOut,
            score: 0,
            confidence: 0.0,
            latency_ms: 2200,
            summary_vi: "quá hạn".to_owned(),
        });
        s.apply(&ScanProgressEvent::Fused {
            risk_score: 94,
            risk_level: RiskLevel::Critical,
        });

        assert_eq!(state_of(&s, AgentKind::Domain), StepState::Ok);
        assert_eq!(state_of(&s, AgentKind::ContentChat), StepState::TimedOut);
        assert_eq!(state_of(&s, AgentKind::FormVisual), StepState::Pending);
        assert_eq!(s.risk_score, Some(94));
        assert_eq!(s.risk_level, Some(RiskLevel::Critical));
        assert_eq!(s.phase, ProgressPhase::Running);
    }

    #[test]
    fn failed_event_ends_progress_with_the_server_message() {
        let mut s = fresh();
        s.apply(&ScanProgressEvent::Failed {
            code: ApiErrorCode::ServiceUnavailable,
            message: "AI provider failed".to_owned(),
        });
        assert_eq!(s.phase, ProgressPhase::Failed);
        assert_eq!(s.message.as_deref(), Some("AI provider failed"));
    }

    #[test]
    fn ndjson_buffer_reassembles_lines_split_across_chunks_and_utf8_boundaries() {
        let line =
            "{\"type\":\"STARTED\",\"channel\":\"WEB_URL\",\"targetPreview\":\"Thưởng MoMo\"}\n";
        let bytes = line.as_bytes();
        // Cut inside the multi-byte "ư" so a naive String-based splitter would corrupt it.
        let cut = line.find('ư').map_or(10, |i| i + 1);
        let mut buf = NdjsonBuffer::default();
        assert!(buf.push(&bytes[..cut]).is_empty());
        let events = buf.push(&bytes[cut..]);
        assert_eq!(events.len(), 1);
        match &events[0] {
            Ok(ScanProgressEvent::Started { target_preview, .. }) => {
                assert_eq!(target_preview, "Thưởng MoMo");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn ndjson_buffer_handles_multiple_lines_blank_lines_and_missing_final_newline() {
        let mut buf = NdjsonBuffer::default();
        let first = buf.push(
            b"{\"type\":\"AGENT_STARTED\",\"agent\":\"DOMAIN\"}\n\n{\"type\":\"AGENT_STARTED\",\"agent\":\"CONTENT_CHAT\"}",
        );
        assert_eq!(first.len(), 1);
        let tail = buf.finish();
        assert!(matches!(
            tail,
            Some(Ok(ScanProgressEvent::AgentStarted {
                agent: AgentKind::ContentChat
            }))
        ));
        assert!(buf.finish().is_none());
    }

    #[test]
    fn ndjson_buffer_reports_garbage_instead_of_dropping_it() {
        let mut buf = NdjsonBuffer::default();
        let out = buf.push(b"not json\n");
        assert!(matches!(out.as_slice(), [Err(_)]));
    }

    #[test]
    fn failed_scan_stays_visible_and_flagged_scan_hands_off_to_alert() {
        let mut failed = fresh();
        failed.phase = ProgressPhase::Failed;
        assert_eq!(linger_for(&failed), FAILURE_LINGER);

        let mut safe = fresh();
        safe.phase = ProgressPhase::Done;
        safe.risk_level = Some(RiskLevel::Low);
        assert_eq!(linger_for(&safe), SAFE_RESULT_LINGER);

        let mut flagged = fresh();
        flagged.phase = ProgressPhase::Done;
        flagged.risk_level = Some(RiskLevel::Critical);
        assert_eq!(linger_for(&flagged), Duration::ZERO);
    }

    #[test]
    fn user_message_extracts_server_reason_and_never_shows_raw_json() {
        let http = ScanCallError::Http {
            status: 503,
            detail: r#"{"error":{"code":"SERVICE_UNAVAILABLE","message":"AI provider failed"}}"#
                .to_owned(),
        };
        assert_eq!(http.user_message(), "AI provider failed");
        let filtered = ScanCallError::Http {
            status: 503,
            detail: r#"{"error":{"code":"SERVICE_UNAVAILABLE","message":"AI provider failed: provider request failed (retryable=false): bedrock content_filtered (stopReason=content_filtered)"}}"#
                .to_owned(),
        };
        assert_eq!(
            filtered.user_message(),
            "Bộ lọc an toàn AI từ chối phân tích nội dung này."
        );
        assert!(!filtered.user_message().contains('{'));
        let html = ScanCallError::Http {
            status: 502,
            detail: "<html>bad gateway</html>".to_owned(),
        };
        assert!(html.user_message().contains("502"));
        assert!(!html.user_message().contains("<html>"));
    }

    #[test]
    fn failed_stream_event_maps_to_http_error_with_parsable_message() {
        let err = failed_event_to_error(ApiErrorCode::ServiceUnavailable, "AI provider failed");
        let ScanCallError::Http { status, detail } = err else {
            panic!("expected Http error");
        };
        assert_eq!(status, 503);
        let parsed: serde_json::Value = serde_json::from_str(&detail).expect("json detail");
        assert_eq!(parsed["error"]["message"], "AI provider failed");
    }
}
