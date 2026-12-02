-- Vergil Closed Self-Learning Loop Schema (Migration 0003)
-- Compatible with PostgreSQL 16 and Supabase PostgreSQL.

CREATE TABLE IF NOT EXISTS learning_skills (
  skill_id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  description TEXT NOT NULL,
  target_agents JSONB NOT NULL DEFAULT '[]'::jsonb,
  channels JSONB NOT NULL DEFAULT '[]'::jsonb,
  trigger_keywords JSONB NOT NULL DEFAULT '[]'::jsonb,
  trigger_signals JSONB NOT NULL DEFAULT '[]'::jsonb,
  domain_patterns JSONB NOT NULL DEFAULT '[]'::jsonb,
  body_md TEXT NOT NULL,
  scope TEXT NOT NULL CHECK (scope IN ('GLOBAL', 'PERSONAL')),
  origin TEXT NOT NULL CHECK (origin IN ('SEED', 'LEARNED_FEEDBACK', 'LEARNED_REVIEW', 'MANUAL_TEACH')),
  status TEXT NOT NULL CHECK (status IN ('ACTIVE', 'DISABLED', 'DEPRECATED')),
  version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
  confidence DOUBLE PRECISION NOT NULL DEFAULT 0.8 CHECK (confidence >= 0.0 AND confidence <= 1.0),
  hit_count BIGINT NOT NULL DEFAULT 0 CHECK (hit_count >= 0),
  last_hit_at TIMESTAMPTZ NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_learning_skills_status ON learning_skills (status, updated_at DESC);

CREATE TABLE IF NOT EXISTS learning_memories (
  memory_kind TEXT PRIMARY KEY CHECK (memory_kind IN ('GLOBAL_MEMORY', 'USER_PROFILE')),
  content_md TEXT NOT NULL,
  char_count INTEGER NOT NULL CHECK (char_count >= 0),
  version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS learning_episodes (
  scan_id UUID PRIMARY KEY,
  channel TEXT NOT NULL CHECK (
    channel IN ('WEB_URL', 'CHAT_TEXT', 'CHAT_IMAGE', 'FILE_DOWNLOAD', 'REMOTE_ACCESS')
  ),
  target_preview TEXT NOT NULL,
  host TEXT NULL,
  risk_level TEXT NOT NULL CHECK (risk_level IN ('LOW', 'MEDIUM', 'HIGH', 'CRITICAL')),
  risk_score SMALLINT NOT NULL CHECK (risk_score BETWEEN 0 AND 100),
  signals TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
  summary_vi TEXT NOT NULL,
  feedback_verdict TEXT NULL CHECK (feedback_verdict IN ('TRUE_POSITIVE', 'FALSE_POSITIVE')),
  feedback_note TEXT NULL,
  applied_skill_ids TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
  reviewed_at TIMESTAMPTZ NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  search_tsv TSVECTOR GENERATED ALWAYS AS (
    to_tsvector(
      'simple',
      coalesce(target_preview, '') || ' ' ||
      coalesce(host, '') || ' ' ||
      coalesce(summary_vi, '') || ' ' ||
      coalesce(feedback_note, '')
    )
  ) STORED
);

CREATE INDEX IF NOT EXISTS idx_learning_episodes_created_desc ON learning_episodes (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_learning_episodes_tsv ON learning_episodes USING GIN (search_tsv);
CREATE INDEX IF NOT EXISTS idx_learning_episodes_unreviewed ON learning_episodes (reviewed_at, created_at DESC);

CREATE TABLE IF NOT EXISTS learning_proposals (
  proposal_id UUID PRIMARY KEY,
  trigger_source TEXT NOT NULL CHECK (trigger_source IN ('FEEDBACK', 'PERIODIC_REVIEW', 'MANUAL_TEACH')),
  kind TEXT NOT NULL CHECK (
    kind IN ('CREATE_SKILL', 'PATCH_SKILL', 'DEPRECATE_SKILL', 'UPSERT_MEMORY', 'PRUNE_MEMORY')
  ),
  status TEXT NOT NULL CHECK (
    status IN ('PENDING_REVIEW', 'AUTO_APPLIED', 'APPROVED', 'REJECTED', 'BLOCKED_SECURITY', 'ROLLED_BACK')
  ),
  impact_level TEXT NOT NULL CHECK (impact_level IN ('LOW', 'HIGH')),
  scope TEXT NOT NULL CHECK (scope IN ('GLOBAL', 'PERSONAL')),
  target_key TEXT NOT NULL,
  title_vi TEXT NOT NULL,
  rationale_vi TEXT NOT NULL,
  before_content TEXT NOT NULL DEFAULT '',
  after_content TEXT NOT NULL DEFAULT '',
  diff_preview TEXT NOT NULL DEFAULT '',
  proposed_payload JSONB NOT NULL,
  security_report JSONB NOT NULL,
  source_scan_id UUID NULL,
  source_feedback_id UUID NULL,
  applied_revision_id UUID NULL,
  decision_reason TEXT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  decided_at TIMESTAMPTZ NULL
);

CREATE INDEX IF NOT EXISTS idx_learning_proposals_status_created ON learning_proposals (status, created_at DESC);

CREATE TABLE IF NOT EXISTS learning_revisions (
  revision_id UUID PRIMARY KEY,
  target_kind TEXT NOT NULL CHECK (target_kind IN ('SKILL', 'MEMORY')),
  target_key TEXT NOT NULL,
  version INTEGER NOT NULL CHECK (version >= 1),
  proposal_id UUID NULL,
  summary_vi TEXT NOT NULL,
  before_snapshot JSONB NULL,
  after_snapshot JSONB NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_learning_revisions_target ON learning_revisions (target_kind, target_key, created_at DESC);

CREATE TABLE IF NOT EXISTS learning_timeline_events (
  event_id UUID PRIMARY KEY,
  event_type TEXT NOT NULL,
  title_vi TEXT NOT NULL,
  detail_vi TEXT NOT NULL,
  target_key TEXT NULL,
  proposal_id UUID NULL,
  revision_id UUID NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_learning_timeline_created ON learning_timeline_events (created_at DESC);
