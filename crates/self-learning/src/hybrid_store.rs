use crate::config::LearningConfig;
use crate::error::LearningError;
use crate::file_store::FileLearningStore;
use crate::markdown_format::{render_skill_markdown, SkillRecord};
use crate::matcher::{fold_vi, tokenize_folded, SkillHitRecorder, SkillMatcher};
use crate::models::{
    EpisodeRecord, LocalFeedbackReceipt, MemoryRecord, ProposalRecord, ProposedPayload,
    RevisionRecord, RevisionSnapshot,
};
use crate::pg_store::PgLearningStore;
use crate::seed_skills::{build_seed_skills, default_global_memory_md, default_user_profile_md};
use chrono::Utc;
use shared_contract::{
    validate_skill_slug, FeedbackRequest, FeedbackResponse, FeedbackVerdict,
    LearningMemoriesResponse, LearningMemoryView, LearningOverviewResponse, LearningRevisionView,
    LearningSettings, LearningSkillDetail, LearningSkillSummary, LearningStorageMode,
    LearningTimelineEvent, MemoryKind, ProposalStatus, RevisionTargetKind, RollbackResponse,
    SkillStatus, UpdateLearningSettingsRequest, MAX_GLOBAL_MEMORY_CHARS, MAX_USER_PROFILE_CHARS,
};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use uuid::Uuid;

pub struct HybridLearningStore {
    config: LearningConfig,
    files: FileLearningStore,
    pg: Option<PgLearningStore>,
    state: RwLock<InMemoryLearningState>,
    matcher: Arc<SkillMatcher>,
}

struct InMemoryLearningState {
    settings: LearningSettings,
    memories: HashMap<MemoryKind, MemoryRecord>,
    skills: HashMap<String, SkillRecord>,
    proposals: HashMap<Uuid, ProposalRecord>,
    revisions: HashMap<Uuid, RevisionRecord>,
    episodes: Vec<EpisodeRecord>,
    timeline: Vec<LearningTimelineEvent>,
    feedback_receipts: HashMap<String, LocalFeedbackReceipt>,
    last_review_at: Option<chrono::DateTime<Utc>>,
}

impl HybridLearningStore {
    #[must_use]
    pub fn new(config: LearningConfig, db_pool: Option<PgPool>) -> Arc<Self> {
        let files = FileLearningStore::new(config.learning_dir.clone());
        let pg = db_pool.map(PgLearningStore::new);
        let initial_settings = config.initial_settings.clone();

        Arc::new_cyclic(|weak_self: &std::sync::Weak<Self>| {
            let weak_for_hits = weak_self.clone();
            let hit_recorder: SkillHitRecorder = Arc::new(move |skill_ids: &[String]| {
                if let Some(store) = weak_for_hits.upgrade() {
                    store.record_skill_hits_nonblocking(skill_ids);
                }
            });
            let wired_matcher =
                Arc::new(SkillMatcher::new(Default::default()).with_hit_recorder(hit_recorder));
            Self {
                config,
                files,
                pg,
                state: RwLock::new(InMemoryLearningState {
                    settings: initial_settings,
                    memories: HashMap::new(),
                    skills: HashMap::new(),
                    proposals: HashMap::new(),
                    revisions: HashMap::new(),
                    episodes: Vec::new(),
                    timeline: Vec::new(),
                    feedback_receipts: HashMap::new(),
                    last_review_at: None,
                }),
                matcher: wired_matcher,
            }
        })
    }

    #[must_use]
    pub fn matcher(&self) -> Arc<SkillMatcher> {
        Arc::clone(&self.matcher)
    }

    #[must_use]
    pub fn storage_mode(&self) -> LearningStorageMode {
        if self.pg.is_some() {
            LearningStorageMode::HybridPostgresAndFiles
        } else {
            LearningStorageMode::LocalFilesOnly
        }
    }

