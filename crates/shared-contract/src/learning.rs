use crate::error::FieldViolation;
use crate::types::{FeedbackVerdict, RiskLevel, ScanChannel};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_GLOBAL_MEMORY_CHARS: usize = 2400;
pub const MAX_USER_PROFILE_CHARS: usize = 1400;
pub const MAX_SKILL_BODY_CHARS: usize = 3000;
pub const MAX_TEACH_LESSON_CHARS: usize = 2000;
pub const MAX_SKILL_NAME_CHARS: usize = 120;
pub const MAX_SKILL_DESC_CHARS: usize = 300;

/// Validates a skill slug (`^[a-z0-9][a-z0-9-]{1,62}$`) to guarantee safe,
/// traversal-free directory names under `skills/<slug>/SKILL.md`.
#[must_use]
pub fn validate_skill_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    if bytes.len() < 2 || bytes.len() > 63 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LearningApprovalMode {
    #[default]
    StagedApproval,
    AutoApplySafe,
    StrictApproval,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LearningStorageMode {
    HybridPostgresAndFiles,
    LocalFilesOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SkillScope {
    #[default]
    Global,
    Personal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SkillOrigin {
    Seed,
    LearnedFeedback,
    LearnedReview,
    ManualTeach,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SkillStatus {
    #[default]
    Active,
    Disabled,
    Deprecated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MemoryKind {
    GlobalMemory,
    UserProfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProposalKind {
    CreateSkill,
    PatchSkill,
    DeprecateSkill,
    UpsertMemory,
    PruneMemory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProposalStatus {
    PendingReview,
    AutoApplied,
    Approved,
    Rejected,
    BlockedSecurity,
    RolledBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProposalImpact {
    Low,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LearningTriggerSource {
    Feedback,
    PeriodicReview,
    ManualTeach,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SecurityRiskGrade {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TeachTargetKind {
    #[default]
    Auto,
    Skill,
    GlobalMemory,
    UserProfile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RevisionTargetKind {
    Skill,
    Memory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedSkillRef {
    pub skill_id: String,
    pub name: String,
    pub version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningSettings {
    pub enabled: bool,
    pub approval_mode: LearningApprovalMode,
    pub nudge_interval_scans: u32,
    pub max_distill_calls_per_hour: u32,
    pub inject_episodic_precedent: bool,
}

impl Default for LearningSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            approval_mode: LearningApprovalMode::StagedApproval,
            nudge_interval_scans: 5,
            max_distill_calls_per_hour: 30,
            inject_episodic_precedent: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLearningSettingsRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub approval_mode: Option<LearningApprovalMode>,
    #[serde(default)]
    pub nudge_interval_scans: Option<u32>,
    #[serde(default)]
    pub max_distill_calls_per_hour: Option<u32>,
    #[serde(default)]
    pub inject_episodic_precedent: Option<bool>,
}

impl UpdateLearningSettingsRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        if let Some(n) = self.nudge_interval_scans {
            if !(1..=100).contains(&n) {
                violations.push(FieldViolation::new(
                    "nudgeIntervalScans",
                    "OUT_OF_RANGE",
                    "nudgeIntervalScans must be between 1 and 100",
                ));
            }
        }
        if let Some(m) = self.max_distill_calls_per_hour {
            if !(1..=200).contains(&m) {
                violations.push(FieldViolation::new(
                    "maxDistillCallsPerHour",
                    "OUT_OF_RANGE",
                    "maxDistillCallsPerHour must be between 1 and 200",
                ));
            }
        }
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningOverviewResponse {
    pub storage_mode: LearningStorageMode,
    pub learning_dir: String,
    pub settings: LearningSettings,
    pub active_skills: u32,
    pub total_skills: u32,
    pub pending_proposals: u32,
    pub blocked_proposals: u32,
    pub total_episodes: u64,
    pub total_skill_hits: u64,
    pub global_memory_chars: u32,
    pub global_memory_limit: u32,
    pub user_profile_chars: u32,
    pub user_profile_limit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_review_at: Option<DateTime<Utc>>,
    pub distill_calls_last_hour: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningSkillSummary {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub target_agents: Vec<crate::types::AgentKind>,
    #[serde(default)]
    pub channels: Vec<ScanChannel>,
    #[serde(default)]
    pub trigger_keywords: Vec<String>,
    #[serde(default)]
    pub trigger_signals: Vec<String>,
    #[serde(default)]
    pub domain_patterns: Vec<String>,
    pub scope: SkillScope,
    pub origin: SkillOrigin,
    pub status: SkillStatus,
    pub version: u32,
    pub confidence: f64,
    pub hit_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_hit_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningRevisionView {
    pub revision_id: Uuid,
    pub target_kind: RevisionTargetKind,
    pub target_key: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<Uuid>,
    pub summary_vi: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningSkillDetail {
    pub summary: LearningSkillSummary,
    pub body_md: String,
    #[serde(default)]
    pub revisions: Vec<LearningRevisionView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSkillRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: Option<SkillStatus>,
    #[serde(default)]
    pub target_agents: Option<Vec<crate::types::AgentKind>>,
    #[serde(default)]
    pub channels: Option<Vec<ScanChannel>>,
    #[serde(default)]
    pub trigger_keywords: Option<Vec<String>>,
    #[serde(default)]
    pub trigger_signals: Option<Vec<String>>,
    #[serde(default)]
    pub domain_patterns: Option<Vec<String>>,
    #[serde(default)]
    pub body_md: Option<String>,
}

impl UpdateSkillRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        if let Some(name) = &self.name {
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_SKILL_NAME_CHARS {
                violations.push(FieldViolation::new(
                    "name",
                    "INVALID_LENGTH",
                    format!("name must be 1..={MAX_SKILL_NAME_CHARS} characters"),
                ));
            }
        }
        if let Some(desc) = &self.description {
            let trimmed = desc.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_SKILL_DESC_CHARS {
                violations.push(FieldViolation::new(
                    "description",
                    "INVALID_LENGTH",
                    format!("description must be 1..={MAX_SKILL_DESC_CHARS} characters"),
                ));
            }
        }
        if let Some(body) = &self.body_md {
            let trimmed = body.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_SKILL_BODY_CHARS {
                violations.push(FieldViolation::new(
                    "bodyMd",
                    "INVALID_LENGTH",
                    format!("bodyMd must be 1..={MAX_SKILL_BODY_CHARS} characters"),
                ));
            }
        }
        if let Some(kw) = &self.trigger_keywords {
            if kw.len() > 24 {
                violations.push(FieldViolation::new(
                    "triggerKeywords",
                    "MAX_ITEMS_EXCEEDED",
                    "triggerKeywords must not exceed 24 items",
                ));
            }
        }
        if let Some(dp) = &self.domain_patterns {
            if dp.len() > 24 {
                violations.push(FieldViolation::new(
                    "domainPatterns",
                    "MAX_ITEMS_EXCEEDED",
                    "domainPatterns must not exceed 24 items",
                ));
            }
        }
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningMemoryView {
    pub kind: MemoryKind,
    pub content_md: String,
    pub char_count: u32,
    pub char_limit: u32,
    pub version: u32,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub revisions: Vec<LearningRevisionView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningMemoriesResponse {
    pub global_memory: LearningMemoryView,
    pub user_profile: LearningMemoryView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMemoryRequest {
    pub content_md: String,
}

impl UpdateMemoryRequest {
    pub fn validate_for_kind(&self, kind: MemoryKind) -> Result<(), Vec<FieldViolation>> {
        let limit = match kind {
            MemoryKind::GlobalMemory => MAX_GLOBAL_MEMORY_CHARS,
            MemoryKind::UserProfile => MAX_USER_PROFILE_CHARS,
        };
        if self.content_md.chars().count() > limit {
            return Err(vec![FieldViolation::new(
                "contentMd",
                "MAX_LENGTH_EXCEEDED",
                format!("contentMd must not exceed {limit} characters"),
            )]);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityScanFinding {
    pub code: String,
    pub severity: SecurityRiskGrade,
    pub message_vi: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityScanReport {
    pub passed: bool,
    pub risk_grade: SecurityRiskGrade,
    #[serde(default)]
    pub findings: Vec<SecurityScanFinding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningProposalView {
    pub proposal_id: Uuid,
    pub trigger_source: LearningTriggerSource,
    pub kind: ProposalKind,
    pub status: ProposalStatus,
    pub impact_level: ProposalImpact,
    pub scope: SkillScope,
    pub target_key: String,
    pub title_vi: String,
    pub rationale_vi: String,
    pub diff_preview: String,
    pub security_report: SecurityScanReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_scan_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_feedback_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_revision_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalDecisionRequest {
    #[serde(default)]
    pub reason: Option<String>,
}

impl ProposalDecisionRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        if let Some(reason) = &self.reason {
            if reason.chars().count() > 500 {
                return Err(vec![FieldViolation::new(
                    "reason",
                    "MAX_LENGTH_EXCEEDED",
                    "reason must not exceed 500 characters",
                )]);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackResponse {
    pub revision_id: Uuid,
    pub target_kind: RevisionTargetKind,
    pub target_key: String,
    pub restored_version: u32,
    pub message_vi: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualTeachRequest {
    pub title: String,
    pub lesson: String,
    #[serde(default)]
    pub channel: Option<ScanChannel>,
    #[serde(default)]
    pub sample_text: Option<String>,
    #[serde(default)]
    pub target_kind: Option<TeachTargetKind>,
}

impl ManualTeachRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        let title_trimmed = self.title.trim();
        if title_trimmed.is_empty() || title_trimmed.chars().count() > 140 {
            violations.push(FieldViolation::new(
                "title",
                "INVALID_LENGTH",
                "title must be 1..=140 characters",
            ));
        }
        let lesson_trimmed = self.lesson.trim();
        if lesson_trimmed.is_empty() || lesson_trimmed.chars().count() > MAX_TEACH_LESSON_CHARS {
            violations.push(FieldViolation::new(
                "lesson",
                "INVALID_LENGTH",
                format!("lesson must be 1..={MAX_TEACH_LESSON_CHARS} characters"),
            ));
        }
        if let Some(sample) = &self.sample_text {
            if sample.chars().count() > 4000 {
                violations.push(FieldViolation::new(
                    "sampleText",
                    "MAX_LENGTH_EXCEEDED",
                    "sampleText must not exceed 4000 characters",
                ));
            }
        }
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualTeachResponse {
    pub proposals: Vec<LearningProposalView>,
    pub summary_vi: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerReviewResponse {
    pub reviewed_episodes: u32,
    pub created_proposals: u32,
    pub proposals: Vec<LearningProposalView>,
    pub message_vi: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearningTimelineEvent {
    pub event_id: Uuid,
    pub event_type: String,
    pub title_vi: String,
    pub detail_vi: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeSearchHit {
    pub scan_id: Uuid,
    pub channel: ScanChannel,
    pub target_preview: String,
    pub risk_level: RiskLevel,
    pub risk_score: u8,
    #[serde(default)]
    pub signals: Vec<String>,
    pub summary_vi: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_verdict: Option<FeedbackVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_note: Option<String>,
    #[serde(default)]
    pub applied_skill_ids: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeSearchResponse {
    pub query: String,
    pub hits: Vec<EpisodeSearchHit>,
}
