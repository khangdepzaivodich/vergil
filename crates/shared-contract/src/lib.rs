#![forbid(unsafe_code)]

//! Shared domain types, API/IPC contracts, boundary validation, SSRF guards,
//! and PII redaction helpers shared across Vergil backend crates and Tauri desktop.

pub mod error;
pub mod ipc;
pub mod progress;
pub mod provider_config;
pub mod redaction;
pub mod triage;
pub mod types;
pub mod validation;

pub use error::{ApiError, ApiErrorBody, ApiErrorCode, FieldViolation};
pub use ipc::{
    ActiveBrowserSnapshot, AlertUserAction, BrowserActivityEvent, DesktopIpcState, MonthlyStats,
    ProtectionMode, ProtectionStatus, ScanStartedEvent,
};
pub use progress::{AgentRunStatus, ScanProgressEvent};
pub use provider_config::{
    mask_api_key_hint, CliAuthStatus, CliHarnessStatus, CliLoginRequest, CliLoginResponse,
    ConnectCliProviderRequest, ConnectCliProviderResponse, LayaModeDto, LayaTriageSettingsUpdate,
    LayaTriageSettingsView, OpenAiCompatSettingsUpdate, OpenAiCompatSettingsView, ProviderKindDto,
    ProviderSettingsResponse, TestProviderRequest, TestProviderResponse,
    UpdateProviderSettingsRequest,
};
pub use redaction::{build_safe_preview, redact_sensitive_text, redact_url_for_preview};
pub use triage::{
    ChatTriageRequest, TestLayaResponse, TriageDecision, TriageRequest, TriageResponse,
    TriageSource, MAX_BROWSER_NAME_LEN, MAX_CHAT_TRIAGE_TEXT_LEN, MAX_PAGE_EXCERPT_LEN,
    MAX_WINDOW_TITLE_LEN,
};
pub use types::{
    AgentFinding, AgentKind, DbStatus, EntryPoint, FeedbackRequest, FeedbackResponse,
    FeedbackVerdict, HealthResponse, LivenessResponse, PaginatedResult, PaginationMeta,
    PaginationQuery, ReadinessResponse, RecommendedAction, RiskLevel, ScanChannel,
    ScanHistoryQuery, ScanInput, ScanReport, ScanRequest, ThreatEntry, ThreatIndicatorType,
    ThreatListKind, ThreatSyncQuery, VerifyQuestion, SCHEMA_VERSION,
};
pub use validation::{
    is_private_or_reserved_ip, validate_http_url, validate_public_http_url, DEFAULT_PAGE_SIZE,
    MAX_BASE64_LEN, MAX_EXTRACTED_URLS, MAX_HTML_SNIPPET_LEN, MAX_NOTE_LEN, MAX_PAGE_SIZE,
    MAX_TEXT_LEN, MAX_URL_LEN,
};
