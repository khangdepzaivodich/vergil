use shared_contract::{
    AgentFinding, AgentKind, RecommendedAction, RiskLevel, ScanChannel, ScanInput, ScanRequest,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RiskThresholds {
    pub medium: u8,
    pub high: u8,
    pub critical: u8,
}

impl Default for RiskThresholds {
    fn default() -> Self {
        Self {
            medium: 35,
            high: 65,
            critical: 85,
        }
    }
}

impl RiskThresholds {
    /// Clamps thresholds into safe operational bounds so adaptive tuning can never disable
    /// high-severity warnings or invert ordering.
    #[must_use]
    pub fn clamped(self) -> Self {
        let medium = self.medium.clamp(25, 50);
        let high = self.high.clamp(medium.saturating_add(15), 80);
        let critical = self.critical.clamp(high.saturating_add(10), 92);
        Self {
            medium,
            high,
            critical,
        }
    }
}

pub trait ThresholdProvider: Send + Sync {
    fn thresholds_for(&self, channel: ScanChannel) -> RiskThresholds;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultThresholds;

impl ThresholdProvider for DefaultThresholds {
    fn thresholds_for(&self, _channel: ScanChannel) -> RiskThresholds {
        RiskThresholds::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FusionOutcome {
    pub risk_score: u8,
    pub risk_level: RiskLevel,
    pub recommended_action: RecommendedAction,
    pub applied_rules: Vec<String>,
}

/// Combines deterministic high-precision rules with confidence-weighted multi-agent AI scores
/// (`US-23`) without letting non-applicable (`confidence == 0.0`) or timed-out agents dilute
/// real high-risk findings.
#[derive(Debug, Default, Clone, Copy)]
pub struct RiskFusionPolicy;

impl RiskFusionPolicy {
    #[must_use]
    pub fn fuse(
        &self,
        request: &ScanRequest,
        findings: &[AgentFinding],
        thresholds: RiskThresholds,
    ) -> FusionOutcome {
        let thresholds = thresholds.clamped();
        let mut applied_rules = Vec::new();

        let signals: Vec<&str> = findings
            .iter()
            .filter(|f| !f.timed_out)
            .flat_map(|f| f.signals.iter().map(String::as_str))
            .collect();

        let mut base_score = compute_weighted_ai_score(findings);

        let has_official_domain = has_signal(&signals, "OFFICIAL_VERIFIED_DOMAIN");
        let has_threat_whitelist = has_signal(&signals, "THREAT_WHITELIST_MATCH");
        let has_threat_blacklist = has_signal(&signals, "THREAT_BLACKLIST_MATCH");
        let has_tls_invalid = has_signal(&signals, "TLS_CERTIFICATE_INVALID");
        let has_lookalike = has_signal_prefix(&signals, "LOOKALIKE_");
        let has_otp_or_card = has_signal_prefix(&signals, "OTP_")
            || has_signal_prefix(&signals, "CARD_")
            || has_signal(&signals, "OTP_FORM_FIELD");
        let has_remote_combo = has_signal(&signals, "REMOTE_ACCESS_BANK_COMBO")
            || matches!(
                &request.input,
                ScanInput::Url { active_remote_tools, .. } if !active_remote_tools.is_empty() && (has_otp_or_card || has_lookalike)
            );
        let has_double_ext = has_signal(&signals, "DOUBLE_EXTENSION_EXECUTABLE")
            || matches!(
                &request.input,
                ScanInput::File {
                    is_double_extension: true,
                    ..
                }
            );
        let has_malicious_app = has_signal(&signals, "MALICIOUS_APP_INSTALL");
        let has_gambling_popups = has_signal(&signals, "GAMBLING_POPUP_ADS")
            || has_signal(&signals, "GAMBLING_POPUP_OVERLAY");
        let has_cracked_software = has_signal(&signals, "PIRATED_CRACKED_SOFTWARE");
        let has_online_gambling = has_signal(&signals, "ONLINE_GAMBLING_BETTING");
        let has_fake_doc_or_illegal = has_signal(&signals, "FAKE_DOCUMENT_ILLEGAL_SERVICE")
            || has_signal(&signals, "ILLEGAL_ACTIVITY_GUIDE")
            || has_signal(&signals, "ILLEGAL_SERVICE_ORDER_FORM");
        let has_investment_scam = has_signal(&signals, "INVESTMENT_SCAM_PONZI");
        let has_soft_cloaking = has_signal(&signals, "CLOAKING_CONTENT_MISMATCH")
            || has_signal(&signals, "CLOAKING_CROSS_DOMAIN_REDIRECT")
            || has_signal(&signals, "CLOAKING_HIDDEN_SENSITIVE_FORM");
        let has_strong_cloaking = has_signal(&signals, "CLOAKING_DUAL_UA_EVASION");
        let has_domain_risk_signal = has_lookalike
            || has_threat_blacklist
            || has_tls_invalid
            || has_signal(&signals, "NEWLY_REGISTERED_DOMAIN")
            || has_signal(&signals, "RAW_IP_HOST");
        let has_non_domain_risk_score = findings.iter().any(|f| {
            !f.timed_out
                && matches!(f.agent, AgentKind::ContentChat | AgentKind::FormVisual)
                && f.confidence > f64::EPSILON
                && f.score >= 45
        });
        let has_corroborating_risk = has_non_domain_risk_score
            || has_domain_risk_signal
            || has_otp_or_card
            || has_gambling_popups
            || has_cracked_software
            || has_online_gambling
            || has_fake_doc_or_illegal
            || has_investment_scam;

        let has_hard_contradiction = has_lookalike
            || has_threat_blacklist
            || has_tls_invalid
            || has_double_ext
            || has_remote_combo
            || has_malicious_app
            || has_online_gambling
            || has_fake_doc_or_illegal
            || has_investment_scam
            || has_strong_cloaking;

        if has_official_domain && !has_hard_contradiction && !has_otp_or_card {
            base_score = base_score.min(20);
            applied_rules.push("RULE_OFFICIAL_DOMAIN_WHITELIST_CAP".to_owned());
        } else if has_threat_whitelist && !has_hard_contradiction && !has_otp_or_card {
            base_score = base_score.min(25);
            applied_rules.push("RULE_THREAT_WHITELIST_CAP".to_owned());
        }

        if has_gambling_popups && base_score < 45 {
            base_score = 45;
            applied_rules.push("RULE_GAMBLING_POPUP_FLOOR_45".to_owned());
        }
        if has_cracked_software && base_score < 45 {
            base_score = 45;
            applied_rules.push("RULE_CRACKED_SOFTWARE_FLOOR_45".to_owned());
        }
        if has_online_gambling && base_score < 72 {
            base_score = 72;
            applied_rules.push("RULE_ONLINE_GAMBLING_FLOOR_72".to_owned());
        }
        if has_strong_cloaking && has_corroborating_risk && base_score < 85 {
            base_score = 85;
            applied_rules.push("RULE_CONFIRMED_CLOAKING_RISK_FLOOR_85".to_owned());
        } else if (has_strong_cloaking || (has_soft_cloaking && has_corroborating_risk))
            && base_score < 74
        {
            base_score = 74;
            applied_rules.push("RULE_CLOAKING_RISK_ASYMMETRY_FLOOR_74".to_owned());
        }
        if has_fake_doc_or_illegal && base_score < 78 {
            base_score = 78;
            applied_rules.push("RULE_ILLEGAL_CONTENT_FLOOR_78".to_owned());
        }
        if has_investment_scam && base_score < 78 {
            base_score = 78;
            applied_rules.push("RULE_INVESTMENT_SCAM_FLOOR_78".to_owned());
        }
        if has_threat_blacklist && base_score < 85 {
            base_score = 85;
            applied_rules.push("RULE_THREAT_BLACKLIST_FLOOR_85".to_owned());
        }
        if has_malicious_app && base_score < 85 {
            base_score = 85;
            applied_rules.push("RULE_MALICIOUS_APP_FLOOR_85".to_owned());
        }
        if has_tls_invalid && has_otp_or_card && base_score < 88 {
            base_score = 88;
            applied_rules.push("RULE_TLS_INVALID_OTP_FLOOR_88".to_owned());
        }
        if has_double_ext && base_score < 90 {
            base_score = 90;
            applied_rules.push("RULE_DOUBLE_EXTENSION_FLOOR_90".to_owned());
        }
        if has_remote_combo && base_score < 88 {
            base_score = 88;
            applied_rules.push("RULE_REMOTE_ACCESS_COMBO_FLOOR_88".to_owned());
        }
        if has_lookalike && has_otp_or_card && base_score < 92 {
            base_score = 92;
            applied_rules.push("RULE_LOOKALIKE_OTP_FLOOR_92".to_owned());
        }

        let risk_level = classify_risk_level(base_score, thresholds);
        let recommended_action = match risk_level {
            RiskLevel::Low => RecommendedAction::Allow,
            RiskLevel::Medium => RecommendedAction::ToastWarn,
            RiskLevel::High | RiskLevel::Critical => RecommendedAction::OverlayBlock,
        };

        FusionOutcome {
            risk_score: base_score,
            risk_level,
            recommended_action,
            applied_rules,
        }
    }
}

fn compute_weighted_ai_score(findings: &[AgentFinding]) -> u8 {
    let mut max_effective: f64 = 0.0;
    let mut weighted_sum: f64 = 0.0;
    let mut total_weight: f64 = 0.0;

    for finding in findings {
        if finding.timed_out || finding.agent == AgentKind::Explainer {
            continue;
        }
        let conf = finding.confidence.clamp(0.0, 1.0);
        if conf <= f64::EPSILON {
            continue;
        }
        let agent_weight = match finding.agent {
            AgentKind::Domain => 1.15,
            AgentKind::ContentChat => 1.0,
            AgentKind::FormVisual => 1.1,
            AgentKind::Explainer => 0.0,
        };
        let weight = agent_weight * conf;
        let effective = f64::from(finding.score) * (0.5 + 0.5 * conf);
        if effective > max_effective {
            max_effective = effective;
        }
        weighted_sum += f64::from(finding.score) * weight;
        total_weight += weight;
    }

    if total_weight <= f64::EPSILON {
        return 0;
    }

    let weighted_avg = weighted_sum / total_weight;
    let blended = (0.65 * max_effective + 0.35 * weighted_avg)
        .round()
        .clamp(0.0, 100.0);

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        blended as u8
    }
}

fn classify_risk_level(score: u8, thresholds: RiskThresholds) -> RiskLevel {
    if score >= thresholds.critical {
        RiskLevel::Critical
    } else if score >= thresholds.high {
        RiskLevel::High
    } else if score >= thresholds.medium {
        RiskLevel::Medium
    } else {
        RiskLevel::Low
    }
}

fn has_signal(signals: &[&str], target: &str) -> bool {
    signals.iter().any(|s| s.eq_ignore_ascii_case(target))
}

fn has_signal_prefix(signals: &[&str], prefix: &str) -> bool {
    signals
        .iter()
        .any(|s| s.to_ascii_uppercase().starts_with(prefix))
}
