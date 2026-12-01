use agent_harness::{
    AgentContext, ExplainerAgent, ExplainerInput, ExplainerOutput, HarnessError, Orchestrator,
    RiskFusionPolicy, RiskThresholds, ScamAgent, TimeBudgets,
};
use async_trait::async_trait;
use shared_contract::{
    AgentFinding, AgentKind, AgentRunStatus, RecommendedAction, RiskLevel, ScanChannel, ScanInput,
    ScanProgressEvent, ScanRequest, VerifyQuestion,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct DelayedAgent {
    kind: AgentKind,
    delay: Duration,
    score: u8,
    confidence: f64,
    signals: Vec<String>,
    summary_vi: String,
}

#[async_trait]
impl ScamAgent for DelayedAgent {
    fn kind(&self) -> AgentKind {
        self.kind
    }

    async fn analyze(&self, _ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError> {
        tokio::time::sleep(self.delay).await;
        Ok(AgentFinding {
            agent: self.kind,
            score: self.score,
            confidence: self.confidence,
            signals: self.signals.clone(),
            summary_vi: self.summary_vi.clone(),
            latency_ms: 0,
            timed_out: false,
        })
    }
}

struct SlowExplainer;

#[async_trait]
impl ExplainerAgent for SlowExplainer {
    async fn explain(&self, _input: &ExplainerInput<'_>) -> Result<ExplainerOutput, HarnessError> {
        tokio::time::sleep(Duration::from_secs(5)).await;
        Err(HarnessError::Timeout(5000))
    }
}

struct FastExplainer;

#[async_trait]
impl ExplainerAgent for FastExplainer {
    async fn explain(&self, input: &ExplainerInput<'_>) -> Result<ExplainerOutput, HarnessError> {
        tokio::time::sleep(Duration::from_millis(60)).await;
        Ok(ExplainerOutput {
            headline_vi: format!("Cảnh báo giả mạo ({}/100)", input.risk_score),
            explanation_vi: "Tên miền momo-vn.com giả mạo thương hiệu và yêu cầu OTP.".to_owned(),
            reasons_vi: vec!["Tên miền giả mạo MoMo".to_owned()],
            verify_questions: vec![VerifyQuestion {
                question_vi: "Người này có đang hối thúc bạn đọc mã OTP không?".to_owned(),
                safe_answer_hint_vi: "MoMo không bao giờ yêu cầu OTP qua link lạ.".to_owned(),
            }],
            shareable_summary_vi: "[Vergil] Cảnh báo giả mạo momo-vn.com.".to_owned(),
            latency_ms: 60,
        })
    }
}

fn sample_url_request() -> ScanRequest {
    ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://momo-vn.com/qua".to_owned(),
            page_title: Some("Nhận thưởng".to_owned()),
            html_snippet: None,
            extracted_text: Some("Nhập OTP ngay".to_owned()),
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    }
}

#[tokio::test]
async fn orchestrator_runs_specialists_in_parallel_well_under_4s_sla() -> TestResult {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        Arc::new(DelayedAgent {
            kind: AgentKind::Domain,
            delay: Duration::from_millis(450),
            score: 94,
            confidence: 0.95,
            signals: vec!["LOOKALIKE_BRAND_MOMO".to_owned()],
            summary_vi: "Tên miền giả mạo MoMo.".to_owned(),
        }),
        Arc::new(DelayedAgent {
            kind: AgentKind::ContentChat,
            delay: Duration::from_millis(450),
            score: 88,
            confidence: 0.9,
            signals: vec!["OTP_REQUEST".to_owned()],
            summary_vi: "Yêu cầu nhập OTP gấp.".to_owned(),
        }),
        Arc::new(DelayedAgent {
            kind: AgentKind::FormVisual,
            delay: Duration::from_millis(450),
            score: 85,
            confidence: 0.85,
            signals: vec!["OTP_FORM_FIELD".to_owned()],
            summary_vi: "Biểu mẫu thu thập OTP.".to_owned(),
        }),
    ];

    let orchestrator =
        Orchestrator::new(specialists, Arc::new(FastExplainer), TimeBudgets::default());

    let start = Instant::now();
    let report = orchestrator.analyze(&sample_url_request()).await?;
    let elapsed = start.elapsed();

    assert!(
        elapsed < Duration::from_millis(1000),
        "expected parallel execution (< 1000ms vs 1350ms sequential), took {elapsed:?}"
    );
    assert_eq!(report.risk_level, RiskLevel::Critical);
    assert_eq!(report.recommended_action, RecommendedAction::OverlayBlock);
    assert!(report.risk_score >= 92);
    assert_eq!(report.agent_findings.len(), 4);
    assert_eq!(report.verify_questions.len(), 1);
    Ok(())
}

