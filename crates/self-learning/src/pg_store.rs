use crate::error::LearningError;
use crate::markdown_format::{
    origin_to_str, parse_origin_str, parse_scope_str, parse_status_str, scope_to_str,
    status_to_str, SkillRecord,
};
use crate::models::{
    EpisodeRecord, MemoryRecord, ProposalRecord, ProposedPayload, RevisionRecord, RevisionSnapshot,
};
use chrono::{DateTime, Utc};
use shared_contract::{
    AgentKind, FeedbackVerdict, LearningTimelineEvent, LearningTriggerSource, MemoryKind,
    ProposalImpact, ProposalKind, ProposalStatus, RevisionTargetKind, RiskLevel, ScanChannel,
    SecurityScanReport,
};
use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct PgLearningStore {
    pool: PgPool,
}

impl PgLearningStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn load_skills(&self) -> Result<Vec<SkillRecord>, LearningError> {
        let rows = sqlx::query(
            "SELECT skill_id, name, description, target_agents, channels, trigger_keywords,
                    trigger_signals, domain_patterns, body_md, scope, origin, status,
                    version, confidence, hit_count, last_hit_at, created_at, updated_at
             FROM learning_skills
             ORDER BY skill_id ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let target_agents: Vec<AgentKind> =
                serde_json::from_value(r.try_get("target_agents").map_err(db_err)?)
                    .unwrap_or_default();
            let channels: Vec<ScanChannel> =
                serde_json::from_value(r.try_get("channels").map_err(db_err)?).unwrap_or_default();
            let trigger_keywords: Vec<String> =
                serde_json::from_value(r.try_get("trigger_keywords").map_err(db_err)?)
                    .unwrap_or_default();
            let trigger_signals: Vec<String> =
                serde_json::from_value(r.try_get("trigger_signals").map_err(db_err)?)
                    .unwrap_or_default();
            let domain_patterns: Vec<String> =
                serde_json::from_value(r.try_get("domain_patterns").map_err(db_err)?)
                    .unwrap_or_default();
            let scope_s: String = r.try_get("scope").map_err(db_err)?;
            let origin_s: String = r.try_get("origin").map_err(db_err)?;
            let status_s: String = r.try_get("status").map_err(db_err)?;
            let version_i32: i32 = r.try_get("version").map_err(db_err)?;
            let hit_i64: i64 = r.try_get("hit_count").map_err(db_err)?;

            out.push(SkillRecord {
                skill_id: r.try_get("skill_id").map_err(db_err)?,
                name: r.try_get("name").map_err(db_err)?,
                description: r.try_get("description").map_err(db_err)?,
                target_agents,
                channels,
                trigger_keywords,
                trigger_signals,
                domain_patterns,
                body_md: r.try_get("body_md").map_err(db_err)?,
                scope: parse_scope_str(&scope_s).unwrap_or(shared_contract::SkillScope::Global),
                origin: parse_origin_str(&origin_s).unwrap_or(shared_contract::SkillOrigin::Seed),
                status: parse_status_str(&status_s).unwrap_or(shared_contract::SkillStatus::Active),
                version: u32::try_from(version_i32.max(1)).unwrap_or(1),
                confidence: r.try_get("confidence").map_err(db_err)?,
                hit_count: u64::try_from(hit_i64.max(0)).unwrap_or(0),
                last_hit_at: r.try_get("last_hit_at").map_err(db_err)?,
                created_at: r.try_get("created_at").map_err(db_err)?,
                updated_at: r.try_get("updated_at").map_err(db_err)?,
            });
        }
        Ok(out)
    }

    pub async fn upsert_skill(&self, s: &SkillRecord) -> Result<(), LearningError> {
        let target_agents = serde_json::to_value(&s.target_agents)
            .map_err(|e| LearningError::Database(e.to_string()))?;
        let channels = serde_json::to_value(&s.channels)
            .map_err(|e| LearningError::Database(e.to_string()))?;
        let keywords = serde_json::to_value(&s.trigger_keywords)
            .map_err(|e| LearningError::Database(e.to_string()))?;
        let signals = serde_json::to_value(&s.trigger_signals)
            .map_err(|e| LearningError::Database(e.to_string()))?;
        let domains = serde_json::to_value(&s.domain_patterns)
            .map_err(|e| LearningError::Database(e.to_string()))?;

        sqlx::query(
            "INSERT INTO learning_skills (
                skill_id, name, description, target_agents, channels, trigger_keywords,
                trigger_signals, domain_patterns, body_md, scope, origin, status,
                version, confidence, hit_count, last_hit_at, created_at, updated_at
             ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)
             ON CONFLICT (skill_id) DO UPDATE SET
                name = EXCLUDED.name,
                description = EXCLUDED.description,
                target_agents = EXCLUDED.target_agents,
                channels = EXCLUDED.channels,
                trigger_keywords = EXCLUDED.trigger_keywords,
                trigger_signals = EXCLUDED.trigger_signals,
                domain_patterns = EXCLUDED.domain_patterns,
                body_md = EXCLUDED.body_md,
                scope = EXCLUDED.scope,
                origin = EXCLUDED.origin,
                status = EXCLUDED.status,
                version = EXCLUDED.version,
                confidence = EXCLUDED.confidence,
                hit_count = GREATEST(learning_skills.hit_count, EXCLUDED.hit_count),
                last_hit_at = COALESCE(EXCLUDED.last_hit_at, learning_skills.last_hit_at),
                updated_at = EXCLUDED.updated_at",
        )
        .bind(&s.skill_id)
        .bind(&s.name)
        .bind(&s.description)
        .bind(target_agents)
        .bind(channels)
        .bind(keywords)
        .bind(signals)
        .bind(domains)
        .bind(&s.body_md)
        .bind(scope_to_str(s.scope))
        .bind(origin_to_str(s.origin))
        .bind(status_to_str(s.status))
        .bind(i32::try_from(s.version.max(1)).unwrap_or(i32::MAX))
        .bind(s.confidence)
        .bind(i64::try_from(s.hit_count).unwrap_or(i64::MAX))
        .bind(s.last_hit_at)
        .bind(s.created_at)
        .bind(s.updated_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn delete_skill(&self, skill_id: &str) -> Result<(), LearningError> {
        sqlx::query("DELETE FROM learning_skills WHERE skill_id = $1")
            .bind(skill_id)
            .execute(&self.pool)
            .await
            .map_err(db_err)?;
        Ok(())
    }

    pub async fn increment_skill_hits(&self, skill_ids: &[String]) -> Result<(), LearningError> {
        if skill_ids.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "UPDATE learning_skills
             SET hit_count = hit_count + 1, last_hit_at = NOW()
             WHERE skill_id = ANY($1)",
        )
        .bind(skill_ids)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn load_memories(&self) -> Result<Vec<MemoryRecord>, LearningError> {
        let rows = sqlx::query(
            "SELECT memory_kind, content_md, version, updated_at FROM learning_memories",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let kind_s: String = r.try_get("memory_kind").map_err(db_err)?;
            let Some(kind) = parse_memory_kind(&kind_s) else {
                continue;
            };
            let ver_i32: i32 = r.try_get("version").map_err(db_err)?;
            out.push(MemoryRecord {
                kind,
                content_md: r.try_get("content_md").map_err(db_err)?,
                version: u32::try_from(ver_i32.max(1)).unwrap_or(1),
                updated_at: r.try_get("updated_at").map_err(db_err)?,
            });
        }
        Ok(out)
    }

    pub async fn upsert_memory(&self, mem: &MemoryRecord) -> Result<(), LearningError> {
        let char_count = i32::try_from(mem.content_md.chars().count()).unwrap_or(i32::MAX);
        sqlx::query(
            "INSERT INTO learning_memories (memory_kind, content_md, char_count, version, updated_at)
             VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (memory_kind) DO UPDATE SET
                content_md = EXCLUDED.content_md,
                char_count = EXCLUDED.char_count,
                version = EXCLUDED.version,
                updated_at = EXCLUDED.updated_at",
        )
        .bind(memory_kind_to_str(mem.kind))
        .bind(&mem.content_md)
        .bind(char_count)
        .bind(i32::try_from(mem.version.max(1)).unwrap_or(i32::MAX))
        .bind(mem.updated_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn upsert_episode(&self, ep: &EpisodeRecord) -> Result<(), LearningError> {
        sqlx::query(
            "INSERT INTO learning_episodes (
                scan_id, channel, target_preview, host, risk_level, risk_score,
                signals, summary_vi, feedback_verdict, feedback_note,
                applied_skill_ids, reviewed_at, created_at
             ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
             ON CONFLICT (scan_id) DO UPDATE SET
                feedback_verdict = COALESCE(EXCLUDED.feedback_verdict, learning_episodes.feedback_verdict),
                feedback_note = COALESCE(EXCLUDED.feedback_note, learning_episodes.feedback_note),
                reviewed_at = COALESCE(EXCLUDED.reviewed_at, learning_episodes.reviewed_at)",
        )
        .bind(ep.scan_id)
        .bind(crate::markdown_format::channel_to_str(ep.channel))
        .bind(&ep.target_preview)
        .bind(ep.host.as_deref())
        .bind(risk_to_str(ep.risk_level))
        .bind(i16::from(ep.risk_score))
        .bind(&ep.signals)
        .bind(&ep.summary_vi)
        .bind(ep.feedback_verdict.map(verdict_to_str))
        .bind(ep.feedback_note.as_deref())
        .bind(&ep.applied_skill_ids)
        .bind(ep.reviewed_at)
        .bind(ep.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn load_recent_episodes(
        &self,
        limit: i64,
    ) -> Result<Vec<EpisodeRecord>, LearningError> {
        let rows = sqlx::query(
            "SELECT scan_id, channel, target_preview, host, risk_level, risk_score,
                    signals, summary_vi, feedback_verdict, feedback_note,
                    applied_skill_ids, reviewed_at, created_at
             FROM learning_episodes
             ORDER BY created_at DESC
             LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            if let Some(ep) = decode_episode_row(r)? {
                out.push(ep);
            }
        }
        Ok(out)
    }

    pub async fn search_episodes_fts(
        &self,
        query_text: &str,
        limit: i64,
    ) -> Result<Vec<EpisodeRecord>, LearningError> {
        let trimmed = query_text.trim();
        if trimmed.is_empty() {
            return self.load_recent_episodes(limit).await;
        }
        let rows = sqlx::query(
            "SELECT scan_id, channel, target_preview, host, risk_level, risk_score,
                    signals, summary_vi, feedback_verdict, feedback_note,
                    applied_skill_ids, reviewed_at, created_at
             FROM learning_episodes
             WHERE search_tsv @@ plainto_tsquery('simple', $1)
                OR target_preview ILIKE $2
                OR summary_vi ILIKE $2
             ORDER BY ts_rank(search_tsv, plainto_tsquery('simple', $1)) DESC, created_at DESC
             LIMIT $3",
        )
        .bind(trimmed)
        .bind(format!("%{trimmed}%"))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            if let Some(ep) = decode_episode_row(r)? {
                out.push(ep);
            }
        }
        Ok(out)
    }

    pub async fn upsert_proposal(&self, p: &ProposalRecord) -> Result<(), LearningError> {
        let payload_json = serde_json::to_value(&p.proposed_payload)
            .map_err(|e| LearningError::Database(e.to_string()))?;
        let sec_json = serde_json::to_value(&p.security_report)
            .map_err(|e| LearningError::Database(e.to_string()))?;
        sqlx::query(
            "INSERT INTO learning_proposals (
                proposal_id, trigger_source, kind, status, impact_level, scope, target_key,
                title_vi, rationale_vi, before_content, after_content, diff_preview,
                proposed_payload, security_report, source_scan_id, source_feedback_id,
                applied_revision_id, decision_reason, created_at, decided_at
             ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20)
             ON CONFLICT (proposal_id) DO UPDATE SET
                status = EXCLUDED.status,
                applied_revision_id = EXCLUDED.applied_revision_id,
                decision_reason = EXCLUDED.decision_reason,
                decided_at = EXCLUDED.decided_at",
        )
        .bind(p.proposal_id)
        .bind(trigger_to_str(p.trigger_source))
        .bind(proposal_kind_to_str(p.kind))
        .bind(proposal_status_to_str(p.status))
        .bind(impact_to_str(p.impact_level))
        .bind(scope_to_str(p.scope))
        .bind(&p.target_key)
        .bind(&p.title_vi)
        .bind(&p.rationale_vi)
        .bind(&p.before_content)
        .bind(&p.after_content)
        .bind(&p.diff_preview)
        .bind(payload_json)
        .bind(sec_json)
        .bind(p.source_scan_id)
        .bind(p.source_feedback_id)
        .bind(p.applied_revision_id)
        .bind(p.decision_reason.as_deref())
        .bind(p.created_at)
        .bind(p.decided_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn load_proposals(&self) -> Result<Vec<ProposalRecord>, LearningError> {
        let rows = sqlx::query(
            "SELECT proposal_id, trigger_source, kind, status, impact_level, scope, target_key,
                    title_vi, rationale_vi, before_content, after_content, diff_preview,
                    proposed_payload, security_report, source_scan_id, source_feedback_id,
                    applied_revision_id, decision_reason, created_at, decided_at
             FROM learning_proposals
             ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let payload_val: serde_json::Value = r.try_get("proposed_payload").map_err(db_err)?;
            let sec_val: serde_json::Value = r.try_get("security_report").map_err(db_err)?;
            let proposed_payload: ProposedPayload = serde_json::from_value(payload_val)
                .map_err(|e| LearningError::Database(e.to_string()))?;
            let security_report: SecurityScanReport = serde_json::from_value(sec_val)
                .map_err(|e| LearningError::Database(e.to_string()))?;

            let trigger_s: String = r.try_get("trigger_source").map_err(db_err)?;
            let kind_s: String = r.try_get("kind").map_err(db_err)?;
            let status_s: String = r.try_get("status").map_err(db_err)?;
            let impact_s: String = r.try_get("impact_level").map_err(db_err)?;
            let scope_s: String = r.try_get("scope").map_err(db_err)?;

            out.push(ProposalRecord {
                proposal_id: r.try_get("proposal_id").map_err(db_err)?,
                trigger_source: parse_trigger(&trigger_s)
                    .unwrap_or(LearningTriggerSource::PeriodicReview),
                kind: parse_proposal_kind(&kind_s).unwrap_or(ProposalKind::CreateSkill),
                status: parse_proposal_status(&status_s).unwrap_or(ProposalStatus::PendingReview),
                impact_level: parse_impact(&impact_s).unwrap_or(ProposalImpact::High),
                scope: parse_scope_str(&scope_s).unwrap_or(shared_contract::SkillScope::Global),
                target_key: r.try_get("target_key").map_err(db_err)?,
                title_vi: r.try_get("title_vi").map_err(db_err)?,
                rationale_vi: r.try_get("rationale_vi").map_err(db_err)?,
                before_content: r.try_get("before_content").map_err(db_err)?,
                after_content: r.try_get("after_content").map_err(db_err)?,
                diff_preview: r.try_get("diff_preview").map_err(db_err)?,
                proposed_payload,
                security_report,
                source_scan_id: r.try_get("source_scan_id").map_err(db_err)?,
                source_feedback_id: r.try_get("source_feedback_id").map_err(db_err)?,
                applied_revision_id: r.try_get("applied_revision_id").map_err(db_err)?,
                decision_reason: r.try_get("decision_reason").map_err(db_err)?,
                created_at: r.try_get("created_at").map_err(db_err)?,
                decided_at: r.try_get("decided_at").map_err(db_err)?,
            });
        }
        Ok(out)
    }

    pub async fn insert_revision(&self, rev: &RevisionRecord) -> Result<(), LearningError> {
        let before_json = rev
            .before_snapshot
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| LearningError::Database(e.to_string()))?;
        let after_json = serde_json::to_value(&rev.after_snapshot)
            .map_err(|e| LearningError::Database(e.to_string()))?;
        sqlx::query(
            "INSERT INTO learning_revisions (
                revision_id, target_kind, target_key, version, proposal_id,
                summary_vi, before_snapshot, after_snapshot, created_at
             ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
             ON CONFLICT (revision_id) DO NOTHING",
        )
        .bind(rev.revision_id)
        .bind(revision_target_to_str(rev.target_kind))
        .bind(&rev.target_key)
        .bind(i32::try_from(rev.version.max(1)).unwrap_or(i32::MAX))
        .bind(rev.proposal_id)
        .bind(&rev.summary_vi)
        .bind(before_json)
        .bind(after_json)
        .bind(rev.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn load_revisions(&self) -> Result<Vec<RevisionRecord>, LearningError> {
        let rows = sqlx::query(
            "SELECT revision_id, target_kind, target_key, version, proposal_id,
                    summary_vi, before_snapshot, after_snapshot, created_at
             FROM learning_revisions
             ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let kind_s: String = r.try_get("target_kind").map_err(db_err)?;
            let Some(target_kind) = parse_revision_target(&kind_s) else {
                continue;
            };
            let before_val: Option<serde_json::Value> =
                r.try_get("before_snapshot").map_err(db_err)?;
            let after_val: serde_json::Value = r.try_get("after_snapshot").map_err(db_err)?;
            let before_snapshot: Option<RevisionSnapshot> = before_val
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| LearningError::Database(e.to_string()))?;
            let after_snapshot: RevisionSnapshot = serde_json::from_value(after_val)
                .map_err(|e| LearningError::Database(e.to_string()))?;
            let ver_i32: i32 = r.try_get("version").map_err(db_err)?;

            out.push(RevisionRecord {
                revision_id: r.try_get("revision_id").map_err(db_err)?,
                target_kind,
                target_key: r.try_get("target_key").map_err(db_err)?,
                version: u32::try_from(ver_i32.max(1)).unwrap_or(1),
                proposal_id: r.try_get("proposal_id").map_err(db_err)?,
                summary_vi: r.try_get("summary_vi").map_err(db_err)?,
                before_snapshot,
                after_snapshot,
                created_at: r.try_get("created_at").map_err(db_err)?,
            });
        }
        Ok(out)
    }

    pub async fn insert_timeline_event(
        &self,
        ev: &LearningTimelineEvent,
    ) -> Result<(), LearningError> {
        sqlx::query(
            "INSERT INTO learning_timeline_events (
                event_id, event_type, title_vi, detail_vi,
                target_key, proposal_id, revision_id, created_at
             ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(ev.event_id)
        .bind(&ev.event_type)
        .bind(&ev.title_vi)
        .bind(&ev.detail_vi)
        .bind(ev.target_key.as_deref())
        .bind(ev.proposal_id)
        .bind(ev.revision_id)
        .bind(ev.created_at)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(())
    }

    pub async fn load_timeline(
        &self,
        limit: i64,
    ) -> Result<Vec<LearningTimelineEvent>, LearningError> {
        let rows = sqlx::query(
            "SELECT event_id, event_type, title_vi, detail_vi,
                    target_key, proposal_id, revision_id, created_at
             FROM learning_timeline_events
             ORDER BY created_at DESC
             LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let created_at: DateTime<Utc> = r.try_get("created_at").map_err(db_err)?;
            out.push(LearningTimelineEvent {
                event_id: r.try_get("event_id").map_err(db_err)?,
                event_type: r.try_get("event_type").map_err(db_err)?,
                title_vi: r.try_get("title_vi").map_err(db_err)?,
                detail_vi: r.try_get("detail_vi").map_err(db_err)?,
                target_key: r.try_get("target_key").map_err(db_err)?,
                proposal_id: r.try_get("proposal_id").map_err(db_err)?,
                revision_id: r.try_get("revision_id").map_err(db_err)?,
                created_at,
            });
        }
        Ok(out)
    }
}

fn decode_episode_row(r: &sqlx::postgres::PgRow) -> Result<Option<EpisodeRecord>, LearningError> {
    let ch_s: String = r.try_get("channel").map_err(db_err)?;
    let Some(channel) = crate::markdown_format::parse_channel_str(&ch_s) else {
        return Ok(None);
    };
    let risk_s: String = r.try_get("risk_level").map_err(db_err)?;
    let Some(risk_level) = parse_risk(&risk_s) else {
        return Ok(None);
    };
    let score_i16: i16 = r.try_get("risk_score").map_err(db_err)?;
    let verdict_s: Option<String> = r.try_get("feedback_verdict").map_err(db_err)?;
    Ok(Some(EpisodeRecord {
        scan_id: r.try_get("scan_id").map_err(db_err)?,
        channel,
        target_preview: r.try_get("target_preview").map_err(db_err)?,
        host: r.try_get("host").map_err(db_err)?,
        risk_level,
        risk_score: u8::try_from(score_i16.clamp(0, 100)).unwrap_or(0),
        specialist_spread: 0,
        signals: r.try_get("signals").map_err(db_err)?,
        summary_vi: r.try_get("summary_vi").map_err(db_err)?,
        feedback_verdict: verdict_s.as_deref().and_then(parse_verdict),
        feedback_note: r.try_get("feedback_note").map_err(db_err)?,
        feedback_client_id: None,
        applied_skill_ids: r.try_get("applied_skill_ids").map_err(db_err)?,
        reviewed_at: r.try_get("reviewed_at").map_err(db_err)?,
        created_at: r.try_get("created_at").map_err(db_err)?,
    }))
}

fn db_err(err: sqlx::Error) -> LearningError {
    LearningError::Database(err.to_string())
}

const fn memory_kind_to_str(k: MemoryKind) -> &'static str {
    match k {
        MemoryKind::GlobalMemory => "GLOBAL_MEMORY",
        MemoryKind::UserProfile => "USER_PROFILE",
    }
}

fn parse_memory_kind(s: &str) -> Option<MemoryKind> {
    match s {
        "GLOBAL_MEMORY" => Some(MemoryKind::GlobalMemory),
        "USER_PROFILE" => Some(MemoryKind::UserProfile),
        _ => None,
    }
}

const fn risk_to_str(r: RiskLevel) -> &'static str {
    match r {
        RiskLevel::Low => "LOW",
        RiskLevel::Medium => "MEDIUM",
        RiskLevel::High => "HIGH",
        RiskLevel::Critical => "CRITICAL",
    }
}

fn parse_risk(s: &str) -> Option<RiskLevel> {
    match s {
        "LOW" => Some(RiskLevel::Low),
        "MEDIUM" => Some(RiskLevel::Medium),
        "HIGH" => Some(RiskLevel::High),
        "CRITICAL" => Some(RiskLevel::Critical),
        _ => None,
    }
}

const fn verdict_to_str(v: FeedbackVerdict) -> &'static str {
    match v {
        FeedbackVerdict::TruePositive => "TRUE_POSITIVE",
        FeedbackVerdict::FalsePositive => "FALSE_POSITIVE",
    }
}

fn parse_verdict(s: &str) -> Option<FeedbackVerdict> {
    match s {
        "TRUE_POSITIVE" => Some(FeedbackVerdict::TruePositive),
        "FALSE_POSITIVE" => Some(FeedbackVerdict::FalsePositive),
        _ => None,
    }
}

const fn trigger_to_str(t: LearningTriggerSource) -> &'static str {
    match t {
        LearningTriggerSource::Feedback => "FEEDBACK",
        LearningTriggerSource::PeriodicReview => "PERIODIC_REVIEW",
        LearningTriggerSource::ManualTeach => "MANUAL_TEACH",
    }
}

fn parse_trigger(s: &str) -> Option<LearningTriggerSource> {
    match s {
        "FEEDBACK" => Some(LearningTriggerSource::Feedback),
        "PERIODIC_REVIEW" => Some(LearningTriggerSource::PeriodicReview),
        "MANUAL_TEACH" => Some(LearningTriggerSource::ManualTeach),
        _ => None,
    }
}

const fn proposal_kind_to_str(k: ProposalKind) -> &'static str {
    match k {
        ProposalKind::CreateSkill => "CREATE_SKILL",
        ProposalKind::PatchSkill => "PATCH_SKILL",
        ProposalKind::DeprecateSkill => "DEPRECATE_SKILL",
        ProposalKind::UpsertMemory => "UPSERT_MEMORY",
        ProposalKind::PruneMemory => "PRUNE_MEMORY",
    }
}

