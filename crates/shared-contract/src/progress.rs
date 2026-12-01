use crate::error::ApiErrorCode;
use crate::types::{AgentKind, RiskLevel, ScanChannel, ScanReport};
use serde::{Deserialize, Serialize};

/// Outcome of a single pipeline stage, as shown to the user while a scan runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AgentRunStatus {
    /// The agent produced a finding.
    Ok,
    /// The agent errored. Its verdict is missing from the report.
    Failed,
    /// The agent exceeded its time budget. Its verdict is missing from the report.
    TimedOut,
    /// The stage was intentionally not run (for example the explainer on a clearly safe scan).
    Skipped,
}

/// One line of the `POST /api/v1/scans/stream` NDJSON response. Events arrive in order and the
/// stream always ends with exactly one `COMPLETED` or `FAILED` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
pub enum ScanProgressEvent {
    Started {
        channel: ScanChannel,
        target_preview: String,
    },
    AgentStarted {
        agent: AgentKind,
    },
    AgentFinished {
        agent: AgentKind,
        status: AgentRunStatus,
        score: u8,
        confidence: f64,
        latency_ms: u32,
        summary_vi: String,
    },
    /// Preliminary verdict computed from the specialists, before the explainer finishes.
    Fused {
        risk_score: u8,
        risk_level: RiskLevel,
    },
    Completed {
        report: Box<ScanReport>,
    },
    Failed {
        code: ApiErrorCode,
        message: String,
    },
}

impl ScanProgressEvent {
    /// `true` for the two events that end the stream.
    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed { .. } | Self::Failed { .. })
    }
}
