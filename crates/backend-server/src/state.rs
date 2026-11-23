use crate::config::ServerConfig;
use crate::metrics::init_prometheus_handle;
use crate::rate_limit::RateLimiter;
use metrics_exporter_prometheus::PrometheusHandle;
use shared_contract::DbStatus;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<ServerConfig>,
    pub db_pool: Option<PgPool>,
    pub rate_limiter: Arc<RateLimiter>,
    pub metrics_handle: Option<PrometheusHandle>,
    pub started_at: Instant,
}

impl AppState {
    #[must_use]
    pub fn new(config: ServerConfig, db_pool: Option<PgPool>) -> Self {
        let rate_limiter = Arc::new(RateLimiter::new(
            config.rate_limit_requests_per_minute,
            config.rate_limit_burst,
        ));
        let metrics_handle = if config.metrics_enabled {
            init_prometheus_handle()
        } else {
            None
        };
        Self {
            config: Arc::new(config),
            db_pool,
            rate_limiter,
            metrics_handle,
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
