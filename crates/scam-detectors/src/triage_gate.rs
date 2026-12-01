use crate::brands_vn::is_official_domain;
use crate::lookalike::detect_lookalike;
use agent_harness::{HarnessError, LayaSubject, LayaTriageInput, ProviderManager, ThreatLookup};
use shared_contract::{
    validate_public_http_url, ChatTriageRequest, ThreatListKind, TriageDecision, TriageRequest,
    TriageResponse, TriageSource,
};
use std::sync::Arc;
use std::time::Instant;
use url::{Host, Url};

/// Verified major routine platforms (search, docs, code, video, OS) that should not trigger
/// redundant heavy multi-agent LLM scans during routine browsing.
const ROUTINE_TRUSTED_DOMAINS: &[&str] = &[
    "google.com",
    "google.com.vn",
    "youtube.com",
    "youtu.be",
    "gmail.com",
    "github.com",
    "gitlab.com",
    "stackoverflow.com",
    "wikipedia.org",
    "microsoft.com",
    "live.com",
    "office.com",
    "apple.com",
    "mozilla.org",
    "cloudflare.com",
    "npmjs.com",
    "crates.io",
    "docs.rs",
    "rust-lang.org",
    "npmjs.org",
    "vnexpress.net",
    "tuoitre.vn",
    "thanhnien.vn",
    "dantri.com.vn",
    "facebook.com",
    "messenger.com",
    "linkedin.com",
    "notion.so",
    "figma.com",
    "vercel.com",
    "openai.com",
    "anthropic.com",
    "chatgpt.com",
    "claude.ai",
    "gemini.google.com",
];

/// Two-stage real-time browser triage filter:
/// 1. Sub-millisecond local & community-list gate (skip internal/whitelisted, escalate lookalike/blacklist/HTTP).
/// 2. Open-source **Laya System 1** (`/v1/systemone`) fast decision model for unfamiliar sites.
pub struct TriageEngine {
    providers: Arc<ProviderManager>,
    threats: Arc<dyn ThreatLookup>,
}

impl TriageEngine {
    #[must_use]
    pub fn new(providers: Arc<ProviderManager>, threats: Arc<dyn ThreatLookup>) -> Self {
        Self { providers, threats }
    }

