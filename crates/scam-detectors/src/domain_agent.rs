use crate::brands_vn::is_official_domain;
use crate::cloaking::{check_cloaking, CloakingKind};
use crate::lookalike::detect_lookalike;
use agent_harness::{AgentContext, HarnessError, NoopThreatLookup, ScamAgent, ThreatLookup};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::Deserialize;
use shared_contract::{
    validate_public_http_url, AgentFinding, AgentKind, ScanInput, ThreatListKind,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use url::{Host, Url};

const CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_CACHE_ENTRIES: usize = 2048;
const PROBE_TIMEOUT: Duration = Duration::from_millis(750);

#[derive(Debug, Clone)]
struct CachedEnrichment {
    domain_age_days: Option<i64>,
    tls_invalid: bool,
    fetched_at: Instant,
}

/// Domain Agent (`US-10`, `US-16`, `US-22`, `US-09`): fast offline lookalike + official brand
/// verification + server threat lookup (`ThreatLookup`), optional SSRF-guarded RDAP domain age
/// & live SSL/TLS certificate verification with 15-minute TTL cache, and optional cloaking check.
pub struct DomainAgent {
    network_enrichment: bool,
    cloaking_enabled: bool,
    http: Option<Client>,
    threats: Arc<dyn ThreatLookup>,
    enrichment_cache: RwLock<HashMap<String, CachedEnrichment>>,
}

impl DomainAgent {
    #[must_use]
    pub fn new(network_enrichment: bool, cloaking_enabled: bool) -> Self {
        Self::with_threat_lookup(
            network_enrichment,
            cloaking_enabled,
            Arc::new(NoopThreatLookup),
        )
    }

    #[must_use]
    pub fn with_threat_lookup(
        network_enrichment: bool,
        cloaking_enabled: bool,
        threats: Arc<dyn ThreatLookup>,
    ) -> Self {
        let http = if network_enrichment || cloaking_enabled {
            Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(PROBE_TIMEOUT)
                .user_agent("VergilAntiScam/0.1")
                .build()
                .ok()
        } else {
            None
        };
        Self {
            network_enrichment,
            cloaking_enabled,
            http,
            threats,
            enrichment_cache: RwLock::new(HashMap::new()),
        }
    }

    async fn evaluate_url(
        &self,
        raw_url: &str,
        client_text_for_cloaking: Option<&str>,
        client_page_title: Option<&str>,
        client_html_snippet: Option<&str>,
        deadline_remaining: Duration,
    ) -> AgentFinding {
        let Ok(parsed) = Url::parse(raw_url) else {
            return AgentFinding {
                agent: AgentKind::Domain,
                score: 40,
                confidence: 0.6,
                signals: vec!["MALFORMED_URL".to_owned()],
                summary_vi: "Đường dẫn URL không đúng chuẩn cần kiểm tra lại.".to_owned(),
                latency_ms: 0,
                timed_out: false,
            };
        };

        let host_str = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        let mut score: u8 = 5;
        let mut confidence: f64 = 0.85;
        let mut signals = Vec::new();
        let mut notes = Vec::new();

        if let Some(brand) = is_official_domain(&host_str) {
            signals.push("OFFICIAL_VERIFIED_DOMAIN".to_owned());
            if parsed.scheme() == "https" {
                return AgentFinding {
                    agent: AgentKind::Domain,
                    score: 0,
                    confidence: 0.98,
                    signals,
                    summary_vi: format!(
                        "Tên miền chính thức đã xác thực của {} ({host_str}).",
                        brand.display_name
                    ),
                    latency_ms: 0,
                    timed_out: false,
                };
            }
            score = 20;
            signals.push("NON_HTTPS_CONNECTION".to_owned());
            notes.push("Kết nối chưa mã hóa HTTPS.".to_owned());
        }

        if let Some(threat_kind) = self.threats.lookup_host(&host_str).await {
            match threat_kind {
                ThreatListKind::Blacklist => {
                    score = score.max(88);
                    confidence = confidence.max(0.95);
                    signals.push("THREAT_BLACKLIST_MATCH".to_owned());
                    notes.push(format!(
                        "Tên miền {host_str} nằm trong danh sách chặn của máy chủ Vergil."
                    ));
                }
                ThreatListKind::Whitelist => {
                    signals.push("THREAT_WHITELIST_MATCH".to_owned());
                }
            }
        }

        if matches!(parsed.host(), Some(Host::Ipv4(_) | Host::Ipv6(_))) {
            score = score.max(72);
            confidence = confidence.max(0.88);
            signals.push("RAW_IP_HOST".to_owned());
            notes.push(format!(
                "Trang web dùng địa chỉ IP trực tiếp ({host_str}) thay vì tên miền hợp pháp."
            ));
        }

        if let Some(m) = detect_lookalike(&host_str) {
            score = score.max(m.score);
            confidence = confidence.max(0.95);
            signals.push(m.signal_code);
            notes.push(m.summary_vi);
        }

        if parsed.scheme() == "http" {
            score = score.saturating_add(15).min(100);
            signals.push("INSECURE_HTTP_SCHEME".to_owned());
            notes.push("Trang không sử dụng chứng chỉ mã hóa SSL/HTTPS.".to_owned());
        }

        if self.network_enrichment
            && deadline_remaining >= Duration::from_millis(500)
            && validate_public_http_url(raw_url, "url").is_ok()
        {
            let enrichment = self
                .fetch_domain_enrichment(&host_str, raw_url, parsed.scheme() == "https")
                .await;

            if let Some(age_days) = enrichment.domain_age_days {
                if age_days < 30 {
                    score = score.max(70).saturating_add(15).min(100);
                    confidence = confidence.max(0.9);
                    signals.push("NEWLY_REGISTERED_DOMAIN".to_owned());
                    notes.push(format!(
                        "Tên miền mới đăng ký chỉ {age_days} ngày trước (nguy cơ cao lập ra để lừa đảo)."
                    ));
                }
            }

            if enrichment.tls_invalid {
                score = score.max(76);
                confidence = confidence.max(0.9);
                signals.push("TLS_CERTIFICATE_INVALID".to_owned());
                notes.push(
                    "Chứng chỉ SSL/TLS không hợp lệ, hết hạn hoặc tự ký (không an toàn)."
                        .to_owned(),
                );
            }
        }

        if self.cloaking_enabled && deadline_remaining >= Duration::from_millis(700) {
            if let (Some(client), Some(client_text)) = (&self.http, client_text_for_cloaking) {
                if let Some(cloak) = check_cloaking(
                    client,
                    raw_url,
                    client_text,
                    client_page_title,
                    client_html_snippet,
                )
                .await
                {
                    match cloak.kind {
                        CloakingKind::None => {}
                        CloakingKind::ClientServerMismatch => {
                            score = score.max(22);
                            confidence = confidence.max(0.55);
                            signals.push("CLOAKING_CONTENT_MISMATCH".to_owned());
                            notes.push(cloak.reason_vi);
                        }
                        CloakingKind::CrossDomainRedirect => {
                            score = score.max(45);
                            confidence = confidence.max(0.70);
                            signals.push("CLOAKING_CROSS_DOMAIN_REDIRECT".to_owned());
                            notes.push(cloak.reason_vi);
                        }
                        CloakingKind::HiddenSensitiveForm => {
                            score = score.max(32);
                            confidence = confidence.max(0.65);
                            signals.push("CLOAKING_HIDDEN_SENSITIVE_FORM".to_owned());
                            notes.push(cloak.reason_vi);
                        }
                        CloakingKind::DualUaDivergence => {
                            score = score.max(76);
                            confidence = confidence.max(0.90);
                            signals.push("CLOAKING_DUAL_UA_EVASION".to_owned());
                            notes.push(cloak.reason_vi);
                        }
                    }
                }
            }
        }

        let summary_vi = if notes.is_empty() {
            format!("Tên miền {host_str} chưa có dấu hiệu giả mạo thương hiệu rõ ràng.")
        } else {
            notes.join(" ")
        };

        AgentFinding {
            agent: AgentKind::Domain,
            score,
            confidence,
            signals,
            summary_vi,
            latency_ms: 0,
            timed_out: false,
        }
    }

    async fn fetch_domain_enrichment(
        &self,
        host: &str,
        raw_url: &str,
        check_tls: bool,
    ) -> CachedEnrichment {
        {
            let cache = self.enrichment_cache.read().await;
            if let Some(entry) = cache.get(host) {
                if entry.fetched_at.elapsed() < CACHE_TTL {
                    return entry.clone();
                }
            }
        }

        let (age_days, tls_invalid) = tokio::join!(
            self.lookup_rdap_age_days(host),
            self.probe_tls_invalid(raw_url, check_tls)
        );

        let entry = CachedEnrichment {
            domain_age_days: age_days,
            tls_invalid,
            fetched_at: Instant::now(),
        };

        let mut cache = self.enrichment_cache.write().await;
        if cache.len() >= MAX_CACHE_ENTRIES {
            cache.retain(|_, v| v.fetched_at.elapsed() < CACHE_TTL);
        }
        cache.insert(host.to_owned(), entry.clone());
        entry
    }

    async fn lookup_rdap_age_days(&self, host: &str) -> Option<i64> {
        let client = self.http.as_ref()?;
        let rdap_url = format!("https://rdap.org/domain/{host}");
        let resp = tokio::time::timeout(PROBE_TIMEOUT, client.get(&rdap_url).send())
            .await
            .ok()?
            .ok()?;
        if resp.status().is_success() {
            let payload: RdapDomainResponse = resp.json().await.ok()?;
            extract_registration_age_days(&payload)
        } else {
            None
        }
    }

    async fn probe_tls_invalid(&self, raw_url: &str, check_tls: bool) -> bool {
        if !check_tls {
            return false;
        }
        let Some(client) = self.http.as_ref() else {
            return false;
        };
        let result = tokio::time::timeout(PROBE_TIMEOUT, client.head(raw_url).send()).await;
        match result {
            Ok(Err(err)) => error_indicates_tls_failure(&err),
            _ => false,
        }
    }
}

fn error_indicates_tls_failure(err: &reqwest::Error) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(source) = current {
        let msg = source.to_string().to_ascii_lowercase();
        if msg.contains("certificate")
            || msg.contains("tls")
            || msg.contains("ssl")
            || msg.contains("handshake")
            || msg.contains("invalid peer")
            || msg.contains("unknown issuer")
        {
            return true;
        }
        current = source.source();
    }
    false
}

