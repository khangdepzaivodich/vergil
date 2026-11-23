-- Vergil Core PostgreSQL Schema (Migration 0001)
-- Compatible with PostgreSQL 16 and Supabase PostgreSQL.

CREATE TABLE IF NOT EXISTS scans (
  scan_id UUID PRIMARY KEY,
  schema_version TEXT NOT NULL DEFAULT '1.0',
  client_id UUID NULL,
  channel TEXT NOT NULL CHECK (
    channel IN ('WEB_URL', 'CHAT_TEXT', 'CHAT_IMAGE', 'FILE_DOWNLOAD', 'REMOTE_ACCESS')
  ),
  target_preview TEXT NOT NULL,
  risk_level TEXT NOT NULL CHECK (
    risk_level IN ('LOW', 'MEDIUM', 'HIGH', 'CRITICAL')
  ),
  risk_score SMALLINT NOT NULL CHECK (risk_score BETWEEN 0 AND 100),
  recommended_action TEXT NOT NULL CHECK (
    recommended_action IN ('ALLOW', 'TOAST_WARN', 'OVERLAY_BLOCK')
  ),
  headline_vi TEXT NOT NULL,
  explanation_vi TEXT NOT NULL,
  reasons_vi JSONB NOT NULL DEFAULT '[]'::jsonb,
  verify_questions JSONB NOT NULL DEFAULT '[]'::jsonb,
  shareable_summary_vi TEXT NOT NULL,
  agent_findings JSONB NOT NULL DEFAULT '[]'::jsonb,
  total_latency_ms INTEGER NOT NULL CHECK (total_latency_ms >= 0),
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_scans_created_at_desc ON scans (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_scans_client_created ON scans (client_id, created_at DESC)
  WHERE client_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_scans_channel_risk ON scans (channel, risk_level, created_at DESC);

CREATE TABLE IF NOT EXISTS feedback (
  feedback_id UUID PRIMARY KEY,
  scan_id UUID NOT NULL REFERENCES scans (scan_id) ON DELETE CASCADE,
  client_id UUID NULL,
  verdict TEXT NOT NULL CHECK (verdict IN ('TRUE_POSITIVE', 'FALSE_POSITIVE')),
  note TEXT NULL CHECK (note IS NULL OR char_length(note) <= 1000),
  idempotency_key TEXT NOT NULL UNIQUE,
  request_hash TEXT NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_feedback_scan_id ON feedback (scan_id);
CREATE INDEX IF NOT EXISTS idx_feedback_created_at_desc ON feedback (created_at DESC);

CREATE TABLE IF NOT EXISTS threats (
  threat_id UUID PRIMARY KEY,
  list_kind TEXT NOT NULL CHECK (list_kind IN ('BLACKLIST', 'WHITELIST')),
  indicator_type TEXT NOT NULL CHECK (
    indicator_type IN ('DOMAIN', 'URL', 'FILE_HASH', 'PHONE_OR_ACCOUNT')
  ),
  indicator_value TEXT NOT NULL,
  reason_vi TEXT NULL,
  confidence DOUBLE PRECISION NOT NULL CHECK (confidence >= 0.0 AND confidence <= 1.0),
  is_active BOOLEAN NOT NULL DEFAULT TRUE,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  CONSTRAINT uq_threats_indicator UNIQUE (list_kind, indicator_type, indicator_value)
);

CREATE INDEX IF NOT EXISTS idx_threats_updated_at ON threats (updated_at ASC, threat_id ASC);
CREATE INDEX IF NOT EXISTS idx_threats_active_kind ON threats (list_kind, is_active);
