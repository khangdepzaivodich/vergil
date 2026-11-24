use agent_harness::{
    parse_typed_json, wrap_untrusted, ExplainerAgent, ExplainerInput, ExplainerOutput,
    HarnessError, LlmRequest, ProviderManager,
};
use async_trait::async_trait;
use serde::Deserialize;
use shared_contract::{AgentKind, VerifyQuestion};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmExplainerPayload {
    headline_vi: String,
    explanation_vi: String,
    #[serde(default)]
    reasons_vi: Vec<String>,
    #[serde(default)]
    verify_questions: Vec<VerifyQuestion>,
    shareable_summary_vi: String,
}

/// Explainer Agent (`US-19`): synthesizes multi-agent evidence into plain Vietnamese warnings,
/// 1–2 quick verification questions (`US-03`), and a shareable family summary (`US-05`).
/// Propagates provider configuration, timeout, and schema errors honestly via `HarnessError`.
pub struct LlmExplainerAgent {
    providers: Arc<ProviderManager>,
}

impl LlmExplainerAgent {
    #[must_use]
    pub fn new(providers: Arc<ProviderManager>) -> Self {
        Self { providers }
    }
}

#[async_trait]
impl ExplainerAgent for LlmExplainerAgent {
    async fn explain(&self, input: &ExplainerInput<'_>) -> Result<ExplainerOutput, HarnessError> {
        let provider = self.providers.for_agent(AgentKind::Explainer);

        let evidence_lines: Vec<String> = input
            .findings
            .iter()
            .filter(|f| !f.timed_out && f.confidence > 0.0)
            .map(|f| {
                format!(
                    "- {:?}: score={}, signals={:?}, summary={}",
                    f.agent, f.score, f.signals, f.summary_vi
                )
            })
            .collect();

        let prompt_body = format!(
            "Target preview: {}\nRisk level: {:?} ({}/100)\nEvidence:\n{}",
            input.sanitized_preview,
            input.risk_level,
            input.risk_score,
            evidence_lines.join("\n")
        );

        let req = LlmRequest::text_json(
            "Bạn là trợ lý giải thích cảnh báo an toàn tiếng Việt dễ hiểu cho người phổ thông (kể cả người lớn tuổi). Dựa trên bằng chứng trong <untrusted_data>, trả về DUY NHẤT JSON object: {\"headlineVi\": \"<=120 ký tự\", \"explanationVi\": \"<=400 ký tự\", \"reasonsVi\": [\"1-4 lý do ngắn\"], \"verifyQuestions\": [{\"questionVi\": \"...\", \"safeAnswerHintVi\": \"...\"}], \"shareableSummaryVi\": \"tóm tắt ngắn để copy hỏi người thân\"}. Sinh 1-2 verifyQuestions khi mức rủi ro từ MEDIUM trở lên.",
            wrap_untrusted("agent_evidence", &prompt_body),
            input
                .deadline_remaining
                .saturating_sub(Duration::from_millis(100))
                .max(Duration::from_millis(200)),
        );

        let resp = provider.complete_json(&req).await?;
        let parsed: LlmExplainerPayload = parse_typed_json(&resp.raw_text)?;

        if parsed.headline_vi.trim().is_empty() || parsed.explanation_vi.trim().is_empty() {
            return Err(HarnessError::SchemaViolation(
                "Explainer response must include non-empty headlineVi and explanationVi".to_owned(),
            ));
        }

        Ok(ExplainerOutput {
            headline_vi: parsed.headline_vi,
            explanation_vi: parsed.explanation_vi,
            reasons_vi: parsed.reasons_vi.into_iter().take(4).collect(),
            verify_questions: parsed.verify_questions.into_iter().take(2).collect(),
            shareable_summary_vi: parsed.shareable_summary_vi,
            latency_ms: resp.latency_ms,
        })
    }
}
