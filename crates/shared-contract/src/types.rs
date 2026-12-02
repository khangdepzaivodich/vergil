use crate::learning::AppliedSkillRef;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const SCHEMA_VERSION: &str = "1.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RecommendedAction {
    Allow,
    ToastWarn,
    OverlayBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScanChannel {
    WebUrl,
    ChatText,
    ChatImage,
    FileDownload,
    RemoteAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AgentKind {
    Domain,
    ContentChat,
    FormVisual,
    Explainer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EntryPoint {
    DesktopApp,
    WebDemo,
    ApiClient,
    Cli,
}

impl EntryPoint {
    #[must_use]
    pub fn parse_header(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "DESKTOP_APP" | "DESKTOP" => Some(Self::DesktopApp),
            "WEB_DEMO" | "WEB" => Some(Self::WebDemo),
            "API_CLIENT" | "API" => Some(Self::ApiClient),
            "CLI" => Some(Self::Cli),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DesktopApp => "DESKTOP_APP",
            Self::WebDemo => "WEB_DEMO",
            Self::ApiClient => "API_CLIENT",
            Self::Cli => "CLI",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FeedbackVerdict {
    TruePositive,
    FalsePositive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ThreatListKind {
    Blacklist,
    Whitelist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ThreatIndicatorType {
    Domain,
    Url,
    FileHash,
    PhoneOrAccount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DbStatus {
    Connected,
    Disconnected,
    NotConfigured,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScanInput {
    #[serde(rename_all = "camelCase")]
    Url {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page_title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        html_snippet: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extracted_text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screenshot_base64: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        active_remote_tools: Vec<String>,
    },
    #[serde(rename_all = "camelCase")]
    Chat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        extracted_urls: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image_base64: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_app: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    File {
        file_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        extracted_urls: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extracted_pdf_text: Option<String>,
        is_double_extension: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<Uuid>,
    pub channel: ScanChannel,
    pub input: ScanInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_latency_ms: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFinding {
    pub agent: AgentKind,
    pub score: u8,
    pub confidence: f64,
    #[serde(default)]
    pub signals: Vec<String>,
    pub summary_vi: String,
    pub latency_ms: u32,
    #[serde(default)]
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyQuestion {
    pub question_vi: String,
    pub safe_answer_hint_vi: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub schema_version: String,
    pub scan_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub channel: ScanChannel,
    pub target_preview: String,
    pub risk_level: RiskLevel,
    pub risk_score: u8,
    pub recommended_action: RecommendedAction,
    pub headline_vi: String,
    pub explanation_vi: String,
    pub reasons_vi: Vec<String>,
    pub verify_questions: Vec<VerifyQuestion>,
    pub agent_findings: Vec<AgentFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied_skills: Vec<AppliedSkillRef>,
    pub total_latency_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackRequest {
    pub scan_id: Uuid,
    pub verdict: FeedbackVerdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackResponse {
    pub feedback_id: Uuid,
    pub scan_id: Uuid,
    pub verdict: FeedbackVerdict,
    pub created_at: DateTime<Utc>,
    pub replayed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreatEntry {
    pub threat_id: Uuid,
    pub list_kind: ThreatListKind,
    pub indicator_type: ThreatIndicatorType,
    pub indicator_value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_vi: Option<String>,
    pub confidence: f64,
    pub updated_at: DateTime<Utc>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginationQuery {
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub page_size: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginationMeta {
    pub page: u32,
    pub page_size: u32,
    pub total_items: u64,
    pub total_pages: u32,
}

impl PaginationMeta {
    #[must_use]
    pub fn from_totals(page: u32, page_size: u32, total_items: u64) -> Self {
        let total_pages = if total_items == 0 || page_size == 0 {
            0
        } else {
            let pages = total_items.div_ceil(u64::from(page_size));
            u32::try_from(pages).unwrap_or(u32::MAX)
        };
        Self {
            page,
            page_size,
            total_items,
            total_pages,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedResult<T> {
    pub data: Vec<T>,
    pub pagination: PaginationMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanHistoryQuery {
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub page_size: Option<u32>,
    #[serde(default)]
    pub channel: Option<ScanChannel>,
    #[serde(default)]
    pub risk_level: Option<RiskLevel>,
    #[serde(default)]
    pub client_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreatSyncQuery {
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub page_size: Option<u32>,
    #[serde(default)]
    pub list_kind: Option<ThreatListKind>,
    #[serde(default)]
    pub updated_after: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivenessResponse {
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadinessResponse {
    pub status: String,
    pub db_status: DbStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub schema_version: String,
    pub status: String,
    pub service: String,
    pub version: String,
    pub db_status: DbStatus,
    pub active_llm_backend: String,
    pub uptime_seconds: u64,
}
