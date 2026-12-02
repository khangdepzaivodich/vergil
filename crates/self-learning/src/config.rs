use shared_contract::{LearningApprovalMode, LearningSettings};
use std::env;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct LearningConfig {
    pub learning_dir: PathBuf,
    pub initial_settings: LearningSettings,
    pub min_distill_interval: Duration,
    pub http_distill_timeout: Duration,
    pub cli_distill_timeout: Duration,
}

impl Default for LearningConfig {
    fn default() -> Self {
        Self {
            learning_dir: default_learning_dir(),
            initial_settings: LearningSettings::default(),
            min_distill_interval: Duration::from_secs(15),
            http_distill_timeout: Duration::from_secs(25),
            cli_distill_timeout: Duration::from_secs(45),
        }
    }
}

impl LearningConfig {
    #[must_use]
    pub fn from_env() -> Self {
        let mut cfg = Self::default();

        if let Some(dir) = env_non_empty("VERGIL_LEARNING_DIR") {
            cfg.learning_dir = PathBuf::from(dir);
        }

        if let Some(raw) = env_non_empty("LEARNING_ENABLED") {
            cfg.initial_settings.enabled =
                matches!(raw.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }

        if let Some(raw) = env_non_empty("LEARNING_APPROVAL_MODE") {
            cfg.initial_settings.approval_mode = match raw.to_ascii_lowercase().as_str() {
                "auto_apply_safe" | "auto" => LearningApprovalMode::AutoApplySafe,
                "strict_approval" | "strict" => LearningApprovalMode::StrictApproval,
                _ => LearningApprovalMode::StagedApproval,
            };
        }

        if let Some(n) = parse_env_u32("LEARNING_NUDGE_INTERVAL_SCANS") {
            cfg.initial_settings.nudge_interval_scans = n.clamp(1, 100);
        }

        if let Some(m) = parse_env_u32("LEARNING_MAX_DISTILL_CALLS_PER_HOUR") {
            cfg.initial_settings.max_distill_calls_per_hour = m.clamp(1, 200);
        }

        if let Some(secs) = parse_env_u64("LEARNING_MIN_DISTILL_INTERVAL_SECS") {
            cfg.min_distill_interval = Duration::from_secs(secs.min(3600));
        }

        cfg
    }
}

#[must_use]
pub fn default_learning_dir() -> PathBuf {
    if let Some(dir) = env_non_empty("VERGIL_LEARNING_DIR") {
        return PathBuf::from(dir);
    }

    if cfg!(windows) {
        if let Some(local_app_data) = env_non_empty("LOCALAPPDATA") {
            return PathBuf::from(local_app_data)
                .join("vergil")
                .join("learning");
        }
    }

    if let Some(xdg) = env_non_empty("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("vergil").join("learning");
    }

    if let Some(home) = env_non_empty("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("vergil")
            .join("learning");
    }

    PathBuf::from(".vergil-learning")
}

fn env_non_empty(var: &str) -> Option<String> {
    env::var(var)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn parse_env_u32(var: &str) -> Option<u32> {
    env_non_empty(var)?.parse::<u32>().ok()
}

fn parse_env_u64(var: &str) -> Option<u64> {
    env_non_empty(var)?.parse::<u64>().ok()
}
