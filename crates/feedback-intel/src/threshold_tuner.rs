use agent_harness::{RiskThresholds, ThresholdProvider};
use shared_contract::ScanChannel;
use std::collections::HashMap;
use std::sync::RwLock;

pub const MIN_FEEDBACK_SAMPLES: u64 = 20;
pub const MAX_THRESHOLD_DELTA: i16 = 10;

/// Computes safe, bounded threshold adjustments (`US-22`) from recent feedback counts.
/// Never shifts any threshold by more than `±10` points and always preserves `RiskThresholds::clamped()`.
#[must_use]
pub fn compute_adjusted_thresholds(true_positives: u64, false_positives: u64) -> RiskThresholds {
    let base = RiskThresholds::default();
    let total = true_positives.saturating_add(false_positives);
    if total < MIN_FEEDBACK_SAMPLES {
        return base;
    }

    #[allow(clippy::cast_precision_loss)]
    let fp_rate = false_positives as f64 / total as f64;
    // Target FP rate <= 15%. Higher FP rate nudges thresholds upward (stricter before alerting),
    // while very low FP rate (< 5%) gently improves recall, strictly clamped within ±10.
    let raw_delta: i16 = if fp_rate > 0.35 {
        10
    } else if fp_rate > 0.25 {
        6
    } else if fp_rate > 0.15 {
        3
    } else if fp_rate < 0.05 {
        -3
    } else {
        0
    };
    let delta = raw_delta.clamp(-MAX_THRESHOLD_DELTA, MAX_THRESHOLD_DELTA);

    let shift = |v: u8| -> u8 {
        let shifted = i16::from(v).saturating_add(delta).clamp(0, 100);
        u8::try_from(shifted).unwrap_or(v)
    };

    RiskThresholds {
        medium: shift(base.medium),
        high: shift(base.high),
        critical: shift(base.critical),
    }
    .clamped()
}

/// Thread-safe `ThresholdProvider` updated asynchronously by `IntelStore` as feedback arrives.
#[derive(Default)]
pub struct AdaptiveThresholdProvider {
    overrides: RwLock<HashMap<ScanChannel, RiskThresholds>>,
}

impl AdaptiveThresholdProvider {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update_channel(&self, channel: ScanChannel, thresholds: RiskThresholds) {
        let clamped = thresholds.clamped();
        match self.overrides.write() {
            Ok(mut map) => {
                map.insert(channel, clamped);
            }
            Err(poisoned) => {
                poisoned.into_inner().insert(channel, clamped);
            }
        }
    }
}

impl ThresholdProvider for AdaptiveThresholdProvider {
    fn thresholds_for(&self, channel: ScanChannel) -> RiskThresholds {
        let guard = match self.overrides.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.get(&channel).copied().unwrap_or_default().clamped()
    }
}