    /// Synchronous local-only hydration used by `AppState::with_providers` (including tests)
    /// so seed skills, `MEMORY.md`, and `USER.md` are available immediately without async DB wait.
    pub fn hydrate_local_sync(&self) -> Result<(), LearningError> {
        self.files.ensure_layout()?;
        let settings = self.files.load_settings(&self.config.initial_settings);
        let _ = self.files.save_settings(&settings);

        let mut memories = self.files.load_memories()?;
        let mut skills_vec = self.files.load_skills()?;
        let proposals_vec = self.files.load_proposals()?;
        let revisions_vec = self.files.load_revisions()?;
        let episodes = self.files.load_episodes()?;
        let mut timeline = self.files.load_timeline()?;
        let feedback_receipts = self.files.load_feedback()?;

        let now = Utc::now();
        if let std::collections::hash_map::Entry::Vacant(e) =
            memories.entry(MemoryKind::GlobalMemory)
        {
            let mem = MemoryRecord {
                kind: MemoryKind::GlobalMemory,
                content_md: default_global_memory_md(),
                version: 1,
                updated_at: now,
            };
            self.files.save_memory(&mem)?;
            e.insert(mem);
        }
        if let std::collections::hash_map::Entry::Vacant(e) =
            memories.entry(MemoryKind::UserProfile)
        {
            let mem = MemoryRecord {
                kind: MemoryKind::UserProfile,
                content_md: default_user_profile_md(),
                version: 1,
                updated_at: now,
            };
            self.files.save_memory(&mem)?;
            e.insert(mem);
        }

        if skills_vec.is_empty() {
            let seeds = build_seed_skills();
            for seed in &seeds {
                self.files.save_skill(seed)?;
            }
            timeline.insert(
                0,
                LearningTimelineEvent {
                    event_id: Uuid::new_v4(),
                    event_type: "SEED_INITIALIZED".to_owned(),
                    title_vi: "Khởi tạo 5 kỹ năng chống lừa đảo Việt Nam".to_owned(),
                    detail_vi:
                        "Nạp bộ kỹ năng nền tảng (VNeID/APK, Tuyển CTV, VietQR/Meme, Fake Bill, Shipper)."
                            .to_owned(),
                    target_key: None,
                    proposal_id: None,
                    revision_id: None,
                    created_at: now,
                },
            );
            let _ = self.files.save_all_timeline(&timeline);
            skills_vec = seeds;
        }

        let mut skills_map = HashMap::new();
        for s in skills_vec {
            skills_map.insert(s.skill_id.clone(), s);
        }
        let mut proposals_map = HashMap::new();
        for p in proposals_vec {
            proposals_map.insert(p.proposal_id, p);
        }
        let mut revisions_map = HashMap::new();
        for r in revisions_vec {
            revisions_map.insert(r.revision_id, r);
        }

        {
            let mut guard = self.write_state();
            guard.settings = settings;
            guard.memories = memories;
            guard.skills = skills_map;
            guard.proposals = proposals_map;
            guard.revisions = revisions_map;
            guard.episodes = episodes;
            guard.timeline = timeline;
            guard.feedback_receipts = feedback_receipts;
        }

        self.refresh_frozen_snapshot();
        Ok(())
    }

    /// Initializes directories, seeds curated Vietnamese anti-scam skills when empty,
    /// loads files + optional PostgreSQL state, and builds the initial `FrozenLearningSnapshot`.
    pub async fn hydrate(&self) -> Result<(), LearningError> {
        self.files.ensure_layout()?;
        let settings = self.files.load_settings(&self.config.initial_settings);
        let _ = self.files.save_settings(&settings);

        let mut memories = self.files.load_memories()?;
        let mut skills_vec = self.files.load_skills()?;
        let mut proposals_vec = self.files.load_proposals()?;
        let mut revisions_vec = self.files.load_revisions()?;
        let mut episodes = self.files.load_episodes()?;
        let mut timeline = self.files.load_timeline()?;
        let feedback_receipts = self.files.load_feedback()?;

        if let Some(pg) = &self.pg {
            if let Ok(pg_skills) = pg.load_skills().await {
                if !pg_skills.is_empty() {
                    let mut by_id: HashMap<String, SkillRecord> = skills_vec
                        .into_iter()
                        .map(|s| (s.skill_id.clone(), s))
                        .collect();
                    for s in pg_skills {
                        let replace = by_id
                            .get(&s.skill_id)
                            .is_none_or(|cur| s.updated_at > cur.updated_at);
                        if replace {
                            let _ = self.files.save_skill(&s);
                            by_id.insert(s.skill_id.clone(), s);
                        }
                    }
                    skills_vec = by_id.into_values().collect();
                }
            }
            if let Ok(pg_mems) = pg.load_memories().await {
                for m in pg_mems {
                    let replace = memories
                        .get(&m.kind)
                        .is_none_or(|cur| m.updated_at > cur.updated_at);
                    if replace {
                        let _ = self.files.save_memory(&m);
                        memories.insert(m.kind, m);
                    }
                }
            }
            if let Ok(pg_props) = pg.load_proposals().await {
                if !pg_props.is_empty() {
                    proposals_vec = pg_props;
                }
            }
            if let Ok(pg_revs) = pg.load_revisions().await {
                if !pg_revs.is_empty() {
                    revisions_vec = pg_revs;
                }
            }
            if let Ok(pg_eps) = pg.load_recent_episodes(1000).await {
                if !pg_eps.is_empty() {
                    episodes = pg_eps;
                }
            }
            if let Ok(pg_tl) = pg.load_timeline(300).await {
                if !pg_tl.is_empty() {
                    timeline = pg_tl;
                }
            }
        }

        // Seed default memories if absent
        let now = Utc::now();
        if let std::collections::hash_map::Entry::Vacant(e) =
            memories.entry(MemoryKind::GlobalMemory)
        {
            let mem = MemoryRecord {
                kind: MemoryKind::GlobalMemory,
                content_md: default_global_memory_md(),
                version: 1,
                updated_at: now,
            };
            self.files.save_memory(&mem)?;
            if let Some(pg) = &self.pg {
                let _ = pg.upsert_memory(&mem).await;
            }
            e.insert(mem);
        }
        if let std::collections::hash_map::Entry::Vacant(e) =
            memories.entry(MemoryKind::UserProfile)
        {
            let mem = MemoryRecord {
                kind: MemoryKind::UserProfile,
                content_md: default_user_profile_md(),
                version: 1,
                updated_at: now,
            };
            self.files.save_memory(&mem)?;
            if let Some(pg) = &self.pg {
                let _ = pg.upsert_memory(&mem).await;
            }
            e.insert(mem);
        }

        // Seed 5 curated Vietnamese skills only when skills directory & DB are empty
        if skills_vec.is_empty() {
            let seeds = build_seed_skills();
            for seed in &seeds {
                self.files.save_skill(seed)?;
                if let Some(pg) = &self.pg {
                    let _ = pg.upsert_skill(seed).await;
                }
            }
            let init_event = LearningTimelineEvent {
                event_id: Uuid::new_v4(),
                event_type: "SEED_INITIALIZED".to_owned(),
                title_vi: "Khởi tạo 5 kỹ năng chống lừa đảo Việt Nam".to_owned(),
                detail_vi:
                    "Nạp bộ kỹ năng nền tảng (VNeID/APK, Tuyển CTV, VietQR/Meme, Fake Bill, Shipper)."
                        .to_owned(),
                target_key: None,
                proposal_id: None,
                revision_id: None,
                created_at: now,
            };
            timeline.insert(0, init_event.clone());
            let _ = self.files.save_all_timeline(&timeline);
            if let Some(pg) = &self.pg {
                let _ = pg.insert_timeline_event(&init_event).await;
            }
            skills_vec = seeds;
        }

        let mut skills_map = HashMap::new();
        for s in skills_vec {
            skills_map.insert(s.skill_id.clone(), s);
        }
        let mut proposals_map = HashMap::new();
        for p in proposals_vec {
            proposals_map.insert(p.proposal_id, p);
        }
        let mut revisions_map = HashMap::new();
        for r in revisions_vec {
            revisions_map.insert(r.revision_id, r);
        }

        {
            let mut guard = self.write_state();
            guard.settings = settings;
            guard.memories = memories;
            guard.skills = skills_map;
            guard.proposals = proposals_map;
            guard.revisions = revisions_map;
            guard.episodes = episodes;
            guard.timeline = timeline;
            guard.feedback_receipts = feedback_receipts;
        }

        self.refresh_frozen_snapshot();
        Ok(())
    }

