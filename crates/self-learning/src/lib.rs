#![forbid(unsafe_code)]

//! Hermes-inspired closed self-learning loop for Vergil (`Solve → Distill → Reuse`):
//! - 3-layer memory (`MEMORY.md` / `USER.md` frozen snapshot, `SKILL.md` progressive disclosure, episodic recall)
//! - 4-layer `SkillSecurityGuard` against persistent prompt injection & anti-scam policy bypasses
//! - Configurable `STAGED_APPROVAL` / `AUTO_APPLY_SAFE` / `STRICT_APPROVAL` with immutable revisions & rollback

pub mod config;
pub mod diff;
pub mod distiller;
pub mod error;
pub mod file_store;
pub mod hybrid_store;
pub mod markdown_format;
pub mod matcher;
pub mod models;
pub mod pg_store;
pub mod security_guard;
pub mod seed_skills;
pub mod worker;

pub use config::LearningConfig;
pub use distiller::LearningDistiller;
pub use error::LearningError;
pub use hybrid_store::{memory_key, HybridLearningStore};
pub use markdown_format::SkillRecord;
pub use matcher::{FrozenLearningSnapshot, SkillMatcher};
pub use models::{EpisodeRecord, MemoryRecord, ProposalRecord, RevisionRecord};
pub use security_guard::SkillSecurityGuard;
pub use worker::{LearningEvent, LearningWorker};

use agent_harness::{LearningContextProvider, ProviderManager};
use chrono::Utc;
use shared_contract::{
    validate_skill_slug, EpisodeSearchResponse, FeedbackRequest, FeedbackResponse, FeedbackVerdict,
    FieldViolation, LearningMemoriesResponse, LearningMemoryView, LearningOverviewResponse,
    LearningProposalView, LearningSettings, LearningSkillDetail, LearningSkillSummary,
    LearningTimelineEvent, ManualTeachRequest, ManualTeachResponse, MemoryKind,
    ProposalDecisionRequest, ProposalStatus, RollbackResponse, ScanReport, ScanRequest,
    TriggerReviewResponse, UpdateLearningSettingsRequest, UpdateMemoryRequest, UpdateSkillRequest,
};
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

const WORKER_QUEUE_CAPACITY: usize = 128;

pub struct SelfLearningEngine {
    store: Arc<HybridLearningStore>,
    distiller: Arc<LearningDistiller>,
    worker: Arc<LearningWorker>,
    event_tx: mpsc::Sender<LearningEvent>,
    event_rx: Mutex<Option<mpsc::Receiver<LearningEvent>>>,
}

impl SelfLearningEngine {
    #[must_use]
    pub fn new(
        config: LearningConfig,
        providers: Arc<ProviderManager>,
        db_pool: Option<PgPool>,
    ) -> Self {
        let store = HybridLearningStore::new(config.clone(), db_pool);
        let distiller = Arc::new(LearningDistiller::new(
            config.clone(),
            providers,
            Arc::clone(&store),
        ));
        let worker = Arc::new(LearningWorker::new(
            config,
            Arc::clone(&store),
            Arc::clone(&distiller),
        ));
        let (event_tx, event_rx) = mpsc::channel(WORKER_QUEUE_CAPACITY);

        Self {
            store,
            distiller,
            worker,
            event_tx,
            event_rx: Mutex::new(Some(event_rx)),
        }
    }

    #[must_use]
    pub fn context_provider(&self) -> Arc<dyn LearningContextProvider> {
        self.store.matcher() as Arc<dyn LearningContextProvider>
    }

    #[must_use]
    pub fn store(&self) -> Arc<HybridLearningStore> {
        Arc::clone(&self.store)
    }

    #[must_use]
    pub fn worker(&self) -> Arc<LearningWorker> {
        Arc::clone(&self.worker)
    }

    pub fn hydrate_local_sync(&self) -> Result<(), LearningError> {
        self.store.hydrate_local_sync()
    }

    pub async fn hydrate(&self) -> Result<(), LearningError> {
        self.store.hydrate().await
    }

    pub fn spawn_worker(&self, shutdown_rx: watch::Receiver<bool>) {
        let rx_opt = match self.event_rx.lock() {
            Ok(mut g) => g.take(),
            Err(p) => p.into_inner().take(),
        };
        let Some(rx) = rx_opt else {
            return;
        };
        let worker = Arc::clone(&self.worker);
        tokio::spawn(async move {
            worker.run_loop(rx, shutdown_rx).await;
        });
    }

