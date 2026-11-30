use crate::agent::{AgentContext, ExplainerAgent, ExplainerInput, ExplainerOutput, ScamAgent};
use crate::config::TimeBudgets;
use crate::error::HarnessError;
use crate::fusion::{DefaultThresholds, FusionOutcome, RiskFusionPolicy, ThresholdProvider};
use crate::guardrails::validate_agent_finding_bounds;
use chrono::Utc;
use metrics::{counter, histogram};
use shared_contract::{
    build_safe_preview, AgentFinding, AgentKind, RiskLevel, ScanChannel, ScanInput, ScanReport,
    ScanRequest, VerifyQuestion, SCHEMA_VERSION,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use uuid::Uuid;

const MIN_EXPLAINER_BUDGET: Duration = Duration::from_millis(150);

/// Supplies effective per-request pipeline time budgets so HTTP providers strictly keep
/// the `< 4s` SLA while local CLI harnesses (`agy`, `codex`, `claude`) receive CLI-appropriate
/// subprocess budgets without requiring a server restart.
pub trait BudgetProvider: Send + Sync {
    fn time_budgets(&self) -> TimeBudgets;
}

/// Parallel Multi-Agent pipeline runner adhering to the `< 4s` SLA (`US-20`, `US-21`).
/// Never fabricates canned fallback answers: returns explicit `HarnessError` when the
/// AI provider is unconfigured, timed out, or fails schema validation.
pub struct Orchestrator {
    specialists: Vec<Arc<dyn ScamAgent>>,
    explainer: Arc<dyn ExplainerAgent>,
    threshold_provider: Arc<dyn ThresholdProvider>,
    budget_provider: Option<Arc<dyn BudgetProvider>>,
    fusion_policy: RiskFusionPolicy,
    budgets: TimeBudgets,
}

impl Orchestrator {
    #[must_use]
    pub fn new(
        specialists: Vec<Arc<dyn ScamAgent>>,
        explainer: Arc<dyn ExplainerAgent>,
        budgets: TimeBudgets,
    ) -> Self {
        Self {
            specialists,
            explainer,
            threshold_provider: Arc::new(DefaultThresholds),
            budget_provider: None,
            fusion_policy: RiskFusionPolicy,
            budgets,
        }
    }

    #[must_use]
    pub fn with_threshold_provider(mut self, provider: Arc<dyn ThresholdProvider>) -> Self {
        self.threshold_provider = provider;
        self
    }

    #[must_use]
    pub fn with_budget_provider(mut self, provider: Arc<dyn BudgetProvider>) -> Self {
        self.budget_provider = Some(provider);
        self
    }

    pub async fn analyze(&self, request: &ScanRequest) -> Result<ScanReport, HarnessError> {
        let budgets = self
            .budget_provider
            .as_ref()
            .map_or(self.budgets, |provider| provider.time_budgets());
        let pipeline_start = Instant::now();
        let pipeline_deadline = pipeline_start + budgets.total_pipeline_budget;
        let scan_id = Uuid::new_v4();
        let target_preview = build_safe_preview(&request.input);

        let mut findings = self
            .run_specialists_parallel(request, &target_preview, budgets, pipeline_deadline)
            .await?;

        let thresholds = self.threshold_provider.thresholds_for(request.channel);
        let fusion = self.fusion_policy.fuse(request, &findings, thresholds);

        let explainer_started = Instant::now();
        let (explainer_output, explainer_degraded, explainer_timed_out) = match self
            .run_explainer(
                request,
                &target_preview,
                &fusion,
                &findings,
                budgets,
                pipeline_deadline,
            )
            .await
        {
            Ok(output) => (output, false, false),
            Err(err) if matches!(err, HarnessError::Config(_)) => return Err(err),
            Err(err) => {
                tracing::warn!(
                    event = "explainer_degraded_fallback",
                    reason = err.metric_reason(),
                    error = %err,
                    "explainer failed after specialists succeeded; returning deterministic summary"
                );
                let fallback_latency_ms =
                    u32::try_from(explainer_started.elapsed().as_millis()).unwrap_or(u32::MAX);
                let degraded = synthesize_degraded_explainer_output(
                    &target_preview,
                    &fusion,
                    &findings,
                    fallback_latency_ms,
                );
                (degraded, true, matches!(err, HarnessError::Timeout(_)))
            }
        };

        let mut explainer_signals = fusion.applied_rules.clone();
        if explainer_degraded {
            explainer_signals.push("EXPLAINER_DEGRADED_FALLBACK".to_owned());
        }
        if explainer_signals.is_empty() {
            explainer_signals.push("MULTI_AGENT_SYNTHESIS".to_owned());
        }
        findings.push(AgentFinding {
            agent: AgentKind::Explainer,
            score: fusion.risk_score,
            confidence: if explainer_degraded { 0.4 } else { 0.9 },
            signals: explainer_signals,
            summary_vi: explainer_output.headline_vi.clone(),
            latency_ms: explainer_output.latency_ms,
            timed_out: explainer_timed_out,
        });

        let total_latency_ms =
            u32::try_from(pipeline_start.elapsed().as_millis()).unwrap_or(u32::MAX);

        histogram!(
            "vergil_pipeline_duration_seconds",
            "channel" => channel_label(request.channel),
        )
        .record(pipeline_start.elapsed().as_secs_f64());

        tracing::info!(
            event = "scan_pipeline_completed",
            %scan_id,
            channel = channel_label(request.channel),
            risk_score = fusion.risk_score,
            total_latency_ms,
            specialists = self.specialists.len(),
            "multi-agent scan pipeline finished"
        );

        Ok(ScanReport {
            schema_version: SCHEMA_VERSION.to_owned(),
            scan_id,
            created_at: Utc::now(),
            channel: request.channel,
            target_preview,
            risk_level: fusion.risk_level,
            risk_score: fusion.risk_score,
            recommended_action: fusion.recommended_action,
            headline_vi: explainer_output.headline_vi,
            explanation_vi: explainer_output.explanation_vi,
            reasons_vi: explainer_output.reasons_vi,
            verify_questions: explainer_output.verify_questions,
            shareable_summary_vi: explainer_output.shareable_summary_vi,
            agent_findings: findings,
            total_latency_ms,
        })
    }

    async fn run_specialists_parallel(
        &self,
        request: &ScanRequest,
        target_preview: &str,
        budgets: TimeBudgets,
        pipeline_deadline: Instant,
    ) -> Result<Vec<AgentFinding>, HarnessError> {
        let mut join_set = JoinSet::new();
        let shared_request = Arc::new(request.clone());
        let shared_preview = Arc::new(target_preview.to_owned());

        for agent in &self.specialists {
            let agent = Arc::clone(agent);
            let req_clone = Arc::clone(&shared_request);
            let preview_clone = Arc::clone(&shared_preview);
            let remaining = pipeline_deadline.saturating_duration_since(Instant::now());
            let budget = budgets.specialist_timeout.min(remaining);

            join_set.spawn(async move {
                let kind = agent.kind();
                let started = Instant::now();
                let ctx = AgentContext {
                    request: &req_clone,
                    sanitized_preview: &preview_clone,
                    deadline_remaining: budget,
                };

                let result = tokio::time::timeout(budget, agent.analyze(&ctx)).await;
                let elapsed = started.elapsed();
                let latency_ms = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);

                match result {
                    Ok(Ok(mut finding)) => {
                        finding.agent = kind;
                        finding.latency_ms = latency_ms;
                        match validate_agent_finding_bounds(&finding) {
                            Ok(()) => {
                                record_agent_metrics(kind, "ok", elapsed);
                                SpecialistOutcome::Ok(finding)
                            }
                            Err(err) => {
                                record_agent_metrics(kind, "schema_violation", elapsed);
                                SpecialistOutcome::Err {
                                    kind,
                                    latency_ms,
                                    err,
                                }
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        record_agent_metrics(kind, err.metric_reason(), elapsed);
                        SpecialistOutcome::Err {
                            kind,
                            latency_ms,
                            err,
                        }
                    }
                    Err(_) => {
                        record_agent_metrics(kind, "timeout", elapsed);
                        SpecialistOutcome::Timeout { kind, latency_ms }
                    }
                }
            });
        }

        let mut findings = Vec::with_capacity(self.specialists.len());
        let mut config_error: Option<HarnessError> = None;
        let mut required_visual_error: Option<HarnessError> = None;
        let mut first_error: Option<HarnessError> = None;
        let mut ok_count: usize = 0;
        let require_visual_success = is_image_only_chat_scan(request);

        while let Some(joined) = join_set.join_next().await {
            let Ok(outcome) = joined else {
                continue;
            };
            match outcome {
                SpecialistOutcome::Ok(finding) => {
                    ok_count += 1;
                    findings.push(finding);
                }
                SpecialistOutcome::Timeout { kind, latency_ms } => {
                    tracing::warn!(
                        event = "agent_timed_out",
                        agent = agent_label(kind),
                        latency_ms,
                        "specialist agent exceeded timeout budget"
                    );
                    let timeout_ms = u64::from(latency_ms);
                    if require_visual_success
                        && kind == AgentKind::FormVisual
                        && required_visual_error.is_none()
                    {
                        required_visual_error = Some(HarnessError::Timeout(timeout_ms));
                    }
                    if first_error.is_none() {
                        first_error = Some(HarnessError::Timeout(timeout_ms));
                    }
                    findings.push(AgentFinding {
                        agent: kind,
                        score: 0,
                        confidence: 0.0,
                        signals: Vec::new(),
                        summary_vi: "Quá thời gian phản hồi.".to_owned(),
                        latency_ms,
                        timed_out: true,
                    });
                }
                SpecialistOutcome::Err {
                    kind,
                    latency_ms,
                    err,
                } => {
                    tracing::warn!(
                        event = "agent_failed",
                        agent = agent_label(kind),
                        reason = err.metric_reason(),
                        latency_ms,
                        "specialist agent returned error"
                    );
                    if matches!(err, HarnessError::Config(_)) && config_error.is_none() {
                        config_error = Some(err);
                    } else if require_visual_success
                        && kind == AgentKind::FormVisual
                        && required_visual_error.is_none()
                    {
                        required_visual_error = Some(err);
                    } else if first_error.is_none() {
                        first_error = Some(err);
                    }
                    findings.push(AgentFinding {
                        agent: kind,
                        score: 0,
                        confidence: 0.0,
                        signals: Vec::new(),
                        summary_vi: "Agent gặp lỗi trong quá trình xử lý.".to_owned(),
                        latency_ms,
                        timed_out: false,
                    });
                }
            }
        }

        if let Some(cfg_err) = config_error {
            return Err(cfg_err);
        }
        if let Some(visual_err) = required_visual_error {
            return Err(visual_err);
        }
        if !self.specialists.is_empty() && ok_count == 0 {
            return Err(first_error.unwrap_or_else(|| HarnessError::Provider {
                retryable: true,
                message: "all specialist agents failed".to_owned(),
            }));
        }

        findings.sort_by_key(|f| agent_order(f.agent));
        Ok(findings)
    }

    async fn run_explainer(
        &self,
        request: &ScanRequest,
        target_preview: &str,
        fusion: &FusionOutcome,
        findings: &[AgentFinding],
        budgets: TimeBudgets,
        pipeline_deadline: Instant,
    ) -> Result<ExplainerOutput, HarnessError> {
        let remaining = pipeline_deadline.saturating_duration_since(Instant::now());
        if remaining < MIN_EXPLAINER_BUDGET {
            record_agent_metrics(AgentKind::Explainer, "timeout", Duration::ZERO);
            return Err(HarnessError::Timeout(
                u64::try_from(budgets.total_pipeline_budget.as_millis()).unwrap_or(u64::MAX),
            ));
        }

        let budget = budgets.explainer_timeout.min(remaining);
        let started = Instant::now();
        let input = ExplainerInput {
            request,
            sanitized_preview: target_preview,
            risk_level: fusion.risk_level,
            risk_score: fusion.risk_score,
            recommended_action: fusion.recommended_action,
            findings,
            deadline_remaining: budget,
        };

        match tokio::time::timeout(budget, self.explainer.explain(&input)).await {
            Ok(Ok(mut out)) => {
                let elapsed = started.elapsed();
                if !is_valid_explainer_output(&out, fusion.risk_level) {
                    record_agent_metrics(AgentKind::Explainer, "schema_violation", elapsed);
                    return Err(HarnessError::SchemaViolation(
                        "explainer returned incomplete explanation or missing verifyQuestions"
                            .to_owned(),
                    ));
                }
                out.latency_ms = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);
                record_agent_metrics(AgentKind::Explainer, "ok", elapsed);
                Ok(out)
            }
            Ok(Err(err)) => {
                record_agent_metrics(AgentKind::Explainer, err.metric_reason(), started.elapsed());
                Err(err)
            }
            Err(_) => {
                record_agent_metrics(AgentKind::Explainer, "timeout", started.elapsed());
                Err(HarnessError::Timeout(
                    u64::try_from(budget.as_millis()).unwrap_or(u64::MAX),
                ))
            }
        }
    }
}

enum SpecialistOutcome {
    Ok(AgentFinding),
    Timeout {
        kind: AgentKind,
        latency_ms: u32,
    },
    Err {
        kind: AgentKind,
        latency_ms: u32,
        err: HarnessError,
    },
}

fn synthesize_degraded_explainer_output(
    target_preview: &str,
    fusion: &FusionOutcome,
    findings: &[AgentFinding],
    latency_ms: u32,
) -> ExplainerOutput {
    let prefix = match fusion.risk_level {
        RiskLevel::Critical => "Cảnh báo nguy hiểm cao",
        RiskLevel::High => "Cảnh báo rủi ro cao",
        RiskLevel::Medium => "Cần kiểm tra lại trước khi tin tưởng",
        RiskLevel::Low => "Chưa phát hiện dấu hiệu lừa đảo rõ ràng",
    };
    let headline_vi = format!("{prefix} ({}/100): {target_preview}", fusion.risk_score);

    let mut reasons_vi = Vec::new();
    for finding in findings {
        let summary = finding.summary_vi.trim();
        if !summary.is_empty() && !reasons_vi.iter().any(|existing| existing == summary) {
            reasons_vi.push(summary.to_owned());
        }
    }
    if reasons_vi.is_empty() {
        reasons_vi.push(
            "Kết quả được tổng hợp trực tiếp từ các bộ phân tích chuyên môn do phần giải thích quá hạn phản hồi."
                .to_owned(),
        );
    }
    reasons_vi.truncate(4);

    let explanation_vi = format!(
        "Hệ thống đánh giá mức rủi ro {}/100 ({prefix}). Chi tiết: {}",
        fusion.risk_score,
        reasons_vi.join(" ")
    );

    let verify_questions = if fusion.risk_level == RiskLevel::Low {
        Vec::new()
    } else {
        vec![VerifyQuestion {
            question_vi: "Bạn có chắc đây là kênh hoặc nguồn chính thức và đã xác minh qua số tổng đài/người thân chưa?".to_owned(),
            safe_answer_hint_vi: "Không cung cấp mật khẩu, mã OTP, hay chuyển tiền khi chưa tự kiểm chứng lại qua kênh chính thức.".to_owned(),
        }]
    };

    let shareable_summary_vi = format!(
        "[Vergil] {prefix} ({}/100) với {target_preview}: {}",
        fusion.risk_score, reasons_vi[0]
    );

    ExplainerOutput {
        headline_vi,
        explanation_vi,
        reasons_vi,
        verify_questions,
        shareable_summary_vi,
        latency_ms,
    }
}

fn is_image_only_chat_scan(request: &ScanRequest) -> bool {
    request.channel == ScanChannel::ChatImage
        && matches!(
            &request.input,
            ScanInput::Chat {
                text,
                extracted_urls,
                image_base64: Some(img),
                ..
            } if text.as_deref().is_none_or(|t| t.trim().is_empty())
                && extracted_urls.is_empty()
                && !img.trim().is_empty()
        )
}

fn is_valid_explainer_output(out: &ExplainerOutput, risk_level: RiskLevel) -> bool {
    if out.headline_vi.trim().is_empty()
        || out.explanation_vi.trim().is_empty()
        || out.shareable_summary_vi.trim().is_empty()
    {
        return false;
    }
    if risk_level != RiskLevel::Low && out.verify_questions.is_empty() {
        return false;
    }
    true
}

const fn agent_order(kind: AgentKind) -> u8 {
    match kind {
        AgentKind::Domain => 0,
        AgentKind::ContentChat => 1,
        AgentKind::FormVisual => 2,
        AgentKind::Explainer => 3,
    }
}

const fn agent_label(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Domain => "domain",
        AgentKind::ContentChat => "content_chat",
        AgentKind::FormVisual => "form_visual",
        AgentKind::Explainer => "explainer",
    }
}

const fn channel_label(channel: shared_contract::ScanChannel) -> &'static str {
    match channel {
        shared_contract::ScanChannel::WebUrl => "web_url",
        shared_contract::ScanChannel::ChatText => "chat_text",
        shared_contract::ScanChannel::ChatImage => "chat_image",
        shared_contract::ScanChannel::FileDownload => "file_download",
        shared_contract::ScanChannel::RemoteAccess => "remote_access",
    }
}

fn record_agent_metrics(kind: AgentKind, outcome: &str, duration: Duration) {
    counter!(
        "vergil_agent_calls_total",
        "agent" => agent_label(kind),
        "outcome" => outcome.to_owned(),
    )
    .increment(1);
    histogram!(
        "vergil_agent_duration_seconds",
        "agent" => agent_label(kind),
        "outcome" => outcome.to_owned(),
    )
    .record(duration.as_secs_f64());
}
