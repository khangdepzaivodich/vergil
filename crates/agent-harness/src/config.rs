use crate::error::HarnessError;
use shared_contract::{AgentKind, ApiFormatDto};
use std::collections::HashMap;
use std::env;
use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    OpenAiCompatible,
    CliClaude,
    CliCodex,
    CliAntigravity,
}

impl ProviderKind {
    pub fn parse_str(raw: &str) -> Result<Self, HarnessError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai_compatible" | "openai" => Ok(Self::OpenAiCompatible),
            "cli_claude" | "claude" => Ok(Self::CliClaude),
            "cli_codex" | "codex" => Ok(Self::CliCodex),
            "cli_antigravity" | "antigravity" | "agy" => Ok(Self::CliAntigravity),
            other => Err(HarnessError::Config(format!(
                "unsupported LLM provider '{other}'"
            ))),
        }
    }

    #[must_use]
    pub const fn is_cli(self) -> bool {
        matches!(
            self,
            Self::CliClaude | Self::CliCodex | Self::CliAntigravity
        )
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "openai_compatible",
            Self::CliClaude => "cli_claude",
            Self::CliCodex => "cli_codex",
            Self::CliAntigravity => "cli_antigravity",
        }
    }
}

#[derive(Clone, Default)]
pub struct OpenAiCompatConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub vision_model: Option<String>,
    pub use_json_schema_format: bool,
    pub api_format: ApiFormatDto,
}

impl fmt::Debug for OpenAiCompatConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &"[REDACTED]")
            .field("model", &self.model)
            .field("vision_model", &self.vision_model)
            .field("use_json_schema_format", &self.use_json_schema_format)
            .field("api_format", &self.api_format)
            .finish()
    }
}

impl OpenAiCompatConfig {
    #[must_use]
    pub fn is_configured(&self) -> bool {
        !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
    }

    #[must_use]
    pub fn vision_or_default_model(&self) -> &str {
        self.vision_model
            .as_deref()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or(&self.model)
    }
}

#[derive(Debug, Clone)]
pub struct CliHarnessConfig {
    pub claude_bin: String,
    pub codex_bin: String,
    pub antigravity_bin: String,
    pub claude_model: Option<String>,
    pub codex_model: Option<String>,
    pub antigravity_model: Option<String>,
}

impl Default for CliHarnessConfig {
    fn default() -> Self {
        Self {
            claude_bin: "claude".to_owned(),
            codex_bin: "codex".to_owned(),
            antigravity_bin: "agy".to_owned(),
            claude_model: None,
            codex_model: None,
            antigravity_model: Some("gemini-3.8-flash-low".to_owned()),
        }
    }
}

impl CliHarnessConfig {
    #[must_use]
    pub fn model_for(&self, kind: ProviderKind) -> Option<&str> {
        let raw = match kind {
            ProviderKind::CliClaude => self.claude_model.as_deref(),
            ProviderKind::CliCodex => self.codex_model.as_deref(),
            ProviderKind::CliAntigravity => self.antigravity_model.as_deref(),
            ProviderKind::OpenAiCompatible => None,
        };
        raw.map(str::trim).filter(|m| !m.is_empty())
    }

