use crate::commands::DesktopRuntimeState;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use shared_contract::{
    MonthlyStats, PaginatedResult, PaginationMeta, RecommendedAction, RiskLevel, ScanChannel,
    ScanHistoryQuery, ScanReport, ThreatEntry, ThreatIndicatorType, ThreatListKind,
};
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

const THREAT_SYNC_INITIAL_DELAY: Duration = Duration::from_secs(3);
const THREAT_SYNC_INTERVAL: Duration = Duration::from_secs(5 * 60);
const CURSOR_KEY_THREATS: &str = "threats_updated_after";

pub struct LocalStore {
    conn: Mutex<Connection>,
}

impl LocalStore {
    pub fn open_default() -> Result<Self, String> {
        let base_dir = dirs::data_local_dir()
            .ok_or_else(|| "Unable to resolve local application data directory".to_owned())?;
        let app_dir = base_dir.join("vn.vergil.desktop");
        fs::create_dir_all(&app_dir)
            .map_err(|e| format!("Failed creating SQLite directory: {e}"))?;
        let db_path = app_dir.join("vergil.db");
        let conn = Connection::open(db_path)
            .map_err(|e| format!("Failed opening SQLite database: {e}"))?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
            .map_err(|e| format!("Failed configuring SQLite pragmas: {e}"))?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("Failed opening in-memory SQLite: {e}"))?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn save_scan_report(&self, report: &ScanReport) -> Result<(), String> {
        let report_json = serde_json::to_string(report)
            .map_err(|e| format!("Failed serializing ScanReport: {e}"))?;
        let month_key = report.created_at.format("%Y-%m").to_string();
        let created_at = report.created_at.to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;

        conn.execute(
            "INSERT OR REPLACE INTO local_scans (
                scan_id, channel, target_preview, risk_level, risk_score,
                recommended_action, created_at, month_key, report_json
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                report.scan_id.to_string(),
                scan_channel_str(report.channel),
                report.target_preview,
                risk_level_str(report.risk_level),
                i64::from(report.risk_score),
                recommended_action_str(report.recommended_action),
                created_at,
                month_key,
                report_json,
            ],
        )
        .map_err(|e| format!("Failed persisting local scan: {e}"))?;
        Ok(())
    }

    pub fn list_scans(
        &self,
        query: &ScanHistoryQuery,
    ) -> Result<PaginatedResult<ScanReport>, String> {
        let (page, page_size) = query
            .validate()
            .map_err(|violations| format!("Invalid history query: {violations:?}"))?;
        let channel_filter = query.channel.map(scan_channel_str);
        let risk_filter = query.risk_level.map(risk_level_str);
        let offset = u64::from(page.saturating_sub(1)).saturating_mul(u64::from(page_size));
        let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);

        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;

        let total_i64: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM local_scans
                 WHERE (?1 IS NULL OR channel = ?1)
                   AND (?2 IS NULL OR risk_level = ?2)",
                params![channel_filter, risk_filter],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed counting local scans: {e}"))?;
        let total_items = u64::try_from(total_i64.max(0)).unwrap_or(0);

        let mut stmt = conn
            .prepare(
                "SELECT report_json FROM local_scans
                 WHERE (?1 IS NULL OR channel = ?1)
                   AND (?2 IS NULL OR risk_level = ?2)
                 ORDER BY created_at DESC
                 LIMIT ?3 OFFSET ?4",
            )
            .map_err(|e| format!("Failed preparing local scans query: {e}"))?;

        let rows = stmt
            .query_map(
                params![
                    channel_filter,
                    risk_filter,
                    i64::from(page_size),
                    offset_i64
                ],
                |row| row.get::<_, String>(0),
            )
            .map_err(|e| format!("Failed querying local scans: {e}"))?;

        let mut data = Vec::new();
        for row in rows {
            let json_str = row.map_err(|e| format!("Failed reading local scan row: {e}"))?;
            let report: ScanReport = serde_json::from_str(&json_str)
                .map_err(|e| format!("Failed decoding stored ScanReport: {e}"))?;
            data.push(report);
        }

        Ok(PaginatedResult {
            data,
            pagination: PaginationMeta::from_totals(page, page_size, total_items),
        })
    }

    pub fn get_monthly_stats(&self, month: &str) -> Result<MonthlyStats, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;

        let mut stmt = conn
            .prepare(
                "SELECT channel, COUNT(*) FROM local_scans
                 WHERE month_key = ?1
                   AND recommended_action IN ('TOAST_WARN', 'OVERLAY_BLOCK')
                 GROUP BY channel",
            )
            .map_err(|e| format!("Failed preparing monthly stats query: {e}"))?;

        let rows = stmt
            .query_map(params![month], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|e| format!("Failed querying monthly stats: {e}"))?;

        let mut web_blocked: u64 = 0;
        let mut chat_blocked: u64 = 0;
        let mut file_blocked: u64 = 0;

        for row in rows {
            let (channel, raw_count) =
                row.map_err(|e| format!("Failed reading monthly stats row: {e}"))?;
            let count = u64::try_from(raw_count.max(0)).unwrap_or(0);
            match channel.as_str() {
                "WEB_URL" | "REMOTE_ACCESS" => {
                    web_blocked = web_blocked.saturating_add(count);
                }
                "CHAT_TEXT" | "CHAT_IMAGE" => {
                    chat_blocked = chat_blocked.saturating_add(count);
                }
                "FILE_DOWNLOAD" => {
                    file_blocked = file_blocked.saturating_add(count);
                }
                _ => {}
            }
        }

        let total_blocked = web_blocked
            .saturating_add(chat_blocked)
            .saturating_add(file_blocked);

        Ok(MonthlyStats {
            month: month.to_owned(),
            total_blocked,
            web_blocked,
            chat_blocked,
            file_blocked,
        })
    }

    pub fn upsert_threats(&self, entries: &[ThreatEntry]) -> Result<usize, String> {
        if entries.is_empty() {
            return Ok(0);
        }

        let mut conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting threat sync transaction: {e}"))?;

        let mut max_updated: Option<DateTime<Utc>> = None;
        for entry in entries {
            let normalized_value = match entry.indicator_type {
                ThreatIndicatorType::Domain => entry
                    .indicator_value
                    .trim()
                    .trim_end_matches('.')
                    .to_ascii_lowercase(),
                ThreatIndicatorType::FileHash => entry.indicator_value.trim().to_ascii_lowercase(),
                ThreatIndicatorType::Url | ThreatIndicatorType::PhoneOrAccount => {
                    entry.indicator_value.trim().to_owned()
                }
            };

            tx.execute(
                "INSERT OR REPLACE INTO local_threats (
                    threat_id, list_kind, indicator_type, indicator_value,
                    reason_vi, confidence, updated_at, is_active
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    entry.threat_id.to_string(),
                    threat_list_kind_str(entry.list_kind),
                    threat_indicator_type_str(entry.indicator_type),
                    normalized_value,
                    entry.reason_vi,
                    entry.confidence,
                    entry.updated_at.to_rfc3339(),
                    i32::from(entry.is_active),
                ],
            )
            .map_err(|e| format!("Failed upserting local threat: {e}"))?;

            if max_updated.is_none_or(|prev| entry.updated_at > prev) {
                max_updated = Some(entry.updated_at);
            }
        }

        if let Some(latest) = max_updated {
            let existing_cursor: Option<String> = tx
                .query_row(
                    "SELECT cursor_value FROM sync_cursor WHERE cursor_key = ?1",
                    params![CURSOR_KEY_THREATS],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| format!("Failed reading sync cursor: {e}"))?;

            let should_advance = existing_cursor
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc))
                .is_none_or(|prev| latest > prev);

            if should_advance {
                tx.execute(
                    "INSERT OR REPLACE INTO sync_cursor (cursor_key, cursor_value) VALUES (?1, ?2)",
                    params![CURSOR_KEY_THREATS, latest.to_rfc3339()],
                )
                .map_err(|e| format!("Failed updating sync cursor: {e}"))?;
            }
        }

        tx.commit()
            .map_err(|e| format!("Failed committing threat sync transaction: {e}"))?;
        Ok(entries.len())
    }

    #[must_use]
    pub fn get_threats_cursor(&self) -> Option<String> {
        let Ok(conn) = self.conn.lock() else {
            return None;
        };
        conn.query_row(
            "SELECT cursor_value FROM sync_cursor WHERE cursor_key = ?1",
            params![CURSOR_KEY_THREATS],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    #[must_use]
    pub fn lookup_domain_threat(&self, host: &str) -> Option<ThreatEntry> {
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if normalized.is_empty() {
            return None;
        }

        let candidates = domain_candidates(&normalized);
        let Ok(conn) = self.conn.lock() else {
            return None;
        };
        let mut stmt = conn
            .prepare(
                "SELECT threat_id, list_kind, indicator_type, indicator_value,
                        reason_vi, confidence, updated_at, is_active
                 FROM local_threats
                 WHERE indicator_type = 'DOMAIN'
                   AND indicator_value = ?1
                   AND is_active = 1
                 ORDER BY CASE WHEN list_kind = 'BLACKLIST' THEN 0 ELSE 1 END ASC,
                          confidence DESC
                 LIMIT 1",
            )
            .ok()?;

        let mut whitelist_hit: Option<ThreatEntry> = None;
        for candidate in candidates {
            if let Ok(Some(entry)) = stmt
                .query_row(params![candidate], row_to_threat_entry)
                .optional()
            {
                if entry.list_kind == ThreatListKind::Blacklist {
                    return Some(entry);
                }
                if whitelist_hit.is_none() {
                    whitelist_hit = Some(entry);
                }
            }
        }
        whitelist_hit
    }

    #[must_use]
    pub fn lookup_file_hash_threat(&self, sha256: &str) -> Option<ThreatEntry> {
        let normalized = sha256.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return None;
        }
        let Ok(conn) = self.conn.lock() else {
            return None;
        };
        conn.query_row(
            "SELECT threat_id, list_kind, indicator_type, indicator_value,
                    reason_vi, confidence, updated_at, is_active
             FROM local_threats
             WHERE indicator_type = 'FILE_HASH'
               AND indicator_value = ?1
               AND is_active = 1
             ORDER BY CASE WHEN list_kind = 'BLACKLIST' THEN 0 ELSE 1 END ASC,
                      confidence DESC
             LIMIT 1",
            params![normalized],
            row_to_threat_entry,
        )
        .optional()
        .ok()
        .flatten()
    }
}

fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_scans (
            scan_id TEXT PRIMARY KEY,
            channel TEXT NOT NULL,
            target_preview TEXT NOT NULL,
            risk_level TEXT NOT NULL,
            risk_score INTEGER NOT NULL,
            recommended_action TEXT NOT NULL,
            created_at TEXT NOT NULL,
            month_key TEXT NOT NULL,
            report_json TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_local_scans_created_desc
            ON local_scans (created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_local_scans_month_action
            ON local_scans (month_key, recommended_action);

        CREATE TABLE IF NOT EXISTS local_threats (
            threat_id TEXT PRIMARY KEY,
            list_kind TEXT NOT NULL,
            indicator_type TEXT NOT NULL,
            indicator_value TEXT NOT NULL,
            reason_vi TEXT NULL,
            confidence REAL NOT NULL,
            updated_at TEXT NOT NULL,
            is_active INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_local_threats_lookup
            ON local_threats (indicator_type, indicator_value, is_active);

        CREATE TABLE IF NOT EXISTS sync_cursor (
            cursor_key TEXT PRIMARY KEY,
            cursor_value TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("Failed initializing SQLite schema: {e}"))?;
    Ok(())
}

fn domain_candidates(normalized_host: &str) -> Vec<&str> {
    let mut out = vec![normalized_host];
    for (idx, byte) in normalized_host.bytes().enumerate() {
        if byte == b'.' {
            let suffix = &normalized_host[idx + 1..];
            if suffix.contains('.') {
                out.push(suffix);
            }
        }
    }
    out
}

fn row_to_threat_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<ThreatEntry> {
    let threat_id_str: String = row.get(0)?;
    let list_kind_str: String = row.get(1)?;
    let indicator_type_str: String = row.get(2)?;
    let indicator_value: String = row.get(3)?;
    let reason_vi: Option<String> = row.get(4)?;
    let confidence: f64 = row.get(5)?;
    let updated_at_str: String = row.get(6)?;
    let is_active_int: i32 = row.get(7)?;

    let threat_id = Uuid::parse_str(&threat_id_str).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let list_kind = match list_kind_str.as_str() {
        "BLACKLIST" => ThreatListKind::Blacklist,
        _ => ThreatListKind::Whitelist,
    };
    let indicator_type = match indicator_type_str.as_str() {
        "DOMAIN" => ThreatIndicatorType::Domain,
        "URL" => ThreatIndicatorType::Url,
        "FILE_HASH" => ThreatIndicatorType::FileHash,
        _ => ThreatIndicatorType::PhoneOrAccount,
    };
    let updated_at = DateTime::parse_from_rfc3339(&updated_at_str)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
        })?;

    Ok(ThreatEntry {
        threat_id,
        list_kind,
        indicator_type,
        indicator_value,
        reason_vi,
        confidence,
        updated_at,
        is_active: is_active_int != 0,
    })
}