    pub fn refresh_frozen_snapshot(&self) {
        let guard = self.read_state();
        let skills: Vec<SkillRecord> = guard.skills.values().cloned().collect();
        let snap = SkillMatcher::build_snapshot_from(
            guard.settings.enabled,
            guard.settings.inject_episodic_precedent,
            &guard.memories,
            &skills,
            &guard.episodes,
        );
        drop(guard);
        self.matcher.swap_snapshot(snap);
    }

    #[must_use]
    pub fn settings(&self) -> LearningSettings {
        self.read_state().settings.clone()
    }

    pub async fn update_settings(
        &self,
        req: &UpdateLearningSettingsRequest,
    ) -> Result<LearningSettings, LearningError> {
        let next = {
            let mut guard = self.write_state();
            if let Some(enabled) = req.enabled {
                guard.settings.enabled = enabled;
            }
            if let Some(mode) = req.approval_mode {
                guard.settings.approval_mode = mode;
            }
            if let Some(n) = req.nudge_interval_scans {
                guard.settings.nudge_interval_scans = n;
            }
            if let Some(m) = req.max_distill_calls_per_hour {
                guard.settings.max_distill_calls_per_hour = m;
            }
            if let Some(inject) = req.inject_episodic_precedent {
                guard.settings.inject_episodic_precedent = inject;
            }
            guard.settings.clone()
        };
        self.files.save_settings(&next)?;
        self.refresh_frozen_snapshot();
        Ok(next)
    }

    #[must_use]
    pub fn overview(&self, distill_calls_last_hour: u32) -> LearningOverviewResponse {
        let guard = self.read_state();
        let active_skills = u32::try_from(
            guard
                .skills
                .values()
                .filter(|s| s.status == SkillStatus::Active)
                .count(),
        )
        .unwrap_or(u32::MAX);
        let total_skills = u32::try_from(guard.skills.len()).unwrap_or(u32::MAX);
        let pending_proposals = u32::try_from(
            guard
                .proposals
                .values()
                .filter(|p| p.status == ProposalStatus::PendingReview)
                .count(),
        )
        .unwrap_or(u32::MAX);
        let blocked_proposals = u32::try_from(
            guard
                .proposals
                .values()
                .filter(|p| p.status == ProposalStatus::BlockedSecurity)
                .count(),
        )
        .unwrap_or(u32::MAX);
        let total_skill_hits = guard.skills.values().map(|s| s.hit_count).sum();
        let global_chars = guard
            .memories
            .get(&MemoryKind::GlobalMemory)
            .map_or(0, |m| {
                u32::try_from(m.content_md.chars().count()).unwrap_or(u32::MAX)
            });
        let user_chars = guard.memories.get(&MemoryKind::UserProfile).map_or(0, |m| {
            u32::try_from(m.content_md.chars().count()).unwrap_or(u32::MAX)
        });

        LearningOverviewResponse {
            storage_mode: self.storage_mode(),
            learning_dir: self.files.root_dir().display().to_string(),
            settings: guard.settings.clone(),
            active_skills,
            total_skills,
            pending_proposals,
            blocked_proposals,
            total_episodes: u64::try_from(guard.episodes.len()).unwrap_or(u64::MAX),
            total_skill_hits,
            global_memory_chars: global_chars,
            global_memory_limit: u32::try_from(MAX_GLOBAL_MEMORY_CHARS).unwrap_or(2400),
            user_profile_chars: user_chars,
            user_profile_limit: u32::try_from(MAX_USER_PROFILE_CHARS).unwrap_or(1400),
            last_review_at: guard.last_review_at,
            distill_calls_last_hour,
        }
    }

