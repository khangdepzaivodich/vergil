use crate::error::IntelError;
use crate::threshold_tuner::{compute_adjusted_thresholds, AdaptiveThresholdProvider};
use agent_harness::ThresholdProvider;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use shared_contract::{
    AgentFinding, FeedbackRequest, FeedbackResponse, FeedbackVerdict, PaginatedResult,
    PaginationMeta, RecommendedAction, RiskLevel, ScanChannel, ScanHistoryQuery, ScanReport,
    ThreatEntry, ThreatIndicatorType, ThreatListKind, ThreatSyncQuery, VerifyQuestion,
};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use tokio::sync::RwLock;
use url::Url;
use uuid::Uuid;

const MAX_MEMORY_SCANS: usize = 500;
const COMMUNITY_QUORUM_MIN_CLIENTS: usize = 3;

const PROTECTED_OFFICIAL_DOMAINS: &[&str] = &[
    "momo.vn",
    "zalopay.vn",
    "vnpay.vn",
    "vietcombank.com.vn",
    "techcombank.com",
    "bidv.com.vn",
    "agribank.com.vn",
    "mbbank.com.vn",
    "vpbank.com.vn",
    "acb.com.vn",
    "tpb.vn",
    "sacombank.com.vn",
    "vietinbank.vn",
    "shopee.vn",
    "lazada.vn",
    "tiki.vn",
    "dichvucong.gov.vn",
    "gdt.gov.vn",
    "vneid.gov.vn",
    "baohiemxahoi.gov.vn",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmissionOutcome {
    pub response: FeedbackResponse,
    pub replayed: bool,
}

#[derive(Debug, Clone)]
struct StoredFeedback {
    response: FeedbackResponse,
    request_hash: String,
    channel: ScanChannel,
    indicator_host: Option<String>,
    client_id: Option<Uuid>,
}

#[derive(Default)]
struct MemoryState {
    scans: VecDeque<(Option<Uuid>, ScanReport)>,
    feedback_by_key: HashMap<String, StoredFeedback>,
    threats: Vec<ThreatEntry>,
}

/// Unified intelligence & history store backed by PostgreSQL (`sqlx`) in production
/// with a bounded in-memory fallback when `DATABASE_URL` is not configured.
pub struct IntelStore {
    db: Option<PgPool>,
    memory: RwLock<MemoryState>,
    thresholds: Arc<AdaptiveThresholdProvider>,
}

impl IntelStore {
    #[must_use]
    pub fn new(db: Option<PgPool>) -> Self {
        Self {
            db,
            memory: RwLock::new(MemoryState::default()),
            thresholds: Arc::new(AdaptiveThresholdProvider::new()),
        }
    }

    #[must_use]
    pub fn threshold_provider(&self) -> Arc<dyn ThresholdProvider> {
        Arc::clone(&self.thresholds) as Arc<dyn ThresholdProvider>
    }

    pub async fn save_scan(
        &self,
        report: &ScanReport,
        client_id: Option<Uuid>,
    ) -> Result<(), IntelError> {
        if let Some(pool) = &self.db {
            let reasons_json = serde_json::to_value(&report.reasons_vi)
                .map_err(|e| IntelError::Database(e.to_string()))?;
            let questions_json = serde_json::to_value(&report.verify_questions)
                .map_err(|e| IntelError::Database(e.to_string()))?;
            let findings_json = serde_json::to_value(&report.agent_findings)
                .map_err(|e| IntelError::Database(e.to_string()))?;

            sqlx::query(
                "INSERT INTO scans (
                    scan_id, schema_version, client_id, channel, target_preview,
                    risk_level, risk_score, recommended_action, headline_vi, explanation_vi,
                    reasons_vi, verify_questions, shareable_summary_vi, agent_findings,
                    total_latency_ms, created_at
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)
                ON CONFLICT (scan_id) DO NOTHING",
            )
            .bind(report.scan_id)
            .bind(&report.schema_version)
            .bind(client_id)
            .bind(channel_to_db(report.channel))
            .bind(&report.target_preview)
            .bind(risk_to_db(report.risk_level))
            .bind(i16::from(report.risk_score))
            .bind(action_to_db(report.recommended_action))
            .bind(&report.headline_vi)
            .bind(&report.explanation_vi)
            .bind(reasons_json)
            .bind(questions_json)
            .bind(&report.shareable_summary_vi)
            .bind(findings_json)
            .bind(i32::try_from(report.total_latency_ms).unwrap_or(i32::MAX))
            .bind(report.created_at)
            .execute(pool)
            .await
            .map_err(|e| IntelError::Database(e.to_string()))?;

            return Ok(());
        }

        let mut mem = self.memory.write().await;
        if mem.scans.len() >= MAX_MEMORY_SCANS {
            mem.scans.pop_back();
        }
        mem.scans.push_front((client_id, report.clone()));
        Ok(())
    }

    pub async fn get_scan(&self, scan_id: Uuid) -> Result<Option<ScanReport>, IntelError> {
        if let Some(pool) = &self.db {
            let row = sqlx::query(
                "SELECT scan_id, schema_version, channel, target_preview, risk_level,
                        risk_score, recommended_action, headline_vi, explanation_vi,
                        reasons_vi, verify_questions, shareable_summary_vi, agent_findings,
                        total_latency_ms, created_at
                 FROM scans WHERE scan_id = $1",
            )
            .bind(scan_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| IntelError::Database(e.to_string()))?;

            return row.map(|r| decode_scan_row(&r)).transpose();
        }

        let mem = self.memory.read().await;
        Ok(mem
            .scans
            .iter()
            .find(|(_, r)| r.scan_id == scan_id)
            .map(|(_, r)| r.clone()))
    }

    pub async fn list_scans(
        &self,
        query: &ScanHistoryQuery,
        page: u32,
        page_size: u32,
    ) -> Result<PaginatedResult<ScanReport>, IntelError> {
        if let Some(pool) = &self.db {
            let channel_filter = query.channel.map(channel_to_db);
            let risk_filter = query.risk_level.map(risk_to_db);
            let offset = i64::from(page.saturating_sub(1)) * i64::from(page_size);

            let total_items: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::BIGINT FROM scans
                 WHERE ($1::TEXT IS NULL OR channel = $1)
                   AND ($2::TEXT IS NULL OR risk_level = $2)
                   AND ($3::UUID IS NULL OR client_id = $3)",
            )
            .bind(channel_filter)
            .bind(risk_filter)
            .bind(query.client_id)
            .fetch_one(pool)
            .await
            .map_err(|e| IntelError::Database(e.to_string()))?;

            let rows = sqlx::query(
                "SELECT scan_id, schema_version, channel, target_preview, risk_level,
                        risk_score, recommended_action, headline_vi, explanation_vi,
                        reasons_vi, verify_questions, shareable_summary_vi, agent_findings,
                        total_latency_ms, created_at
                 FROM scans
                 WHERE ($1::TEXT IS NULL OR channel = $1)
                   AND ($2::TEXT IS NULL OR risk_level = $2)
                   AND ($3::UUID IS NULL OR client_id = $3)
                 ORDER BY created_at DESC
                 LIMIT $4 OFFSET $5",
            )
            .bind(channel_filter)
            .bind(risk_filter)
            .bind(query.client_id)
            .bind(i64::from(page_size))
            .bind(offset)
            .fetch_all(pool)
            .await
            .map_err(|e| IntelError::Database(e.to_string()))?;

            let mut data = Vec::with_capacity(rows.len());
            for r in &rows {
                data.push(decode_scan_row(r)?);
            }
            let total_u64 = u64::try_from(total_items.max(0)).unwrap_or(0);
            return Ok(PaginatedResult {
                data,
                pagination: PaginationMeta::from_totals(page, page_size, total_u64),
            });
        }

        let mem = self.memory.read().await;
        let filtered: Vec<ScanReport> = mem
            .scans
            .iter()
            .filter(|(cid, report)| {
                query.channel.is_none_or(|c| report.channel == c)
                    && query.risk_level.is_none_or(|r| report.risk_level == r)
                    && query.client_id.is_none_or(|id| *cid == Some(id))
            })
            .map(|(_, r)| r.clone())
            .collect();

        let total_items = u64::try_from(filtered.len()).unwrap_or(0);
        let start = usize::try_from(page.saturating_sub(1))
            .unwrap_or(0)
            .saturating_mul(usize::try_from(page_size).unwrap_or(20));
        let limit = usize::try_from(page_size).unwrap_or(20);
        let data = filtered.into_iter().skip(start).take(limit).collect();

        Ok(PaginatedResult {
            data,
            pagination: PaginationMeta::from_totals(page, page_size, total_items),
        })
    }

    /// Atomically claims `idempotency_key`, replays identical payloads (`replayed: true`),
    /// and rejects reused keys with mismatched payloads (`IntelError::IdempotencyKeyReused`).
    pub async fn submit_feedback(
        &self,
        req: &FeedbackRequest,
        idempotency_key: &str,
    ) -> Result<SubmissionOutcome, IntelError> {
        let request_hash = compute_feedback_hash(req);

        if let Some(pool) = &self.db {
            return self
                .submit_feedback_pg(pool, req, idempotency_key, &request_hash)
                .await;
        }

        let mut mem = self.memory.write().await;
        if let Some(existing) = mem.feedback_by_key.get(idempotency_key) {
            if existing.request_hash == request_hash {
                let mut replayed = existing.response.clone();
                replayed.replayed = true;
                return Ok(SubmissionOutcome {
                    response: replayed,
                    replayed: true,
                });
            }
            return Err(IntelError::IdempotencyKeyReused);
        }

        let Some(scan) = mem
            .scans
            .iter()
            .find(|(_, s)| s.scan_id == req.scan_id)
            .map(|(_, s)| s.clone())
        else {
            return Err(IntelError::ScanNotFound);
        };

        let response = FeedbackResponse {
            feedback_id: Uuid::new_v4(),
            scan_id: req.scan_id,
            verdict: req.verdict,
            created_at: Utc::now(),
            replayed: false,
        };
        let indicator_host = extract_host_from_preview(&scan.target_preview);
        mem.feedback_by_key.insert(
            idempotency_key.to_owned(),
            StoredFeedback {
                response: response.clone(),
                request_hash,
                channel: scan.channel,
                indicator_host: indicator_host.clone(),
                client_id: req.client_id,
            },
        );

        let (tp, fp) = mem
            .feedback_by_key
            .values()
            .filter(|f| f.channel == scan.channel)
            .fold((0_u64, 0_u64), |(tp, fp), f| match f.response.verdict {
                FeedbackVerdict::TruePositive => (tp + 1, fp),
                FeedbackVerdict::FalsePositive => (tp, fp + 1),
            });
        self.thresholds
            .update_channel(scan.channel, compute_adjusted_thresholds(tp, fp));

        if let Some(host) = indicator_host {
            promote_community_threat_memory(&mut mem, &host, req.verdict);
        }

        Ok(SubmissionOutcome {
            response,
            replayed: false,
        })
    }

    async fn submit_feedback_pg(
        &self,
        pool: &PgPool,
        req: &FeedbackRequest,
        idempotency_key: &str,
        request_hash: &str,
    ) -> Result<SubmissionOutcome, IntelError> {
        let feedback_id = Uuid::new_v4();
        let inserted = sqlx::query(
            "INSERT INTO feedback (
                feedback_id, scan_id, client_id, verdict, note, idempotency_key, request_hash
             ) VALUES ($1,$2,$3,$4,$5,$6,$7)
             ON CONFLICT (idempotency_key) DO NOTHING
             RETURNING feedback_id, scan_id, verdict, created_at",
        )
        .bind(feedback_id)
        .bind(req.scan_id)
        .bind(req.client_id)
        .bind(verdict_to_db(req.verdict))
        .bind(req.note.as_deref())
        .bind(idempotency_key)
        .bind(request_hash)
        .fetch_optional(pool)
        .await;

        match inserted {
            Ok(Some(row)) => {
                let response = FeedbackResponse {
                    feedback_id: row.try_get("feedback_id").map_err(db_err)?,
                    scan_id: row.try_get("scan_id").map_err(db_err)?,
                    verdict: parse_verdict(
                        row.try_get::<String, _>("verdict")
                            .map_err(db_err)?
                            .as_str(),
                    )?,
                    created_at: row.try_get("created_at").map_err(db_err)?,
                    replayed: false,
                };
                self.recompute_pg_intelligence(pool, req.scan_id, req.verdict)
                    .await;
                Ok(SubmissionOutcome {
                    response,
                    replayed: false,
                })
            }
            Ok(None) => {
                let existing = sqlx::query(
                    "SELECT feedback_id, scan_id, verdict, request_hash, created_at
                     FROM feedback WHERE idempotency_key = $1",
                )
                .bind(idempotency_key)
                .fetch_one(pool)
                .await
                .map_err(db_err)?;

                let existing_hash: String = existing.try_get("request_hash").map_err(db_err)?;
                if existing_hash != request_hash {
                    return Err(IntelError::IdempotencyKeyReused);
                }

                let response = FeedbackResponse {
                    feedback_id: existing.try_get("feedback_id").map_err(db_err)?,
                    scan_id: existing.try_get("scan_id").map_err(db_err)?,
                    verdict: parse_verdict(
                        existing
                            .try_get::<String, _>("verdict")
                            .map_err(db_err)?
                            .as_str(),
                    )?,
                    created_at: existing.try_get("created_at").map_err(db_err)?,
                    replayed: true,
                };
                Ok(SubmissionOutcome {
                    response,
                    replayed: true,
                })
            }
            Err(err) => {
                if let sqlx::Error::Database(db_e) = &err {
                    if db_e.code().as_deref() == Some("23503") {
                        return Err(IntelError::ScanNotFound);
                    }
                }
                Err(db_err(err))
            }
        }
    }

    async fn recompute_pg_intelligence(
        &self,
        pool: &PgPool,
        scan_id: Uuid,
        verdict: FeedbackVerdict,
    ) {
        let Ok(Some(scan)) = self.get_scan(scan_id).await else {
            return;
        };
        let channel_str = channel_to_db(scan.channel);
        if let Ok(row) = sqlx::query(
            "SELECT
                COUNT(*) FILTER (WHERE f.verdict = 'TRUE_POSITIVE')::BIGINT AS tp,
                COUNT(*) FILTER (WHERE f.verdict = 'FALSE_POSITIVE')::BIGINT AS fp
             FROM feedback f
             JOIN scans s ON s.scan_id = f.scan_id
             WHERE s.channel = $1 AND f.created_at >= NOW() - INTERVAL '7 days'",
        )
        .bind(channel_str)
        .fetch_one(pool)
        .await
        {
            let tp = u64::try_from(row.try_get::<i64, _>("tp").unwrap_or(0).max(0)).unwrap_or(0);
            let fp = u64::try_from(row.try_get::<i64, _>("fp").unwrap_or(0).max(0)).unwrap_or(0);
            self.thresholds
                .update_channel(scan.channel, compute_adjusted_thresholds(tp, fp));
        }

        if let Some(host) = extract_host_from_preview(&scan.target_preview) {
            if verdict == FeedbackVerdict::TruePositive && is_protected_official(&host) {
                return;
            }
            let pattern = format!("%{host}%");
            if let Ok(distinct_clients) = sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(DISTINCT f.client_id)::BIGINT
                 FROM feedback f
                 JOIN scans s ON s.scan_id = f.scan_id
                 WHERE f.verdict = $1
                   AND f.client_id IS NOT NULL
                   AND s.target_preview ILIKE $2
                   AND f.created_at >= NOW() - INTERVAL '7 days'",
            )
            .bind(verdict_to_db(verdict))
            .bind(pattern)
            .fetch_one(pool)
            .await
            {
                if usize::try_from(distinct_clients.max(0)).unwrap_or(0)
                    >= COMMUNITY_QUORUM_MIN_CLIENTS
                {
                    let list_kind = match verdict {
                        FeedbackVerdict::TruePositive => "BLACKLIST",
                        FeedbackVerdict::FalsePositive => "WHITELIST",
                    };
                    let _ = sqlx::query(
                        "INSERT INTO threats (
                            threat_id, list_kind, indicator_type, indicator_value,
                            reason_vi, confidence, is_active, updated_at
                         ) VALUES ($1,$2,'DOMAIN',$3,$4,0.88,TRUE,NOW())
                         ON CONFLICT (list_kind, indicator_type, indicator_value)
                         DO UPDATE SET updated_at = NOW(), is_active = TRUE",
                    )
                    .bind(Uuid::new_v4())
                    .bind(list_kind)
                    .bind(&host)
                    .bind("Tổng hợp từ phản hồi đồng thuận của cộng đồng Vergil.")
                    .execute(pool)
                    .await;
                }
            }
        }
    }

    pub async fn list_threats(
        &self,
        query: &ThreatSyncQuery,
        page: u32,
        page_size: u32,
    ) -> Result<PaginatedResult<ThreatEntry>, IntelError> {
        if let Some(pool) = &self.db {
            let kind_filter = query.list_kind.map(list_kind_to_db);
            let offset = i64::from(page.saturating_sub(1)) * i64::from(page_size);

            let total_items: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::BIGINT FROM threats
                 WHERE ($1::TEXT IS NULL OR list_kind = $1)
                   AND ($2::TIMESTAMPTZ IS NULL OR updated_at > $2)",
            )
            .bind(kind_filter)
            .bind(query.updated_after)
            .fetch_one(pool)
            .await
            .map_err(db_err)?;

            let rows = sqlx::query(
                "SELECT threat_id, list_kind, indicator_type, indicator_value,
                        reason_vi, confidence, updated_at, is_active
                 FROM threats
                 WHERE ($1::TEXT IS NULL OR list_kind = $1)
                   AND ($2::TIMESTAMPTZ IS NULL OR updated_at > $2)
                 ORDER BY updated_at ASC, threat_id ASC
                 LIMIT $3 OFFSET $4",
            )
            .bind(kind_filter)
            .bind(query.updated_after)
            .bind(i64::from(page_size))
            .bind(offset)
            .fetch_all(pool)
            .await
            .map_err(db_err)?;

            let mut data = Vec::with_capacity(rows.len());
            for row in &rows {
                data.push(decode_threat_row(row)?);
            }
            let total_u64 = u64::try_from(total_items.max(0)).unwrap_or(0);
            return Ok(PaginatedResult {
                data,
                pagination: PaginationMeta::from_totals(page, page_size, total_u64),
            });
        }

        let mem = self.memory.read().await;
        let mut filtered: Vec<ThreatEntry> = mem
            .threats
            .iter()
            .filter(|t| {
                query.list_kind.is_none_or(|k| t.list_kind == k)
                    && query.updated_after.is_none_or(|ts| t.updated_at > ts)
            })
            .cloned()
            .collect();
        filtered.sort_by_key(|t| (t.updated_at, t.threat_id));

        let total_items = u64::try_from(filtered.len()).unwrap_or(0);
        let start = usize::try_from(page.saturating_sub(1))
            .unwrap_or(0)
            .saturating_mul(usize::try_from(page_size).unwrap_or(20));
        let limit = usize::try_from(page_size).unwrap_or(20);
        let data = filtered.into_iter().skip(start).take(limit).collect();

        Ok(PaginatedResult {
            data,
            pagination: PaginationMeta::from_totals(page, page_size, total_items),
        })
    }
}

