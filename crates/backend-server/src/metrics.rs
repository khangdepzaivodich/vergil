use metrics::{counter, histogram};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};
use std::sync::OnceLock;

const HTTP_DURATION_BUCKETS: &[f64] = &[0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 4.0, 10.0];

static PROMETHEUS_HANDLE: OnceLock<Option<PrometheusHandle>> = OnceLock::new();

/// Installs the global Prometheus metrics recorder once per process so both production
/// startups and parallel integration tests share a safe, bounded-cardinality handle.
#[must_use]
pub fn init_prometheus_handle() -> Option<PrometheusHandle> {
    PROMETHEUS_HANDLE
        .get_or_init(|| {
            PrometheusBuilder::new()
                .set_buckets_for_metric(
                    Matcher::Full("vergil_http_request_duration_seconds".to_owned()),
                    HTTP_DURATION_BUCKETS,
                )
                .ok()
                .and_then(|builder| builder.install_recorder().ok())
        })
        .clone()
}

/// Records RED metrics with strictly bounded label cardinality (method, route template, status_class).
pub fn record_http_request(method: &str, route: &str, status: u16, duration_secs: f64) {
    let status_class = match status {
        200..=299 => "2xx",
        300..=399 => "3xx",
        400..=499 => "4xx",
        _ => "5xx",
    };

    counter!(
        "vergil_http_requests_total",
        "method" => method.to_owned(),
        "route" => route.to_owned(),
        "status_class" => status_class,
    )
    .increment(1);

    histogram!(
        "vergil_http_request_duration_seconds",
        "method" => method.to_owned(),
        "route" => route.to_owned(),
        "status_class" => status_class,
    )
    .record(duration_secs);
}
