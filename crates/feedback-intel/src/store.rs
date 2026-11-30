use crate::error::IntelError;
use crate::threshold_tuner::{compute_adjusted_thresholds, AdaptiveThresholdProvider};
use agent_harness::{RiskThresholds, ThreatLookup, ThresholdProvider};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use shared_contract::{
    AgentFinding, FeedbackRequest, FeedbackResponse, FeedbackVerdict, PaginatedResult,
    PaginationMeta, RecommendedAction, RiskLevel, ScanChannel, ScanHistoryQuery, ScanReport,
    ThreatEntry, ThreatIndicatorType, ThreatListKind, ThreatSyncQuery, VerifyQuestion,
};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use url::Url;
use uuid::Uuid;

const COMMUNITY_QUORUM_MIN_CLIENTS: usize = 3;
const THREAT_CACHE_TTL: Duration = Duration::from_secs(30);
const CLIENT_FEEDBACK_WINDOW: Duration = Duration::from_secs(10 * 60);
const CLIENT_FEEDBACK_BURST_LIMIT: usize = 10;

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

#[derive(Debug, Default)]
struct ThreatCache {
    fetched_at: Option<Instant>,
    domains: HashMap<String, ThreatListKind>,
}

/// PostgreSQL-backed intelligence & history store (`sqlx`).
/// Never fakes persistence in memory: returns `IntelError::DatabaseNotConfigured`
/// when PostgreSQL is unavailable.
pub struct IntelStore {
    db: Option<PgPool>,
    thresholds: Arc<AdaptiveThresholdProvider>,
    threat_cache: RwLock<ThreatCache>,
    client_feedback_window: Mutex<HashMap<Uuid, VecDeque<Instant>>>,
}

