use agent_harness::{
    parse_typed_json, wrap_untrusted, AgentContext, HarnessError, LlmImage, LlmRequest,
    ProviderManager, ScamAgent,
};
use async_trait::async_trait;
use serde::Deserialize;
use shared_contract::{AgentFinding, AgentKind, ScanInput};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmVisualAssessment {
    score: u8,
    confidence: f64,
    #[serde(default)]
    signals: Vec<String>,
    summary_vi: String,
}

/// Form & Visual Agent (`US-12`, `US-18`):
/// Analyzes HTML snippets and user-captured webpage/bill screenshots using the configured
/// `LlmProvider` (text / vision model). Propagates provider errors honestly without fake fallbacks.
pub struct FormVisualAgent {
    providers: Arc<ProviderManager>,
}

impl FormVisualAgent {
    #[must_use]
    pub fn new(providers: Arc<ProviderManager>) -> Self {
        Self { providers }
    }
}

#[async_trait]
impl ScamAgent for FormVisualAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::FormVisual
    }

    async fn analyze(&self, ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError> {
        let (html_opt, image_opt) = match &ctx.request.input {
            ScanInput::Url {
                html_snippet,
                screenshot_base64,
                ..
            } => (html_snippet.as_deref(), screenshot_base64.as_deref()),
            ScanInput::Chat { image_base64, .. } => (None, image_base64.as_deref()),
            ScanInput::File { .. } => (None, None),
        };

        let html_trimmed = html_opt.map(str::trim).filter(|s| !s.is_empty());
        let img_trimmed = image_opt.map(str::trim).filter(|s| !s.is_empty());

        if html_trimmed.is_none() && img_trimmed.is_none() {
            return Ok(AgentFinding {
                agent: AgentKind::FormVisual,
                score: 0,
                confidence: 0.0,
                signals: Vec::new(),
                summary_vi: "Không có biểu mẫu HTML hoặc hình ảnh để phân tích.".to_owned(),
                latency_ms: 0,
                timed_out: false,
            });
        }

        let provider = self.providers.for_agent(AgentKind::FormVisual);
        let mut prompt_sections = vec![format!("Target: {}", ctx.sanitized_preview)];
        if let Some(html) = html_trimmed {
            prompt_sections.push(wrap_untrusted("html_snippet", html));
        }

        let mut req = LlmRequest::text_json(
            "Bạn là chuyên gia phát hiện biểu mẫu thu thập OTP/thẻ/mật khẩu và giao diện hoặc biên lai giả mạo ngân hàng/MoMo/Shopee tại Việt Nam. Phân tích dữ liệu trong <untrusted_data> và hình ảnh đính kèm (nếu có). Trả về DUY NHẤT JSON object: {\"score\": 0-100, \"confidence\": 0.0-1.0, \"signals\": [\"OTP_FORM_FIELD\"|\"IMPERSONATED_BRAND_UI\"|\"FAKE_TRANSFER_BILL\"], \"summaryVi\": \"1 câu tiếng Việt ngắn gọn\"}.",
            prompt_sections.join("\n\n"),
            ctx.deadline_remaining
                .saturating_sub(Duration::from_millis(100))
                .max(Duration::from_millis(200)),
        );

        if let Some(raw_b64) = img_trimmed {
            let (mime, pure_b64) = split_data_url_or_default(raw_b64);
            let img = LlmImage::new(mime, pure_b64)?;
            req.use_vision_model = true;
            req.images.push(img);
        }

        let resp = provider.complete_json(&req).await?;
        let parsed: LlmVisualAssessment = parse_typed_json(&resp.raw_text)?;

        Ok(AgentFinding {
            agent: AgentKind::FormVisual,
            score: parsed.score,
            confidence: parsed.confidence,
            signals: parsed.signals.into_iter().take(6).collect(),
            summary_vi: parsed.summary_vi,
            latency_ms: resp.latency_ms,
            timed_out: false,
        })
    }
}

fn split_data_url_or_default(raw: &str) -> (&str, &str) {
    if let Some(rest) = raw.strip_prefix("data:") {
        if let Some((meta, data)) = rest.split_once(',') {
            let mime = meta.split(';').next().unwrap_or("image/png");
            return (mime, data);
        }
    }
    if raw.starts_with("/9j/") {
        ("image/jpeg", raw)
    } else if raw.starts_with("UklGR") {
        ("image/webp", raw)
    } else {
        ("image/png", raw)
    }
}