const fn scan_channel_str(channel: ScanChannel) -> &'static str {
    match channel {
        ScanChannel::WebUrl => "WEB_URL",
        ScanChannel::ChatText => "CHAT_TEXT",
        ScanChannel::ChatImage => "CHAT_IMAGE",
        ScanChannel::FileDownload => "FILE_DOWNLOAD",
        ScanChannel::RemoteAccess => "REMOTE_ACCESS",
    }
}

const fn risk_level_str(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Low => "LOW",
        RiskLevel::Medium => "MEDIUM",
        RiskLevel::High => "HIGH",
        RiskLevel::Critical => "CRITICAL",
    }
}

const fn recommended_action_str(action: RecommendedAction) -> &'static str {
    match action {
        RecommendedAction::Allow => "ALLOW",
        RecommendedAction::ToastWarn => "TOAST_WARN",
        RecommendedAction::OverlayBlock => "OVERLAY_BLOCK",
    }
}

const fn threat_list_kind_str(kind: ThreatListKind) -> &'static str {
    match kind {
        ThreatListKind::Blacklist => "BLACKLIST",
        ThreatListKind::Whitelist => "WHITELIST",
    }
}

const fn threat_indicator_type_str(kind: ThreatIndicatorType) -> &'static str {
    match kind {
        ThreatIndicatorType::Domain => "DOMAIN",
        ThreatIndicatorType::Url => "URL",
        ThreatIndicatorType::FileHash => "FILE_HASH",
        ThreatIndicatorType::PhoneOrAccount => "PHONE_OR_ACCOUNT",
    }
}