impl IntelStore {
    #[must_use]
    pub fn new(db: Option<PgPool>) -> Self {
        Self {
            db,
            thresholds: Arc::new(AdaptiveThresholdProvider::new()),
            threat_cache: RwLock::new(ThreatCache::default()),
            client_feedback_window: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn threshold_provider(&self) -> Arc<dyn ThresholdProvider> {
        Arc::clone(&self.thresholds) as Arc<dyn ThresholdProvider>
    }

    /// Loads persisted `channel_thresholds` and active domain threats from PostgreSQL on startup.
    pub async fn hydrate_from_db(&self) {
        let Some(pool) = &self.db else {
            return;
        };
        if let Ok(rows) = sqlx::query(
            "SELECT channel, medium_threshold, high_threshold, critical_threshold
             FROM channel_thresholds",
        )
        .fetch_all(pool)
        .await
        {
            for row in rows {
                let Ok(channel_str) = row.try_get::<String, _>("channel") else {
                    continue;
                };
                let Ok(channel) = parse_channel(&channel_str) else {
                    continue;
                };
                let medium = u8::try_from(row.try_get::<i16, _>("medium_threshold").unwrap_or(35))
                    .unwrap_or(35);
                let high = u8::try_from(row.try_get::<i16, _>("high_threshold").unwrap_or(65))
                    .unwrap_or(65);
                let critical =
                    u8::try_from(row.try_get::<i16, _>("critical_threshold").unwrap_or(85))
                        .unwrap_or(85);
                self.thresholds.update_channel(
                    channel,
                    RiskThresholds {
                        medium,
                        high,
                        critical,
                    },
                );
            }
        }
        self.refresh_threat_cache(pool).await;
    }

    async fn refresh_threat_cache(&self, pool: &PgPool) {
        if let Ok(rows) = sqlx::query(
            "SELECT list_kind, indicator_value
             FROM threats
             WHERE is_active = TRUE AND indicator_type = 'DOMAIN'",
        )
        .fetch_all(pool)
        .await
        {
            let mut next = HashMap::with_capacity(rows.len());
            for row in rows {
                let Ok(kind_str) = row.try_get::<String, _>("list_kind") else {
                    continue;
                };
                let Ok(val) = row.try_get::<String, _>("indicator_value") else {
                    continue;
                };
                let kind = match kind_str.as_str() {
                    "BLACKLIST" => ThreatListKind::Blacklist,
                    "WHITELIST" => ThreatListKind::Whitelist,
                    _ => continue,
                };
                let normalized = val.trim().trim_end_matches('.').to_ascii_lowercase();
                if normalized.is_empty() {
                    continue;
                }
                // Blacklist takes precedence if both entries ever exist.
                next.entry(normalized)
                    .and_modify(|existing| {
                        if kind == ThreatListKind::Blacklist {
                            *existing = ThreatListKind::Blacklist;
                        }
                    })
                    .or_insert(kind);
            }
            let mut guard = self.threat_cache.write().await;
            guard.domains = next;
            guard.fetched_at = Some(Instant::now());
        }
    }

    fn require_pool(&self) -> Result<&PgPool, IntelError> {
        self.db.as_ref().ok_or(IntelError::DatabaseNotConfigured)
    }

    pub async fn save_scan(
        &self,
        report: &ScanReport,
        client_id: Option<Uuid>,
    ) -> Result<(), IntelError> {
        let pool = self.require_pool()?;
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
        .map_err(db_err)?;

        Ok(())
    }

    pub async fn get_scan(&self, scan_id: Uuid) -> Result<Option<ScanReport>, IntelError> {
        let pool = self.require_pool()?;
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
        .map_err(db_err)?;

        row.map(|r| decode_scan_row(&r)).transpose()
    }

    pub async fn list_scans(
        &self,
        query: &ScanHistoryQuery,
        page: u32,
        page_size: u32,
    ) -> Result<PaginatedResult<ScanReport>, IntelError> {
        let pool = self.require_pool()?;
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
        .map_err(db_err)?;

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
        .map_err(db_err)?;

        let mut data = Vec::with_capacity(rows.len());
        for r in &rows {
            data.push(decode_scan_row(r)?);
        }
        let total_u64 = u64::try_from(total_items.max(0)).unwrap_or(0);
        Ok(PaginatedResult {
            data,
            pagination: PaginationMeta::from_totals(page, page_size, total_u64),
        })
    }

    fn allow_client_for_quorum(&self, client_id: Option<Uuid>) -> Option<Uuid> {
        let cid = client_id.filter(|id| !id.is_nil())?;
        let now = Instant::now();
        let Ok(mut map) = self.client_feedback_window.lock() else {
            return Some(cid);
        };
        if map.len() > 2048 {
            map.retain(|_, times| {
                times.retain(|ts| now.duration_since(*ts) < CLIENT_FEEDBACK_WINDOW);
                !times.is_empty()
            });
        }
        let entries = map.entry(cid).or_default();
        while let Some(&front) = entries.front() {
            if now.duration_since(front) >= CLIENT_FEEDBACK_WINDOW {
                entries.pop_front();
            } else {
                break;
            }
        }
        if entries.len() >= CLIENT_FEEDBACK_BURST_LIMIT {
            return None;
        }
        entries.push_back(now);
        Some(cid)
    }

    pub async fn submit_feedback(
        &self,
        req: &FeedbackRequest,
        idempotency_key: &str,
    ) -> Result<SubmissionOutcome, IntelError> {
        let pool = self.require_pool()?;
        let request_hash = compute_feedback_hash(req);
        let feedback_id = Uuid::new_v4();
        let quorum_client_id = self.allow_client_for_quorum(req.client_id);

        let inserted = sqlx::query(
            "INSERT INTO feedback (
                feedback_id, scan_id, client_id, verdict, note, idempotency_key, request_hash
             ) VALUES ($1,$2,$3,$4,$5,$6,$7)
             ON CONFLICT (idempotency_key) DO NOTHING
             RETURNING feedback_id, scan_id, verdict, created_at",
        )
        .bind(feedback_id)
        .bind(req.scan_id)
        .bind(quorum_client_id)
        .bind(verdict_to_db(req.verdict))
        .bind(req.note.as_deref())
        .bind(idempotency_key)
        .bind(&request_hash)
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
            let adjusted = compute_adjusted_thresholds(tp, fp).clamped();
            self.thresholds.update_channel(scan.channel, adjusted);
            let sample_count = i32::try_from(tp.saturating_add(fp)).unwrap_or(i32::MAX);
            let _ = sqlx::query(
                "INSERT INTO channel_thresholds (
                    channel, medium_threshold, high_threshold, critical_threshold, sample_count, updated_at
                 ) VALUES ($1,$2,$3,$4,$5,NOW())
                 ON CONFLICT (channel) DO UPDATE SET
                    medium_threshold = EXCLUDED.medium_threshold,
                    high_threshold = EXCLUDED.high_threshold,
                    critical_threshold = EXCLUDED.critical_threshold,
                    sample_count = EXCLUDED.sample_count,
                    updated_at = NOW()",
            )
            .bind(channel_str)
            .bind(i16::from(adjusted.medium))
            .bind(i16::from(adjusted.high))
            .bind(i16::from(adjusted.critical))
            .bind(sample_count)
            .execute(pool)
            .await;
        }

