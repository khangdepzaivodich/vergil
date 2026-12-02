use crate::agent::{AgentContext, ExplainerAgent, ExplainerInput, ExplainerOutput, ScamAgent};
use crate::config::TimeBudgets;
use crate::error::HarnessError;
use crate::fusion::{DefaultThresholds, FusionOutcome, RiskFusionPolicy, ThresholdProvider};
use crate::guardrails::validate_agent_finding_bounds;
use crate::learning::{LearnedPromptContext, LearningContextProvider, NoopLearningContextProvider};
use chrono::Utc;
use metrics::{counter, histogram};
use shared_contract::{
    build_safe_preview, AgentFinding, AgentKind, AgentRunStatus, RiskLevel, ScanProgressEvent,
    ScanReport, ScanRequest, VerifyQuestion, SCHEMA_VERSION,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinSet;
use uuid::Uuid;

const MIN_EXPLAINER_BUDGET: Duration = Duration::from_millis(150);

/// Receives live pipeline events (best effort: a dropped receiver never fails a scan).
pub type ProgressSink = UnboundedSender<ScanProgressEvent>;

fn emit(sink: Option<&ProgressSink>, event: ScanProgressEvent) {
    if let Some(tx) = sink {
        let _ = tx.send(event);
    }
}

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
    learning_provider: Arc<dyn LearningContextProvider>,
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
            learning_provider: Arc::new(NoopLearningContextProvider),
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

    #[must_use]
    pub fn with_learning_provider(mut self, provider: Arc<dyn LearningContextProvider>) -> Self {
        self.learning_provider = provider;
        self
    }

    pub async fn analyze(&self, request: &ScanRequest) -> Result<ScanReport, HarnessError> {
        self.analyze_with_progress(request, None).await
    }

    /// Same pipeline as [`Self::analyze`], additionally reporting each stage to `progress`.
    pub async fn analyze_with_progress(
        &self,
        request: &ScanRequest,
        progress: Option<ProgressSink>,
    ) -> Result<ScanReport, HarnessError> {
        let base_budgets = self
            .budget_provider
            .as_ref()
            .map_or(self.budgets, |provider| provider.time_budgets());
        let budgets = effective_budgets_for_request(base_budgets, request);
        let pipeline_start = Instant::now();
        let pipeline_deadline = pipeline_start + budgets.total_pipeline_budget;
        let scan_id = Uuid::new_v4();
        let target_preview = build_safe_preview(&request.input);

        emit(
            progress.as_ref(),
            ScanProgressEvent::Started {
                channel: request.channel,
                target_preview: target_preview.clone(),
            },
        );

        let thresholds = self.threshold_provider.thresholds_for(request.channel);
        let learned_context = Arc::new(
            self.learning_provider
                .resolve_for_scan(request, &target_preview),
        );
        // Lets the user see a provisional verdict as soon as the fast deterministic agent
        // answers, instead of waiting for slow LLM agents.
        let preview_fusion = |partial: &[AgentFinding]| {
            let outcome = self.fusion_policy.fuse(request, partial, thresholds);
            (outcome.risk_score, outcome.risk_level)
        };

        let mut findings = self
            .run_specialists_parallel(
                request,
                &target_preview,
                &learned_context,
                budgets,
                pipeline_deadline,
                progress.as_ref(),
                &preview_fusion,
            )
            .await?;

        let fusion = self.fusion_policy.fuse(request, &findings, thresholds);
        emit(
            progress.as_ref(),
            ScanProgressEvent::Fused {
                risk_score: fusion.risk_score,
                risk_level: fusion.risk_level,
            },
        );

        // Every specialist succeeded (any AI failure already returned an error). A clearly safe
        // result needs no LLM prose, so the explainer is skipped to keep benign scans fast.
        let skip_explainer = fusion.risk_level == RiskLevel::Low;

        let explainer_output = if skip_explainer {
            let out = summarize_low_risk_result(&target_preview, &fusion, &findings);
            emit(
                progress.as_ref(),
                ScanProgressEvent::AgentFinished {
                    agent: AgentKind::Explainer,
                    status: AgentRunStatus::Skipped,
                    score: fusion.risk_score,
                    confidence: 0.8,
                    latency_ms: 0,
                    summary_vi: "Không phát hiện dấu hiệu rủi ro nên bỏ qua bước giải thích AI."
                        .to_owned(),
                },
            );
            out
        } else {
            emit(
                progress.as_ref(),
                ScanProgressEvent::AgentStarted {
                    agent: AgentKind::Explainer,
                },
            );
            let explainer_started = Instant::now();
            match self
                .run_explainer(
                    request,
                    &target_preview,
                    &learned_context,
                    &fusion,
                    &findings,
                    budgets,
                    pipeline_deadline,
                )
                .await
            {
                Ok(output) => {
                    emit(
                        progress.as_ref(),
                        ScanProgressEvent::AgentFinished {
                            agent: AgentKind::Explainer,
                            status: AgentRunStatus::Ok,
                            score: fusion.risk_score,
                            confidence: 0.9,
                            latency_ms: output.latency_ms,
                            summary_vi: output.headline_vi.clone(),
                        },
                    );
                    output
                }
                // No canned fallback text: if the AI cannot explain, the scan fails honestly.
                Err(err) => {
                    emit(
                        progress.as_ref(),
                        ScanProgressEvent::AgentFinished {
                            agent: AgentKind::Explainer,
                            status: if matches!(err, HarnessError::Timeout(_)) {
                                AgentRunStatus::TimedOut
                            } else {
                                AgentRunStatus::Failed
                            },
                            score: 0,
                            confidence: 0.0,
                            latency_ms: u32::try_from(explainer_started.elapsed().as_millis())
                                .unwrap_or(u32::MAX),
                            summary_vi: failure_summary_vi(&err),
                        },
                    );
                    return Err(err);
                }
            }
        };

        let mut explainer_signals = fusion.applied_rules.clone();
        if skip_explainer {
            explainer_signals.push("EXPLAINER_SKIPPED_LOW_RISK".to_owned());
        }
        if explainer_signals.is_empty() {
            explainer_signals.push("MULTI_AGENT_SYNTHESIS".to_owned());
        }
        findings.push(AgentFinding {
            agent: AgentKind::Explainer,
            score: fusion.risk_score,
            confidence: if skip_explainer { 0.8 } else { 0.9 },
            signals: explainer_signals,
            summary_vi: explainer_output.headline_vi.clone(),
            latency_ms: explainer_output.latency_ms,
            timed_out: false,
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

        let applied_skills = learned_context.applied_skill_refs();
        if !applied_skills.is_empty() {
            let hit_ids: Vec<String> = applied_skills.iter().map(|s| s.skill_id.clone()).collect();
            self.learning_provider.record_skill_hits(&hit_ids);
        }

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
            agent_findings: findings,
            applied_skills,
            total_latency_ms,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_specialists_parallel(
        &self,
        request: &ScanRequest,
        target_preview: &str,
        learned_context: &Arc<LearnedPromptContext>,
        budgets: TimeBudgets,
        pipeline_deadline: Instant,
        progress: Option<&ProgressSink>,
        preview_fusion: &(dyn Fn(&[AgentFinding]) -> (u8, RiskLevel) + Sync),
    ) -> Result<Vec<AgentFinding>, HarnessError> {
        let mut join_set = JoinSet::new();
        let shared_request = Arc::new(request.clone());
        let shared_preview = Arc::new(target_preview.to_owned());

        for agent in &self.specialists {
            let agent = Arc::clone(agent);
            let req_clone = Arc::clone(&shared_request);
            let preview_clone = Arc::clone(&shared_preview);
            let learned_clone = Arc::clone(learned_context);
            let remaining = pipeline_deadline.saturating_duration_since(Instant::now());
            let budget = budgets.specialist_timeout.min(remaining);
            let sink = progress.cloned();

            join_set.spawn(async move {
                let kind = agent.kind();
                emit(
                    sink.as_ref(),
                    ScanProgressEvent::AgentStarted { agent: kind },
                );
                let started = Instant::now();
                let ctx = AgentContext {
                    request: &req_clone,
                    sanitized_preview: &preview_clone,
                    deadline_remaining: budget,
                    learning_context: Some(&learned_clone),
                };

                let result = tokio::time::timeout(budget, agent.analyze(&ctx)).await;
                let elapsed = started.elapsed();
                let latency_ms = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);

                let outcome = match result {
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
                };
                emit(sink.as_ref(), outcome.progress_event());
                outcome
            });
        }

        let mut findings = Vec::with_capacity(self.specialists.len());
        // Any AI agent that errors or times out fails the whole scan. A partial verdict built
        // from the agents that happened to answer would be a silent fallback.
        let mut failure: Option<HarnessError> = None;

        while let Some(joined) = join_set.join_next().await {
            let Ok(outcome) = joined else {
                continue;
            };
            match outcome {
                SpecialistOutcome::Ok(finding) => {
                    findings.push(finding);
                    if progress.is_some() && failure.is_none() {
                        let (risk_score, risk_level) = preview_fusion(&findings);
                        emit(
                            progress,
                            ScanProgressEvent::Fused {
                                risk_score,
                                risk_level,
                            },
                        );
                    }
                }
                SpecialistOutcome::Timeout { kind, latency_ms } => {
                    tracing::warn!(
                        event = "agent_timed_out",
                        agent = agent_label(kind),
                        latency_ms,
                        "specialist agent exceeded timeout budget"
                    );
                    if failure.is_none() {
                        failure = Some(HarnessError::Timeout(u64::from(latency_ms)));
                    }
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
                    // A configuration error is the most actionable, so it wins.
                    let replace = failure.is_none()
                        || (matches!(err, HarnessError::Config(_))
                            && !matches!(failure, Some(HarnessError::Config(_))));
                    if replace {
                        failure = Some(err);
                    }
                }
            }
        }

        if let Some(err) = failure {
            return Err(err);
        }
        findings.sort_by_key(|f| agent_order(f.agent));
        Ok(findings)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_explainer(
        &self,
        request: &ScanRequest,
        target_preview: &str,
        learned_context: &LearnedPromptContext,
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
            learning_context: Some(learned_context),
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

/// Short, user-facing reason an agent could not run. Never includes raw provider output.
fn failure_summary_vi(err: &HarnessError) -> String {
    if err.is_content_filtered() {
        return "Bộ lọc an toàn AI từ chối phân tích nội dung này.".to_owned();
    }
    match err {
        HarnessError::Timeout(_) => "Quá thời gian phản hồi.".to_owned(),
        HarnessError::RateLimited | HarnessError::CircuitOpen => {
            "Nhà cung cấp AI đang quá tải, tạm thời chưa dùng được.".to_owned()
        }
        HarnessError::Provider { message, .. } => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("quota")
                || lower.contains("resource_exhausted")
                || lower.contains("429")
                || lower.contains("rate limit")
            {
                "Tài khoản AI đã hết hạn mức sử dụng.".to_owned()
            } else if lower.contains("login")
                || lower.contains("unauthorized")
                || lower.contains("401")
                || lower.contains("api key")
            {
                "Tài khoản AI chưa đăng nhập hoặc khóa không hợp lệ.".to_owned()
            } else {
                "Nhà cung cấp AI gặp lỗi, chưa phân tích được.".to_owned()
            }
        }
        _ => "Agent gặp lỗi trong quá trình xử lý.".to_owned(),
    }
}

impl SpecialistOutcome {
    fn progress_event(&self) -> ScanProgressEvent {
        match self {
            Self::Ok(finding) => ScanProgressEvent::AgentFinished {
                agent: finding.agent,
                status: AgentRunStatus::Ok,
                score: finding.score,
                confidence: finding.confidence,
                latency_ms: finding.latency_ms,
                summary_vi: finding.summary_vi.clone(),
            },
            Self::Timeout { kind, latency_ms } => ScanProgressEvent::AgentFinished {
                agent: *kind,
                status: AgentRunStatus::TimedOut,
                score: 0,
                confidence: 0.0,
                latency_ms: *latency_ms,
                summary_vi: "Quá thời gian phản hồi.".to_owned(),
            },
            Self::Err {
                kind,
                latency_ms,
                err,
            } => ScanProgressEvent::AgentFinished {
                agent: *kind,
                status: AgentRunStatus::Failed,
                score: 0,
                confidence: 0.0,
                latency_ms: *latency_ms,
                summary_vi: failure_summary_vi(err),
            },
        }
    }
}

/// Plain summary for a fully analysed LOW-risk scan, built from the specialists' own findings.
/// Only used when every AI agent answered; it is never a substitute for a failed AI call.
fn summarize_low_risk_result(
    target_preview: &str,
    fusion: &FusionOutcome,
    findings: &[AgentFinding],
) -> ExplainerOutput {
    let latency_ms = 0;
    let prefix = match fusion.risk_level {
        RiskLevel::Critical => "Cảnh báo nguy hiểm cao",
        RiskLevel::High => "Cảnh báo rủi ro cao",
        RiskLevel::Medium => "Cần kiểm tra lại trước khi tin tưởng",
        RiskLevel::Low => "Chưa phát hiện dấu hiệu lừa đảo rõ ràng",
    };
    let headline_vi = format!("{prefix} ({}/100): {target_preview}", fusion.risk_score);

    let mut reasons_vi = Vec::new();
    for finding in findings
        .iter()
        .filter(|f| !f.timed_out && f.confidence > 0.0)
    {
        let summary = finding.summary_vi.trim();
        if !summary.is_empty() && !reasons_vi.iter().any(|existing| existing == summary) {
            reasons_vi.push(summary.to_owned());
        }
    }
    if reasons_vi.is_empty() {
        for finding in findings {
            let summary = finding.summary_vi.trim();
            if !summary.is_empty() && !reasons_vi.iter().any(|existing| existing == summary) {
                reasons_vi.push(summary.to_owned());
            }
        }
    }
    if reasons_vi.is_empty() {
        reasons_vi.push("Chưa phát hiện dấu hiệu rủi ro từ dữ liệu hiện có.".to_owned());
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

    ExplainerOutput {
        headline_vi,
        explanation_vi,
        reasons_vi,
        verify_questions,
        latency_ms,
    }
}

fn is_valid_explainer_output(out: &ExplainerOutput, risk_level: RiskLevel) -> bool {
    if out.headline_vi.trim().is_empty() || out.explanation_vi.trim().is_empty() {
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

fn request_has_image(request: &ScanRequest) -> bool {
    match &request.input {
        shared_contract::ScanInput::Url {
            screenshot_base64: Some(img),
            ..
        }
        | shared_contract::ScanInput::Chat {
            image_base64: Some(img),
            ..
        } => !img.trim().is_empty(),
        _ => false,
    }
}

pub(crate) fn effective_budgets_for_request(
    base: TimeBudgets,
    request: &ScanRequest,
) -> TimeBudgets {
    if request_has_image(request) && base.total_pipeline_budget >= Duration::from_secs(2) {
        TimeBudgets {
            specialist_timeout: base.specialist_timeout.max(Duration::from_millis(12_000)),
            explainer_timeout: base.explainer_timeout.max(Duration::from_millis(7_000)),
            total_pipeline_budget: base
                .total_pipeline_budget
                .max(Duration::from_millis(18_000)),
            min_retry_margin: base.min_retry_margin,
        }
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::effective_budgets_for_request;
    use crate::config::TimeBudgets;
    use shared_contract::{ScanChannel, ScanInput, ScanRequest};
    use std::time::Duration;

    #[test]
    fn multimodal_requests_expand_vision_budget_while_text_keeps_4s_sla() {
        let base = TimeBudgets::default();
        let text_req = ScanRequest {
            client_id: None,
            channel: ScanChannel::WebUrl,
            input: ScanInput::Url {
                url: "https://xoso.com.vn/".to_owned(),
                page_title: None,
                html_snippet: None,
                extracted_text: Some("Kết quả xổ số".to_owned()),
                screenshot_base64: None,
                active_remote_tools: Vec::new(),
            },
            client_latency_ms: None,
        };
        assert_eq!(effective_budgets_for_request(base, &text_req), base);

        let vision_req = ScanRequest {
            client_id: None,
            channel: ScanChannel::WebUrl,
            input: ScanInput::Url {
                url: "https://xoso.com.vn/".to_owned(),
                page_title: None,
                html_snippet: None,
                extracted_text: Some("Kết quả xổ số".to_owned()),
                screenshot_base64: Some("/9j/4AAQSkZJRg==".to_owned()),
                active_remote_tools: Vec::new(),
            },
            client_latency_ms: None,
        };
        let expanded = effective_budgets_for_request(base, &vision_req);
        assert!(expanded.specialist_timeout >= Duration::from_millis(12_000));
        assert!(expanded.explainer_timeout >= Duration::from_millis(7_000));
        assert!(expanded.total_pipeline_budget >= Duration::from_millis(18_000));
    }

    #[test]
    fn failure_summary_vi_recognizes_bedrock_content_filters() {
        use super::failure_summary_vi;
        use crate::error::HarnessError;

        let filtered = HarnessError::Provider {
            retryable: false,
            message: "bedrock content_filtered (stopReason=content_filtered)".to_owned(),
        };
        assert_eq!(
            failure_summary_vi(&filtered),
            "Bộ lọc an toàn AI từ chối phân tích nội dung này."
        );

        let guardrail = HarnessError::Provider {
            retryable: false,
            message: "bedrock content_filtered (stopReason=guardrail_intervened)".to_owned(),
        };
        assert_eq!(
            failure_summary_vi(&guardrail),
            "Bộ lọc an toàn AI từ chối phân tích nội dung này."
        );
    }
}
