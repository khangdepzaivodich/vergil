#![forbid(unsafe_code)]

use backend_server::{build_router, connect_db_with_retry, AppState, LogFormat, ServerConfig};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = dotenvy::dotenv();
    let config = ServerConfig::from_env()?;
    init_tracing(config.log_format);

    let db_pool = if let Some(database_url) = &config.database_url {
        tracing::info!(event = "db_pool_connecting", "connecting to PostgreSQL");
        let pool = connect_db_with_retry(
            database_url,
            config.db_max_connections,
            Duration::from_secs(config.db_connect_timeout_secs),
            5,
            Duration::from_secs(1),
        )
        .await?;
        tracing::info!(event = "db_pool_connected", "PostgreSQL connection ready");
        Some(pool)
    } else {
        tracing::warn!(
            event = "db_not_configured",
            "DATABASE_URL is not set; /api/v1/health/ready will report 503"
        );
        None
    };

    let addr = config.socket_addr()?;
    let state = AppState::new(config, db_pool.clone())?;
    state.intel_store.hydrate_from_db().await;
    if let Err(err) = state.learning_engine.hydrate().await {
        tracing::warn!(
            event = "learning_hydrate_failed",
            error = %err,
            "failed hydrating self-learning engine"
        );
    }
    let (learning_shutdown_tx, learning_shutdown_rx) = tokio::sync::watch::channel(false);
    state.learning_engine.spawn_worker(learning_shutdown_rx);

    let warmup_providers = std::sync::Arc::clone(&state.providers);
    tokio::spawn(async move {
        tokio::join!(
            warmup_providers.warmup_local_laya(),
            warmup_providers.warmup_cli_probes(),
        );
    });
    let router = build_router(state);

    let listener = TcpListener::bind(addr).await?;
    tracing::info!(
        event = "server_started",
        address = %addr,
        "vergil backend server listening"
    );

    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    let _ = learning_shutdown_tx.send(true);

    if let Some(pool) = db_pool {
        pool.close().await;
        tracing::info!(event = "db_pool_closed", "PostgreSQL pool closed cleanly");
    }
    tracing::info!(event = "server_stopped", "vergil backend server shut down");
    Ok(())
}

fn init_tracing(format: LogFormat) {
    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(
            "backend_server=info,agent_harness=warn,scam_detectors=warn,tower_http=info,sqlx=warn",
        )
    });

    match format {
        LogFormat::Json => {
            tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .json()
                .with_current_span(true)
                .init();
        }
        LogFormat::Pretty => {
            tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .compact()
                .init();
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            let _ = sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
    tracing::info!(
        event = "shutdown_signal_received",
        "initiating graceful shutdown"
    );
}