        if let Some(host) = extract_host_from_preview(&scan.target_preview) {
            if let Ok(row) = sqlx::query(
                "SELECT
                    COUNT(DISTINCT f.client_id) FILTER (WHERE f.verdict = $1)::BIGINT AS matching_clients,
                    COUNT(DISTINCT f.scan_id) FILTER (WHERE f.verdict = $1)::BIGINT AS matching_scans,
                    COUNT(DISTINCT f.client_id) FILTER (WHERE f.verdict <> $1)::BIGINT AS opposing_clients
                 FROM feedback f
                 JOIN scans s ON s.scan_id = f.scan_id
                 WHERE f.client_id IS NOT NULL
                   AND f.client_id <> '00000000-0000-0000-0000-000000000000'::uuid
                   AND s.target_preview ILIKE $2
                   AND f.created_at >= NOW() - INTERVAL '7 days'",
            )
            .bind(verdict_to_db(verdict))
            .bind(format!("%{host}%"))
            .fetch_one(pool)
            .await
            {
                let matching_clients =
                    usize::try_from(row.try_get::<i64, _>("matching_clients").unwrap_or(0).max(0))
                        .unwrap_or(0);
                let matching_scans =
                    usize::try_from(row.try_get::<i64, _>("matching_scans").unwrap_or(0).max(0))
                        .unwrap_or(0);
                let opposing_clients =
                    usize::try_from(row.try_get::<i64, _>("opposing_clients").unwrap_or(0).max(0))
                        .unwrap_or(0);

                if let Some(target_kind) = evaluate_quorum_promotion(
                    matching_clients,
                    matching_scans,
                    opposing_clients,
                    is_protected_official(&host),
                    verdict,
                ) {
                    let list_kind = list_kind_to_db(target_kind);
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
                    self.refresh_threat_cache(pool).await;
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
        let pool = self.require_pool()?;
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
        Ok(PaginatedResult {
            data,
            pagination: PaginationMeta::from_totals(page, page_size, total_u64),
        })
    }
}

#[async_trait]
impl ThreatLookup for IntelStore {
    async fn lookup_host(&self, host: &str) -> Option<ThreatListKind> {
        let pool = self.db.as_ref()?;
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if normalized.is_empty() {
            return None;
        }

        let needs_refresh = {
            let guard = self.threat_cache.read().await;
            guard
                .fetched_at
                .is_none_or(|ts| ts.elapsed() >= THREAT_CACHE_TTL)
        };
        if needs_refresh {
            self.refresh_threat_cache(pool).await;
        }

        let guard = self.threat_cache.read().await;
        if let Some(&kind) = guard.domains.get(&normalized) {
            return Some(kind);
        }
        // Check parent domain suffixes (e.g. sub.evil.xyz matches evil.xyz).
        let mut rest = normalized.as_str();
        while let Some((_, parent)) = rest.split_once('.') {
            if let Some(&kind) = guard.domains.get(parent) {
                return Some(kind);
            }
            rest = parent;
        }
        None
    }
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

#[must_use]
pub fn evaluate_quorum_promotion(
    matching_clients: usize,
    matching_scans: usize,
    opposing_clients: usize,
    is_official: bool,
    verdict: FeedbackVerdict,
) -> Option<ThreatListKind> {
    if verdict == FeedbackVerdict::TruePositive && is_official {
        return None;
    }
    if matching_clients < COMMUNITY_QUORUM_MIN_CLIENTS
        || matching_scans < COMMUNITY_QUORUM_MIN_CLIENTS
    {
        return None;
    }
    if matching_clients <= opposing_clients.saturating_mul(2) {
        return None;
    }
    Some(match verdict {
        FeedbackVerdict::TruePositive => ThreatListKind::Blacklist,
        FeedbackVerdict::FalsePositive => ThreatListKind::Whitelist,
    })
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