#[tokio::test]
async fn explainer_timeout_fails_the_scan_instead_of_returning_canned_text() {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![Arc::new(DelayedAgent {
        kind: AgentKind::Domain,
        delay: Duration::from_millis(50),
        score: 90,
        confidence: 0.95,
        signals: vec!["LOOKALIKE_BRAND_MOMO".to_owned()],
        summary_vi: "Tên miền giả mạo MoMo.".to_owned(),
    })];
    let budgets = TimeBudgets {
        specialist_timeout: Duration::from_millis(250),
        explainer_timeout: Duration::from_millis(150),
        total_pipeline_budget: Duration::from_millis(600),
        min_retry_margin: Duration::from_millis(100),
    };
    let orchestrator = Orchestrator::new(specialists, Arc::new(SlowExplainer), budgets);
    let result = orchestrator.analyze(&sample_url_request()).await;
    assert!(
        matches!(result, Err(HarnessError::Timeout(_))),
        "{result:?}"
    );
}
struct ConfigErrorExplainer;

#[async_trait]
impl ExplainerAgent for ConfigErrorExplainer {
    async fn explain(&self, _input: &ExplainerInput<'_>) -> Result<ExplainerOutput, HarnessError> {
        Err(HarnessError::Config("missing explainer config".to_owned()))
    }
}

#[tokio::test]
async fn orchestrator_still_propagates_explainer_config_error() {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![Arc::new(DelayedAgent {
        kind: AgentKind::Domain,
        delay: Duration::from_millis(20),
        score: 90,
        confidence: 0.95,
        signals: vec!["LOOKALIKE_BRAND_MOMO".to_owned()],
        summary_vi: "Tên miền giả mạo MoMo.".to_owned(),
    })];
    let orchestrator = Orchestrator::new(
        specialists,
        Arc::new(ConfigErrorExplainer),
        TimeBudgets::default(),
    );
    let err = orchestrator.analyze(&sample_url_request()).await;
    assert!(matches!(err, Err(HarnessError::Config(_))));
}

#[test]
fn fusion_policy_applies_whitelist_cap_and_double_extension_floor() {
    let policy = RiskFusionPolicy;
    let thresholds = RiskThresholds::default();

    let safe_req = ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://momo.vn".to_owned(),
            page_title: None,
            html_snippet: None,
            extracted_text: None,
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    };
    let safe_findings = vec![
        AgentFinding {
            agent: AgentKind::Domain,
            score: 5,
            confidence: 0.99,
            signals: vec!["OFFICIAL_VERIFIED_DOMAIN".to_owned()],
            summary_vi: "Domain chính thức.".to_owned(),
            latency_ms: 5,
            timed_out: false,
        },
        AgentFinding {
            agent: AgentKind::ContentChat,
            score: 55,
            confidence: 0.6,
            signals: vec!["PROMO_TEXT".to_owned()],
            summary_vi: "Có từ khóa khuyến mãi.".to_owned(),
            latency_ms: 100,
            timed_out: false,
        },
    ];
    let safe_out = policy.fuse(&safe_req, &safe_findings, thresholds);
    assert_eq!(safe_out.risk_level, RiskLevel::Low);
    assert!(safe_out.risk_score <= 20);

    let file_req = ScanRequest {
        client_id: None,
        channel: ScanChannel::FileDownload,
        input: ScanInput::File {
            file_name: "HoaDon.pdf.exe".to_owned(),
            sha256: None,
            extracted_urls: Vec::new(),
            extracted_pdf_text: None,
            is_double_extension: true,
        },
        client_latency_ms: None,
    };
    let file_out = policy.fuse(&file_req, &[], thresholds);
    assert_eq!(file_out.risk_level, RiskLevel::Critical);
    assert_eq!(file_out.recommended_action, RecommendedAction::OverlayBlock);
    assert!(file_out.risk_score >= 90);
}

struct FailingVisualAgent;

#[async_trait]
impl ScamAgent for FailingVisualAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::FormVisual
    }

    async fn analyze(&self, _ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError> {
        Err(HarnessError::Provider {
            retryable: false,
            message: "CLI harness provider does not support raw base64 image attachments"
                .to_owned(),
        })
    }
}

