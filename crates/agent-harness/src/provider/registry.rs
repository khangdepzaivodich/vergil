use crate::config::{HarnessConfig, ProviderKind};
use crate::error::HarnessError;
use crate::provider::{CliHarnessKind, CliHarnessProvider, LlmProvider, OpenAiCompatibleProvider};
use shared_contract::AgentKind;
use std::collections::HashMap;
use std::sync::Arc;

/// Maps each `AgentKind` to its configured `LlmProvider`, supporting a global default
/// plus optional per-agent overrides.
#[derive(Clone)]
pub struct ProviderRegistry {
    default: Arc<dyn LlmProvider>,
    overrides: HashMap<AgentKind, Arc<dyn LlmProvider>>,
}

impl ProviderRegistry {
    #[must_use]
    pub fn with_default(default: Arc<dyn LlmProvider>) -> Self {
        Self {
            default,
            overrides: HashMap::new(),
        }
    }

    pub fn insert_override(&mut self, kind: AgentKind, provider: Arc<dyn LlmProvider>) {
        self.overrides.insert(kind, provider);
    }

    #[must_use]
    pub fn for_agent(&self, kind: AgentKind) -> Arc<dyn LlmProvider> {
        self.overrides
            .get(&kind)
            .cloned()
            .unwrap_or_else(|| Arc::clone(&self.default))
    }

    pub fn from_config(cfg: &HarnessConfig) -> Result<Self, HarnessError> {
        let mut instances: HashMap<ProviderKind, Arc<dyn LlmProvider>> = HashMap::new();
        let default = get_or_build(cfg.default_provider, cfg, &mut instances)?;

        let mut registry = Self::with_default(default);
        for (&agent_kind, &provider_kind) in &cfg.agent_provider_overrides {
            let provider = get_or_build(provider_kind, cfg, &mut instances)?;
            registry.insert_override(agent_kind, provider);
        }
        Ok(registry)
    }
}

fn get_or_build(
    kind: ProviderKind,
    cfg: &HarnessConfig,
    cache: &mut HashMap<ProviderKind, Arc<dyn LlmProvider>>,
) -> Result<Arc<dyn LlmProvider>, HarnessError> {
    if let Some(existing) = cache.get(&kind) {
        return Ok(Arc::clone(existing));
    }

    let built: Arc<dyn LlmProvider> = match kind {
        ProviderKind::OpenAiCompatible => Arc::new(OpenAiCompatibleProvider::new(
            cfg.openai_compat.clone(),
            cfg.retry,
            cfg.budgets,
            cfg.max_concurrent_llm_calls,
            cfg.circuit_failure_threshold,
            cfg.circuit_cooldown,
        )?),
        ProviderKind::CliClaude => Arc::new(CliHarnessProvider::with_model(
            CliHarnessKind::Claude,
            &cfg.cli_harness.claude_bin,
            cfg.cli_harness.claude_model.clone(),
        )?),
        ProviderKind::CliCodex => Arc::new(CliHarnessProvider::with_model(
            CliHarnessKind::Codex,
            &cfg.cli_harness.codex_bin,
            cfg.cli_harness.codex_model.clone(),
        )?),
        ProviderKind::CliAntigravity => Arc::new(CliHarnessProvider::with_model(
            CliHarnessKind::Antigravity,
            &cfg.cli_harness.antigravity_bin,
            cfg.cli_harness.antigravity_model.clone(),
        )?),
    };

    cache.insert(kind, Arc::clone(&built));
    Ok(built)
}
