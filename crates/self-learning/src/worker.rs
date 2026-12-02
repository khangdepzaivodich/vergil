use crate::config::LearningConfig;
use crate::distiller::LearningDistiller;
use crate::error::LearningError;
use crate::hybrid_store::HybridLearningStore;
use crate::models::{EpisodeRecord, ProposalRecord};
use chrono::Utc;
use shared_contract::{FeedbackVerdict, RiskLevel};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch, Semaphore};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum LearningEvent {
    ScanCompleted(EpisodeRecord),
    FeedbackSubmitted {
        scan_id: Uuid,
        feedback_id: Option<Uuid>,
        verdict: FeedbackVerdict,
        note: Option<String>,
        client_id: Option<Uuid>,
        fallback_episode: Option<EpisodeRecord>,
    },
    ManualReviewRequested,
}

#[derive(Debug, Default)]
struct BudgetGuard {
    last_background_distill: Option<Instant>,
    hourly_calls: VecDeque<Instant>,
    notable_since_nudge: u32,
}

impl BudgetGuard {
    fn prune_hour(&mut self, now: Instant) {
        while let Some(&front) = self.hourly_calls.front() {
            if now.duration_since(front) >= Duration::from_secs(3600) {
                self.hourly_calls.pop_front();
            } else {
                break;
            }
        }
    }

    fn calls_last_hour(&mut self) -> u32 {
        self.prune_hour(Instant::now());
        u32::try_from(self.hourly_calls.len()).unwrap_or(u32::MAX)
    }

    fn try_reserve_call(&mut self, max_per_hour: u32, min_interval: Option<Duration>) -> bool {
        let now = Instant::now();
        self.prune_hour(now);
        if self.hourly_calls.len() >= max_per_hour as usize {
            return false;
        }
        if let Some(interval) = min_interval {
            if let Some(last) = self.last_background_distill {
                if now.duration_since(last) < interval {
                    return false;
                }
            }
            self.last_background_distill = Some(now);
        }
        self.hourly_calls.push_back(now);
        true
    }
}

/// Asynchronous closed-loop background worker (`Semaphore(1)`, bounded channel,
/// cooldown & hourly LLM budget, periodic review nudge, and graceful shutdown).
pub struct LearningWorker {
    config: LearningConfig,
    store: Arc<HybridLearningStore>,
    distiller: Arc<LearningDistiller>,
    distill_sem: Arc<Semaphore>,
    budget: Mutex<BudgetGuard>,
}

impl LearningWorker {
    #[must_use]
    pub fn new(
        config: LearningConfig,
        store: Arc<HybridLearningStore>,
        distiller: Arc<LearningDistiller>,
    ) -> Self {
        Self {
            config,
            store,
            distiller,
            distill_sem: Arc::new(Semaphore::new(1)),
            budget: Mutex::new(BudgetGuard::default()),
        }
    }

    #[must_use]
    pub fn distill_calls_last_hour(&self) -> u32 {
        match self.budget.lock() {
            Ok(mut g) => g.calls_last_hour(),
            Err(p) => p.into_inner().calls_last_hour(),
        }
    }

    pub fn try_reserve_manual_budget(&self) -> Result<(), LearningError> {
        let max_per_hour = self.store.settings().max_distill_calls_per_hour;
        let allowed = match self.budget.lock() {
            Ok(mut g) => g.try_reserve_call(max_per_hour, None),
            Err(p) => p.into_inner().try_reserve_call(max_per_hour, None),
        };
        if allowed {
            Ok(())
        } else {
            Err(LearningError::RateLimited)
        }
    }

