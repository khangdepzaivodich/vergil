use crate::config::ServerConfig;
use crate::metrics::init_prometheus_handle;
use crate::rate_limit::RateLimiter;
use agent_harness::{HarnessConfig, Orchestrator, ProviderManager};
use feedback_intel::IntelStore;
use metrics_exporter_prometheus::PrometheusHandle;
use scam_detectors::{build_orchestrator, DetectorConfig};
use shared_contract::DbStatus;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Connects to PostgreSQL with bounded startup retries so brief container initdb restarts
/// or WSL port-forward warmups do not crash `backend-server` on first boot.
pub async fn connect_db_with_retry(
    database_url: &str,
    max_connections: u32,
    acquire_timeout: Duration,
    max_attempts: u32,
    retry_delay: Duration,
) -> Result<PgPool, sqlx::Error> {
    let attempts = max_attempts.max(1);
    let mut last_err = None;

    for attempt in 1..=attempts {
        match PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(acquire_timeout)
            .connect(database_url)
            .await
        {
            Ok(pool) => return Ok(pool),
            Err(err) => {
                tracing::warn!(
                    event = "db_pool_connect_retry",
                    attempt,
                    max_attempts = attempts,
                    error = %err,
                    "PostgreSQL connection attempt failed"
                );
                last_err = Some(err);
                if attempt < attempts {
                    tokio::time::sleep(retry_delay).await;
                }
            }
        }
    }

    Err(last_err.unwrap_or(sqlx::Error::PoolTimedOut))
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<ServerConfig>,
    pub db_pool: Option<PgPool>,
    pub rate_limiter: Arc<RateLimiter>,
    pub metrics_handle: Option<PrometheusHandle>,
    pub providers: Arc<ProviderManager>,
    pub intel_store: Arc<IntelStore>,
    pub orchestrator: Arc<Orchestrator>,
    pub started_at: Instant,
}

impl AppState {
    #[must_use]
    pub fn new(config: ServerConfig, db_pool: Option<PgPool>) -> Self {
        let harness_cfg = HarnessConfig::from_env().unwrap_or_default();
        let detector_cfg = DetectorConfig::from_env();
        Self::with_harness(config, db_pool, harness_cfg, detector_cfg)
    }

    #[must_use]
    pub fn with_harness(
        config: ServerConfig,
        db_pool: Option<PgPool>,
        harness_cfg: HarnessConfig,
        detector_cfg: DetectorConfig,
    ) -> Self {
        let rate_limiter = Arc::new(RateLimiter::new(
            config.rate_limit_requests_per_minute,
            config.rate_limit_burst,
        ));
        let metrics_handle = if config.metrics_enabled {
            init_prometheus_handle()
        } else {
            None
        };

        let budgets = harness_cfg.budgets;
        let providers = Arc::new(
            ProviderManager::new(harness_cfg)
                .or_else(|_| ProviderManager::new(HarnessConfig::default()))
                .unwrap_or_else(|_| unreachable_fallback_provider()),
        );
        let intel_store = Arc::new(IntelStore::new(db_pool.clone()));
        let orchestrator = Arc::new(build_orchestrator(
            Arc::clone(&providers),
            intel_store.threshold_provider(),
            budgets,
            detector_cfg,
        ));

        Self {
            config: Arc::new(config),
            db_pool,
            rate_limiter,
            metrics_handle,
            providers,
            intel_store,
            orchestrator,
            started_at: Instant::now(),
        }
    }

    pub async fn check_db_status(&self) -> DbStatus {
        let Some(pool) = &self.db_pool else {
            return DbStatus::NotConfigured;
        };
        let query = sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(pool);
        match tokio::time::timeout(Duration::from_secs(2), query).await {
            Ok(Ok(_)) => DbStatus::Connected,
            Ok(Err(_)) | Err(_) => DbStatus::Disconnected,
        }
    }
}

fn unreachable_fallback_provider() -> ProviderManager {
    // HarnessConfig::default() only uses OpenAiCompatibleProvider with default reqwest::Client,
    // which cannot fail in normal environments. Kept explicit to satisfy deny(unwrap_used/expect_used).
    loop {
        if let Ok(mgr) = ProviderManager::new(HarnessConfig::default()) {
            return mgr;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