#[async_trait]
impl ScamAgent for DomainAgent {
    fn kind(&self) -> AgentKind {
        AgentKind::Domain
    }

    async fn analyze(&self, ctx: &AgentContext<'_>) -> Result<AgentFinding, HarnessError> {
        match &ctx.request.input {
            ScanInput::Url {
                url,
                page_title,
                html_snippet,
                extracted_text,
                ..
            } => Ok(self
                .evaluate_url(
                    url,
                    extracted_text.as_deref(),
                    page_title.as_deref(),
                    html_snippet.as_deref(),
                    ctx.deadline_remaining,
                )
                .await),
            ScanInput::Chat { extracted_urls, .. } | ScanInput::File { extracted_urls, .. } => {
                if extracted_urls.is_empty() {
                    return Ok(AgentFinding {
                        agent: AgentKind::Domain,
                        score: 0,
                        confidence: 0.0,
                        signals: Vec::new(),
                        summary_vi: "Không có đường dẫn URL để phân tích tên miền.".to_owned(),
                        latency_ms: 0,
                        timed_out: false,
                    });
                }

                let mut worst: Option<AgentFinding> = None;
                for url in extracted_urls.iter().take(5) {
                    let finding = self
                        .evaluate_url(url, None, None, None, ctx.deadline_remaining)
                        .await;
                    let replace = worst.as_ref().is_none_or(|prev| finding.score > prev.score);
                    if replace {
                        worst = Some(finding);
                    }
                }
                Ok(worst.unwrap_or(AgentFinding {
                    agent: AgentKind::Domain,
                    score: 0,
                    confidence: 0.0,
                    signals: Vec::new(),
                    summary_vi: "Không có đường dẫn URL để phân tích tên miền.".to_owned(),
                    latency_ms: 0,
                    timed_out: false,
                }))
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct RdapDomainResponse {
    #[serde(default)]
    events: Vec<RdapEvent>,
}

#[derive(Debug, Deserialize)]
struct RdapEvent {
    #[serde(rename = "eventAction", default)]
    event_action: String,
    #[serde(rename = "eventDate", default)]
    event_date: String,
}

fn extract_registration_age_days(payload: &RdapDomainResponse) -> Option<i64> {
    let reg = payload
        .events
        .iter()
        .find(|e| e.event_action.eq_ignore_ascii_case("registration"))?;
    let dt = DateTime::parse_from_rfc3339(&reg.event_date).ok()?;
    let days = (Utc::now() - dt.with_timezone(&Utc)).num_days();
    Some(days.max(0))
}