    pub async fn run_loop(
        self: Arc<Self>,
        mut rx: mpsc::Receiver<LearningEvent>,
        mut shutdown_rx: watch::Receiver<bool>,
    ) {
        loop {
            tokio::select! {
                biased;
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        tracing::info!(event = "learning_worker_stopped", "self-learning worker shutting down");
                        break;
                    }
                }
                maybe_ev = rx.recv() => {
                    let Some(ev) = maybe_ev else {
                        break;
                    };
                    self.process_event(ev).await;
                }
            }
        }
    }

    pub async fn process_event(&self, event: LearningEvent) {
        if !self.store.settings().enabled {
            return;
        }
        match event {
            LearningEvent::ScanCompleted(ep) => {
                let is_notable = matches!(ep.risk_level, RiskLevel::High | RiskLevel::Critical)
                    || ep.specialist_spread >= 35;
                if let Err(err) = self.store.upsert_episode(ep).await {
                    tracing::warn!(event = "learning_episode_save_failed", error = %err);
                    return;
                }
                if !is_notable {
                    return;
                }
                let nudge_threshold = self.store.settings().nudge_interval_scans.max(1);
                let trigger_nudge = {
                    let mut guard = match self.budget.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    guard.notable_since_nudge = guard.notable_since_nudge.saturating_add(1);
                    if guard.notable_since_nudge >= nudge_threshold {
                        guard.notable_since_nudge = 0;
                        true
                    } else {
                        false
                    }
                };
                if trigger_nudge {
                    let _ = self.run_periodic_review_internal(true).await;
                }
            }
            LearningEvent::FeedbackSubmitted {
                scan_id,
                feedback_id,
                verdict,
                note,
                client_id,
                fallback_episode,
            } => {
                let ep = match self
                    .store
                    .attach_feedback_to_episode(scan_id, verdict, note, client_id, fallback_episode)
                    .await
                {
                    Ok(Some(ep)) => ep,
                    Ok(None) => return,
                    Err(err) => {
                        tracing::warn!(event = "learning_feedback_attach_failed", error = %err);
                        return;
                    }
                };

                let settings = self.store.settings();
                let allowed = {
                    let mut guard = match self.budget.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    guard.try_reserve_call(
                        settings.max_distill_calls_per_hour,
                        Some(self.config.min_distill_interval),
                    )
                };
                if !allowed {
                    return;
                }

                let Ok(_permit) = self.distill_sem.acquire().await else {
                    return;
                };
                match self.distiller.distill_from_feedback(&ep, feedback_id).await {
                    Ok(_) => {
                        self.store.mark_episodes_reviewed(&[ep.scan_id]).await;
                    }
                    Err(err) => {
                        tracing::warn!(
                            event = "learning_feedback_distill_failed",
                            %scan_id,
                            error = %err
                        );
                    }
                }
            }
            LearningEvent::ManualReviewRequested => {
                let _ = self.run_periodic_review_internal(false).await;
            }
        }
    }

    pub async fn run_manual_review_now(&self) -> Result<(u32, Vec<ProposalRecord>), LearningError> {
        self.run_periodic_review_internal(false).await
    }

    async fn run_periodic_review_internal(
        &self,
        respect_cooldown: bool,
    ) -> Result<(u32, Vec<ProposalRecord>), LearningError> {
        let batch = self.store.unreviewed_notable_episodes(8);
        if batch.is_empty() {
            return Ok((0, Vec::new()));
        }
        let settings = self.store.settings();
        let allowed = {
            let mut guard = match self.budget.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.try_reserve_call(
                settings.max_distill_calls_per_hour,
                if respect_cooldown {
                    Some(self.config.min_distill_interval)
                } else {
                    None
                },
            )
        };
        if !allowed {
            return Err(LearningError::RateLimited);
        }

        let _permit = self
            .distill_sem
            .acquire()
            .await
            .map_err(|_| LearningError::InvalidState("worker semaphore closed".to_owned()))?;

        let proposals = self.distiller.distill_from_review_batch(&batch).await?;
        let scan_ids: Vec<Uuid> = batch.iter().map(|e| e.scan_id).collect();
        self.store.mark_episodes_reviewed(&scan_ids).await;
        self.store
            .append_timeline(
                "PERIODIC_REVIEW_COMPLETED",
                format!("Rà soát {} lượt quét đáng chú ý", scan_ids.len()),
                if proposals.is_empty() {
                    "Chưa phát hiện mẫu mới cần cập nhật kỹ năng.".to_owned()
                } else {
                    format!("Đã tạo {} đề xuất tri thức mới.", proposals.len())
                },
                None,
                proposals.first().map(|p| p.proposal_id),
                None,
            )
            .await;

        let count = u32::try_from(scan_ids.len()).unwrap_or(u32::MAX);
        Ok((count, proposals))
    }

    #[must_use]
    pub fn build_episode_from_scan(
        request: &shared_contract::ScanRequest,
        report: &shared_contract::ScanReport,
    ) -> EpisodeRecord {
        let mut signals = Vec::new();
        let mut min_score: u8 = 100;
        let mut max_score: u8 = 0;
        let mut specialist_count = 0usize;

        for f in &report.agent_findings {
            if f.agent != shared_contract::AgentKind::Explainer
                && !f.timed_out
                && f.confidence > 0.0
            {
                specialist_count += 1;
                min_score = min_score.min(f.score);
                max_score = max_score.max(f.score);
            }
            for s in &f.signals {
                if !signals.contains(s) {
                    signals.push(s.clone());
                }
            }
        }
        let specialist_spread = if specialist_count >= 2 {
            max_score.saturating_sub(min_score)
        } else {
            0
        };

        let host = match &request.input {
            shared_contract::ScanInput::Url { url, .. } => crate::matcher::extract_host(url),
            shared_contract::ScanInput::Chat { extracted_urls, .. }
            | shared_contract::ScanInput::File { extracted_urls, .. } => extracted_urls
                .first()
                .and_then(|u| crate::matcher::extract_host(u)),
        };

        EpisodeRecord {
            scan_id: report.scan_id,
            channel: report.channel,
            target_preview: report.target_preview.clone(),
            host,
            risk_level: report.risk_level,
            risk_score: report.risk_score,
            specialist_spread,
            signals,
            summary_vi: report.headline_vi.clone(),
            feedback_verdict: None,
            feedback_note: None,
            feedback_client_id: None,
            applied_skill_ids: report
                .applied_skills
                .iter()
                .map(|s| s.skill_id.clone())
                .collect(),
            reviewed_at: None,
            created_at: Utc::now(),
        }
    }
}