fn promote_community_threat_memory(mem: &mut MemoryState, host: &str, verdict: FeedbackVerdict) {
    if verdict == FeedbackVerdict::TruePositive && is_protected_official(host) {
        return;
    }
    let distinct_clients: HashSet<Uuid> = mem
        .feedback_by_key
        .values()
        .filter(|f| f.response.verdict == verdict && f.indicator_host.as_deref() == Some(host))
        .filter_map(|f| f.client_id)
        .collect();

    if distinct_clients.len() < COMMUNITY_QUORUM_MIN_CLIENTS {
        return;
    }

    let list_kind = match verdict {
        FeedbackVerdict::TruePositive => ThreatListKind::Blacklist,
        FeedbackVerdict::FalsePositive => ThreatListKind::Whitelist,
    };

    if let Some(existing) = mem.threats.iter_mut().find(|t| {
        t.list_kind == list_kind
            && t.indicator_type == ThreatIndicatorType::Domain
            && t.indicator_value == host
    }) {
        existing.updated_at = Utc::now();
        existing.is_active = true;
        return;
    }

    mem.threats.push(ThreatEntry {
        threat_id: Uuid::new_v4(),
        list_kind,
        indicator_type: ThreatIndicatorType::Domain,
        indicator_value: host.to_owned(),
        reason_vi: Some("Tổng hợp từ phản hồi đồng thuận của cộng đồng Vergil.".to_owned()),
        confidence: 0.88,
        updated_at: Utc::now(),
        is_active: true,
    });
}

