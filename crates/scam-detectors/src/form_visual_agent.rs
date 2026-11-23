use crate::brands_vn::is_official_domain;
use agent_harness::{
    parse_typed_json, wrap_untrusted, AgentContext, HarnessError, LlmImage, LlmRequest,
    ProviderManager, ScamAgent,
};
use async_trait::async_trait;
use regex::Regex;
use serde::Deserialize;
use shared_contract::{AgentFinding, AgentKind, ScanInput};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use url::Url;

fn otp_input_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(
            r#"(?i)<input[^>]{0,200}(otp|mã\s*xác\s*(thực|nhận)|cvv|cardnumber|card_number|số\s*thẻ|pin\b|smartotp)"#,
        )
        .ok()
    })
    .as_ref()
}

fn password_form_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| Regex::new(r#"(?i)<input[^>]{0,200}type\s*=\s*["']?password["']?"#).ok())
        .as_ref()
}

fn brand_visual_hint_regex() -> Option<&'static Regex> {
    static CELL: OnceLock<Option<Regex>> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(
            r"(?i)(vietcombank|techcombank|bidv|agribank|mbbank|vpbank|momo|zalopay|vnpay|shopee|vneid|dịch\s*vụ\s*công)",
        )
        .ok()
    })
    .as_ref()
}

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
/// Inspects HTML snippets for untrusted OTP/card/password forms and invokes Vision LLM
/// on explicitly provided webpage screenshots or bill/UI captures.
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
        let (html_opt, image_opt, is_verified_official) = match &ctx.request.input {
            ScanInput::Url {
                url,
                html_snippet,
                screenshot_base64,
                ..
            } => {
                let official = Url::parse(url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .is_some_and(|h| is_official_domain(&h).is_some());
                (
                    html_snippet.as_deref(),
                    screenshot_base64.as_deref(),
                    official,
                )
            }
            ScanInput::Chat { image_base64, .. } => (None, image_base64.as_deref(), false),
            ScanInput::File { .. } => (None, None, false),
        };

        let mut score: u8 = 0;
        let mut confidence: f64 = 0.0;
        let mut signals = Vec::new();
        let mut notes = Vec::new();

        if let Some(html) = html_opt.map(str::trim).filter(|s| !s.is_empty()) {
            let has_otp = otp_input_regex().is_some_and(|re| re.is_match(html));
            let has_password = password_form_regex().is_some_and(|re| re.is_match(html));
            let mentions_brand = brand_visual_hint_regex().is_some_and(|re| re.is_match(html));

            if is_verified_official {
                confidence = 0.7;
                notes.push("Biểu mẫu nằm trên tên miền chính thức đã xác thực.".to_owned());
            } else {
                if has_otp {
                    score = score.max(88);
                    confidence = confidence.max(0.92);
                    signals.push("OTP_FORM_FIELD".to_owned());
                    notes.push(
                        "Biểu mẫu thu thập mã OTP hoặc số thẻ trên tên miền không chính thức."
                            .to_owned(),
                    );
                }
                if has_password && mentions_brand {
                    score = score.max(86);
                    confidence = confidence.max(0.9);
                    signals.push("IMPERSONATED_BRAND_UI".to_owned());
                    notes.push(
                        "Giao diện đăng nhập mô phỏng ngân hàng/ví điện tử trên trang lạ."
                            .to_owned(),
                    );
                } else if has_password {
                    score = score.max(45);
                    confidence = confidence.max(0.65);
                    signals.push("UNVERIFIED_PASSWORD_FORM".to_owned());
                    notes.push(
                        "Trang có biểu mẫu nhập mật khẩu trên tên miền chưa xác thực.".to_owned(),
                    );
                }
            }
        }

        if let Some(raw_b64) = image_opt.map(str::trim).filter(|s| !s.is_empty()) {
            if ctx.deadline_remaining >= Duration::from_millis(900) {
                let (mime, pure_b64) = split_data_url_or_default(raw_b64);
                if let Ok(img) = LlmImage::new(mime, pure_b64) {
                    let provider = self.providers.for_agent(AgentKind::FormVisual);
                    let mut req = LlmRequest::text_json(
                        "Bạn là chuyên gia phát hiện giao diện/biên lai chuyển khoản giả mạo tại Việt Nam (ngân hàng, MoMo, ZaloPay, Shopee, VNeID). Chỉ phân tích hình ảnh và trả về DUY NHẤT JSON object: {\"score\": 0-100, \"confidence\": 0.0-1.0, \"signals\": [\"IMPERSONATED_BRAND_UI\"|\"FAKE_TRANSFER_BILL\"|\"QR_PHISHING\"], \"summaryVi\": \"1 câu tiếng Việt ngắn gọn\"}.",
                        wrap_untrusted("visual_context", ctx.sanitized_preview),
                        ctx.deadline_remaining.min(Duration::from_millis(1900)),
                    );
                    req.use_vision_model = true;
                    req.images.push(img);

                    if let Ok(resp) = provider.complete_json(&req).await {
                        if let Ok(parsed) = parse_typed_json::<LlmVisualAssessment>(&resp.raw_text)
                        {
                            if parsed.score <= 100 && (0.0..=1.0).contains(&parsed.confidence) {
                                score = score.max(parsed.score);
                                confidence = confidence.max(parsed.confidence);
                                for sig in parsed.signals.into_iter().take(6) {
                                    if !signals.contains(&sig) {
                                        signals.push(sig);
                                    }
                                }
                                if !parsed.summary_vi.trim().is_empty() {
                                    notes.push(parsed.summary_vi);
                                }
                            }
                        }
                    }
                }
            }
        }

        let summary_vi = if notes.is_empty() {
            "Không có biểu mẫu nhạy cảm hoặc ảnh chụp giao diện bất thường.".to_owned()
        } else {
            notes.join(" ")
        };

        Ok(AgentFinding {
            agent: AgentKind::FormVisual,
            score,
            confidence,
            signals,
            summary_vi,
            latency_ms: 0,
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
