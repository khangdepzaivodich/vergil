use agent_harness::{
    parse_typed_json, wrap_untrusted, ExplainerAgent, ExplainerInput, ExplainerOutput,
    HarnessError, LlmRequest, ProviderManager,
};
use async_trait::async_trait;
use serde::Deserialize;
use shared_contract::{AgentKind, ScanChannel, VerifyQuestion};
use std::sync::Arc;
use std::time::{Duration, Instant};

const EXPLAINER_SYSTEM_PROMPT: &str = concat!(
    "Bạn là trợ lý tổng hợp & giải thích cảnh báo an toàn tiếng Việt ngắn gọn, dễ hiểu cho người phổ thông. ",
    "Dựa trên bằng chứng trong <untrusted_data>, trả về DUY NHẤT JSON object súc tích: ",
    "{\"headlineVi\": \"<=85 ký tự\", \"explanationVi\": \"1-2 câu ngắn gọn <=220 ký tự nêu rõ bản chất đúng loại đối tượng được quét và lý do chấm điểm\", \"reasonsVi\": [\"2-3 lý do ngắn gọn\"], \"verifyQuestions\": [{\"questionVi\": \"...\", \"safeAnswerHintVi\": \"...\"}]}. ",
    "LUÔN gọi đúng loại đối tượng theo trường 'Đối tượng' trong <untrusted_data> (ví dụ ảnh chụp màn hình/đoạn chat, tin nhắn, tệp tin, hoặc trang web); TUYỆT ĐỐI KHÔNG gọi ảnh chụp đoạn chat hay tin nhắn là 'trang web'. ",
    "Nếu mức rủi ro từ MEDIUM trở lên, sinh 1 verifyQuestions sát nhất kèm gợi ý ngắn đúng loại rủi ro (lừa đảo OTP/chuyển tiền vs. cờ bạc/popup cá cược vs. phần mềm/game crack dễ dính mã độc vs. dịch vụ trái pháp luật)."
);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmExplainerPayload {
    headline_vi: String,
    explanation_vi: String,
    #[serde(default)]
    reasons_vi: Vec<String>,
    #[serde(default)]
    verify_questions: Vec<VerifyQuestion>,
}

/// Explainer Agent (`US-19`): synthesizes multi-agent evidence into plain Vietnamese warnings and
/// 1–2 quick verification questions (`US-03`).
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
        let started = Instant::now();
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

        let subject_vi = channel_subject_vi(input.request.channel);
        let prompt_body = format!(
            "Kênh quét: {:?} (Đối tượng: {})\nTarget preview: {}\nRisk level: {:?} ({}/100)\nEvidence:\n{}",
            input.request.channel,
            subject_vi,
            input.sanitized_preview,
            input.risk_level,
            input.risk_score,
            evidence_lines.join("\n")
        );

        let system_prompt = match input
            .learning_context
            .and_then(|l| l.render_for_agent(AgentKind::Explainer))
        {
            Some(learned) => format!("{EXPLAINER_SYSTEM_PROMPT}\n\n{learned}"),
            None => EXPLAINER_SYSTEM_PROMPT.to_owned(),
        };

        let mut req = LlmRequest::text_json(
            system_prompt,
            wrap_untrusted("agent_evidence", &prompt_body),
            input
                .deadline_remaining
                .saturating_sub(Duration::from_millis(100))
                .max(Duration::from_millis(200)),
        );
        req.max_tokens = 640;

        let resp = match provider.complete_json(&req).await {
            Ok(r) => r,
            Err(err) if err.is_content_filtered() => {
                let sanitized_lines: Vec<String> = input
                    .findings
                    .iter()
                    .filter(|f| !f.timed_out && f.confidence > 0.0)
                    .map(|f| {
                        format!(
                            "- {:?}: score={}, signals={:?}",
                            f.agent, f.score, f.signals
                        )
                    })
                    .collect();
                let sanitized_body = format!(
                    "Kênh quét: {:?} (Đối tượng: {})\nRisk level: {:?} ({}/100)\nEvidence:\n{}",
                    input.request.channel,
                    subject_vi,
                    input.risk_level,
                    input.risk_score,
                    sanitized_lines.join("\n")
                );
                let retry_budget = input
                    .deadline_remaining
                    .saturating_sub(started.elapsed())
                    .saturating_sub(Duration::from_millis(100))
                    .max(Duration::from_millis(200));
                let mut retry_req = LlmRequest::text_json(
                    EXPLAINER_SYSTEM_PROMPT,
                    wrap_untrusted("agent_evidence", &sanitized_body),
                    retry_budget,
                );
                retry_req.max_tokens = 640;
                provider.complete_json(&retry_req).await?
            }
            Err(err) => return Err(err),
        };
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
            latency_ms: resp.latency_ms,
        })
    }
}

fn channel_subject_vi(channel: ScanChannel) -> &'static str {
    match channel {
        ScanChannel::WebUrl => "trang web",
        ScanChannel::ChatText => "tin nhắn trò chuyện",
        ScanChannel::ChatImage => "ảnh chụp màn hình / đoạn chat",
        ScanChannel::FileDownload => "tệp tin tải xuống",
        ScanChannel::RemoteAccess => "phiên điều khiển từ xa trên trang tài chính",
    }
}

#[cfg(test)]
mod tests {
    use super::channel_subject_vi;
    use shared_contract::ScanChannel;

    #[test]
    fn channel_subject_vi_distinguishes_chat_file_and_web() {
        assert_eq!(channel_subject_vi(ScanChannel::WebUrl), "trang web");
        assert!(!channel_subject_vi(ScanChannel::ChatImage).contains("trang web"));
        assert!(!channel_subject_vi(ScanChannel::ChatText).contains("trang web"));
        assert!(!channel_subject_vi(ScanChannel::FileDownload).contains("trang web"));
        assert_eq!(
            channel_subject_vi(ScanChannel::ChatImage),
            "ảnh chụp màn hình / đoạn chat"
        );
    }
}