#[tokio::test]
async fn orchestrator_propagates_form_visual_error_for_image_only_chat_scan() {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        Arc::new(DelayedAgent {
            kind: AgentKind::Domain,
            delay: Duration::from_millis(5),
            score: 0,
            confidence: 0.0,
            signals: Vec::new(),
            summary_vi: "Không có URL.".to_owned(),
        }),
        Arc::new(DelayedAgent {
            kind: AgentKind::ContentChat,
            delay: Duration::from_millis(5),
            score: 0,
            confidence: 0.0,
            signals: Vec::new(),
            summary_vi: "Không có văn bản.".to_owned(),
        }),
        Arc::new(FailingVisualAgent),
    ];

    let orchestrator =
        Orchestrator::new(specialists, Arc::new(FastExplainer), TimeBudgets::default());

    let image_req = ScanRequest {
        client_id: None,
        channel: ScanChannel::ChatImage,
        input: ScanInput::Chat {
            text: None,
            extracted_urls: Vec::new(),
            image_base64: Some("iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB".to_owned()),
            source_app: Some("Zalo PC".to_owned()),
        },
        client_latency_ms: None,
    };

    let err = orchestrator.analyze(&image_req).await;
    assert!(
        matches!(err, Err(HarnessError::Provider { .. })),
        "image-only CHAT_IMAGE scan must not mask FormVisual failure as LOW risk, got {err:?}"
    );
}

struct FailingAgent(AgentKind);

#[async_trait]
impl ScamAgent for FailingAgent {
    fn kind(&self) -> AgentKind {
        self.0
    }

    async fn analyze(&self, _ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError> {
        Err(HarnessError::Provider {
            retryable: false,
            message: "provider down".to_owned(),
        })
    }
}

fn clean_agent(kind: AgentKind) -> Arc<dyn ScamAgent> {
    Arc::new(DelayedAgent {
        kind,
        delay: Duration::from_millis(5),
        score: 0,
        confidence: 0.9,
        signals: Vec::new(),
        summary_vi: "Không thấy dấu hiệu bất thường.".to_owned(),
    })
}

fn clean_request() -> ScanRequest {
    ScanRequest {
        client_id: None,
        channel: ScanChannel::WebUrl,
        input: ScanInput::Url {
            url: "https://example.org/".to_owned(),
            page_title: None,
            html_snippet: None,
            extracted_text: None,
            screenshot_base64: None,
            active_remote_tools: Vec::new(),
        },
        client_latency_ms: None,
    }
}

#[tokio::test]
async fn any_failed_ai_agent_fails_the_scan_with_no_partial_verdict() {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        clean_agent(AgentKind::Domain),
        Arc::new(FailingAgent(AgentKind::ContentChat)),
    ];
    let orchestrator =
        Orchestrator::new(specialists, Arc::new(FastExplainer), TimeBudgets::default());
    let result = orchestrator.analyze(&clean_request()).await;
    assert!(
        matches!(result, Err(HarnessError::Provider { .. })),
        "a scan with a failed AI agent must not return a report: {result:?}"
    );
}

#[tokio::test]
async fn timed_out_ai_agent_fails_the_scan() {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        clean_agent(AgentKind::Domain),
        Arc::new(DelayedAgent {
            kind: AgentKind::ContentChat,
            delay: Duration::from_secs(5),
            score: 0,
            confidence: 0.9,
            signals: Vec::new(),
            summary_vi: String::new(),
        }),
    ];
    let budgets = TimeBudgets {
        specialist_timeout: Duration::from_millis(100),
        explainer_timeout: Duration::from_millis(100),
        total_pipeline_budget: Duration::from_millis(400),
        min_retry_margin: Duration::from_millis(50),
    };
    let orchestrator = Orchestrator::new(specialists, Arc::new(FastExplainer), budgets);
    let result = orchestrator.analyze(&clean_request()).await;
    assert!(
        matches!(result, Err(HarnessError::Timeout(_))),
        "{result:?}"
    );
}
#[tokio::test]
async fn fully_analysed_safe_scan_skips_llm_explainer_and_stays_fast() -> TestResult {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        clean_agent(AgentKind::Domain),
        clean_agent(AgentKind::ContentChat),
    ];
    // SlowExplainer would take 5s: a skipped explainer proves the fast path.
    let orchestrator =
        Orchestrator::new(specialists, Arc::new(SlowExplainer), TimeBudgets::default());

    let started = Instant::now();
    let report = orchestrator.analyze(&clean_request()).await?;

    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(report.risk_level, RiskLevel::Low);
    assert_eq!(report.recommended_action, RecommendedAction::Allow);
    let explainer = report
        .agent_findings
        .iter()
        .find(|f| f.agent == AgentKind::Explainer)
        .ok_or("explainer finding missing")?;
    assert!(explainer
        .signals
        .iter()
        .any(|s| s == "EXPLAINER_SKIPPED_LOW_RISK"));
    assert!(!explainer.timed_out);
    Ok(())
}