fn compute_feedback_hash(req: &FeedbackRequest) -> String {
    let canonical = format!(
        "{}|{}|{}|{}",
        req.scan_id,
        verdict_to_db(req.verdict),
        req.note.as_deref().unwrap_or(""),
        req.client_id.map_or_else(String::new, |id| id.to_string())
    );
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

fn extract_host_from_preview(preview: &str) -> Option<String> {
    let parsed = Url::parse(preview).ok()?;
    parsed.host_str().map(str::to_ascii_lowercase)
}

fn is_protected_official(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    PROTECTED_OFFICIAL_DOMAINS
        .iter()
        .any(|d| normalized == *d || normalized.ends_with(&format!(".{d}")))
}

fn db_err(e: sqlx::Error) -> IntelError {
    IntelError::Database(e.to_string())
}

fn channel_to_db(c: ScanChannel) -> &'static str {
    match c {
        ScanChannel::WebUrl => "WEB_URL",
        ScanChannel::ChatText => "CHAT_TEXT",
        ScanChannel::ChatImage => "CHAT_IMAGE",
        ScanChannel::FileDownload => "FILE_DOWNLOAD",
        ScanChannel::RemoteAccess => "REMOTE_ACCESS",
    }
}

fn parse_channel(s: &str) -> Result<ScanChannel, IntelError> {
    match s {
        "WEB_URL" => Ok(ScanChannel::WebUrl),
        "CHAT_TEXT" => Ok(ScanChannel::ChatText),
        "CHAT_IMAGE" => Ok(ScanChannel::ChatImage),
        "FILE_DOWNLOAD" => Ok(ScanChannel::FileDownload),
        "REMOTE_ACCESS" => Ok(ScanChannel::RemoteAccess),
        other => Err(IntelError::Database(format!("unknown channel {other}"))),
    }
}

