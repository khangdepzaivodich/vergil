use crate::page_fetcher::PageFetcher;
use agent_harness::{
    parse_typed_json, wrap_untrusted, AgentContext, HarnessError, LlmImage, LlmRequest,
    ProviderManager, ScamAgent,
};
use async_trait::async_trait;
use serde::Deserialize;
use shared_contract::{AgentFinding, AgentKind, ScanInput};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    page_fetcher: Option<Arc<PageFetcher>>,
}

impl FormVisualAgent {
    #[must_use]
    pub fn new(providers: Arc<ProviderManager>) -> Self {
        Self::with_page_fetcher(providers, None)
    }

    #[must_use]
    pub fn with_page_fetcher(
        providers: Arc<ProviderManager>,
        page_fetcher: Option<Arc<PageFetcher>>,
    ) -> Self {
        Self {
            providers,
            page_fetcher,
        }
    }
}

#[async_trait]
impl ScamAgent for FormVisualAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::FormVisual
    }

    async fn analyze(&self, ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError> {
        let (url_opt, html_opt, image_opt) = match &ctx.request.input {
            ScanInput::Url {
                url,
                html_snippet,
                screenshot_base64,
                ..
            } => (
                Some(url.as_str()),
                html_snippet.as_deref(),
                screenshot_base64.as_deref(),
            ),
            ScanInput::Chat { image_base64, .. } => (None, None, image_base64.as_deref()),
            ScanInput::File { .. } => (None, None, None),
        };

        let mut fetched_html: Option<String> = None;
        let mut fetch_elapsed = Duration::ZERO;
        let inline_html = html_opt.map(str::trim).filter(|s| !s.is_empty());
        let img_trimmed = image_opt.map(str::trim).filter(|s| !s.is_empty());

        if inline_html.is_none() && img_trimmed.is_none() {
            if let (Some(raw_url), Some(fetcher)) = (url_opt, &self.page_fetcher) {
                let fetch_started = Instant::now();
                let fetched = fetcher
                    .fetch_public_page(raw_url, ctx.deadline_remaining)
                    .await;
                fetch_elapsed = fetch_started.elapsed();
                if let Some(page) = fetched {
                    match page.form_html_snippet {
                        Some(snippet) => fetched_html = Some(snippet),
                        None => {
                            return Ok(AgentFinding {
                                agent: AgentKind::FormVisual,
                                score: 0,
                                confidence: 0.0,
                                signals: Vec::new(),
                                summary_vi: "Trang web không chứa biểu mẫu nhập liệu nhạy cảm."
                                    .to_owned(),
                                latency_ms: u32::try_from(fetch_elapsed.as_millis())
                                    .unwrap_or(u32::MAX),
                                timed_out: false,
                            });
                        }
                    }
                }
            }
        }

        let html_trimmed = inline_html.or(fetched_html.as_deref());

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

        let llm_budget = ctx
            .deadline_remaining
            .saturating_sub(fetch_elapsed)
            .saturating_sub(Duration::from_millis(100))
            .max(Duration::from_millis(200));

        let provider = self.providers.for_agent(AgentKind::FormVisual);
        let mut prompt_sections = vec![format!("Target: {}", ctx.sanitized_preview)];
        if let Some(html) = html_trimmed {
            prompt_sections.push(wrap_untrusted("html_snippet", html));
        }

        let mut req = LlmRequest::text_json(
            concat!(
                "Bạn là chuyên gia phân tích giao diện, biểu mẫu và ảnh chụp màn hình chống lừa đảo tại Việt Nam. ",
                "Phân tích dữ liệu trong <untrusted_data> và hình ảnh đính kèm (nếu có). ",
                "CHỈ chấm điểm cao (>= 60) và gắn tín hiệu khi có BẰNG CHỨNG RÕ RÀNG: biểu mẫu thu thập OTP/mật khẩu/số thẻ đáng ngờ, giao diện đăng nhập hoặc thanh toán giả mạo ngân hàng/MoMo/Shopee, biên lai chuyển khoản chỉnh sửa/giả mạo, hoặc ảnh chụp đoạn chat có hành vi thúc ép chuyển tiền/đòi OTP/giả danh công an hoặc ngân hàng. ",
                "Các màn hình phần mềm bình thường (ứng dụng desktop, bảng cài đặt/lịch sử/bảo mật kể cả giao diện Vergil, trình duyệt, trình soạn code, tài liệu hoặc đoạn chat thông thường không đòi tiền/OTP) PHẢI chấm điểm 0–15 với \"signals\": []; KHÔNG đánh dấu lừa đảo chỉ vì thấy tên thương hiệu tài chính hoặc từ khóa cảnh báo xuất hiện trong nhật ký/bảng lịch sử. ",
                "Trả về DUY NHẤT JSON object: {\"score\": 0-100, \"confidence\": 0.0-1.0, \"signals\": [\"OTP_FORM_FIELD\"|\"IMPERSONATED_BRAND_UI\"|\"FAKE_TRANSFER_BILL\"], \"summaryVi\": \"1 câu tiếng Việt ngắn gọn\"}."
            ),
            prompt_sections.join("\n\n"),
            llm_budget,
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