    pub fn set_model(&mut self, kind: ProviderKind, model: Option<String>) {
        let cleaned = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
        match kind {
            ProviderKind::CliClaude => self.claude_model = cleaned,
            ProviderKind::CliCodex => self.codex_model = cleaned,
            ProviderKind::CliAntigravity => self.antigravity_model = cleaned,
            ProviderKind::OpenAiCompatible => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeBudgets {
    pub specialist_timeout: Duration,
    pub explainer_timeout: Duration,
    pub total_pipeline_budget: Duration,
    pub min_retry_margin: Duration,
}

impl Default for TimeBudgets {
    fn default() -> Self {
        Self {
            specialist_timeout: Duration::from_millis(6_000),
            explainer_timeout: Duration::from_millis(6_000),
            total_pipeline_budget: Duration::from_millis(12_000),
            min_retry_margin: Duration::from_millis(1_200),
        }
    }
}

impl TimeBudgets {
    #[must_use]
    pub const fn cli_default() -> Self {
        Self {
            specialist_timeout: Duration::from_millis(20_000),
            explainer_timeout: Duration::from_millis(20_000),
            total_pipeline_budget: Duration::from_millis(42_000),
            min_retry_margin: Duration::from_millis(4_000),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_retries: u8,
    pub base_backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 1,
            base_backoff: Duration::from_millis(150),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LayaMode {
    #[default]
    LocalEmbedded,
    RemoteHttp,
}

impl LayaMode {
    pub fn parse_str(raw: &str) -> Result<Self, HarnessError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local" | "local_embedded" | "embedded" => Ok(Self::LocalEmbedded),
            "remote" | "remote_http" | "http" => Ok(Self::RemoteHttp),
            other => Err(HarnessError::Config(format!(
                "unsupported LAYA_MODE '{other}' (expected local_embedded or remote_http)"
            ))),
        }
    }
}

#[derive(Clone)]
pub struct LayaTriageConfig {
    pub enabled: bool,
    pub mode: LayaMode,
    pub variant: String,
    pub model_dir: Option<String>,
    pub base_url: String,
    pub api_key: String,
    pub model: Option<String>,
    pub threshold: f64,
    pub timeout: Duration,
}

impl fmt::Debug for LayaTriageConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LayaTriageConfig")
            .field("enabled", &self.enabled)
            .field("mode", &self.mode)
            .field("variant", &self.variant)
            .field("model_dir", &self.model_dir)
            .field("base_url", &self.base_url)
            .field("api_key", &"[REDACTED]")
            .field("model", &self.model)
            .field("threshold", &self.threshold)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl Default for LayaTriageConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: LayaMode::LocalEmbedded,
            variant: "multilingual".to_owned(),
            model_dir: None,
            base_url: String::new(),
            api_key: String::new(),
            model: None,
            threshold: 0.45,
            timeout: Duration::from_millis(4000),
        }
    }
}

impl LayaTriageConfig {
    #[must_use]
    pub fn is_configured(&self) -> bool {
        if !self.enabled {
            return false;
        }
        match self.mode {
            LayaMode::LocalEmbedded => !self.variant.trim().is_empty() || self.model_dir.is_some(),
            LayaMode::RemoteHttp => !self.base_url.trim().is_empty(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HarnessConfig {
    pub default_provider: ProviderKind,
    pub agent_provider_overrides: HashMap<AgentKind, ProviderKind>,
    pub openai_compat: OpenAiCompatConfig,
    pub cli_harness: CliHarnessConfig,
    pub laya_triage: LayaTriageConfig,
    pub budgets: TimeBudgets,
    pub cli_budgets: TimeBudgets,
    pub retry: RetryPolicy,
    pub max_concurrent_llm_calls: usize,
    pub circuit_failure_threshold: u32,
    pub circuit_cooldown: Duration,
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            default_provider: ProviderKind::OpenAiCompatible,
            agent_provider_overrides: HashMap::new(),
            openai_compat: OpenAiCompatConfig {
                base_url: String::new(),
                api_key: String::new(),
                model: String::new(),
                vision_model: None,
                use_json_schema_format: false,
                api_format: ApiFormatDto::Auto,
            },
            cli_harness: CliHarnessConfig::default(),
            laya_triage: LayaTriageConfig::default(),
            budgets: TimeBudgets::default(),
            cli_budgets: TimeBudgets::cli_default(),
            retry: RetryPolicy::default(),
            max_concurrent_llm_calls: 12,
            circuit_failure_threshold: 5,
            circuit_cooldown: Duration::from_secs(15),
        }
    }
}

impl HarnessConfig {
    pub fn from_env() -> Result<Self, HarnessError> {
        let mut cfg = Self::default();

        if let Some(raw) = env_non_empty("LLM_PROVIDER") {
            cfg.default_provider = ProviderKind::parse_str(&raw)?;
        }

        let override_pairs = [
            ("LLM_PROVIDER_DOMAIN", AgentKind::Domain),
            ("LLM_PROVIDER_CONTENT_CHAT", AgentKind::ContentChat),
            ("LLM_PROVIDER_FORM_VISUAL", AgentKind::FormVisual),
            ("LLM_PROVIDER_EXPLAINER", AgentKind::Explainer),
        ];
        for (var, kind) in override_pairs {
            if let Some(raw) = env_non_empty(var) {
                cfg.agent_provider_overrides
                    .insert(kind, ProviderKind::parse_str(&raw)?);
            }
        }

        cfg.openai_compat.base_url = env_non_empty("OPENAI_COMPAT_BASE_URL").unwrap_or_default();
        cfg.openai_compat.api_key = env_non_empty("OPENAI_COMPAT_API_KEY").unwrap_or_default();
        cfg.openai_compat.model = env_non_empty("OPENAI_COMPAT_MODEL").unwrap_or_default();
        cfg.openai_compat.vision_model = env_non_empty("OPENAI_COMPAT_VISION_MODEL");

        if let Some(bin) = env_non_empty("CLI_HARNESS_CLAUDE_BIN") {
            cfg.cli_harness.claude_bin = bin;
        }
        if let Some(bin) = env_non_empty("CLI_HARNESS_CODEX_BIN") {
            cfg.cli_harness.codex_bin = bin;
        }
        if let Some(bin) = env_non_empty("CLI_HARNESS_ANTIGRAVITY_BIN") {
            cfg.cli_harness.antigravity_bin = bin;
        }
        if let Some(model) = env_non_empty("CLI_HARNESS_CLAUDE_MODEL") {
            cfg.cli_harness.claude_model = Some(model);
        }
        if let Some(model) = env_non_empty("CLI_HARNESS_CODEX_MODEL") {
            cfg.cli_harness.codex_model = Some(model);
        }
        if let Some(model) = env_non_empty("CLI_HARNESS_ANTIGRAVITY_MODEL") {
            cfg.cli_harness.antigravity_model = Some(model);
        }

        cfg.laya_triage.base_url = env_non_empty("LAYA_BASE_URL").unwrap_or_default();
        cfg.laya_triage.api_key = env_non_empty("LAYA_API_KEY").unwrap_or_default();
        cfg.laya_triage.model = env_non_empty("LAYA_MODEL");
        cfg.laya_triage.model_dir = env_non_empty("LAYA_MODEL_DIR");
        if let Some(variant) = env_non_empty("LAYA_VARIANT") {
            cfg.laya_triage.variant = variant;
        }
        cfg.laya_triage.mode = match env_non_empty("LAYA_MODE") {
            Some(raw) => LayaMode::parse_str(&raw)?,
            None if !cfg.laya_triage.base_url.is_empty() => LayaMode::RemoteHttp,
            None => LayaMode::LocalEmbedded,
        };
        cfg.laya_triage.enabled = match env_non_empty("LAYA_TRIAGE_ENABLED") {
            Some(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"),
            None => !cfg.laya_triage.base_url.is_empty() || cfg.laya_triage.model_dir.is_some(),
        };
        if let Some(raw_threshold) = env_non_empty("LAYA_SCAN_THRESHOLD") {
            cfg.laya_triage.threshold = raw_threshold.parse::<f64>().map_err(|err| {
                HarnessError::Config(format!("invalid LAYA_SCAN_THRESHOLD: {err}"))
            })?;
        }
        let default_laya_timeout_ms = match cfg.laya_triage.mode {
            LayaMode::LocalEmbedded => 4000,
            LayaMode::RemoteHttp => 900,
        };
        cfg.laya_triage.timeout =
            Duration::from_millis(parse_env_u64("LAYA_TIMEOUT_MS", default_laya_timeout_ms)?);

        cfg.budgets.specialist_timeout =
            Duration::from_millis(parse_env_u64("HARNESS_SPECIALIST_TIMEOUT_MS", 6000)?);
        cfg.budgets.explainer_timeout =
            Duration::from_millis(parse_env_u64("HARNESS_EXPLAINER_TIMEOUT_MS", 6000)?);
        cfg.budgets.total_pipeline_budget =
            Duration::from_millis(parse_env_u64("HARNESS_TOTAL_BUDGET_MS", 12000)?);
        cfg.cli_budgets.specialist_timeout =
            Duration::from_millis(parse_env_u64("HARNESS_CLI_SPECIALIST_TIMEOUT_MS", 20_000)?);
        cfg.cli_budgets.explainer_timeout =
            Duration::from_millis(parse_env_u64("HARNESS_CLI_EXPLAINER_TIMEOUT_MS", 20_000)?);
        cfg.cli_budgets.total_pipeline_budget =
            Duration::from_millis(parse_env_u64("HARNESS_CLI_TOTAL_BUDGET_MS", 42_000)?);
        cfg.max_concurrent_llm_calls =
            usize::try_from(parse_env_u64("HARNESS_MAX_CONCURRENT_LLM_CALLS", 12)?).map_err(
                |_| HarnessError::Config("HARNESS_MAX_CONCURRENT_LLM_CALLS overflow".to_owned()),
            )?;

        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), HarnessError> {
        if self.max_concurrent_llm_calls == 0 {
            return Err(HarnessError::Config(
                "max_concurrent_llm_calls must be >= 1".to_owned(),
            ));
        }
        if self.budgets.total_pipeline_budget.is_zero()
            || self.budgets.specialist_timeout.is_zero()
            || self.budgets.explainer_timeout.is_zero()
        {
            return Err(HarnessError::Config(
                "time budgets must be greater than zero".to_owned(),
            ));
        }
        if self.budgets.total_pipeline_budget > Duration::from_millis(30_000) {
            return Err(HarnessError::Config(
                "total_pipeline_budget must not exceed 30000ms".to_owned(),
            ));
        }
        if self.cli_budgets.total_pipeline_budget.is_zero()
            || self.cli_budgets.specialist_timeout.is_zero()
            || self.cli_budgets.explainer_timeout.is_zero()
            || self.cli_budgets.total_pipeline_budget > Duration::from_millis(60_000)
        {
            return Err(HarnessError::Config(
                "cli_budgets must be non-zero and not exceed 60000ms".to_owned(),
            ));
        }
        if !self.laya_triage.threshold.is_finite()
            || !(0.05..=0.95).contains(&self.laya_triage.threshold)
        {
            return Err(HarnessError::Config(
                "laya_triage.threshold must be between 0.05 and 0.95".to_owned(),
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn provider_for(&self, kind: AgentKind) -> ProviderKind {
        self.agent_provider_overrides
            .get(&kind)
            .copied()
            .unwrap_or(self.default_provider)
    }

    #[must_use]
    pub fn uses_cli_provider(&self) -> bool {
        self.default_provider.is_cli() || self.agent_provider_overrides.values().any(|k| k.is_cli())
    }

    #[must_use]
    pub fn effective_budgets(&self) -> TimeBudgets {
        if self.uses_cli_provider() {
            self.cli_budgets
        } else {
            self.budgets
        }
    }
}

fn env_non_empty(var: &str) -> Option<String> {
    env::var(var)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn parse_env_u64(var: &str, default: u64) -> Result<u64, HarnessError> {
    match env_non_empty(var) {
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|err| HarnessError::Config(format!("invalid {var}: {err}"))),
        None => Ok(default),
    }
}