fn risk_to_db(r: RiskLevel) -> &'static str {
    match r {
        RiskLevel::Low => "LOW",
        RiskLevel::Medium => "MEDIUM",
        RiskLevel::High => "HIGH",
        RiskLevel::Critical => "CRITICAL",
    }
}

fn parse_risk(s: &str) -> Result<RiskLevel, IntelError> {
    match s {
        "LOW" => Ok(RiskLevel::Low),
        "MEDIUM" => Ok(RiskLevel::Medium),
        "HIGH" => Ok(RiskLevel::High),
        "CRITICAL" => Ok(RiskLevel::Critical),
        other => Err(IntelError::Database(format!("unknown risk_level {other}"))),
    }
}

fn action_to_db(a: RecommendedAction) -> &'static str {
    match a {
        RecommendedAction::Allow => "ALLOW",
        RecommendedAction::ToastWarn => "TOAST_WARN",
        RecommendedAction::OverlayBlock => "OVERLAY_BLOCK",
    }
}

fn parse_action(s: &str) -> Result<RecommendedAction, IntelError> {
    match s {
        "ALLOW" => Ok(RecommendedAction::Allow),
        "TOAST_WARN" => Ok(RecommendedAction::ToastWarn),
        "OVERLAY_BLOCK" => Ok(RecommendedAction::OverlayBlock),
        other => Err(IntelError::Database(format!(
            "unknown recommended_action {other}"
        ))),
    }
}

