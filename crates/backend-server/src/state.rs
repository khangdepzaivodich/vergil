use crate::config::ServerConfig;
use crate::metrics::init_prometheus_handle;
use crate::rate_limit::RateLimiter;
use agent_harness::{HarnessConfig, HarnessError, Orchestrator, ProviderManager, ThreatLookup};
use feedback_intel::IntelStore;
use metrics_exporter_prometheus::PrometheusHandle;
use scam_detectors::{build_orchestrator_with_learning, DetectorConfig, TriageEngine};
use self_learning::{LearningConfig, SelfLearningEngine};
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
    pub learning_engine: Arc<SelfLearningEngine>,
    pub orchestrator: Arc<Orchestrator>,
    pub triage_engine: Arc<TriageEngine>,
    pub started_at: Instant,
}

impl AppState {
    pub fn new(config: ServerConfig, db_pool: Option<PgPool>) -> Result<Self, HarnessError> {
        let harness_cfg = HarnessConfig::from_env()?;
        let detector_cfg = DetectorConfig::from_env();
        let learning_cfg = LearningConfig::from_env();
        let providers = Arc::new(ProviderManager::with_default_persistence(harness_cfg)?);
        Self::with_providers(config, db_pool, providers, detector_cfg, learning_cfg)
    }

    pub fn with_harness(
        config: ServerConfig,
        db_pool: Option<PgPool>,
        harness_cfg: HarnessConfig,
        detector_cfg: DetectorConfig,
    ) -> Result<Self, HarnessError> {
        Self::with_persistence_path(config, db_pool, harness_cfg, detector_cfg, None)
    }

    pub fn with_persistence_path(
        config: ServerConfig,
        db_pool: Option<PgPool>,
        harness_cfg: HarnessConfig,
        detector_cfg: DetectorConfig,
        persistence_path: Option<std::path::PathBuf>,
    ) -> Result<Self, HarnessError> {
        let learning_dir = persistence_path
            .as_ref()
            .and_then(|p| p.parent())
            .map_or_else(
                || {
                    std::env::temp_dir()
                        .join(format!("vergil-test-learning-{}", uuid::Uuid::new_v4()))
                },
                |parent| parent.join("learning"),
            );
        let learning_cfg = LearningConfig {
            learning_dir,
            ..LearningConfig::from_env()
        };
        let providers = Arc::new(ProviderManager::with_persistence_path(
            harness_cfg,
            persistence_path,
        )?);
        Self::with_providers(config, db_pool, providers, detector_cfg, learning_cfg)
    }

    fn with_providers(
        config: ServerConfig,
        db_pool: Option<PgPool>,
        providers: Arc<ProviderManager>,
        detector_cfg: DetectorConfig,
        learning_cfg: LearningConfig,
    ) -> Result<Self, HarnessError> {
        let rate_limiter = Arc::new(RateLimiter::new(
            config.rate_limit_requests_per_minute,
            config.rate_limit_burst,
        ));
        let metrics_handle = if config.metrics_enabled {
            init_prometheus_handle()
        } else {
            None
        };

        let budgets = providers.effective_budgets();
        let intel_store = Arc::new(IntelStore::new(db_pool.clone()));
        let learning_engine = Arc::new(SelfLearningEngine::new(
            learning_cfg,
            Arc::clone(&providers),
            db_pool.clone(),
        ));
        if let Err(err) = learning_engine.hydrate_local_sync() {
            tracing::warn!(
                event = "learning_local_hydrate_failed",
                error = %err,
                "failed synchronous local hydration for self-learning engine"
            );
        }
        let threats: Arc<dyn ThreatLookup> = Arc::clone(&intel_store) as Arc<dyn ThreatLookup>;
        let orchestrator = Arc::new(build_orchestrator_with_learning(
            Arc::clone(&providers),
            intel_store.threshold_provider(),
            Arc::clone(&threats),
            learning_engine.context_provider(),
            budgets,
            detector_cfg,
        ));
        let triage_engine = Arc::new(TriageEngine::new(Arc::clone(&providers), threats));

        Ok(Self {
            config: Arc::new(config),
            db_pool,
            rate_limiter,
            metrics_handle,
            providers,
            intel_store,
            learning_engine,
            orchestrator,
            triage_engine,
            started_at: Instant::now(),
        })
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
