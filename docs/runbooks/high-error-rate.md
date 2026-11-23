# Runbook: High 5xx Error Rate on Vergil Backend

**Means:** Backend API is returning unexpected internal errors (`5xx`), typically caused by an upstream LLM/provider outage, database query failure, or a recent bad deployment.

**First check:**
1. Query structured logs filtered by `status>=500` and inspect `requestId`, `entryPoint`, and `route`.
2. Check `/api/v1/health/ready` and `/metrics` (`vergil_http_requests_total{status_class="5xx"}`) to isolate whether failures come from DB readiness or a specific route.
3. If caused by a recent deployment, roll back to the previous container image tag immediately.

**Escalate to:** Khang (Backend & Multi-Agent Owner).