fn parse_proposal_kind(s: &str) -> Option<ProposalKind> {
    match s {
        "CREATE_SKILL" => Some(ProposalKind::CreateSkill),
        "PATCH_SKILL" => Some(ProposalKind::PatchSkill),
        "DEPRECATE_SKILL" => Some(ProposalKind::DeprecateSkill),
        "UPSERT_MEMORY" => Some(ProposalKind::UpsertMemory),
        "PRUNE_MEMORY" => Some(ProposalKind::PruneMemory),
        _ => None,
    }
}

const fn proposal_status_to_str(s: ProposalStatus) -> &'static str {
    match s {
        ProposalStatus::PendingReview => "PENDING_REVIEW",
        ProposalStatus::AutoApplied => "AUTO_APPLIED",
        ProposalStatus::Approved => "APPROVED",
        ProposalStatus::Rejected => "REJECTED",
        ProposalStatus::BlockedSecurity => "BLOCKED_SECURITY",
        ProposalStatus::RolledBack => "ROLLED_BACK",
    }
}

fn parse_proposal_status(s: &str) -> Option<ProposalStatus> {
    match s {
        "PENDING_REVIEW" => Some(ProposalStatus::PendingReview),
        "AUTO_APPLIED" => Some(ProposalStatus::AutoApplied),
        "APPROVED" => Some(ProposalStatus::Approved),
        "REJECTED" => Some(ProposalStatus::Rejected),
        "BLOCKED_SECURITY" => Some(ProposalStatus::BlockedSecurity),
        "ROLLED_BACK" => Some(ProposalStatus::RolledBack),
        _ => None,
    }
}

const fn impact_to_str(i: ProposalImpact) -> &'static str {
    match i {
        ProposalImpact::Low => "LOW",
        ProposalImpact::High => "HIGH",
    }
}

fn parse_impact(s: &str) -> Option<ProposalImpact> {
    match s {
        "LOW" => Some(ProposalImpact::Low),
        "HIGH" => Some(ProposalImpact::High),
        _ => None,
    }
}

const fn revision_target_to_str(t: RevisionTargetKind) -> &'static str {
    match t {
        RevisionTargetKind::Skill => "SKILL",
        RevisionTargetKind::Memory => "MEMORY",
    }
}

fn parse_revision_target(s: &str) -> Option<RevisionTargetKind> {
    match s {
        "SKILL" => Some(RevisionTargetKind::Skill),
        "MEMORY" => Some(RevisionTargetKind::Memory),
        _ => None,
    }
}