/// Spawns periodic incremental delta sync for community blacklist/whitelist entries (`US-24`).
pub fn spawn_threat_sync(state: Arc<DesktopRuntimeState>) {
    if state.local_store().is_none() {
        return;
    }

    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(THREAT_SYNC_INITIAL_DELAY).await;
        loop {
            if let Some(store) = state.local_store() {
                let cursor = store.get_threats_cursor();
                let url = format!("{}/api/v1/threats", state.backend_base_url());
                let mut req = state
                    .http()
                    .get(&url)
                    .header("X-Entry-Point", "DESKTOP_APP")
                    .header("X-Request-Id", Uuid::new_v4().to_string())
                    .query(&[("page", "1"), ("pageSize", "100")]);
                if let Some(ref updated_after) = cursor {
                    req = req.query(&[("updatedAfter", updated_after.as_str())]);
                }

                if let Ok(resp) = req.send().await {
                    if resp.status().is_success() {
                        state.set_backend_connected(true);
                        if let Ok(page) = resp.json::<PaginatedResult<ThreatEntry>>().await {
                            let _ = store.upsert_threats(&page.data);
                        }
                    }
                }
            }
            tokio::time::sleep(THREAT_SYNC_INTERVAL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::LocalStore;
    use chrono::{DateTime, TimeZone, Utc};
    use shared_contract::{
        RecommendedAction, RiskLevel, ScanChannel, ScanHistoryQuery, ScanReport, ThreatEntry,
        ThreatIndicatorType, ThreatListKind, SCHEMA_VERSION,
    };
    use uuid::Uuid;

    fn sample_report(
        channel: ScanChannel,
        risk_level: RiskLevel,
        action: RecommendedAction,
        created_at: DateTime<Utc>,
    ) -> ScanReport {
        ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id: Uuid::new_v4(),
            created_at,
            channel,
            target_preview: "https://example.test".to_owned(),
            risk_level,
            risk_score: 80,
            recommended_action: action,
            headline_vi: "Cảnh báo".to_owned(),
            explanation_vi: "Chi tiết".to_owned(),
            reasons_vi: vec!["Lý do".to_owned()],
            verify_questions: Vec::new(),
            shareable_summary_vi: "Tóm tắt".to_owned(),
            agent_findings: Vec::new(),
            total_latency_ms: 100,
        }
    }

    #[test]
    fn saves_and_paginates_scans_with_channel_and_risk_filters() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let t1 = Utc.with_ymd_and_hms(2026, 11, 20, 10, 0, 0).unwrap();
        let t2 = Utc.with_ymd_and_hms(2026, 11, 21, 10, 0, 0).unwrap();
        let t3 = Utc.with_ymd_and_hms(2026, 11, 22, 10, 0, 0).unwrap();

        let r1 = sample_report(
            ScanChannel::WebUrl,
            RiskLevel::Critical,
            RecommendedAction::OverlayBlock,
            t1,
        );
        let r2 = sample_report(
            ScanChannel::ChatText,
            RiskLevel::Medium,
            RecommendedAction::ToastWarn,
            t2,
        );
        let r3 = sample_report(
            ScanChannel::WebUrl,
            RiskLevel::High,
            RecommendedAction::OverlayBlock,
            t3,
        );

        store.save_scan_report(&r1).expect("save r1");
        store.save_scan_report(&r2).expect("save r2");
        store.save_scan_report(&r3).expect("save r3");

        let all = store
            .list_scans(&ScanHistoryQuery {
                page: Some(1),
                page_size: Some(2),
                ..ScanHistoryQuery::default()
            })
            .expect("list all");
        assert_eq!(all.pagination.total_items, 3);
        assert_eq!(all.pagination.total_pages, 2);
        assert_eq!(all.data.len(), 2);
        assert_eq!(all.data[0].scan_id, r3.scan_id);

        let filtered = store
            .list_scans(&ScanHistoryQuery {
                page: Some(1),
                page_size: Some(20),
                channel: Some(ScanChannel::WebUrl),
                risk_level: Some(RiskLevel::Critical),
                client_id: None,
            })
            .expect("filtered list");
        assert_eq!(filtered.pagination.total_items, 1);
        assert_eq!(filtered.data[0].scan_id, r1.scan_id);
    }

    #[test]
    fn computes_real_monthly_stats_by_web_chat_and_file() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let nov = Utc.with_ymd_and_hms(2026, 11, 24, 8, 0, 0).unwrap();
        let oct = Utc.with_ymd_and_hms(2026, 10, 15, 8, 0, 0).unwrap();

        // Counted in 2026-11
        store
            .save_scan_report(&sample_report(
                ScanChannel::WebUrl,
                RiskLevel::Critical,
                RecommendedAction::OverlayBlock,
                nov,
            ))
            .unwrap();
        store
            .save_scan_report(&sample_report(
                ScanChannel::RemoteAccess,
                RiskLevel::Critical,
                RecommendedAction::OverlayBlock,
                nov,
            ))
            .unwrap();
        store
            .save_scan_report(&sample_report(
                ScanChannel::ChatImage,
                RiskLevel::High,
                RecommendedAction::ToastWarn,
                nov,
            ))
            .unwrap();
        store
            .save_scan_report(&sample_report(
                ScanChannel::FileDownload,
                RiskLevel::Critical,
                RecommendedAction::OverlayBlock,
                nov,
            ))
            .unwrap();
        // Benign Allow must NOT count as blocked
        store
            .save_scan_report(&sample_report(
                ScanChannel::WebUrl,
                RiskLevel::Low,
                RecommendedAction::Allow,
                nov,
            ))
            .unwrap();
        // Different month must NOT count in 2026-11
        store
            .save_scan_report(&sample_report(
                ScanChannel::FileDownload,
                RiskLevel::Critical,
                RecommendedAction::OverlayBlock,
                oct,
            ))
            .unwrap();

        let stats = store.get_monthly_stats("2026-11").expect("monthly stats");
        assert_eq!(stats.month, "2026-11");
        assert_eq!(stats.web_blocked, 2);
        assert_eq!(stats.chat_blocked, 1);
        assert_eq!(stats.file_blocked, 1);
        assert_eq!(stats.total_blocked, 4);
    }

    #[test]
    fn upserts_community_threats_tracks_cursor_and_matches_subdomains() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let t1 = Utc.with_ymd_and_hms(2026, 11, 23, 4, 10, 0).unwrap();
        let t2 = Utc.with_ymd_and_hms(2026, 11, 23, 5, 30, 0).unwrap();

        let entries = vec![
            ThreatEntry {
                threat_id: Uuid::new_v4(),
                list_kind: ThreatListKind::Blacklist,
                indicator_type: ThreatIndicatorType::Domain,
                indicator_value: "MoMo-VN.com.".to_owned(),
                reason_vi: Some("Giả mạo MoMo".to_owned()),
                confidence: 0.98,
                updated_at: t1,
                is_active: true,
            },
            ThreatEntry {
                threat_id: Uuid::new_v4(),
                list_kind: ThreatListKind::Whitelist,
                indicator_type: ThreatIndicatorType::Domain,
                indicator_value: "momo.vn".to_owned(),
                reason_vi: Some("Chính thức".to_owned()),
                confidence: 1.0,
                updated_at: t2,
                is_active: true,
            },
        ];

        assert_eq!(store.upsert_threats(&entries).expect("upsert"), 2);
        assert_eq!(
            store.get_threats_cursor(),
            Some("2026-11-23T05:30:00+00:00".to_owned())
        );

        let sub_hit = store
            .lookup_domain_threat("login.momo-vn.com")
            .expect("subdomain should match blacklist");
        assert_eq!(sub_hit.list_kind, ThreatListKind::Blacklist);

        let safe_hit = store
            .lookup_domain_threat("pay.momo.vn")
            .expect("subdomain should match whitelist");
        assert_eq!(safe_hit.list_kind, ThreatListKind::Whitelist);

        assert!(store.lookup_domain_threat("example.org").is_none());
    }
}
