use crate::markdown_format::SkillRecord;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use shared_contract::{
    AgentKind, EpisodeSearchHit, FeedbackVerdict, LearningProposalView, LearningRevisionView,
    LearningTriggerSource, MemoryKind, ProposalImpact, ProposalKind, ProposalStatus,
    RevisionTargetKind, RiskLevel, ScanChannel, SecurityScanReport, SkillScope,
    MAX_GLOBAL_MEMORY_CHARS, MAX_USER_PROFILE_CHARS,
};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryRecord {
    pub kind: MemoryKind,
    pub content_md: String,
    pub version: u32,
    pub updated_at: DateTime<Utc>,
}

impl MemoryRecord {
    #[must_use]
    pub fn char_limit(&self) -> usize {
        match self.kind {
            MemoryKind::GlobalMemory => MAX_GLOBAL_MEMORY_CHARS,
            MemoryKind::UserProfile => MAX_USER_PROFILE_CHARS,
        }
    }

    #[must_use]
    pub fn to_view(
        &self,
        revisions: Vec<LearningRevisionView>,
    ) -> shared_contract::LearningMemoryView {
        let char_count = u32::try_from(self.content_md.chars().count()).unwrap_or(u32::MAX);
        let char_limit = u32::try_from(self.char_limit()).unwrap_or(u32::MAX);
        shared_contract::LearningMemoryView {
            kind: self.kind,
            content_md: self.content_md.clone(),
            char_count,
            char_limit,
            version: self.version,
            updated_at: self.updated_at,
            revisions,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeRecord {
    pub scan_id: Uuid,
    pub channel: ScanChannel,
    pub target_preview: String,
    #[serde(default)]
    pub host: Option<String>,
    pub risk_level: RiskLevel,
    pub risk_score: u8,
    #[serde(default)]
    pub specialist_spread: u8,
    #[serde(default)]
    pub signals: Vec<String>,
    pub summary_vi: String,
    #[serde(default)]
    pub feedback_verdict: Option<FeedbackVerdict>,
    #[serde(default)]
    pub feedback_note: Option<String>,
    #[serde(default)]
    pub feedback_client_id: Option<Uuid>,
    #[serde(default)]
    pub applied_skill_ids: Vec<String>,
    #[serde(default)]
    pub reviewed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl EpisodeRecord {
    #[must_use]
    pub fn to_hit(&self) -> EpisodeSearchHit {
        EpisodeSearchHit {
            scan_id: self.scan_id,
            channel: self.channel,
            target_preview: self.target_preview.clone(),
            risk_level: self.risk_level,
            risk_score: self.risk_score,
            signals: self.signals.clone(),
            summary_vi: self.summary_vi.clone(),
            feedback_verdict: self.feedback_verdict,
            feedback_note: self.feedback_note.clone(),
            applied_skill_ids: self.applied_skill_ids.clone(),
            created_at: self.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedSkillPayload {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub target_agents: Vec<AgentKind>,
    #[serde(default)]
    pub channels: Vec<ScanChannel>,
    #[serde(default)]
    pub trigger_keywords: Vec<String>,
    #[serde(default)]
    pub trigger_signals: Vec<String>,
    #[serde(default)]
    pub domain_patterns: Vec<String>,
    pub body_md: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedMemoryPayload {
    pub kind: MemoryKind,
    pub content_md: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProposedPayload {
    Skill(ProposedSkillPayload),
    DeprecateSkill { skill_id: String },
    Memory(ProposedMemoryPayload),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalRecord {
    pub proposal_id: Uuid,
    pub trigger_source: LearningTriggerSource,
    pub kind: ProposalKind,
    pub status: ProposalStatus,
    pub impact_level: ProposalImpact,
    pub scope: SkillScope,
    pub target_key: String,
    pub title_vi: String,
    pub rationale_vi: String,
    pub before_content: String,
    pub after_content: String,
    pub diff_preview: String,
    pub proposed_payload: ProposedPayload,
    pub security_report: SecurityScanReport,
    #[serde(default)]
    pub source_scan_id: Option<Uuid>,
    #[serde(default)]
    pub source_feedback_id: Option<Uuid>,
    #[serde(default)]
    pub applied_revision_id: Option<Uuid>,
    #[serde(default)]
    pub decision_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub decided_at: Option<DateTime<Utc>>,
}

impl ProposalRecord {
    #[must_use]
    pub fn to_view(&self) -> LearningProposalView {
        LearningProposalView {
            proposal_id: self.proposal_id,
            trigger_source: self.trigger_source,
            kind: self.kind,
            status: self.status,
            impact_level: self.impact_level,
            scope: self.scope,
            target_key: self.target_key.clone(),
            title_vi: self.title_vi.clone(),
            rationale_vi: self.rationale_vi.clone(),
            diff_preview: self.diff_preview.clone(),
            security_report: self.security_report.clone(),
            source_scan_id: self.source_scan_id,
            source_feedback_id: self.source_feedback_id,
            applied_revision_id: self.applied_revision_id,
            decision_reason: self.decision_reason.clone(),
            created_at: self.created_at,
            decided_at: self.decided_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RevisionSnapshot {
    Skill(Box<SkillRecord>),
    Memory(MemoryRecord),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionRecord {
    pub revision_id: Uuid,
    pub target_kind: RevisionTargetKind,
    pub target_key: String,
    pub version: u32,
    #[serde(default)]
    pub proposal_id: Option<Uuid>,
    pub summary_vi: String,
    #[serde(default)]
    pub before_snapshot: Option<RevisionSnapshot>,
    pub after_snapshot: RevisionSnapshot,
    pub created_at: DateTime<Utc>,
}

impl RevisionRecord {
    #[must_use]
    pub fn to_view(&self) -> LearningRevisionView {
        LearningRevisionView {
            revision_id: self.revision_id,
            target_kind: self.target_kind,
            target_key: self.target_key.clone(),
            version: self.version,
            proposal_id: self.proposal_id,
            summary_vi: self.summary_vi.clone(),
            created_at: self.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalFeedbackReceipt {
    pub idempotency_key: String,
    pub feedback_id: Uuid,
    pub scan_id: Uuid,
    pub verdict: FeedbackVerdict,
    #[serde(default)]
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}
