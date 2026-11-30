#![forbid(unsafe_code)]

//! PostgreSQL persistence for scan history (`US-07`), atomic idempotent feedback
//! ingestion (`US-08`, `US-22`), persisted adaptive threshold tuning (`ThresholdProvider`),
//! and anti-poisoning community threat sync & lookup (`ThreatLookup`, `US-24`).

pub mod error;
pub mod store;
pub mod threshold_tuner;

pub use error::IntelError;
pub use store::{evaluate_quorum_promotion, IntelStore, SubmissionOutcome};
pub use threshold_tuner::{compute_adjusted_thresholds, AdaptiveThresholdProvider};
