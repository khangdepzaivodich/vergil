#![forbid(unsafe_code)]

//! Production-grade Axum HTTP server foundation for Vergil backend.

pub mod config;
pub mod error;
pub mod metrics;
pub mod middleware;
pub mod rate_limit;
pub mod routes;
pub mod state;

pub use config::{AuthMode, ConfigError, LogFormat, ServerConfig};
pub use routes::build_router;
pub use state::{connect_db_with_retry, AppState};
