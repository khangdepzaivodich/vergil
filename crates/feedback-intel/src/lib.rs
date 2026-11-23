#![forbid(unsafe_code)]

//! PostgreSQL persistence + in-memory dev fallback for scan history (`US-07`),
//! atomic idempotent feedback ingestion (`US-08`, `US-22`), bounded adaptive threshold
//! tuning (`ThresholdProvider`), and anti-poisoning community threat sync (`US-24`).

pub mod error;
pub mod store;
pub mod threshold_tuner;

pub use error::IntelError;
pub use store::{IntelStore, SubmissionOutcome};
pub use threshold_tuner::{compute_adjusted_thresholds, AdaptiveThresholdProvider};
