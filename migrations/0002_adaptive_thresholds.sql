-- Vergil Adaptive Thresholds & Anti-Poisoning Community Quorum (Migration 0002)

CREATE TABLE IF NOT EXISTS channel_thresholds (
  channel TEXT PRIMARY KEY CHECK (
    channel IN ('WEB_URL', 'CHAT_TEXT', 'CHAT_IMAGE', 'FILE_DOWNLOAD', 'REMOTE_ACCESS')
  ),
  medium_threshold SMALLINT NOT NULL CHECK (medium_threshold BETWEEN 25 AND 50),
  high_threshold SMALLINT NOT NULL CHECK (high_threshold BETWEEN 40 AND 80),
  critical_threshold SMALLINT NOT NULL CHECK (critical_threshold BETWEEN 60 AND 92),
  sample_count INTEGER NOT NULL DEFAULT 0 CHECK (sample_count >= 0),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