fn verdict_to_db(v: FeedbackVerdict) -> &'static str {
    match v {
        FeedbackVerdict::TruePositive => "TRUE_POSITIVE",
        FeedbackVerdict::FalsePositive => "FALSE_POSITIVE",
    }
}

fn parse_verdict(s: &str) -> Result<FeedbackVerdict, IntelError> {
    match s {
        "TRUE_POSITIVE" => Ok(FeedbackVerdict::TruePositive),
        "FALSE_POSITIVE" => Ok(FeedbackVerdict::FalsePositive),
        other => Err(IntelError::Database(format!("unknown verdict {other}"))),
    }
}

fn list_kind_to_db(k: ThreatListKind) -> &'static str {
    match k {
        ThreatListKind::Blacklist => "BLACKLIST",
        ThreatListKind::Whitelist => "WHITELIST",
    }
}

fn decode_scan_row(row: &sqlx::postgres::PgRow) -> Result<ScanReport, IntelError> {
    let reasons_val: serde_json::Value = row.try_get("reasons_vi").map_err(db_err)?;
    let questions_val: serde_json::Value = row.try_get("verify_questions").map_err(db_err)?;
    let findings_val: serde_json::Value = row.try_get("agent_findings").map_err(db_err)?;

    let reasons_vi: Vec<String> =
        serde_json::from_value(reasons_val).map_err(|e| IntelError::Database(e.to_string()))?;
    let verify_questions: Vec<VerifyQuestion> =
        serde_json::from_value(questions_val).map_err(|e| IntelError::Database(e.to_string()))?;
    let agent_findings: Vec<AgentFinding> =
        serde_json::from_value(findings_val).map_err(|e| IntelError::Database(e.to_string()))?;

    let score_i16: i16 = row.try_get("risk_score").map_err(db_err)?;
    let latency_i32: i32 = row.try_get("total_latency_ms").map_err(db_err)?;

    Ok(ScanReport {
        schema_version: row.try_get("schema_version").map_err(db_err)?,
        scan_id: row.try_get("scan_id").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        channel: parse_channel(
            row.try_get::<String, _>("channel")
                .map_err(db_err)?
                .as_str(),
        )?,
        target_preview: row.try_get("target_preview").map_err(db_err)?,
        risk_level: parse_risk(
            row.try_get::<String, _>("risk_level")
                .map_err(db_err)?
                .as_str(),
        )?,
        risk_score: u8::try_from(score_i16.clamp(0, 100)).unwrap_or(0),
        recommended_action: parse_action(
            row.try_get::<String, _>("recommended_action")
                .map_err(db_err)?
                .as_str(),
        )?,
        headline_vi: row.try_get("headline_vi").map_err(db_err)?,
        explanation_vi: row.try_get("explanation_vi").map_err(db_err)?,
        reasons_vi,
        verify_questions,
        shareable_summary_vi: row.try_get("shareable_summary_vi").map_err(db_err)?,
        agent_findings,
        total_latency_ms: u32::try_from(latency_i32.max(0)).unwrap_or(0),
    })
}