    pub fn notify_scan_completed(&self, request: &ScanRequest, report: &ScanReport) {
        if !self.store.settings().enabled {
            return;
        }
        let ep = LearningWorker::build_episode_from_scan(request, report);
        let _ = self.event_tx.try_send(LearningEvent::ScanCompleted(ep));
    }

    pub fn notify_feedback_submitted(
        &self,
        scan_id: Uuid,
        feedback_id: Option<Uuid>,
        verdict: FeedbackVerdict,
        note: Option<String>,
        client_id: Option<Uuid>,
        fallback_report: Option<&ScanReport>,
    ) {
        if !self.store.settings().enabled {
            return;
        }
        let fallback_episode = fallback_report.map(|r| EpisodeRecord {
            scan_id: r.scan_id,
            channel: r.channel,
            target_preview: r.target_preview.clone(),
            host: None,
            risk_level: r.risk_level,
            risk_score: r.risk_score,
            specialist_spread: 0,
            signals: r
                .agent_findings
                .iter()
                .flat_map(|f| f.signals.iter().cloned())
                .collect(),
            summary_vi: r.headline_vi.clone(),
            feedback_verdict: Some(verdict),
            feedback_note: note.clone(),
            feedback_client_id: client_id,
            applied_skill_ids: r
                .applied_skills
                .iter()
                .map(|s| s.skill_id.clone())
                .collect(),
            reviewed_at: None,
            created_at: r.created_at,
        });

        let _ = self.event_tx.try_send(LearningEvent::FeedbackSubmitted {
            scan_id,
            feedback_id,
            verdict,
            note,
            client_id,
            fallback_episode,
        });
    }

    #[must_use]
    pub fn has_episode(&self, scan_id: Uuid) -> bool {
        self.store.has_episode(scan_id)
    }

    pub fn record_local_feedback(
        &self,
        req: &FeedbackRequest,
        idempotency_key: &str,
    ) -> Result<(FeedbackResponse, bool), LearningError> {
        self.store.record_local_feedback(req, idempotency_key)
    }

    #[must_use]
    pub fn overview(&self) -> LearningOverviewResponse {
        self.store.overview(self.worker.distill_calls_last_hour())
    }

    pub async fn update_settings(
        &self,
        req: &UpdateLearningSettingsRequest,
    ) -> Result<LearningSettings, LearningError> {
        req.validate().map_err(LearningError::Validation)?;
        let updated = self.store.update_settings(req).await?;
        self.store
            .append_timeline(
                "SETTINGS_UPDATED",
                "Cập nhật cấu hình tự học".to_owned(),
                format!(
                    "enabled={}, approvalMode={:?}, nudgeInterval={}",
                    updated.enabled, updated.approval_mode, updated.nudge_interval_scans
                ),
                None,
                None,
                None,
            )
            .await;
        Ok(updated)
    }

    #[must_use]
    pub fn list_skills(&self) -> Vec<LearningSkillSummary> {
        self.store.list_skills()
    }

    pub fn get_skill(&self, slug: &str) -> Result<LearningSkillDetail, LearningError> {
        self.store.get_skill_detail(slug)
    }