#[tokio::test]
async fn progress_events_cover_every_stage_in_order() -> TestResult {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![Arc::new(DelayedAgent {
        kind: AgentKind::Domain,
        delay: Duration::from_millis(5),
        score: 94,
        confidence: 0.95,
        signals: vec!["LOOKALIKE_BRAND_MOMO".to_owned()],
        summary_vi: "Tên miền giả mạo MoMo.".to_owned(),
    })];
    let orchestrator =
        Orchestrator::new(specialists, Arc::new(FastExplainer), TimeBudgets::default());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    let report = orchestrator
        .analyze_with_progress(&sample_url_request(), Some(tx))
        .await?;

    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    assert!(matches!(
        events.first(),
        Some(ScanProgressEvent::Started { .. })
    ));
    let position = |pred: &dyn Fn(&ScanProgressEvent) -> bool| events.iter().position(pred);
    let domain_done = position(&|e| {
        matches!(
            e,
            ScanProgressEvent::AgentFinished {
                agent: AgentKind::Domain,
                status: AgentRunStatus::Ok,
                ..
            }
        )
    })
    .ok_or("no domain finish")?;
    let fused = position(&|e| matches!(e, ScanProgressEvent::Fused { .. })).ok_or("no Fused")?;
    let expl_start = position(&|e| {
        matches!(
            e,
            ScanProgressEvent::AgentStarted {
                agent: AgentKind::Explainer
            }
        )
    })
    .ok_or("no explainer start")?;
    let expl_end = position(&|e| {
        matches!(
            e,
            ScanProgressEvent::AgentFinished {
                agent: AgentKind::Explainer,
                status: AgentRunStatus::Ok,
                ..
            }
        )
    })
    .ok_or("no explainer finish")?;
    assert!(domain_done < fused && fused < expl_start && expl_start < expl_end);
    assert_eq!(report.risk_level, RiskLevel::Critical);
    Ok(())
}

#[tokio::test]
async fn progress_reports_the_failed_agent_before_the_scan_errors() {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        clean_agent(AgentKind::Domain),
        Arc::new(FailingAgent(AgentKind::ContentChat)),
    ];
    let orchestrator =
        Orchestrator::new(specialists, Arc::new(FastExplainer), TimeBudgets::default());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    let result = orchestrator
        .analyze_with_progress(&clean_request(), Some(tx))
        .await;
    assert!(result.is_err());

    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    assert!(events.iter().any(|e| matches!(
        e,
        ScanProgressEvent::AgentFinished {
            agent: AgentKind::ContentChat,
            status: AgentRunStatus::Failed,
            ..
        }
    )));
    assert!(
        !events.iter().any(|e| matches!(
            e,
            ScanProgressEvent::AgentStarted {
                agent: AgentKind::Explainer
            }
        )),
        "explainer must not run after an AI failure"
    );
}
struct QuotaExhaustedAgent;

#[async_trait]
impl ScamAgent for QuotaExhaustedAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::ContentChat
    }

    async fn analyze(&self, _ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError> {
        Err(HarnessError::Provider {
            retryable: false,
            message: "CLI exited: Individual quota reached (RESOURCE_EXHAUSTED code 429)"
                .to_owned(),
        })
    }
}

#[tokio::test]
async fn failed_agent_explains_the_reason_without_leaking_raw_provider_output() -> TestResult {
    let specialists: Vec<Arc<dyn ScamAgent>> = vec![
        clean_agent(AgentKind::Domain),
        Arc::new(QuotaExhaustedAgent),
    ];
    let orchestrator =
        Orchestrator::new(specialists, Arc::new(FastExplainer), TimeBudgets::default());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = orchestrator
        .analyze_with_progress(&clean_request(), Some(tx))
        .await;

    let mut summary = None;
    while let Some(ev) = rx.recv().await {
        if let ScanProgressEvent::AgentFinished {
            agent: AgentKind::ContentChat,
            summary_vi,
            ..
        } = ev
        {
            summary = Some(summary_vi);
        }
    }
    let summary = summary.ok_or("content agent progress missing")?;
    assert!(summary.contains("hết hạn mức"), "{summary}");
    assert!(!summary.contains("RESOURCE_EXHAUSTED"));
    Ok(())
}
