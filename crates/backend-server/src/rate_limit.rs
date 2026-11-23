use std::collections::HashMap;
use std::time::Instant;
use tokio::sync::Mutex;

const MAX_TRACKED_KEYS: usize = 10_000;

#[derive(Debug, Clone)]
struct Bucket {
    tokens: f64,
    last_refill: Instant,
}

/// Per-key token-bucket rate limiter.
/// Note: For multi-replica horizontal scaling in V2, back this with a shared store (Redis/Postgres).
pub struct RateLimiter {
    refill_per_sec: f64,
    capacity: f64,
    buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    #[must_use]
    pub fn new(requests_per_minute: u32, burst: u32) -> Self {
        let rpm = f64::from(requests_per_minute.max(1));
        let cap = f64::from(burst.max(1));
        Self {
            refill_per_sec: rpm / 60.0,
            capacity: cap,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Consumes 1 token for `key`. Returns `Ok(())` when allowed, or `Err(retry_after_secs)` when limited.
    pub async fn check(&self, key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut map = self.buckets.lock().await;

        if map.len() >= MAX_TRACKED_KEYS && !map.contains_key(key) {
            map.retain(|_, b| now.duration_since(b.last_refill).as_secs() < 300);
        }

        let bucket = map.entry(key.to_owned()).or_insert_with(|| Bucket {
            tokens: self.capacity,
            last_refill: now,
        });

        let elapsed = now.duration_since(bucket.last_refill).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        bucket.last_refill = now;

        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            let needed = (1.0 - bucket.tokens).max(0.0);
            let wait_secs = (needed / self.refill_per_sec).ceil().max(1.0);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let retry_after = wait_secs as u64;
            Err(retry_after)
        }
    }
}
