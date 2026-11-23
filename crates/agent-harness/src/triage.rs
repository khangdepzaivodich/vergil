use crate::config::LayaTriageConfig;
use crate::error::HarnessError;
use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use shared_contract::{redact_sensitive_text, TestLayaResponse, ThreatListKind};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Read-only community threat lookup implemented by `feedback-intel` and consumed
/// by triage pre-filtering, `DomainAgent`, and `RiskFusionPolicy` without circular deps.
#[async_trait]
pub trait ThreatLookup: Send + Sync {
    async fn lookup_host(&self, host: &str) -> Option<ThreatListKind>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopThreatLookup;

#[async_trait]
impl ThreatLookup for NoopThreatLookup {
    async fn lookup_host(&self, _host: &str) -> Option<ThreatListKind> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct LayaTriageInput<'a> {
    pub url: &'a str,
    pub host: &'a str,
    pub window_title: Option<&'a str>,
    pub browser_name: Option<&'a str>,
    pub page_excerpt: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct LayaTriageVerdict {
    pub should_scan: bool,
    pub scan_probability: f64,
    pub site_category: String,
    pub confidence: f64,
    pub model: Option<String>,
    pub latency_ms: u32,
}

#[derive(Debug, Serialize)]
struct SystemOneRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    state: Value,
    questions: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize)]
struct SystemOneResponse {
    #[serde(default)]
    model: Option<String>,
    answers: BTreeMap<String, SystemOneAnswer>,
}

#[derive(Debug, Deserialize)]
struct SystemOneAnswer {
    #[serde(default)]
    noul: Option<f64>,
    #[serde(default)]
    choice: Option<String>,
    #[serde(default)]
    confidence: Option<f64>,
}

/// Wire-compatible HTTP client for open-source **Laya System 1** (`POST /v1/systemone`,
/// compatible with `convaiinnovations/laya`, `laya-serve`, `laya-rs`, `laya-system-one`).
/// Evaluates active browser pages in a single non-autoregressive forward pass to filter out
/// routine benign sites before invoking the multi-agent LLM pipeline.
pub struct LayaSystemOneClient {
    config: LayaTriageConfig,
    http: Client,
}

impl LayaSystemOneClient {
    pub fn new(config: LayaTriageConfig) -> Result<Self, HarnessError> {
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(config.timeout.max(Duration::from_millis(200)))
            .user_agent("VergilLayaTriage/0.1")
            .build()
            .map_err(|err| {
                HarnessError::Config(format!("failed to build Laya HTTP client: {err}"))
            })?;
        Ok(Self { config, http })
    }

    fn endpoint_url(&self) -> Result<String, HarnessError> {
        let base = self.config.base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err(HarnessError::Config(
                "LAYA_BASE_URL is not configured".to_owned(),
            ));
        }
        if base.ends_with("/v1/systemone") {
            Ok(base.to_owned())
        } else {
            Ok(format!("{base}/v1/systemone"))
        }
    }

    pub async fn evaluate(
        &self,
        input: &LayaTriageInput<'_>,
    ) -> Result<LayaTriageVerdict, HarnessError> {
        let endpoint = self.endpoint_url()?;
        let started = Instant::now();

        let state = json!({
            "url": redact_sensitive_text(input.url),
            "host": input.host,
            "windowTitle": input.window_title.map(redact_sensitive_text).unwrap_or_default(),
            "browser": input.browser_name.unwrap_or(""),
            "excerpt": input.page_excerpt.map(redact_sensitive_text).unwrap_or_default(),
        });

        let mut questions = BTreeMap::new();
        questions.insert(
            "needs_scam_scan".to_owned(),
            json!({
                "type": "noul",
                "instructions": "Should a real-time anti-scam scanner inspect this active browser tab? Answer yes if the URL or title suggests banking, e-wallets, login, OTP, payment, checkout, downloads, prizes, refunds, government services, or an unfamiliar/suspicious domain; answer no for routine benign sites like docs, search, news, coding, or video streaming."
            }),
        );
        questions.insert(
            "site_category".to_owned(),
            json!({
                "type": "choice",
                "instructions": "Classify the security triage category of this webpage.",
                "criteria": {
                    "benign_routine": "Routine reading, documentation, search, media, or productivity on a regular site",
                    "sensitive_transaction": "Login, banking, e-wallet, payment, OTP verification, or government portal",
                    "suspicious_unknown": "Unfamiliar domain, prize/refund claim, urgent verification, download trap, or brand impersonation"
                }
            }),
        );

        let payload = SystemOneRequest {
            model: self.config.model.clone(),
            state,
            questions,
        };

        let mut req = self.http.post(&endpoint).json(&payload);
        if !self.config.api_key.trim().is_empty() {
            req = req.bearer_auth(self.config.api_key.trim());
        }

        let resp = tokio::time::timeout(self.config.timeout, req.send())
            .await
            .map_err(|_| {
                HarnessError::Timeout(
                    u64::try_from(self.config.timeout.as_millis()).unwrap_or(u64::MAX),
                )
            })?
            .map_err(|err| HarnessError::Provider {
                retryable: true,
                message: format!("Laya /v1/systemone request failed: {err}"),
            })?;

        let status = resp.status();
        if !status.is_success() {
            let body_preview = resp.text().await.unwrap_or_default();
            let short: String = body_preview.chars().take(180).collect();
            return Err(HarnessError::Provider {
                retryable: status.is_server_error() || status.as_u16() == 429,
                message: format!("Laya HTTP {}: {short}", status.as_u16()),
            });
        }

        let parsed: SystemOneResponse = resp.json().await.map_err(|err| {
            HarnessError::InvalidJson(format!("invalid Laya response JSON: {err}"))
        })?;

        let noul_prob = parsed
            .answers
            .get("needs_scam_scan")
            .and_then(|a| a.noul)
            .ok_or_else(|| {
                HarnessError::SchemaViolation(
                    "Laya response missing answers.needs_scam_scan.noul".to_owned(),
                )
            })?;

        if !noul_prob.is_finite() || !(0.0..=1.0).contains(&noul_prob) {
            return Err(HarnessError::SchemaViolation(format!(
                "Laya noul probability out of bounds: {noul_prob}"
            )));
        }

        let cat_ans = parsed.answers.get("site_category");
        let site_category = cat_ans
            .and_then(|a| a.choice.clone())
            .unwrap_or_else(|| "unknown".to_owned());
        let confidence = cat_ans
            .and_then(|a| a.confidence)
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| (noul_prob - 0.5).abs() * 2.0)
            .clamp(0.0, 1.0);

        let should_scan = noul_prob >= self.config.threshold || site_category != "benign_routine";

        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);

        Ok(LayaTriageVerdict {
            should_scan,
            scan_probability: noul_prob,
            site_category,
            confidence,
            model: parsed.model,
            latency_ms,
        })
    }

    pub async fn test_connection(&self) -> TestLayaResponse {
        let started = Instant::now();
        let probe = LayaTriageInput {
            url: "https://example.com/docs",
            host: "example.com",
            window_title: Some("Documentation"),
            browser_name: Some("Chrome"),
            page_excerpt: None,
        };
        match self.evaluate(&probe).await {
            Ok(verdict) => TestLayaResponse {
                ok: true,
                model: verdict.model,
                latency_ms: verdict.latency_ms,
                message: format!(
                    "Connected to Laya /v1/systemone (noul={:.2}, category={})",
                    verdict.scan_probability, verdict.site_category
                ),
            },
            Err(err) => TestLayaResponse {
                ok: false,
                model: None,
                latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
                message: err.to_string(),
            },
        }
    }
}
