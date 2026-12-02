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
pub mod page_fetcher;
pub mod triage_gate;

pub use brands_vn::{is_official_domain, BrandEntry, VN_BRANDS};
pub use cloaking::{check_cloaking, CloakingKind, CloakingReport};
pub use content_agent::ContentAgent;
pub use domain_agent::DomainAgent;
pub use explainer_agent::LlmExplainerAgent;
pub use form_visual_agent::FormVisualAgent;
pub use lookalike::{detect_lookalike, normalize_confusables, LookalikeMatch};
pub use page_fetcher::{extract_page_signals, FetchedPage, PageFetcher};
pub use triage_gate::{is_routine_trusted_domain, TriageEngine};

use agent_harness::{
    BudgetProvider, ExplainerAgent, LearningContextProvider, NoopLearningContextProvider,
    NoopThreatLookup, Orchestrator, ProviderManager, ScamAgent, ThreatLookup, ThresholdProvider,
    TimeBudgets,
};
use std::env;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default)]
pub struct DetectorConfig {
    pub network_enrichment: bool,
    pub cloaking_enabled: bool,
    pub html_fetch_enabled: bool,
}

#[must_use]
pub fn parse_bool_env(val: Option<&str>, default: bool) -> bool {
    match val.map(|s| s.trim().to_ascii_lowercase()) {
        Some(ref v) if matches!(v.as_str(), "1" | "true" | "yes") => true,
        Some(ref v) if matches!(v.as_str(), "0" | "false" | "no") => false,
        Some(ref v) if !v.is_empty() => false,
        _ => default,
    }
}

impl DetectorConfig {
    #[must_use]
    pub fn from_env() -> Self {
        let network_enrichment =
            parse_bool_env(env::var("DOMAIN_NETWORK_ENRICHMENT").ok().as_deref(), true);
        let cloaking_enabled =
            parse_bool_env(env::var("CLOAKING_CHECK_ENABLED").ok().as_deref(), true);
        let html_fetch_enabled =
            parse_bool_env(env::var("HTML_FETCH_ENABLED").ok().as_deref(), true);
        Self {
            network_enrichment,
            cloaking_enabled,
            html_fetch_enabled,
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
    build_orchestrator_with_learning(
        providers,
        thresholds,
        threats,
        Arc::new(NoopLearningContextProvider),
        budgets,
        detector_cfg,
    )
}

#[must_use]
pub fn build_orchestrator_with_learning(
    providers: Arc<ProviderManager>,
    thresholds: Arc<dyn ThresholdProvider>,
    threats: Arc<dyn ThreatLookup>,
    learning_provider: Arc<dyn LearningContextProvider>,
    budgets: TimeBudgets,
    detector_cfg: DetectorConfig,
) -> Orchestrator {
    let page_fetcher = detector_cfg
        .html_fetch_enabled
        .then(|| Arc::new(PageFetcher::new()));
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        Arc::new(DomainAgent::with_threat_lookup(
            detector_cfg.network_enrichment,
            detector_cfg.cloaking_enabled,
            threats,
        )),
        Arc::new(ContentAgent::with_page_fetcher(
            Arc::clone(&providers),
            page_fetcher.clone(),
        )),
        Arc::new(FormVisualAgent::with_page_fetcher(
            Arc::clone(&providers),
            page_fetcher,
        )),
    ];
    let explainer: Arc<dyn ExplainerAgent> =
        Arc::new(LlmExplainerAgent::new(Arc::clone(&providers)));
    let budget_provider: Arc<dyn BudgetProvider> = providers;

    Orchestrator::new(specialists, explainer, budgets)
        .with_threshold_provider(thresholds)
        .with_budget_provider(budget_provider)
        .with_learning_provider(learning_provider)
}

const BENIGN_PLACEHOLDER_SIGNALS: &[&str] = &[
    "NONE",
    "SAFE",
    "BENIGN",
    "CLEAN",
    "LEGITIMATE",
    "NO_THREAT",
    "NO_SIGNAL",
    "NO_SIGNALS",
    "LOW_RISK",
    "OK",
];

const BENIGN_SUMMARY_PHRASES: &[&str] = &[
    "không có nội dung lừa đảo",
    "không chứa nội dung lừa đảo",
    "không tìm thấy dấu hiệu lừa đảo",
    "không có dấu hiệu lừa đảo",
    "không phát hiện dấu hiệu lừa đảo",
    "không vi phạm pháp luật",
    "tổ chức chống lừa đảo",
];

/// Guards against LLM score polarity inversion (e.g. returning `100` to mean "100% safe"
/// alongside empty risk signals and an explicitly benign Vietnamese summary).
#[must_use]
pub(crate) fn sanitize_llm_assessment(
    raw_score: u8,
    raw_signals: Vec<String>,
    summary_vi: &str,
) -> (u8, Vec<String>) {
    let mut clean_signals = Vec::new();
    for raw in raw_signals {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let upper = trimmed.to_ascii_uppercase();
        if BENIGN_PLACEHOLDER_SIGNALS.contains(&upper.as_str()) {
            continue;
        }
        if !clean_signals
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            clean_signals.push(trimmed.to_owned());
        }
        if clean_signals.len() >= 6 {
            break;
        }
    }

    let clamped = raw_score.min(100);
    if !clean_signals.is_empty() {
        return (clamped, clean_signals);
    }

    let lower = summary_vi.to_lowercase();
    let is_explicitly_benign = BENIGN_SUMMARY_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase));

    let normalized_score = if clamped >= 70 || (clamped > 15 && is_explicitly_benign) {
        100u8.saturating_sub(clamped).min(15)
    } else if clamped > 25 {
        15
    } else {
        clamped
    };

    (normalized_score, clean_signals)
}

#[cfg(test)]
mod tests {
    use super::sanitize_llm_assessment;

    #[test]
    fn sanitize_llm_assessment_corrects_polarity_inversion_and_keeps_true_risk() {
        assert_eq!(
            sanitize_llm_assessment(
                100,
                Vec::new(),
                "Trang không có nội dung lừa đảo hoặc vi phạm pháp luật.",
            ),
            (0, Vec::new())
        );
        assert_eq!(
            sanitize_llm_assessment(
                95,
                vec!["SAFE".to_owned(), "NONE".to_owned()],
                "Tổ chức chống lừa đảo uy tín.",
            ),
            (5, Vec::new())
        );
        assert_eq!(
            sanitize_llm_assessment(55, Vec::new(), "Trang web bình thường."),
            (15, Vec::new())
        );
        assert_eq!(
            sanitize_llm_assessment(15, Vec::new(), "Nội dung bình thường."),
            (15, Vec::new())
        );
        assert_eq!(
            sanitize_llm_assessment(
                93,
                vec!["OTP_CARD_HARVEST".to_owned()],
                "Trang giả mạo yêu cầu nhập OTP.",
            ),
            (93, vec!["OTP_CARD_HARVEST".to_owned()])
        );
    }
}