    pub async fn evaluate(&self, req: &TriageRequest) -> Result<TriageResponse, HarnessError> {
        let started = Instant::now();
        let raw_url = req.url.trim();

        let Ok(parsed) = Url::parse(raw_url) else {
            return Ok(TriageResponse {
                should_scan: false,
                decision: TriageDecision::SkipInternal,
                source: TriageSource::LocalGate,
                confidence: 1.0,
                reason_vi: "Không phải địa chỉ web công khai cần quét.".to_owned(),
                latency_ms: elapsed_ms(started),
            });
        };

        if validate_public_http_url(raw_url, "url").is_err() {
            return Ok(TriageResponse {
                should_scan: false,
                decision: TriageDecision::SkipInternal,
                source: TriageSource::LocalGate,
                confidence: 1.0,
                reason_vi: "Trang nội bộ trình duyệt hoặc địa chỉ cục bộ (bỏ qua).".to_owned(),
                latency_ms: elapsed_ms(started),
            });
        }

        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();

        if let Some(kind) = self.threats.lookup_host(&host).await {
            match kind {
                ThreatListKind::Blacklist => {
                    return Ok(TriageResponse {
                        should_scan: true,
                        decision: TriageDecision::ScanCommunityBlacklist,
                        source: TriageSource::CommunityList,
                        confidence: 0.96,
                        reason_vi: format!(
                            "Tên miền {host} nằm trong danh sách cảnh báo cộng đồng Vergil."
                        ),
                        latency_ms: elapsed_ms(started),
                    });
                }
                ThreatListKind::Whitelist => {
                    return Ok(TriageResponse {
                        should_scan: false,
                        decision: TriageDecision::SkipCommunityWhitelist,
                        source: TriageSource::CommunityList,
                        confidence: 0.9,
                        reason_vi: format!(
                            "Tên miền {host} thuộc danh sách tin cậy cộng đồng (bỏ qua)."
                        ),
                        latency_ms: elapsed_ms(started),
                    });
                }
            }
        }

        if parsed.scheme() == "https" {
            if let Some(brand) = is_official_domain(&host) {
                return Ok(TriageResponse {
                    should_scan: false,
                    decision: TriageDecision::SkipOfficialWhitelist,
                    source: TriageSource::LocalGate,
                    confidence: 0.99,
                    reason_vi: format!("Trang chính thức đã xác thực của {}.", brand.display_name),
                    latency_ms: elapsed_ms(started),
                });
            }
            if is_routine_trusted_domain(&host) {
                return Ok(TriageResponse {
                    should_scan: false,
                    decision: TriageDecision::SkipOfficialWhitelist,
                    source: TriageSource::LocalGate,
                    confidence: 0.95,
                    reason_vi: format!("Trang phổ biến tin cậy ({host}), không cần quét sâu."),
                    latency_ms: elapsed_ms(started),
                });
            }
        }

        if matches!(parsed.host(), Some(Host::Ipv4(_) | Host::Ipv6(_))) {
            return Ok(TriageResponse {
                should_scan: true,
                decision: TriageDecision::ScanLookalike,
                source: TriageSource::LocalGate,
                confidence: 0.92,
                reason_vi: format!(
                    "Trang web truy cập trực tiếp bằng địa chỉ IP ({host}), cần quét sâu."
                ),
                latency_ms: elapsed_ms(started),
            });
        }

        if let Some(lookalike) = detect_lookalike(&host) {
            return Ok(TriageResponse {
                should_scan: true,
                decision: TriageDecision::ScanLookalike,
                source: TriageSource::LocalGate,
                confidence: 0.95,
                reason_vi: lookalike.summary_vi,
                latency_ms: elapsed_ms(started),
            });
        }

        if parsed.scheme() == "http" {
            return Ok(TriageResponse {
                should_scan: true,
                decision: TriageDecision::ScanLookalike,
                source: TriageSource::LocalGate,
                confidence: 0.85,
                reason_vi: format!("Trang {host} dùng kết nối HTTP không mã hóa, cần kiểm tra."),
                latency_ms: elapsed_ms(started),
            });
        }

        let laya_cfg = self.providers.laya_config();
        if laya_cfg.enabled {
            let verdict = self
                .providers
                .evaluate_laya(&LayaTriageInput {
                    subject: LayaSubject::WebPage,
                    url: raw_url,
                    host: &host,
                    window_title: req.window_title.as_deref(),
                    browser_name: req.browser_name.as_deref(),
                    page_excerpt: req.page_excerpt.as_deref(),
                })
                .await?;

            return Ok(if verdict.should_scan {
                TriageResponse {
                    should_scan: true,
                    decision: TriageDecision::ScanLayaSuspicious,
                    source: TriageSource::LayaSystemOne,
                    confidence: verdict.confidence,
                    reason_vi: format!(
                        "Laya System 1 đánh giá cần quét sâu (nhóm: {}, xác suất: {:.0}%).",
                        verdict.site_category,
                        verdict.scan_probability * 100.0
                    ),
                    latency_ms: elapsed_ms(started),
                }
            } else {
                TriageResponse {
                    should_scan: false,
                    decision: TriageDecision::SkipLayaBenign,
                    source: TriageSource::LayaSystemOne,
                    confidence: verdict.confidence,
                    reason_vi: format!(
                        "Laya System 1 xác định trang thông thường ({}, {:.0}%), bỏ qua.",
                        verdict.site_category,
                        (1.0 - verdict.scan_probability) * 100.0
                    ),
                    latency_ms: elapsed_ms(started),
                }
            });
        }

        Ok(TriageResponse {
            should_scan: true,
            decision: TriageDecision::ScanUntrustedUnknown,
            source: TriageSource::LocalGate,
            confidence: 0.65,
            reason_vi: format!("Tên miền mới/chưa xác thực ({host}), chuyển sang phân tích."),
            latency_ms: elapsed_ms(started),
        })
    }
}

impl TriageEngine {
    /// Decides whether a copied chat message (no link) needs a full scan, using Laya only.
    /// There is no keyword rule behind it: if Laya is disabled or fails, this returns the error
    /// so the caller can tell the user the message was not checked.
    pub async fn evaluate_chat(
        &self,
        req: &ChatTriageRequest,
    ) -> Result<TriageResponse, HarnessError> {
        let started = Instant::now();
        if !self.providers.laya_config().enabled {
            return Err(HarnessError::Config(
                "Laya triage is disabled; chat messages cannot be triaged".to_owned(),
            ));
        }
        let verdict = self
            .providers
            .evaluate_laya(&LayaTriageInput {
                subject: LayaSubject::ChatMessage,
                url: "",
                host: "",
                window_title: None,
                browser_name: req.source_app.as_deref(),
                page_excerpt: Some(req.text.as_str()),
            })
            .await?;

        Ok(if verdict.should_scan {
            TriageResponse {
                should_scan: true,
                decision: TriageDecision::ScanLayaSuspicious,
                source: TriageSource::LayaSystemOne,
                confidence: verdict.confidence,
                reason_vi: format!(
                    "Laya đánh giá tin nhắn cần phân tích sâu (nhóm: {}, xác suất: {:.0}%).",
                    verdict.site_category,
                    verdict.scan_probability * 100.0
                ),
                latency_ms: elapsed_ms(started),
            }
        } else {
            TriageResponse {
                should_scan: false,
                decision: TriageDecision::SkipLayaBenign,
                source: TriageSource::LayaSystemOne,
                confidence: verdict.confidence,
                reason_vi: format!(
                    "Laya xác định tin nhắn thông thường ({}, {:.0}%), bỏ qua.",
                    verdict.site_category,
                    (1.0 - verdict.scan_probability) * 100.0
                ),
                latency_ms: elapsed_ms(started),
            }
        })
    }
}

#[must_use]
pub fn is_routine_trusted_domain(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    ROUTINE_TRUSTED_DOMAINS
        .iter()
        .any(|d| normalized == *d || normalized.ends_with(&format!(".{d}")))
}

fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}
