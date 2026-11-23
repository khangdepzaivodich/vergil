# Runbook: Database Readiness Probe Failed (`/api/v1/health/ready` = 503)

**Means:** `backend-server` cannot complete `SELECT 1` against PostgreSQL within the 2-second readiness timeout, or `DATABASE_URL` is misconfigured.

**First check:**
1. Verify `DATABASE_URL` and network reachability to Supabase/PostgreSQL (never print credentials to logs).
2. Run `SELECT count(*) FROM pg_stat_activity WHERE datname = current_database();` to check for connection pool exhaustion against `DB_MAX_CONNECTIONS`.
3. In local dev (WSL), verify the container state with `wsl docker compose ps postgres`.

**Escalate to:** Khang (Backend & Database Owner).
