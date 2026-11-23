use crate::agent::{AgentContext, ExplainerAgent, ExplainerInput, ExplainerOutput, ScamAgent};
use crate::config::TimeBudgets;
use crate::fusion::{DefaultThresholds, FusionOutcome, RiskFusionPolicy, ThresholdProvider};
use crate::guardrails::validate_agent_finding_bounds;
use chrono::Utc;
use metrics::{counter, histogram};
use shared_contract::{
    build_safe_preview, AgentFinding, AgentKind, RiskLevel, ScanReport, ScanRequest,
    VerifyQuestion, SCHEMA_VERSION,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use uuid::Uuid;

const MIN_EXPLAINER_BUDGET: Duration = Duration::from_millis(150);

/// Parallel Multi-Agent pipeline runner adhering to the `< 4s` SLA (`US-20`, `US-21`).
pub struct Orchestrator {
    specialists: Vec<Arc<dyn ScamAgent>>,
    explainer: Option<Arc<dyn ExplainerAgent>>,
    threshold_provider: Arc<dyn ThresholdProvider>,
    fusion_policy: RiskFusionPolicy,
    budgets: TimeBudgets,
}

impl Orchestrator {
    #[must_use]
    pub fn new(
        specialists: Vec<Arc<dyn ScamAgent>>,
        explainer: Option<Arc<dyn ExplainerAgent>>,
        budgets: TimeBudgets,
    ) -> Self {
        Self {
            specialists,
            explainer,
            threshold_provider: Arc::new(DefaultThresholds),
            fusion_policy: RiskFusionPolicy,
            budgets,
        }
    }

    #[must_use]
    pub fn with_threshold_provider(mut self, provider: Arc<dyn ThresholdProvider>) -> Self {
        self.threshold_provider = provider;
        self
    }

    pub async fn analyze(&self, request: &ScanRequest) -> ScanReport {
        let pipeline_start = Instant::now();
        let pipeline_deadline = pipeline_start + self.budgets.total_pipeline_budget;
        let scan_id = Uuid::new_v4();
        let target_preview = build_safe_preview(&request.input);

        let mut findings = self
            .run_specialists_parallel(request, &target_preview, pipeline_deadline)
            .await;

        let thresholds = self.threshold_provider.thresholds_for(request.channel);
        let fusion = self.fusion_policy.fuse(request, &findings, thresholds);

        let explainer_output = self
            .run_explainer_or_fallback(
                request,
                &target_preview,
                &fusion,
                &findings,
                pipeline_deadline,
            )
            .await;

        let mut explainer_signals = fusion.applied_rules.clone();
        if explainer_signals.is_empty() {
            explainer_signals.push("MULTI_AGENT_SYNTHESIS".to_owned());
        }
        findings.push(AgentFinding {
            agent: AgentKind::Explainer,
            score: fusion.risk_score,
            confidence: if findings.iter().any(|f| !f.timed_out && f.confidence > 0.0) {
                0.9
            } else {
                0.5
            },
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

        ScanReport {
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
        }
    }

    async fn run_specialists_parallel(
        &self,
        request: &ScanRequest,
        target_preview: &str,
        pipeline_deadline: Instant,
    ) -> Vec<AgentFinding> {
        let mut join_set = JoinSet::new();
        let shared_request = Arc::new(request.clone());
        let shared_preview = Arc::new(target_preview.to_owned());

        for agent in &self.specialists {
            let agent = Arc::clone(agent);
            let req_clone = Arc::clone(&shared_request);
            let preview_clone = Arc::clone(&shared_preview);
            let remaining = pipeline_deadline.saturating_duration_since(Instant::now());
            let budget = self.budgets.specialist_timeout.min(remaining);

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
                                finding
                            }
                            Err(err) => {
                                record_agent_metrics(kind, "schema_violation", elapsed);
                                tracing::warn!(
                                    event = "agent_output_rejected",
                                    agent = agent_label(kind),
                                    reason = %err,
                                    "discarded invalid specialist finding"
                                );
                                degraded_finding(kind, latency_ms, false)
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        record_agent_metrics(kind, err.metric_reason(), elapsed);
                        tracing::warn!(
                            event = "agent_failed",
                            agent = agent_label(kind),
                            reason = err.metric_reason(),
                            latency_ms,
                            "specialist agent failed; continuing with remaining agents"
                        );
                        degraded_finding(kind, latency_ms, false)
                    }
                    Err(_) => {
                        record_agent_metrics(kind, "timeout", elapsed);
                        tracing::warn!(
                            event = "agent_timed_out",
                            agent = agent_label(kind),
                            latency_ms,
                            "specialist agent exceeded timeout budget"
                        );
                        degraded_finding(kind, latency_ms, true)
                    }
                }
            });
        }

        let mut findings = Vec::with_capacity(self.specialists.len());
        while let Some(joined) = join_set.join_next().await {
            if let Ok(finding) = joined {
                findings.push(finding);
            }
        }
        findings.sort_by_key(|f| agent_order(f.agent));
        findings
    }

    async fn run_explainer_or_fallback(
        &self,
        request: &ScanRequest,
        target_preview: &str,
        fusion: &FusionOutcome,
        findings: &[AgentFinding],
        pipeline_deadline: Instant,
    ) -> ExplainerOutput {
        let remaining = pipeline_deadline.saturating_duration_since(Instant::now());
        if let Some(explainer) = &self.explainer {
            if remaining >= MIN_EXPLAINER_BUDGET {
                let budget = self.budgets.explainer_timeout.min(remaining);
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
                match tokio::time::timeout(budget, explainer.explain(&input)).await {
                    Ok(Ok(mut out)) if is_valid_explainer_output(&out, fusion.risk_level) => {
                        let elapsed = started.elapsed();
                        out.latency_ms = u32::try_from(elapsed.as_millis()).unwrap_or(u32::MAX);
                        record_agent_metrics(AgentKind::Explainer, "ok", elapsed);
                        return out;
                    }
                    Ok(Ok(_)) => {
                        record_agent_metrics(
                            AgentKind::Explainer,
                            "schema_violation",
                            started.elapsed(),
                        );
                    }
                    Ok(Err(err)) => {
                        record_agent_metrics(
                            AgentKind::Explainer,
                            err.metric_reason(),
                            started.elapsed(),
                        );
                    }
                    Err(_) => {
                        record_agent_metrics(AgentKind::Explainer, "timeout", started.elapsed());
                    }
                }
            }
        }

        fallback_explain(target_preview, fusion, findings)
    }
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

