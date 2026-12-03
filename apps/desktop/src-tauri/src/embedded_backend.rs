use backend_server::{build_router, connect_db_with_retry, AppState, ServerConfig};
use std::net::{Ipv4Addr, SocketAddr, TcpListener as StdTcpListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::watch;
use url::Url;

const TAURI_CORS_ORIGINS: &[&str] = &[
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
];

#[derive(Default)]
pub struct EmbeddedBackendGuard(Mutex<Option<watch::Sender<bool>>>);

impl EmbeddedBackendGuard {
    pub fn store(&self, sender: Option<watch::Sender<bool>>) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = sender;
        }
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.0.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(true);
            }
        }
    }
}

impl Drop for EmbeddedBackendGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Returns a loopback socket address only when `base_url` points to localhost/127.0.0.1 over HTTP.
#[must_use]
pub fn parse_local_bind_addr(base_url: &str) -> Option<SocketAddr> {
    let parsed = Url::parse(base_url.trim()).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    let host = parsed.host_str()?;
    if !host.eq_ignore_ascii_case("127.0.0.1") && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let port = parsed.port_or_known_default().unwrap_or(8080);
    Some(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
}

fn build_embedded_config(addr: SocketAddr) -> ServerConfig {
    let mut cfg = ServerConfig::from_env().unwrap_or_default();
    cfg.host = addr.ip().to_string();
    cfg.port = addr.port();
    cfg.provider_admin_enabled = true;
    // Embedded desktop shares 127.0.0.1 across UI polling, watchers, and manual scans;
    // keep a high local ceiling so burst requests never cause false 429 disconnects.
    cfg.rate_limit_requests_per_minute = cfg.rate_limit_requests_per_minute.max(600);
    cfg.rate_limit_burst = cfg.rate_limit_burst.max(120);
    for origin in TAURI_CORS_ORIGINS {
        if !cfg.cors_allowed_origins.iter().any(|o| o == origin) {
            cfg.cors_allowed_origins.push((*origin).to_owned());
        }
    }
    cfg
}

async fn run_embedded_server(
    std_listener: StdTcpListener,
    config: ServerConfig,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let db_pool = if let Some(database_url) = config.database_url.as_deref() {
        connect_db_with_retry(
            database_url,
            config.db_max_connections,
            Duration::from_secs(1),
            1,
            Duration::from_millis(100),
        )
        .await
        .ok()
    } else {
        None
    };

    let Ok(state) = AppState::new(config, db_pool.clone()) else {
        if let Some(pool) = db_pool {
            pool.close().await;
        }
        return;
    };
    state.intel_store.hydrate_from_db().await;
    let _ = state.learning_engine.hydrate().await;
    state.learning_engine.spawn_worker(shutdown_rx.clone());

    let warmup_providers = Arc::clone(&state.providers);
    tokio::spawn(async move {
        tokio::join!(
            warmup_providers.warmup_local_laya(),
            warmup_providers.warmup_cli_probes(),
        );
    });

    let Ok(listener) = TcpListener::from_std(std_listener) else {
        if let Some(pool) = db_pool {
            pool.close().await;
        }
        return;
    };
    let router = build_router(state);

    let _ = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        while !*shutdown_rx.borrow() {
            if shutdown_rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;

    if let Some(pool) = db_pool {
        pool.close().await;
    }
}

/// Synchronously binds the local loopback port for `backend_base_url` and spawns the in-process
/// Vergil Axum backend on the Tauri async runtime. Yields `None` cleanly if another backend is
/// already listening on that port or if `backend_base_url` points to a remote host.
pub fn spawn_if_needed(backend_base_url: &str) -> Option<watch::Sender<bool>> {
    #[cfg(debug_assertions)]
    {
        let _ = dotenvy::dotenv();
    }
    let addr = parse_local_bind_addr(backend_base_url)?;
    let std_listener = StdTcpListener::bind(addr).ok()?;
    std_listener.set_nonblocking(true).ok()?;

    let config = build_embedded_config(addr);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    tauri::async_runtime::spawn(async move {
        run_embedded_server(std_listener, config, shutdown_rx).await;
    });

    Some(shutdown_tx)
}

#[cfg(test)]
mod tests {
    use super::{build_embedded_config, parse_local_bind_addr, run_embedded_server};
    use std::net::{Ipv4Addr, SocketAddr, TcpListener as StdTcpListener};
    use std::time::Duration;
    use tokio::sync::watch;

    #[test]
    fn parse_local_bind_addr_handles_localhost_and_skips_remote_urls() {
        assert_eq!(
            parse_local_bind_addr("http://127.0.0.1:8080"),
            Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 8080)))
        );
        assert_eq!(
            parse_local_bind_addr("http://localhost:9090/"),
            Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 9090)))
        );
        assert_eq!(
            parse_local_bind_addr("http://localhost"),
            Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 80)))
        );
        assert_eq!(parse_local_bind_addr("https://api.vergil.vn"), None);
        assert_eq!(parse_local_bind_addr("http://192.168.1.20:8080"), None);
    }

    #[tokio::test]
    async fn embedded_backend_serves_health_and_providers_without_postgres() {
        let std_listener = StdTcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .expect("ephemeral localhost bind should succeed");
        let addr = std_listener.local_addr().expect("local addr");
        std_listener
            .set_nonblocking(true)
            .expect("nonblocking should succeed");

        let mut config = build_embedded_config(addr);
        assert!(
            config.rate_limit_requests_per_minute >= 600,
            "embedded localhost rate limit should be >= 600 req/min"
        );
        assert!(
            config.rate_limit_burst >= 120,
            "embedded localhost rate limit burst should be >= 120"
        );
        config.database_url = None;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let server_task = tokio::spawn(async move {
            run_embedded_server(std_listener, config, shutdown_rx).await;
        });

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .expect("client");

        let health_url = format!("http://{addr}/api/v1/health/live");
        let mut live_ok = false;
        for _ in 0..40 {
            if let Ok(resp) = client.get(&health_url).send().await {
                if resp.status().is_success() {
                    live_ok = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(live_ok, "embedded backend should serve /api/v1/health/live");

        let providers_url = format!("http://{addr}/api/v1/providers");
        let providers_resp = client
            .get(&providers_url)
            .send()
            .await
            .expect("providers endpoint should answer");
        assert!(providers_resp.status().is_success());

        let _ = shutdown_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(3), server_task).await;
    }
}