    pub async fn update_skill(
        &self,
        slug: &str,
        req: &UpdateSkillRequest,
    ) -> Result<LearningSkillDetail, LearningError> {
        if !validate_skill_slug(slug) {
            return Err(LearningError::NotFound(slug.to_owned()));
        }
        req.validate().map_err(LearningError::Validation)?;

        let mut skill = self
            .store
            .get_skill_record(slug)
            .ok_or_else(|| LearningError::NotFound(slug.to_owned()))?;

        if let Some(name) = &req.name {
            skill.name = name.trim().to_owned();
        }
        if let Some(desc) = &req.description {
            skill.description = desc.trim().to_owned();
        }
        if let Some(status) = req.status {
            skill.status = status;
        }
        if let Some(agents) = &req.target_agents {
            skill.target_agents = agents.clone();
        }
        if let Some(channels) = &req.channels {
            skill.channels = channels.clone();
        }
        if let Some(kw) = &req.trigger_keywords {
            skill.trigger_keywords = kw.clone();
        }
        if let Some(sigs) = &req.trigger_signals {
            skill.trigger_signals = sigs.clone();
        }
        if let Some(dp) = &req.domain_patterns {
            skill.domain_patterns = dp.clone();
        }
        if let Some(body) = &req.body_md {
            skill.body_md = body.trim().to_owned();
        }

        let scan_text = format!(
            "{}\n{}\n{}\n{}",
            skill.name,
            skill.description,
            skill.trigger_keywords.join(" "),
            skill.body_md
        );
        let sec = SkillSecurityGuard::scan_text(&scan_text, &skill.domain_patterns);
        if !sec.passed {
            let reason = sec.findings.first().map_or_else(
                || "vi phạm kiểm tra bảo mật".to_owned(),
                |f| f.message_vi.clone(),
            );
            return Err(LearningError::SecurityBlocked(reason));
        }

        let rev = self
            .store
            .save_skill_with_revision(skill.clone(), None, "Chỉnh sửa kỹ năng thủ công")
            .await?;
        self.store
            .append_timeline(
                "SKILL_UPDATED",
                format!("Đã cập nhật kỹ năng '{}'", skill.name),
                format!("Phiên bản v{} ({:?}).", rev.version, skill.status),
                Some(skill.skill_id.clone()),
                None,
                Some(rev.revision_id),
            )
            .await;

        self.store.get_skill_detail(slug)
    }

    pub async fn delete_skill(&self, slug: &str) -> Result<bool, LearningError> {
        self.store.delete_skill(slug).await
    }

    #[must_use]
    pub fn get_memories(&self) -> LearningMemoriesResponse {
        self.store.get_memories()
    }

    pub async fn update_memory(
        &self,
        kind: MemoryKind,
        req: &UpdateMemoryRequest,
    ) -> Result<LearningMemoryView, LearningError> {
        req.validate_for_kind(kind)
            .map_err(LearningError::Validation)?;
        let sec = SkillSecurityGuard::scan_text(&req.content_md, &[]);
        if !sec.passed {
            let reason = sec.findings.first().map_or_else(
                || "vi phạm kiểm tra bảo mật".to_owned(),
                |f| f.message_vi.clone(),
            );
            return Err(LearningError::SecurityBlocked(reason));
        }

        let (view, rev) = self
            .store
            .save_memory_with_revision(
                kind,
                req.content_md.trim().to_owned(),
                None,
                "Chỉnh sửa bộ nhớ thủ công",
            )
            .await?;
        self.store
            .append_timeline(
                "MEMORY_UPDATED",
                format!("Đã cập nhật {}", memory_key(kind)),
                format!("Phiên bản v{} ({} ký tự).", view.version, view.char_count),
                Some(memory_key(kind).to_owned()),
                None,
                Some(rev.revision_id),
            )
            .await;
        Ok(view)
    }

    #[must_use]
    pub fn list_proposals(&self, status: Option<ProposalStatus>) -> Vec<LearningProposalView> {
        self.store
            .list_proposals(status)
            .into_iter()
            .map(|p| p.to_view())
            .collect()
    }

    pub async fn approve_proposal(
        &self,
        proposal_id: Uuid,
        req: &ProposalDecisionRequest,
    ) -> Result<LearningProposalView, LearningError> {
        req.validate().map_err(LearningError::Validation)?;
        let prop = self
            .store
            .get_proposal(proposal_id)
            .ok_or_else(|| LearningError::NotFound(proposal_id.to_string()))?;

        if !prop.security_report.passed || prop.status == ProposalStatus::BlockedSecurity {
            return Err(LearningError::SecurityBlocked(
                "Đề xuất đã bị SkillSecurityGuard chặn và không thể kích hoạt.".to_owned(),
            ));
        }
        if prop.status != ProposalStatus::PendingReview {
            return Err(LearningError::InvalidState(format!(
                "proposal is already in state {:?}",
                prop.status
            )));
        }

        let updated = self
            .store
            .apply_proposal_record(prop, ProposalStatus::Approved, req.reason.clone())
            .await?;
        Ok(updated.to_view())
    }

