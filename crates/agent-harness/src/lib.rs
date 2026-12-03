#![forbid(unsafe_code)]

//! Multi-Agent execution harness for Vergil:
//! - Pluggable `LlmProvider` (`OpenAiCompatibleProvider` + allowlisted `CliHarnessProvider`)
//! - Global + per-agent provider routing via `ProviderRegistry`
//! - Prompt-injection framing, PII scrubbing, strict JSON extraction & schema validation
//! - Concurrency limiting, bounded retries within deadline, circuit breaker
//! - Rule + AI risk fusion (`RiskFusionPolicy`) and `< 4s` parallel `Orchestrator`

pub mod agent;
pub mod config;
pub mod error;
pub mod fusion;
pub mod guardrails;
pub mod learning;
pub mod orchestrator;
pub mod provider;
pub mod triage;

pub use agent::{AgentContext, ExplainerAgent, ExplainerInput, ExplainerOutput, ScamAgent};
pub use config::{
    CliHarnessConfig, HarnessConfig, LayaMode, LayaTriageConfig, OpenAiCompatConfig, ProviderKind,
    RetryPolicy, TimeBudgets,
};
pub use error::HarnessError;
pub use fusion::{
    DefaultThresholds, FusionOutcome, RiskFusionPolicy, RiskThresholds, ThresholdProvider,
};
pub use guardrails::{
    extract_json_value, parse_typed_json, validate_agent_finding_bounds, wrap_untrusted,
    MAX_PROMPT_CHARS,
};
pub use learning::{
    EpisodicPrecedentHint, LearnedPromptContext, LearningContextProvider, MatchedSkillPrompt,
    NoopLearningContextProvider, MAX_LEARNED_PROMPT_CHARS,
};
pub use orchestrator::{BudgetProvider, Orchestrator, ProgressSink};
pub use provider::{
    default_settings_path, discover_provider_models, from_provider_dto, is_binary_available,
    load_persisted_secrets, load_persisted_settings, parse_agy_models, pick_default_agy_model,
    probe_cli_harness, resolve_cli_binary, save_persisted_settings, secrets_path_for,
    spawn_cli_login, to_provider_dto, unwrap_cli_response_text, CliHarnessKind, CliHarnessProvider,
    LlmImage, LlmJsonResponse, LlmProvider, LlmRequest, OpenAiCompatibleProvider,
    PersistedProviderSecrets, PersistedProviderSettings, ProviderManager, ProviderRegistry,
};
pub use triage::{
    is_local_laya_checkpoint_ready, LayaSubject, LayaSystemOneClient, LayaTriageInput,
    LayaTriageVerdict, LocalLayaRuntime, NoopThreatLookup, ThreatLookup,
};
