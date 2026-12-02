#![forbid(unsafe_code)]

//! Shared domain types, API/IPC contracts, boundary validation, SSRF guards,
//! and PII redaction helpers shared across Vergil backend crates and Tauri desktop.

pub mod error;
pub mod ipc;
pub mod learning;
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
pub use learning::{
    validate_skill_slug, AppliedSkillRef, EpisodeSearchHit, EpisodeSearchResponse,
    LearningApprovalMode, LearningMemoriesResponse, LearningMemoryView, LearningOverviewResponse,
    LearningProposalView, LearningRevisionView, LearningSettings, LearningSkillDetail,
    LearningSkillSummary, LearningStorageMode, LearningTimelineEvent, LearningTriggerSource,
    ManualTeachRequest, ManualTeachResponse, MemoryKind, ProposalDecisionRequest, ProposalImpact,
    ProposalKind, ProposalStatus, RevisionTargetKind, RollbackResponse, SecurityRiskGrade,
    SecurityScanFinding, SecurityScanReport, SkillOrigin, SkillScope, SkillStatus, TeachTargetKind,
    TriggerReviewResponse, UpdateLearningSettingsRequest, UpdateMemoryRequest, UpdateSkillRequest,
    MAX_GLOBAL_MEMORY_CHARS, MAX_SKILL_BODY_CHARS, MAX_SKILL_DESC_CHARS, MAX_SKILL_NAME_CHARS,
    MAX_TEACH_LESSON_CHARS, MAX_USER_PROFILE_CHARS,
};
pub use progress::{AgentRunStatus, ScanProgressEvent};
pub use provider_config::{
    mask_api_key_hint, ApiFormatDto, CliAuthStatus, CliHarnessStatus, CliLoginRequest,
    CliLoginResponse, ConnectCliProviderRequest, ConnectCliProviderResponse, LayaModeDto,
    LayaTriageSettingsUpdate, LayaTriageSettingsView, ListProviderModelsRequest,
    ListProviderModelsResponse, OpenAiCompatSettingsUpdate, OpenAiCompatSettingsView,
    ProviderKindDto, ProviderModelOption, ProviderSettingsResponse, TestProviderRequest,
    TestProviderResponse, UpdateProviderSettingsRequest,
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