/// Deterministic Vietnamese fallback explainer (< 1ms) so users always get clear reasons,
/// 1–2 verification questions, and a shareable family summary even if the LLM times out.
#[must_use]
pub fn fallback_explain(
    target_preview: &str,
    fusion: &FusionOutcome,
    findings: &[AgentFinding],
) -> ExplainerOutput {
    let headline_vi = match fusion.risk_level {
        RiskLevel::Critical => {
            "Cảnh báo nguy hiểm: Phát hiện dấu hiệu lừa đảo nghiêm trọng".to_owned()
        }
        RiskLevel::High => "Cảnh báo cao: Nội dung có nguy cơ lừa đảo".to_owned(),
        RiskLevel::Medium => "Cẩn trọng: Phát hiện một số dấu hiệu bất thường".to_owned(),
        RiskLevel::Low => "Chưa phát hiện dấu hiệu lừa đảo rõ ràng".to_owned(),
    };

    let mut reasons_vi: Vec<String> = findings
        .iter()
        .filter(|f| !f.timed_out && f.score >= 35 && !f.summary_vi.trim().is_empty())
        .map(|f| f.summary_vi.clone())
        .take(4)
        .collect();

    if reasons_vi.is_empty() {
        if fusion.risk_level == RiskLevel::Low {
            reasons_vi
                .push("Các kiểm tra tên miền, nội dung và biểu mẫu đều ở mức an toàn.".to_owned());
        } else {
            reasons_vi.push(
                "Hệ thống ghi nhận tổ hợp tín hiệu rủi ro cao cần xác minh trước khi tiếp tục."
                    .to_owned(),
            );
        }
    }

    let explanation_vi = match fusion.risk_level {
        RiskLevel::Critical | RiskLevel::High => format!(
            "Vergil đánh giá mục \"{target_preview}\" ở mức rủi ro {}/100. Không nhập mã OTP, mật khẩu, thông tin thẻ hoặc cài ứng dụng lạ trước khi xác minh qua kênh chính thức.",
            fusion.risk_score
        ),
        RiskLevel::Medium => format!(
            "Mục \"{target_preview}\" có dấu hiệu cần thận trọng ({}/100). Hãy kiểm tra kỹ nguồn gửi trước khi thao tác tài chính.",
            fusion.risk_score
        ),
        RiskLevel::Low => format!(
            "Mục \"{target_preview}\" hiện chưa có dấu hiệu giả mạo nổi bật ({}/100).",
            fusion.risk_score
        ),
    };

    let verify_questions = if fusion.risk_level == RiskLevel::Low {
        Vec::new()
    } else {
        vec![
            VerifyQuestion {
                question_vi: "Người gửi có đang hối thúc bạn chuyển tiền gấp, đọc mã OTP hoặc cài ứng dụng ngoài kho chính thức không?".to_owned(),
                safe_answer_hint_vi: "Ngân hàng, ví điện tử và cơ quan nhà nước không bao giờ yêu cầu OTP hay cài file .apk qua link chat.".to_owned(),
            },
            VerifyQuestion {
                question_vi: "Bạn đã kiểm tra lại bằng cách tự mở ứng dụng chính thức hoặc gọi hotline niêm yết chưa?".to_owned(),
                safe_answer_hint_vi: "Luôn tự gõ địa chỉ trang chính thức hoặc gọi người thân xác nhận qua kênh khác.".to_owned(),
            },
        ]
    };

    let risk_label_vi = match fusion.risk_level {
        RiskLevel::Critical => "NGUY HIỂM",
        RiskLevel::High => "CAO",
        RiskLevel::Medium => "TRUNG BÌNH",
        RiskLevel::Low => "THẤP",
    };

    let shareable_summary_vi = format!(
        "[Vergil] Cảnh báo mức {risk_label_vi} ({}/100) cho \"{target_preview}\". Lý do: {}. Khuyến nghị dừng thao tác và hỏi lại người thân/tổng đài chính thức.",
        fusion.risk_score,
        reasons_vi.join("; ")
    );

    ExplainerOutput {
        headline_vi,
        explanation_vi,
        reasons_vi,
        verify_questions,
        shareable_summary_vi,
        latency_ms: 0,
    }
}

fn degraded_finding(kind: AgentKind, latency_ms: u32, timed_out: bool) -> AgentFinding {
    AgentFinding {
        agent: kind,
        score: 0,
        confidence: 0.0,
        signals: Vec::new(),
        summary_vi: if timed_out {
            "Agent quá hạn thời gian cho phép, tạm bỏ qua để giữ độ trễ < 4 giây.".to_owned()
        } else {
            "Agent tạm thời không khả dụng, sử dụng kết quả từ các agent còn lại.".to_owned()
        },
        latency_ms,
        timed_out,
    }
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