    #[must_use]
    pub fn list_skills(&self) -> Vec<LearningSkillSummary> {
        let guard = self.read_state();
        let mut items: Vec<LearningSkillSummary> =
            guard.skills.values().map(SkillRecord::to_summary).collect();
        items.sort_by(|a, b| {
            b.hit_count
                .cmp(&a.hit_count)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.skill_id.cmp(&b.skill_id))
        });
        items
    }

    #[must_use]
    pub fn list_skill_records(&self) -> Vec<SkillRecord> {
        let guard = self.read_state();
        let mut items: Vec<SkillRecord> = guard.skills.values().cloned().collect();
        items.sort_by(|a, b| a.skill_id.cmp(&b.skill_id));
        items
    }

    #[must_use]
    pub fn get_skill_record(&self, slug: &str) -> Option<SkillRecord> {
        self.read_state().skills.get(slug).cloned()
    }

    pub fn get_skill_detail(&self, slug: &str) -> Result<LearningSkillDetail, LearningError> {
        if !validate_skill_slug(slug) {
            return Err(LearningError::NotFound(slug.to_owned()));
        }
        let guard = self.read_state();
        let skill = guard
            .skills
            .get(slug)
            .ok_or_else(|| LearningError::NotFound(slug.to_owned()))?;
        let revisions = collect_revisions(&guard.revisions, RevisionTargetKind::Skill, slug);
        Ok(skill.to_detail(revisions))
    }

    pub async fn save_skill_with_revision(
        &self,
        mut skill: SkillRecord,
        proposal_id: Option<Uuid>,
        summary_vi: &str,
    ) -> Result<RevisionRecord, LearningError> {
        let before = self.get_skill_record(&skill.skill_id);
        let next_version = before.as_ref().map_or(1, |b| b.version.saturating_add(1));
        skill.version = next_version;
        skill.updated_at = Utc::now();
        if let Some(prev) = &before {
            skill.created_at = prev.created_at;
            skill.hit_count = skill.hit_count.max(prev.hit_count);
            skill.last_hit_at = prev.last_hit_at.or(skill.last_hit_at);
        }

        self.files.save_skill(&skill)?;
        if let Some(pg) = &self.pg {
            pg.upsert_skill(&skill).await?;
        }

        let revision = RevisionRecord {
            revision_id: Uuid::new_v4(),
            target_kind: RevisionTargetKind::Skill,
            target_key: skill.skill_id.clone(),
            version: next_version,
            proposal_id,
            summary_vi: summary_vi.to_owned(),
            before_snapshot: before.map(|b| RevisionSnapshot::Skill(Box::new(b))),
            after_snapshot: RevisionSnapshot::Skill(Box::new(skill.clone())),
            created_at: Utc::now(),
        };
        self.files.save_revision(&revision)?;
        if let Some(pg) = &self.pg {
            pg.insert_revision(&revision).await?;
        }

        {
            let mut guard = self.write_state();
            guard.skills.insert(skill.skill_id.clone(), skill);
            guard
                .revisions
                .insert(revision.revision_id, revision.clone());
        }
        self.refresh_frozen_snapshot();
        Ok(revision)
    }

    pub async fn delete_skill(&self, slug: &str) -> Result<bool, LearningError> {
        if !validate_skill_slug(slug) {
            return Err(LearningError::NotFound(slug.to_owned()));
        }
        let existed = {
            let mut guard = self.write_state();
            guard.skills.remove(slug).is_some()
        };
        if !existed {
            return Err(LearningError::NotFound(slug.to_owned()));
        }
        let _ = self.files.delete_skill(slug)?;
        if let Some(pg) = &self.pg {
            pg.delete_skill(slug).await?;
        }
        self.append_timeline(
            "SKILL_DELETED",
            format!("Đã xóa kỹ năng '{slug}'"),
            "Kỹ năng đã được gỡ khỏi thư viện và bộ khớp thời gian thực.".to_owned(),
            Some(slug.to_owned()),
            None,
            None,
        )
        .await;
        self.refresh_frozen_snapshot();
        Ok(true)
    }

    #[must_use]
    pub fn get_memories(&self) -> LearningMemoriesResponse {
        let guard = self.read_state();
        let global = guard
            .memories
            .get(&MemoryKind::GlobalMemory)
            .cloned()
            .unwrap_or_else(|| MemoryRecord {
                kind: MemoryKind::GlobalMemory,
                content_md: String::new(),
                version: 1,
                updated_at: Utc::now(),
            });
        let user = guard
            .memories
            .get(&MemoryKind::UserProfile)
            .cloned()
            .unwrap_or_else(|| MemoryRecord {
                kind: MemoryKind::UserProfile,
                content_md: String::new(),
                version: 1,
                updated_at: Utc::now(),
            });

        LearningMemoriesResponse {
            global_memory: global.to_view(collect_revisions(
                &guard.revisions,
                RevisionTargetKind::Memory,
                "GLOBAL_MEMORY",
            )),
            user_profile: user.to_view(collect_revisions(
                &guard.revisions,
                RevisionTargetKind::Memory,
                "USER_PROFILE",
            )),
        }
    }

    #[must_use]
    pub fn get_memory_record(&self, kind: MemoryKind) -> Option<MemoryRecord> {
        self.read_state().memories.get(&kind).cloned()
    }

    pub async fn save_memory_with_revision(
        &self,
        kind: MemoryKind,
        content_md: String,
        proposal_id: Option<Uuid>,
        summary_vi: &str,
    ) -> Result<(LearningMemoryView, RevisionRecord), LearningError> {
        let before = self.get_memory_record(kind);
        let next_version = before.as_ref().map_or(1, |b| b.version.saturating_add(1));
        let next = MemoryRecord {
            kind,
            content_md,
            version: next_version,
            updated_at: Utc::now(),
        };

        self.files.save_memory(&next)?;
        if let Some(pg) = &self.pg {
            pg.upsert_memory(&next).await?;
        }

        let target_key = memory_key(kind).to_owned();
        let revision = RevisionRecord {
            revision_id: Uuid::new_v4(),
            target_kind: RevisionTargetKind::Memory,
            target_key: target_key.clone(),
            version: next_version,
            proposal_id,
            summary_vi: summary_vi.to_owned(),
            before_snapshot: before.map(RevisionSnapshot::Memory),
            after_snapshot: RevisionSnapshot::Memory(next.clone()),
            created_at: Utc::now(),
        };
        self.files.save_revision(&revision)?;
        if let Some(pg) = &self.pg {
            pg.insert_revision(&revision).await?;
        }

        let revisions_for_view = {
            let mut guard = self.write_state();
            guard.memories.insert(kind, next.clone());
            guard
                .revisions
                .insert(revision.revision_id, revision.clone());
            collect_revisions(&guard.revisions, RevisionTargetKind::Memory, &target_key)
        };
        self.refresh_frozen_snapshot();
        Ok((next.to_view(revisions_for_view), revision))
    }

    pub async fn save_proposal(&self, proposal: ProposalRecord) -> Result<(), LearningError> {
        self.files.save_proposal(&proposal)?;
        if let Some(pg) = &self.pg {
            pg.upsert_proposal(&proposal).await?;
        }
        let mut guard = self.write_state();
        guard.proposals.insert(proposal.proposal_id, proposal);
        Ok(())
    }

    #[must_use]
    pub fn list_proposals(&self, status_filter: Option<ProposalStatus>) -> Vec<ProposalRecord> {
        let guard = self.read_state();
        let mut out: Vec<ProposalRecord> = guard
            .proposals
            .values()
            .filter(|p| status_filter.is_none_or(|f| p.status == f))
            .cloned()
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        out
    }

    #[must_use]
    pub fn get_proposal(&self, proposal_id: Uuid) -> Option<ProposalRecord> {
        self.read_state().proposals.get(&proposal_id).cloned()
    }

    pub async fn apply_proposal_record(
        &self,
        mut proposal: ProposalRecord,
        new_status: ProposalStatus,
        reason: Option<String>,
    ) -> Result<ProposalRecord, LearningError> {
        let revision = match &proposal.proposed_payload {
            ProposedPayload::Skill(sp) => {
                let existing = self.get_skill_record(&sp.skill_id);
                let origin = existing.as_ref().map_or_else(
                    || match proposal.trigger_source {
                        shared_contract::LearningTriggerSource::Feedback => {
                            shared_contract::SkillOrigin::LearnedFeedback
                        }
                        shared_contract::LearningTriggerSource::PeriodicReview => {
                            shared_contract::SkillOrigin::LearnedReview
                        }
                        shared_contract::LearningTriggerSource::ManualTeach => {
                            shared_contract::SkillOrigin::ManualTeach
                        }
                    },
                    |e| e.origin,
                );
                let rec = SkillRecord {
                    skill_id: sp.skill_id.clone(),
                    name: sp.name.clone(),
                    description: sp.description.clone(),
                    target_agents: sp.target_agents.clone(),
                    channels: sp.channels.clone(),
                    trigger_keywords: sp.trigger_keywords.clone(),
                    trigger_signals: sp.trigger_signals.clone(),
                    domain_patterns: sp.domain_patterns.clone(),
                    body_md: sp.body_md.clone(),
                    scope: proposal.scope,
                    origin,
                    status: SkillStatus::Active,
                    version: existing.as_ref().map_or(1, |e| e.version + 1),
                    confidence: sp.confidence,
                    hit_count: existing.as_ref().map_or(0, |e| e.hit_count),
                    last_hit_at: existing.as_ref().and_then(|e| e.last_hit_at),
                    created_at: existing.as_ref().map_or_else(Utc::now, |e| e.created_at),
                    updated_at: Utc::now(),
                };
                self.save_skill_with_revision(rec, Some(proposal.proposal_id), &proposal.title_vi)
                    .await?
            }
            ProposedPayload::DeprecateSkill { skill_id } => {
                let mut existing = self
                    .get_skill_record(skill_id)
                    .ok_or_else(|| LearningError::NotFound(skill_id.clone()))?;
                existing.status = SkillStatus::Deprecated;
                self.save_skill_with_revision(
                    existing,
                    Some(proposal.proposal_id),
                    &proposal.title_vi,
                )
                .await?
            }
            ProposedPayload::Memory(mp) => {
                let (_, rev) = self
                    .save_memory_with_revision(
                        mp.kind,
                        mp.content_md.clone(),
                        Some(proposal.proposal_id),
                        &proposal.title_vi,
                    )
                    .await?;
                rev
            }
        };

        proposal.status = new_status;
        proposal.applied_revision_id = Some(revision.revision_id);
        proposal.decision_reason = reason;
        proposal.decided_at = Some(Utc::now());
        self.save_proposal(proposal.clone()).await?;

        self.append_timeline(
            if new_status == ProposalStatus::AutoApplied {
                "PROPOSAL_AUTO_APPLIED"
            } else {
                "PROPOSAL_APPROVED"
            },
            proposal.title_vi.clone(),
            proposal.rationale_vi.clone(),
            Some(proposal.target_key.clone()),
            Some(proposal.proposal_id),
            Some(revision.revision_id),
        )
        .await;

        Ok(proposal)
    }

    pub async fn rollback_revision(
        &self,
        revision_id: Uuid,
    ) -> Result<RollbackResponse, LearningError> {
        let rev = {
            let guard = self.read_state();
            guard
                .revisions
                .get(&revision_id)
                .cloned()
                .ok_or_else(|| LearningError::NotFound(revision_id.to_string()))?
        };

        let restored_version = match (&rev.before_snapshot, &rev.after_snapshot) {
            (Some(RevisionSnapshot::Skill(prev_skill)), _) => {
                let mut restored = (**prev_skill).clone();
                let current_ver = self
                    .get_skill_record(&restored.skill_id)
                    .map_or(rev.version, |s| s.version);
                restored.version = current_ver.saturating_add(1);
                let new_rev = self
                    .save_skill_with_revision(
                        restored,
                        rev.proposal_id,
                        &format!("Khôi phục từ phiên bản v{}", prev_skill.version),
                    )
                    .await?;
                new_rev.version
            }
            (None, RevisionSnapshot::Skill(created_skill)) => {
                let mut deprecated = (**created_skill).clone();
                deprecated.status = SkillStatus::Deprecated;
                let new_rev = self
                    .save_skill_with_revision(
                        deprecated,
                        rev.proposal_id,
                        "Ngưng kích hoạt kỹ năng do khôi phục phiên bản khởi tạo",
                    )
                    .await?;
                new_rev.version
            }
            (Some(RevisionSnapshot::Memory(prev_mem)), _) => {
                let (view, _) = self
                    .save_memory_with_revision(
                        prev_mem.kind,
                        prev_mem.content_md.clone(),
                        rev.proposal_id,
                        &format!("Khôi phục bộ nhớ về v{}", prev_mem.version),
                    )
                    .await?;
                view.version
            }
            (None, RevisionSnapshot::Memory(created_mem)) => {
                let (view, _) = self
                    .save_memory_with_revision(
                        created_mem.kind,
                        String::new(),
                        rev.proposal_id,
                        "Khôi phục bộ nhớ về trạng thái rỗng",
                    )
                    .await?;
                view.version
            }
        };

        if let Some(pid) = rev.proposal_id {
            if let Some(mut prop) = self.get_proposal(pid) {
                prop.status = ProposalStatus::RolledBack;
                prop.decided_at = Some(Utc::now());
                let _ = self.save_proposal(prop).await;
            }
        }

        self.append_timeline(
            "REVISION_ROLLED_BACK",
            format!("Đã khôi phục '{}'", rev.target_key),
            format!(
                "Khôi phục về trước phiên bản v{} (tạo v{restored_version}).",
                rev.version
            ),
            Some(rev.target_key.clone()),
            rev.proposal_id,
            Some(rev.revision_id),
        )
        .await;

        Ok(RollbackResponse {
            revision_id: rev.revision_id,
            target_kind: rev.target_kind,
            target_key: rev.target_key,
            restored_version,
            message_vi: format!("Đã khôi phục thành công (phiên bản mới v{restored_version})."),
        })
    }

    pub async fn upsert_episode(&self, ep: EpisodeRecord) -> Result<(), LearningError> {
        let should_refresh = ep.feedback_verdict.is_some();
        let snapshot_eps = {
            let mut guard = self.write_state();
            if let Some(existing) = guard.episodes.iter_mut().find(|e| e.scan_id == ep.scan_id) {
                if ep.feedback_verdict.is_some() {
                    existing.feedback_verdict = ep.feedback_verdict;
                }
                if ep.feedback_note.is_some() {
                    existing.feedback_note = ep.feedback_note.clone();
                }
                if ep.feedback_client_id.is_some() {
                    existing.feedback_client_id = ep.feedback_client_id;
                }
                if ep.reviewed_at.is_some() {
                    existing.reviewed_at = ep.reviewed_at;
                }
            } else {
                guard.episodes.insert(0, ep.clone());
                guard.episodes.truncate(2000);
            }
            guard.episodes.clone()
        };
        let _ = self.files.save_all_episodes(&snapshot_eps);
        if let Some(pg) = &self.pg {
            let _ = pg.upsert_episode(&ep).await;
        }
        if should_refresh {
            self.refresh_frozen_snapshot();
        }
        Ok(())
    }

    #[must_use]
    pub fn get_episode(&self, scan_id: Uuid) -> Option<EpisodeRecord> {
        self.read_state()
            .episodes
            .iter()
            .find(|e| e.scan_id == scan_id)
            .cloned()
    }

    pub async fn attach_feedback_to_episode(
        &self,
        scan_id: Uuid,
        verdict: FeedbackVerdict,
        note: Option<String>,
        client_id: Option<Uuid>,
        fallback_ep: Option<EpisodeRecord>,
    ) -> Result<Option<EpisodeRecord>, LearningError> {
        let updated = {
            let mut guard = self.write_state();
            if let Some(existing) = guard.episodes.iter_mut().find(|e| e.scan_id == scan_id) {
                existing.feedback_verdict = Some(verdict);
                existing.feedback_note = note.clone();
                existing.feedback_client_id = client_id;
                Some(existing.clone())
            } else if let Some(mut ep) = fallback_ep {
                ep.feedback_verdict = Some(verdict);
                ep.feedback_note = note;
                ep.feedback_client_id = client_id;
                guard.episodes.insert(0, ep.clone());
                guard.episodes.truncate(2000);
                Some(ep)
            } else {
                None
            }
        };

        if let Some(ref ep) = updated {
            let snapshot_eps = self.read_state().episodes.clone();
            let _ = self.files.save_all_episodes(&snapshot_eps);
            if let Some(pg) = &self.pg {
                let _ = pg.upsert_episode(ep).await;
            }
            self.refresh_frozen_snapshot();
        }
        Ok(updated)
    }

    #[must_use]
    pub fn has_episode(&self, scan_id: Uuid) -> bool {
        self.read_state()
            .episodes
            .iter()
            .any(|e| e.scan_id == scan_id)
    }

    pub fn record_local_feedback(
        &self,
        req: &FeedbackRequest,
        idempotency_key: &str,
    ) -> Result<(FeedbackResponse, bool), LearningError> {
        let normalized_note = req
            .note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let (response, all_receipts) = {
            let mut guard = self.write_state();
            if let Some(existing) = guard.feedback_receipts.get(idempotency_key) {
                if existing.scan_id == req.scan_id
                    && existing.verdict == req.verdict
                    && existing.note == normalized_note
                {
                    return Ok((
                        FeedbackResponse {
                            feedback_id: existing.feedback_id,
                            scan_id: existing.scan_id,
                            verdict: existing.verdict,
                            created_at: existing.created_at,
                            replayed: true,
                        },
                        true,
                    ));
                }
                return Err(LearningError::IdempotencyConflict);
            }

            let now = Utc::now();
            let feedback_id = Uuid::new_v4();
            let receipt = LocalFeedbackReceipt {
                idempotency_key: idempotency_key.to_owned(),
                feedback_id,
                scan_id: req.scan_id,
                verdict: req.verdict,
                note: normalized_note,
                created_at: now,
            };
            guard
                .feedback_receipts
                .insert(idempotency_key.to_owned(), receipt);

            let mut all: Vec<LocalFeedbackReceipt> =
                guard.feedback_receipts.values().cloned().collect();
            all.sort_by_key(|a| std::cmp::Reverse(a.created_at));
            all.truncate(5000);
            if all.len() < guard.feedback_receipts.len() {
                guard.feedback_receipts = all
                    .iter()
                    .map(|r| (r.idempotency_key.clone(), r.clone()))
                    .collect();
            }

            let resp = FeedbackResponse {
                feedback_id,
                scan_id: req.scan_id,
                verdict: req.verdict,
                created_at: now,
                replayed: false,
            };
            (resp, all)
        };

        self.files.save_all_feedback(&all_receipts)?;
        Ok((response, false))
    }

    #[must_use]
    pub fn recent_episodes(&self, limit: usize) -> Vec<EpisodeRecord> {
        self.read_state()
            .episodes
            .iter()
            .take(limit)
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn unreviewed_notable_episodes(&self, limit: usize) -> Vec<EpisodeRecord> {
        self.read_state()
            .episodes
            .iter()
            .filter(|e| {
                e.reviewed_at.is_none()
                    && (matches!(
                        e.risk_level,
                        shared_contract::RiskLevel::High | shared_contract::RiskLevel::Critical
                    ) || e.specialist_spread >= 35
                        || e.feedback_verdict.is_some())
            })
            .take(limit)
            .cloned()
            .collect()
    }

    pub async fn mark_episodes_reviewed(&self, scan_ids: &[Uuid]) {
        if scan_ids.is_empty() {
            return;
        }
        let now = Utc::now();
        let (updated_eps, all_eps) = {
            let mut guard = self.write_state();
            guard.last_review_at = Some(now);
            let mut changed = Vec::new();
            for ep in &mut guard.episodes {
                if scan_ids.contains(&ep.scan_id) {
                    ep.reviewed_at = Some(now);
                    changed.push(ep.clone());
                }
            }
            (changed, guard.episodes.clone())
        };
        let _ = self.files.save_all_episodes(&all_eps);
        if let Some(pg) = &self.pg {
            for ep in &updated_eps {
                let _ = pg.upsert_episode(ep).await;
            }
        }
    }

    pub async fn search_episodes(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<EpisodeRecord>, LearningError> {
        if let Some(pg) = &self.pg {
            let cap = i64::try_from(limit.clamp(1, 50)).unwrap_or(20);
            if let Ok(hits) = pg.search_episodes_fts(query, cap).await {
                return Ok(hits);
            }
        }

        let guard = self.read_state();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(guard.episodes.iter().take(limit).cloned().collect());
        }

        let folded_query = fold_vi(trimmed);
        let q_tokens: HashSet<String> = tokenize_folded(&folded_query).into_iter().collect();

        let mut scored: Vec<(EpisodeRecord, f64)> = guard
            .episodes
            .iter()
            .filter_map(|ep| {
                let doc = fold_vi(&format!(
                    "{} {} {} {} {}",
                    ep.target_preview,
                    ep.host.as_deref().unwrap_or(""),
                    ep.summary_vi,
                    ep.feedback_note.as_deref().unwrap_or(""),
                    ep.signals.join(" ")
                ));
                let mut score = 0.0;
                if doc.contains(&folded_query) {
                    score += 3.0;
                }
                if !q_tokens.is_empty() {
                    let doc_tokens: HashSet<String> = tokenize_folded(&doc).into_iter().collect();
                    let overlap = q_tokens.intersection(&doc_tokens).count();
                    #[allow(clippy::cast_precision_loss)]
                    {
                        score += overlap as f64;
                    }
                }
                (score > 0.0).then_some((ep.clone(), score))
            })
            .collect();

        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.0.created_at.cmp(&a.0.created_at))
        });

        Ok(scored.into_iter().take(limit).map(|(e, _)| e).collect())
    }

    pub async fn append_timeline(
        &self,
        event_type: &str,
        title_vi: String,
        detail_vi: String,
        target_key: Option<String>,
        proposal_id: Option<Uuid>,
        revision_id: Option<Uuid>,
    ) {
        let ev = LearningTimelineEvent {
            event_id: Uuid::new_v4(),
            event_type: event_type.to_owned(),
            title_vi,
            detail_vi,
            target_key,
            proposal_id,
            revision_id,
            created_at: Utc::now(),
        };
        let all = {
            let mut guard = self.write_state();
            guard.timeline.insert(0, ev.clone());
            guard.timeline.truncate(500);
            guard.timeline.clone()
        };
        let _ = self.files.save_all_timeline(&all);
        if let Some(pg) = &self.pg {
            let _ = pg.insert_timeline_event(&ev).await;
        }
    }

    #[must_use]
    pub fn list_timeline(&self, limit: usize) -> Vec<LearningTimelineEvent> {
        self.read_state()
            .timeline
            .iter()
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn record_skill_hits_nonblocking(&self, skill_ids: &[String]) {
        if skill_ids.is_empty() {
            return;
        }
        let now = Utc::now();
        let mut updated_skills = Vec::new();
        {
            let mut guard = self.write_state();
            for id in skill_ids {
                if let Some(skill) = guard.skills.get_mut(id) {
                    skill.hit_count = skill.hit_count.saturating_add(1);
                    skill.last_hit_at = Some(now);
                    updated_skills.push(skill.clone());
                }
                metrics::counter!(
                    "vergil_learning_skill_hits_total",
                    "skill_id" => id.clone(),
                )
                .increment(1);
            }
        }
        for s in updated_skills {
            let _ = self.files.save_skill(&s);
        }
        if let Some(pg) = self.pg.clone() {
            let ids = skill_ids.to_vec();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = pg.increment_skill_hits(&ids).await;
                });
            }
        }
    }

    #[must_use]
    pub fn render_skill_before(&self, skill_id: &str) -> String {
        self.get_skill_record(skill_id)
            .map(|s| render_skill_markdown(&s))
            .unwrap_or_default()
    }

    fn read_state(&self) -> std::sync::RwLockReadGuard<'_, InMemoryLearningState> {
        match self.state.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    fn write_state(&self) -> std::sync::RwLockWriteGuard<'_, InMemoryLearningState> {
        match self.state.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

fn collect_revisions(
    revisions: &HashMap<Uuid, RevisionRecord>,
    target_kind: RevisionTargetKind,
    target_key: &str,
) -> Vec<LearningRevisionView> {
    let mut list: Vec<LearningRevisionView> = revisions
        .values()
        .filter(|r| r.target_kind == target_kind && r.target_key == target_key)
        .map(RevisionRecord::to_view)
        .collect();
    list.sort_by(|a, b| {
        b.version
            .cmp(&a.version)
            .then_with(|| b.created_at.cmp(&a.created_at))
    });
    list
}

#[must_use]
pub const fn memory_key(kind: MemoryKind) -> &'static str {
    match kind {
        MemoryKind::GlobalMemory => "GLOBAL_MEMORY",
        MemoryKind::UserProfile => "USER_PROFILE",
    }
}