fn decode_threat_row(row: &sqlx::postgres::PgRow) -> Result<ThreatEntry, IntelError> {
    let list_kind = match row
        .try_get::<String, _>("list_kind")
        .map_err(db_err)?
        .as_str()
    {
        "BLACKLIST" => ThreatListKind::Blacklist,
        "WHITELIST" => ThreatListKind::Whitelist,
        other => return Err(IntelError::Database(format!("unknown list_kind {other}"))),
    };
    let indicator_type = match row
        .try_get::<String, _>("indicator_type")
        .map_err(db_err)?
        .as_str()
    {
        "DOMAIN" => ThreatIndicatorType::Domain,
        "URL" => ThreatIndicatorType::Url,
        "FILE_HASH" => ThreatIndicatorType::FileHash,
        "PHONE_OR_ACCOUNT" => ThreatIndicatorType::PhoneOrAccount,
        other => {
            return Err(IntelError::Database(format!(
                "unknown indicator_type {other}"
            )))
        }
    };
    let updated_at: DateTime<Utc> = row.try_get("updated_at").map_err(db_err)?;
    Ok(ThreatEntry {
        threat_id: row.try_get("threat_id").map_err(db_err)?,
        list_kind,
        indicator_type,
        indicator_value: row.try_get("indicator_value").map_err(db_err)?,
        reason_vi: row.try_get("reason_vi").map_err(db_err)?,
        confidence: row.try_get("confidence").map_err(db_err)?,
        updated_at,
        is_active: row.try_get("is_active").map_err(db_err)?,
    })
}
