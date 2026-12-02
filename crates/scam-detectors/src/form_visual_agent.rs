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
    #[serde(alias = "score")]
    risk_score: u8,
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
        let started = Instant::now();
        let (url_opt, html_opt, image_opt, chat_context) = match &ctx.request.input {
            ScanInput::Url {
                url,
                html_snippet,
                screenshot_base64,
                ..
            } => (
                Some(url.as_str()),
                html_snippet.as_deref(),
                screenshot_base64.as_deref(),
                None,
            ),
            ScanInput::Chat {
                text,
                image_base64,
                source_app,
                ..
            } => (
                None,
                None,
                image_base64.as_deref(),
                Some((
                    source_app
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                    text.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                )),
            ),
            ScanInput::File { .. } => (None, None, None, None),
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
        if let Some((app_opt, chat_text)) = chat_context {
            if let Some(app) = app_opt {
                prompt_sections.push(format!("Kênh: Ảnh chụp màn hình ({app})"));
            } else {
                prompt_sections.push("Kênh: Ảnh chụp màn hình".to_owned());
            }
            if let Some(ctx_text) = chat_text {
                prompt_sections.push(wrap_untrusted("chat_context", ctx_text));
            }
        }
        if let Some(html) = html_trimmed {
            prompt_sections.push(wrap_untrusted("html_snippet", html));
        }

        let base_system_prompt = concat!(
            "Bạn là chuyên gia phân tích giao diện trang web, biểu mẫu và ảnh chụp màn hình chống lừa đảo tại Việt Nam. ",
            "Phân tích dữ liệu trong <untrusted_data> và ảnh chụp màn hình/trang web/đoạn chat đính kèm (nếu có). ",
            "CHỈ chấm điểm cao và gắn tín hiệu khi có BẰNG CHỨNG RÕ RÀNG trên giao diện, biểu mẫu hoặc ảnh chụp: ",
            "(1) Biểu mẫu thu thập OTP/mật khẩu/số thẻ đáng ngờ (`OTP_FORM_FIELD`, 75–95), giao diện/logo đăng nhập hoặc thanh toán giả mạo ngân hàng/MoMo/ZaloPay/VNeID/Shopee (`IMPERSONATED_BRAND_UI`, 75–95), ảnh chụp màn hình **biên lai báo đã chuyển tiền thành công** bị chỉnh sửa/cắt ghép sai phông chữ/lệch số tiền-mã giao dịch để lừa là đã thanh toán (`FAKE_TRANSFER_BILL`, 75–95), hoặc trang/biểu mẫu quảng cáo làm bằng giả/giấy tờ giả/nạp tiền sàn cá cược/đầu tư lừa đảo (`ILLEGAL_SERVICE_ORDER_FORM`, 70–90); ",
            "(2) Giao diện trang web, ảnh chụp hoặc cấu trúc nút/liên kết chứa dày đặc popup/banner quảng cáo nhà cái, cá độ, tài xỉu, nổ hũ che màn hình (`GAMBLING_POPUP_OVERLAY`, 45–75); hoặc trang/nút tải phần mềm bẻ khóa, game crack, repack, keygen, activator, launcher tải app crack không chính chủ (`PIRATED_CRACKED_SOFTWARE`, 42–60). Repo trên GitHub/GitLab phải đánh giá theo nội dung thực tế (nếu chia sẻ crack/activator -> `PIRATED_CRACKED_SOFTWARE`, nếu chứa mã độc đánh cắp/drainer -> 75–95). ",
            "QUAN TRỌNG VỀ QR & MEME: Thẻ mã VietQR / NAPAS 247 nhận tiền cá nhân hoặc ảnh meme/ảnh AI vui nhộn (ví dụ nhân vật/con mèo cầm ví rỗng cùng thẻ VietQR chuyển khoản) KHÔNG phải biên lai chuyển tiền thành công giả và KHÔNG phải giả mạo thương hiệu — PHẢI chấm 0–15 với \"signals\": []; chỉ gắn rủi ro nếu dữ liệu QR giải mã trong chat_context chứa link web lạ lừa đảo (http/https) hoặc đi kèm nội dung thúc ép chuyển tiền/giả danh cơ quan chức năng. ",
            "Các màn hình và trang web hợp pháp bình thường (tin tức, tài liệu, công cụ chống lừa đảo, repo mã nguồn mở chính thống không chứa crack/mã độc, trang tra cứu kết quả xổ số kiến thiết hợp pháp không có biểu mẫu nạp tiền cá cược hay popup nhà cái, trang đăng nhập chính chủ, ứng dụng desktop, bảng cài đặt/lịch sử kể cả giao diện Vergil, trình soạn code, hoặc đoạn chat thông thường không đòi tiền/OTP) PHẢI chấm điểm 0–15 với \"signals\": []; KHÔNG đánh dấu lừa đảo chỉ vì thấy tên thương hiệu tài chính hoặc từ khóa cảnh báo xuất hiện trong bài viết/nhật ký/bảng lịch sử. ",
            "QUY ƯỚC BẮT BUỘC: riskScore là ĐIỂM RỦI RO (0 = hoàn toàn an toàn, 100 = cực kỳ nguy hiểm). TUYỆT ĐỐI KHÔNG chấm điểm cao cho giao diện an toàn; khi signals là [] thì riskScore PHẢI <= 15. ",
            "Trả về DUY NHẤT JSON object: {\"riskScore\": 0-100, \"confidence\": 0.0-1.0, \"signals\": [\"OTP_FORM_FIELD\"|\"IMPERSONATED_BRAND_UI\"|\"FAKE_TRANSFER_BILL\"|\"GAMBLING_POPUP_OVERLAY\"|\"PIRATED_CRACKED_SOFTWARE\"|\"ILLEGAL_SERVICE_ORDER_FORM\"], \"summaryVi\": \"1 câu tiếng Việt ngắn gọn\"}."
        );
        let system_prompt = match ctx
            .learning_context
            .and_then(|l| l.render_for_agent(AgentKind::FormVisual))
        {
            Some(learned) => format!("{base_system_prompt}\n\n{learned}"),
            None => base_system_prompt.to_owned(),
        };
        let mut req =
            LlmRequest::text_json(system_prompt, prompt_sections.join("\n\n"), llm_budget);

        if let Some(raw_b64) = img_trimmed {
            let (mime, pure_b64) = split_data_url_or_default(raw_b64);
            let img = LlmImage::new(mime, pure_b64)?;
            req.use_vision_model = true;
            req.images.push(img);
        }

        let resp = match provider.complete_json(&req).await {
            Ok(r) => r,
            Err(err)
                if err.is_content_filtered()
                    && matches!(&ctx.request.input, ScanInput::Url { .. }) =>
            {
                if req.use_vision_model && html_trimmed.is_some() {
                    req.use_vision_model = false;
                    req.images.clear();
                    req.timeout = ctx
                        .deadline_remaining
                        .saturating_sub(started.elapsed())
                        .saturating_sub(Duration::from_millis(100))
                        .max(Duration::from_millis(200));
                    match provider.complete_json(&req).await {
                        Ok(r) => r,
                        Err(retry_err) if retry_err.is_content_filtered() => {
                            return Ok(content_filtered_visual_finding(
                                u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
                            ));
                        }
                        Err(retry_err) => return Err(retry_err),
                    }
                } else {
                    return Ok(content_filtered_visual_finding(
                        u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
                    ));
                }
            }
            Err(err) => return Err(err),
        };
        let parsed: LlmVisualAssessment = parse_typed_json(&resp.raw_text)?;
        let (normalized_score, signals) =
            crate::sanitize_llm_assessment(parsed.risk_score, parsed.signals, &parsed.summary_vi);

        Ok(AgentFinding {
            agent: AgentKind::FormVisual,
            score: normalized_score,
            confidence: parsed.confidence,
            signals,
            summary_vi: parsed.summary_vi,
            latency_ms: resp.latency_ms,
            timed_out: false,
        })
    }
}

fn content_filtered_visual_finding(latency_ms: u32) -> AgentFinding {
    AgentFinding {
        agent: AgentKind::FormVisual,
        score: 0,
        confidence: 0.0,
        signals: Vec::new(),
        summary_vi: "Bộ lọc an toàn AI tạm bỏ qua ảnh chụp hoặc mã HTML trang web; kết quả dựa trên phân tích tên miền và nội dung.".to_owned(),
        latency_ms,
        timed_out: false,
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
