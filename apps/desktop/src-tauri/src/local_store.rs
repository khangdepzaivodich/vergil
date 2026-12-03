use crate::commands::DesktopRuntimeState;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use shared_contract::{
    MonthlyStats, PaginatedResult, PaginationMeta, ProtectionMode, RecommendedAction, RiskLevel,
    ScanChannel, ScanHistoryQuery, ScanReport, ThreatEntry, ThreatIndicatorType, ThreatListKind,
};
use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

const THREAT_SYNC_INITIAL_DELAY: Duration = Duration::from_secs(3);
const THREAT_SYNC_INTERVAL: Duration = Duration::from_secs(5 * 60);
const THREAT_SYNC_PAGE_SIZE: u32 = 100;
const MAX_THREAT_SYNC_PAGES: u32 = 100;
const CURSOR_KEY_THREATS: &str = "threats_updated_after";
const SETTING_PROTECTION_ENABLED: &str = "protection_enabled";
const SETTING_PROTECTION_MODE: &str = "protection_mode";
const MAX_LOCAL_SCAN_IMAGES: i64 = 100;
const MAX_LOCAL_SCAN_IMAGE_B64_LEN: usize = 7_000_000;
pub const BLOCKED_HOST_TTL_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct BlockedHostEntry {
    pub report: ScanReport,
    pub blocked_at: DateTime<Utc>,
}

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

    pub fn save_scan_image(&self, scan_id: Uuid, raw_base64: &str) -> Result<(), String> {
        let Some((mime_type, pure_b64)) = normalize_image_payload(raw_base64) else {
            return Err("Invalid or oversized image payload".to_owned());
        };
        let created_at = Utc::now().to_rfc3339();
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;

        conn.execute(
            "INSERT OR REPLACE INTO local_scan_images (
                scan_id, mime_type, image_base64, created_at
            ) VALUES (?1, ?2, ?3, ?4)",
            params![scan_id.to_string(), mime_type, pure_b64, created_at],
        )
        .map_err(|e| format!("Failed persisting local scan image: {e}"))?;

        conn.execute(
            "DELETE FROM local_scan_images
             WHERE scan_id NOT IN (
                 SELECT scan_id FROM local_scan_images
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT ?1
             )",
            params![MAX_LOCAL_SCAN_IMAGES],
        )
        .map_err(|e| format!("Failed pruning old local scan images: {e}"))?;
        Ok(())
    }

    pub fn get_scan_image(&self, scan_id: Uuid) -> Result<Option<String>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;

        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT mime_type, image_base64 FROM local_scan_images WHERE scan_id = ?1",
                params![scan_id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| format!("Failed reading local scan image: {e}"))?;

        Ok(row.map(|(mime, b64)| format!("data:{mime};base64,{b64}")))
    }

    pub fn delete_scan(&self, scan_id: Uuid) -> Result<bool, String> {
        let id_str = scan_id.to_string();
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting delete scan transaction: {e}"))?;
        tx.execute(
            "DELETE FROM local_scan_images WHERE scan_id = ?1",
            params![id_str],
        )
        .map_err(|e| format!("Failed deleting local scan image: {e}"))?;
        let deleted = tx
            .execute(
                "DELETE FROM local_scans WHERE scan_id = ?1",
                params![id_str],
            )
            .map_err(|e| format!("Failed deleting local scan: {e}"))?;
        tx.commit()
            .map_err(|e| format!("Failed committing delete scan transaction: {e}"))?;
        Ok(deleted > 0)
    }

    pub fn clear_scans(&self) -> Result<u64, String> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting clear scans transaction: {e}"))?;
        tx.execute("DELETE FROM local_scan_images", [])
            .map_err(|e| format!("Failed clearing local scan images: {e}"))?;
        let deleted = tx
            .execute("DELETE FROM local_scans", [])
            .map_err(|e| format!("Failed clearing local scans: {e}"))?;
        tx.commit()
            .map_err(|e| format!("Failed committing clear scans transaction: {e}"))?;
        Ok(u64::try_from(deleted).unwrap_or(0))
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

    #[must_use]
    pub fn load_protection_prefs(&self) -> (Option<bool>, Option<ProtectionMode>) {
        let enabled = self
            .get_app_setting(SETTING_PROTECTION_ENABLED)
            .and_then(|val| match val.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            });
        let mode = self
            .get_app_setting(SETTING_PROTECTION_MODE)
            .and_then(|val| match val.as_str() {
                "STRICT_GUARD" => Some(ProtectionMode::StrictGuard),
                "WARN_ONLY" => Some(ProtectionMode::WarnOnly),
                _ => None,
            });
        (enabled, mode)
    }

    pub fn save_protection_enabled(&self, enabled: bool) -> Result<(), String> {
        self.set_app_setting(
            SETTING_PROTECTION_ENABLED,
            if enabled { "true" } else { "false" },
        )
    }

    pub fn save_protection_mode(&self, mode: ProtectionMode) -> Result<(), String> {
        let mode_str = match mode {
            ProtectionMode::StrictGuard => "STRICT_GUARD",
            ProtectionMode::WarnOnly => "WARN_ONLY",
        };
        self.set_app_setting(SETTING_PROTECTION_MODE, mode_str)
    }

    #[must_use]
    pub fn load_blocked_hosts(&self) -> HashMap<String, BlockedHostEntry> {
        let mut out = HashMap::new();
        let Ok(conn) = self.conn.lock() else {
            return out;
        };
        let now = Utc::now();
        let mut stale_hosts: Vec<String> = Vec::new();
        {
            let Ok(mut stmt) =
                conn.prepare("SELECT host, report_json, blocked_at FROM blocked_hosts")
            else {
                return out;
            };
            let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            }) else {
                return out;
            };

            for row in rows.flatten() {
                let normalized = row.0.to_ascii_lowercase();
                let Ok(report) = serde_json::from_str::<ScanReport>(&row.1) else {
                    stale_hosts.push(normalized);
                    continue;
                };
                let Ok(blocked_at) =
                    DateTime::parse_from_rfc3339(&row.2).map(|dt| dt.with_timezone(&Utc))
                else {
                    stale_hosts.push(normalized);
                    continue;
                };
                let is_expired = (now - blocked_at).num_seconds() >= BLOCKED_HOST_TTL_SECS;
                if is_expired
                    || report.channel == ScanChannel::RemoteAccess
                    || crate::prefilter::is_vn_finance_or_gov_host(&normalized)
                {
                    stale_hosts.push(normalized);
                } else {
                    out.insert(normalized, BlockedHostEntry { report, blocked_at });
                }
            }
        }

        for host in stale_hosts {
            let _ = conn.execute("DELETE FROM blocked_hosts WHERE host = ?1", params![host]);
        }
        out
    }

    pub fn save_blocked_host(&self, host: &str, report: &ScanReport) -> Result<(), String> {
        let normalized = host.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return Ok(());
        }
        let report_json = serde_json::to_string(report)
            .map_err(|e| format!("Failed serializing blocked ScanReport: {e}"))?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;
        conn.execute(
            "INSERT OR REPLACE INTO blocked_hosts (host, report_json, blocked_at)
             VALUES (?1, ?2, ?3)",
            params![normalized, report_json, Utc::now().to_rfc3339()],
        )
        .map_err(|e| format!("Failed saving blocked host: {e}"))?;
        Ok(())
    }

    pub fn remove_blocked_host(&self, host: &str) -> Result<(), String> {
        let normalized = host.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return Ok(());
        }
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;
        conn.execute(
            "DELETE FROM blocked_hosts WHERE host = ?1",
            params![normalized],
        )
        .map_err(|e| format!("Failed removing blocked host: {e}"))?;
        Ok(())
    }

    pub fn clear_blocked_hosts(&self) -> Result<u64, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;
        let deleted = conn
            .execute("DELETE FROM blocked_hosts", [])
            .map_err(|e| format!("Failed clearing blocked hosts: {e}"))?;
        Ok(u64::try_from(deleted).unwrap_or(0))
    }

    fn get_app_setting(&self, key: &str) -> Option<String> {
        let Ok(conn) = self.conn.lock() else {
            return None;
        };
        conn.query_row(
            "SELECT setting_value FROM app_settings WHERE setting_key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    fn set_app_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| "LocalStore lock poisoned".to_owned())?;
        conn.execute(
            "INSERT OR REPLACE INTO app_settings (setting_key, setting_value) VALUES (?1, ?2)",
            params![key, value],
        )
        .map_err(|e| format!("Failed persisting app setting {key}: {e}"))?;
        Ok(())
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
        );

        CREATE TABLE IF NOT EXISTS app_settings (
            setting_key TEXT PRIMARY KEY,
            setting_value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS blocked_hosts (
            host TEXT PRIMARY KEY,
            report_json TEXT NOT NULL,
            blocked_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS local_scan_images (
            scan_id TEXT PRIMARY KEY,
            mime_type TEXT NOT NULL,
            image_base64 TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_local_scan_images_created_desc
            ON local_scan_images (created_at DESC);",
    )
    .map_err(|e| format!("Failed initializing SQLite schema: {e}"))?;
    Ok(())
}

fn normalize_image_payload(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_LOCAL_SCAN_IMAGE_B64_LEN {
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix("data:") {
        if let Some((mime, b64)) = rest.split_once(";base64,") {
            let mime_lower = mime.trim().to_ascii_lowercase();
            let valid_mime = matches!(
                mime_lower.as_str(),
                "image/png" | "image/jpeg" | "image/webp" | "image/gif"
            );
            let b64_trimmed = b64.trim();
            if valid_mime && !b64_trimmed.is_empty() {
                return Some((mime_lower, b64_trimmed.to_owned()));
            }
            return None;
        }
        return None;
    }

    let inferred_mime = if trimmed.starts_with("iVBOR") {
        "image/png"
    } else if trimmed.starts_with("/9j/") {
        "image/jpeg"
    } else if trimmed.starts_with("UklGR") {
        "image/webp"
    } else if trimmed.starts_with("R0lGOD") {
        "image/gif"
    } else {
        "image/png"
    };
    Some((inferred_mime.to_owned(), trimmed.to_owned()))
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

/// Fetches all available delta pages from `GET /api/v1/threats` using a single consistent cursor.
pub async fn sync_all_threat_pages(
    http: &reqwest::Client,
    base_url: &str,
    store: &LocalStore,
) -> Result<usize, String> {
    let cursor = store.get_threats_cursor();
    let url = format!("{}/api/v1/threats", base_url.trim_end_matches('/'));
    let page_size_str = THREAT_SYNC_PAGE_SIZE.to_string();
    let mut total_synced = 0usize;

    for page_num in 1..=MAX_THREAT_SYNC_PAGES {
        let page_str = page_num.to_string();
        let mut req = http
            .get(&url)
            .header("X-Entry-Point", "DESKTOP_APP")
            .header("X-Request-Id", Uuid::new_v4().to_string())
            .query(&[
                ("page", page_str.as_str()),
                ("pageSize", page_size_str.as_str()),
            ]);
        if let Some(ref updated_after) = cursor {
            req = req.query(&[("updatedAfter", updated_after.as_str())]);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("Threat sync request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Threat sync returned HTTP {}",
                resp.status().as_u16()
            ));
        }

        let page = resp
            .json::<PaginatedResult<ThreatEntry>>()
            .await
            .map_err(|e| format!("Failed decoding threat page {page_num}: {e}"))?;
        if page.data.is_empty() {
            break;
        }
        total_synced = total_synced.saturating_add(store.upsert_threats(&page.data)?);

        if page.pagination.total_pages == 0 || page_num >= page.pagination.total_pages {
            break;
        }
    }

    Ok(total_synced)
}

/// Spawns periodic incremental delta sync for Vergil server threat list entries (`US-24`).
pub fn spawn_threat_sync(state: Arc<DesktopRuntimeState>) {
    if state.local_store().is_none() {
        return;
    }

    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(THREAT_SYNC_INITIAL_DELAY).await;
        loop {
            if let Some(store) = state.local_store() {
                if sync_all_threat_pages(state.http(), state.backend_base_url(), store.as_ref())
                    .await
                    .is_ok()
                {
                    state.set_backend_connected(true);
                }
            }
            tokio::time::sleep(THREAT_SYNC_INTERVAL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{sync_all_threat_pages, LocalStore};
    use chrono::{DateTime, TimeZone, Utc};
    use shared_contract::{
        PaginatedResult, PaginationMeta, ProtectionMode, RecommendedAction, RiskLevel, ScanChannel,
        ScanHistoryQuery, ScanReport, ThreatEntry, ThreatIndicatorType, ThreatListKind,
        SCHEMA_VERSION,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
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
            agent_findings: Vec::new(),
            applied_skills: Vec::new(),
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
    fn upserts_synced_threats_tracks_cursor_and_matches_subdomains() {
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

    #[test]
    fn persists_protection_prefs_and_blocked_hosts() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        assert_eq!(store.load_protection_prefs(), (None, None));
        assert!(store.load_blocked_hosts().is_empty());

        store.save_protection_enabled(false).expect("save enabled");
        store
            .save_protection_mode(ProtectionMode::WarnOnly)
            .expect("save mode");
        assert_eq!(
            store.load_protection_prefs(),
            (Some(false), Some(ProtectionMode::WarnOnly))
        );

        let report = sample_report(
            ScanChannel::WebUrl,
            RiskLevel::Critical,
            RecommendedAction::OverlayBlock,
            Utc::now(),
        );
        store
            .save_blocked_host("MoMo-VN.com", &report)
            .expect("save blocked host");
        let loaded = store.load_blocked_hosts();
        assert_eq!(
            loaded.get("momo-vn.com").map(|e| e.report.scan_id),
            Some(report.scan_id)
        );

        store
            .remove_blocked_host("MOMO-VN.COM")
            .expect("remove blocked host");
        assert!(store.load_blocked_hosts().is_empty());

        store
            .save_blocked_host("scam-one.xyz", &report)
            .expect("save blocked host 1");
        store
            .save_blocked_host("scam-two.xyz", &report)
            .expect("save blocked host 2");
        assert_eq!(store.clear_blocked_hosts().expect("clear blocked hosts"), 2);
        assert!(store.load_blocked_hosts().is_empty());
    }

    #[tokio::test]
    async fn sync_all_threat_pages_fetches_multiple_pages() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock threat server");
        let addr = listener.local_addr().expect("local addr");

        let t1 = Utc.with_ymd_and_hms(2026, 11, 25, 1, 0, 0).unwrap();
        let t2 = Utc.with_ymd_and_hms(2026, 11, 25, 2, 0, 0).unwrap();
        let page1 = PaginatedResult {
            data: vec![ThreatEntry {
                threat_id: Uuid::new_v4(),
                list_kind: ThreatListKind::Blacklist,
                indicator_type: ThreatIndicatorType::Domain,
                indicator_value: "page1-scam.vn".to_owned(),
                reason_vi: Some("Trang 1".to_owned()),
                confidence: 0.99,
                updated_at: t1,
                is_active: true,
            }],
            pagination: PaginationMeta::from_totals(1, 100, 150),
        };
        let page2 = PaginatedResult {
            data: vec![ThreatEntry {
                threat_id: Uuid::new_v4(),
                list_kind: ThreatListKind::Blacklist,
                indicator_type: ThreatIndicatorType::Domain,
                indicator_value: "page2-scam.vn".to_owned(),
                reason_vi: Some("Trang 2".to_owned()),
                confidence: 0.99,
                updated_at: t2,
                is_active: true,
            }],
            pagination: PaginationMeta::from_totals(2, 100, 150),
        };
        let body1 = serde_json::to_string(&page1).expect("serialize page 1");
        let body2 = serde_json::to_string(&page2).expect("serialize page 2");

        let server = tokio::spawn(async move {
            for body in [body1, body2] {
                let (mut socket, _) = listener.accept().await.expect("accept request");
                let mut buf = [0u8; 2048];
                let _ = socket.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let http = reqwest::Client::new();
        let base_url = format!("http://{addr}");
        let synced = sync_all_threat_pages(&http, &base_url, &store)
            .await
            .expect("sync should fetch all pages");
        let _ = server.await;

        assert_eq!(synced, 2);
        assert!(store.lookup_domain_threat("page1-scam.vn").is_some());
        assert!(store.lookup_domain_threat("page2-scam.vn").is_some());
        assert_eq!(
            store.get_threats_cursor(),
            Some("2026-11-25T02:00:00+00:00".to_owned())
        );
    }

    #[test]
    fn load_blocked_hosts_purges_stale_remote_access_entries() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let remote_report = sample_report(
            ScanChannel::RemoteAccess,
            RiskLevel::Critical,
            RecommendedAction::OverlayBlock,
            Utc::now(),
        );
        let phishing_report = sample_report(
            ScanChannel::WebUrl,
            RiskLevel::Critical,
            RecommendedAction::OverlayBlock,
            Utc::now(),
        );

        store
            .save_blocked_host("www.momo.vn", &remote_report)
            .expect("save remote report");
        store
            .save_blocked_host("scam-phish.xyz", &phishing_report)
            .expect("save phishing report");

        let loaded = store.load_blocked_hosts();
        assert!(!loaded.contains_key("www.momo.vn"));
        assert!(loaded.contains_key("scam-phish.xyz"));
    }

    #[test]
    fn load_blocked_hosts_purges_expired_entries_after_24h() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let fresh_report = sample_report(
            ScanChannel::WebUrl,
            RiskLevel::Critical,
            RecommendedAction::OverlayBlock,
            Utc::now(),
        );
        let expired_report = sample_report(
            ScanChannel::WebUrl,
            RiskLevel::High,
            RecommendedAction::OverlayBlock,
            Utc::now(),
        );

        store
            .save_blocked_host("fresh-scam.xyz", &fresh_report)
            .expect("save fresh blocked host");
        {
            let conn = store.conn.lock().expect("lock sqlite");
            let expired_ts = (Utc::now() - chrono::Duration::hours(25)).to_rfc3339();
            let report_json = serde_json::to_string(&expired_report).expect("serialize");
            conn.execute(
                "INSERT OR REPLACE INTO blocked_hosts (host, report_json, blocked_at) VALUES (?1, ?2, ?3)",
                rusqlite::params!["expired-scam.xyz", report_json, expired_ts],
            )
            .expect("insert expired host");
        }

        let loaded = store.load_blocked_hosts();
        assert!(loaded.contains_key("fresh-scam.xyz"));
        assert!(!loaded.contains_key("expired-scam.xyz"));

        let conn = store.conn.lock().expect("lock sqlite");
        let remaining: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM blocked_hosts WHERE host = 'expired-scam.xyz'",
                [],
                |row| row.get(0),
            )
            .expect("count remaining rows");
        assert_eq!(remaining, 0);
    }

    #[test]
    fn saves_loads_and_prunes_local_scan_images() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let png_id = Uuid::new_v4();
        let jpg_id = Uuid::new_v4();
        let data_url_id = Uuid::new_v4();

        store
            .save_scan_image(png_id, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB")
            .expect("save png image");
        store
            .save_scan_image(jpg_id, "/9j/4AAQSkZJRgABAQAAAQABAAD/")
            .expect("save jpeg image");
        store
            .save_scan_image(data_url_id, "data:image/jpeg;base64,/9j/DATAURL")
            .expect("save data url image");

        assert_eq!(
            store.get_scan_image(png_id).expect("load png"),
            Some("data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB".to_owned())
        );
        assert_eq!(
            store.get_scan_image(jpg_id).expect("load jpeg"),
            Some("data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD/".to_owned())
        );
        assert_eq!(
            store.get_scan_image(data_url_id).expect("load data url"),
            Some("data:image/jpeg;base64,/9j/DATAURL".to_owned())
        );
        assert_eq!(
            store.get_scan_image(Uuid::new_v4()).expect("missing id"),
            None
        );

        let mut inserted_ids = vec![png_id, jpg_id, data_url_id];
        for _ in 0..102 {
            let id = Uuid::new_v4();
            store
                .save_scan_image(id, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB")
                .expect("save retained image");
            inserted_ids.push(id);
        }

        // Total 105 inserted -> oldest 5 pruned, latest 100 retained
        for old_id in &inserted_ids[..5] {
            assert_eq!(
                store.get_scan_image(*old_id).expect("query pruned"),
                None,
                "expected oldest image {old_id} to be pruned"
            );
        }
        assert!(store
            .get_scan_image(*inserted_ids.last().expect("last id"))
            .expect("query newest")
            .is_some());
    }

    #[test]
    fn deletes_single_scan_and_clears_all_scans_with_images() {
        let store = LocalStore::open_in_memory().expect("in-memory sqlite should open");
        let now = Utc::now();
        let month_key = now.format("%Y-%m").to_string();
        let r1 = sample_report(
            ScanChannel::WebUrl,
            RiskLevel::Critical,
            RecommendedAction::OverlayBlock,
            now,
        );
        let r2 = sample_report(
            ScanChannel::ChatImage,
            RiskLevel::High,
            RecommendedAction::ToastWarn,
            now + chrono::Duration::seconds(1),
        );

        store.save_scan_report(&r1).expect("save r1");
        store.save_scan_report(&r2).expect("save r2");
        store
            .save_scan_image(r1.scan_id, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB")
            .expect("save r1 image");
        store
            .save_scan_image(r2.scan_id, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB")
            .expect("save r2 image");

        assert!(store.delete_scan(r1.scan_id).expect("delete r1"));
        assert!(!store
            .delete_scan(r1.scan_id)
            .expect("delete r1 second time"));
        assert_eq!(store.get_scan_image(r1.scan_id).expect("img r1"), None);
        assert!(store.get_scan_image(r2.scan_id).expect("img r2").is_some());

        let after_one = store
            .list_scans(&ScanHistoryQuery {
                page: Some(1),
                page_size: Some(20),
                channel: None,
                risk_level: None,
                client_id: None,
            })
            .expect("list after deleting r1");
        assert_eq!(after_one.pagination.total_items, 1);
        assert_eq!(after_one.data[0].scan_id, r2.scan_id);

        assert_eq!(store.clear_scans().expect("clear remaining scans"), 1);
        assert_eq!(
            store
                .get_scan_image(r2.scan_id)
                .expect("img r2 after clear"),
            None
        );

        let after_clear = store
            .list_scans(&ScanHistoryQuery {
                page: Some(1),
                page_size: Some(20),
                channel: None,
                risk_level: None,
                client_id: None,
            })
            .expect("list after clear");
        assert_eq!(after_clear.pagination.total_items, 0);
        assert!(after_clear.data.is_empty());

        let stats = store
            .get_monthly_stats(&month_key)
            .expect("stats after clear");
        assert_eq!(stats.total_blocked, 0);
    }
}
