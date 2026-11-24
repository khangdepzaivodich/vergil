#![forbid(unsafe_code)]

//! Specialized scam detection agents for Vietnamese phishing, lookalike domains,
//! deceptive web/Zalo/WhatsApp/PDF content, fake OTP/payment forms & bills,
//! two-stage Laya System 1 triage, and Vietnamese explanations.

pub mod brands_vn;
pub mod cloaking;
pub mod content_agent;
pub mod domain_agent;
pub mod explainer_agent;
pub mod form_visual_agent;
pub mod lookalike;
pub mod triage_gate;

pub use brands_vn::{is_official_domain, BrandEntry, VN_BRANDS};
pub use cloaking::{check_cloaking, CloakingReport};
pub use content_agent::ContentAgent;
pub use domain_agent::DomainAgent;
pub use explainer_agent::LlmExplainerAgent;
pub use form_visual_agent::FormVisualAgent;
pub use lookalike::{detect_lookalike, normalize_confusables, LookalikeMatch};
pub use triage_gate::{is_routine_trusted_domain, TriageEngine};

use agent_harness::{
    BudgetProvider, ExplainerAgent, NoopThreatLookup, Orchestrator, ProviderManager, ScamAgent,
    ThreatLookup, ThresholdProvider, TimeBudgets,
};
use std::env;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default)]
pub struct DetectorConfig {
    pub network_enrichment: bool,
    pub cloaking_enabled: bool,
}

impl DetectorConfig {
    #[must_use]
    pub fn from_env() -> Self {
        let network_enrichment = env::var("DOMAIN_NETWORK_ENRICHMENT").ok().is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        });
        let cloaking_enabled = env::var("CLOAKING_CHECK_ENABLED").ok().is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        });
        Self {
            network_enrichment,
            cloaking_enabled,
        }
    }
}

/// Builds a production `Orchestrator` backed by the live hot-swappable `ProviderManager`,
/// injectable `ThresholdProvider` (`US-22`), and `ThreatLookup` (`US-22`/`US-23`).
#[must_use]
pub fn build_orchestrator(
    providers: Arc<ProviderManager>,
    thresholds: Arc<dyn ThresholdProvider>,
    budgets: TimeBudgets,
    detector_cfg: DetectorConfig,
) -> Orchestrator {
    build_orchestrator_with_threats(
        providers,
        thresholds,
        Arc::new(NoopThreatLookup),
        budgets,
        detector_cfg,
    )
}

#[must_use]
pub fn build_orchestrator_with_threats(
    providers: Arc<ProviderManager>,
    thresholds: Arc<dyn ThresholdProvider>,
    threats: Arc<dyn ThreatLookup>,
    budgets: TimeBudgets,
    detector_cfg: DetectorConfig,
) -> Orchestrator {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        Arc::new(DomainAgent::with_threat_lookup(
            detector_cfg.network_enrichment,
            detector_cfg.cloaking_enabled,
            threats,
        )),
        Arc::new(ContentAgent::new(Arc::clone(&providers))),
        Arc::new(FormVisualAgent::new(Arc::clone(&providers))),
    ];
    let explainer: Arc<dyn ExplainerAgent> =
        Arc::new(LlmExplainerAgent::new(Arc::clone(&providers)));
    let budget_provider: Arc<dyn BudgetProvider> = providers;

    Orchestrator::new(specialists, explainer, budgets)
        .with_threshold_provider(thresholds)
        .with_budget_provider(budget_provider)
}