    pub async fn reject_proposal(
        &self,
        proposal_id: Uuid,
        req: &ProposalDecisionRequest,
    ) -> Result<LearningProposalView, LearningError> {
        req.validate().map_err(LearningError::Validation)?;
        let mut prop = self
            .store
            .get_proposal(proposal_id)
            .ok_or_else(|| LearningError::NotFound(proposal_id.to_string()))?;

        if prop.status != ProposalStatus::PendingReview {
            return Err(LearningError::InvalidState(format!(
                "proposal is already in state {:?}",
                prop.status
            )));
        }

        prop.status = ProposalStatus::Rejected;
        prop.decision_reason = req.reason.clone();
        prop.decided_at = Some(Utc::now());
        self.store.save_proposal(prop.clone()).await?;
        self.store
            .append_timeline(
                "PROPOSAL_REJECTED",
                format!("Đã từ chối: {}", prop.title_vi),
                req.reason
                    .clone()
                    .unwrap_or_else(|| "Người dùng từ chối áp dụng đề xuất này.".to_owned()),
                Some(prop.target_key.clone()),
                Some(prop.proposal_id),
                None,
            )
            .await;
        Ok(prop.to_view())
    }

    pub async fn rollback_revision(
        &self,
        revision_id: Uuid,
    ) -> Result<RollbackResponse, LearningError> {
        self.store.rollback_revision(revision_id).await
    }

    pub async fn teach_manual(
        &self,
        req: &ManualTeachRequest,
    ) -> Result<ManualTeachResponse, LearningError> {
        req.validate().map_err(LearningError::Validation)?;

        let pre_check_text = format!(
            "{}\n{}\n{}",
            req.title,
            req.lesson,
            req.sample_text.as_deref().unwrap_or("")
        );
        let pre_sec = SkillSecurityGuard::scan_text(&pre_check_text, &[]);
        if !pre_sec.passed {
            let msg = pre_sec.findings.first().map_or_else(
                || "vi phạm kiểm tra bảo mật".to_owned(),
                |f| f.message_vi.clone(),
            );
            return Err(LearningError::SecurityBlocked(msg));
        }

        self.worker.try_reserve_manual_budget()?;
        let proposals = self.distiller.distill_from_manual_teach(req).await?;
        let views: Vec<LearningProposalView> =
            proposals.iter().map(ProposalRecord::to_view).collect();
        let summary_vi = if views.is_empty() {
            "AI đánh giá bài học này chưa cần tạo kỹ năng mới (đã có tri thức tương đương)."
                .to_owned()
        } else {
            format!("Đã chưng cất {} đề xuất từ bài học của bạn.", views.len())
        };
        Ok(ManualTeachResponse {
            proposals: views,
            summary_vi,
        })
    }

    pub async fn trigger_review_now(&self) -> Result<TriggerReviewResponse, LearningError> {
        let (reviewed, proposals) = self.worker.run_manual_review_now().await?;
        let views: Vec<LearningProposalView> =
            proposals.iter().map(ProposalRecord::to_view).collect();
        let created = u32::try_from(views.len()).unwrap_or(u32::MAX);
        let message_vi = if reviewed == 0 {
            "Chưa có lượt quét mới đáng chú ý cần rà soát thêm.".to_owned()
        } else if created == 0 {
            format!("Đã rà soát {reviewed} lượt quét gần đây; chưa có mẫu mới cần đề xuất.")
        } else {
            format!("Đã rà soát {reviewed} lượt quét và tạo {created} đề xuất mới.")
        };
        Ok(TriggerReviewResponse {
            reviewed_episodes: reviewed,
            created_proposals: created,
            proposals: views,
            message_vi,
        })
    }

    #[must_use]
    pub fn list_timeline(&self, limit: usize) -> Vec<LearningTimelineEvent> {
        self.store.list_timeline(limit.clamp(1, 200))
    }

    pub async fn search_episodes(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<EpisodeSearchResponse, LearningError> {
        if query.chars().count() > 200 {
            return Err(LearningError::Validation(vec![FieldViolation::new(
                "q",
                "MAX_LENGTH_EXCEEDED",
                "search query must not exceed 200 characters",
            )]));
        }
        let eps = self
            .store
            .search_episodes(query, limit.clamp(1, 50))
            .await?;
        Ok(EpisodeSearchResponse {
            query: query.to_owned(),
            hits: eps.iter().map(EpisodeRecord::to_hit).collect(),
        })
    }
}
