use crate::config::LayaTriageConfig;
use crate::error::HarnessError;
use async_trait::async_trait;
use laya::{Answer, QType, Question, RLAgent};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use shared_contract::{redact_sensitive_text, TestLayaResponse, ThreatListKind};
use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

const CHECKPOINT_FILES: &[&str] = &[
    "rl_agent_config.json",
    "encoder/config.json",
    "tokenizer/tokenizer.json",
    "tokenizer/tokenizer_config.json",
    "model.safetensors",
];

/// Read-only server threat list lookup implemented by `feedback-intel` and consumed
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

/// What Laya is asked to classify. Each subject gets its own state layout and questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayaSubject {
    /// An open browser tab: `url`, `host`, title and optional page excerpt.
    WebPage,
    /// A copied chat message: `page_excerpt` holds the text, `browser_name` the chat app.
    ChatMessage,
}

#[derive(Debug, Clone)]
pub struct LayaTriageInput<'a> {
    pub subject: LayaSubject,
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

/// Resolves the Hugging Face repo ID for a Laya checkpoint variant.
pub fn resolve_hf_repo(variant: &str) -> Result<(&'static str, &'static str), HarnessError> {
    match variant.trim().to_ascii_lowercase().as_str() {
        "" | "multilingual" | "laya-multilingual" => {
            Ok(("convaiinnovations/laya-multilingual", "laya-multilingual"))
        }
        "typed-decisions" | "laya-typed-decisions" | "english" => Ok((
            "convaiinnovations/laya-typed-decisions",
            "laya-typed-decisions",
        )),
        other => Err(HarnessError::Config(format!(
            "unsupported Laya variant '{other}' (expected 'multilingual' or 'typed-decisions')"
        ))),
    }
}

/// Resolves the cross-platform local cache directory for embedded Laya weights
/// (uses `%LOCALAPPDATA%\vergil\models` on Windows so it works without `$HOME`).
pub fn resolve_local_model_dir(cfg: &LayaTriageConfig) -> Result<(String, PathBuf), HarnessError> {
    if let Some(explicit) = cfg
        .model_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(("local-custom".to_owned(), PathBuf::from(explicit)));
    }

    let (hf_repo, dir_name) = resolve_hf_repo(&cfg.variant)?;
    let cache_root = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("vergil").join("models"))
        .or_else(|| {
            env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("vergil").join("models"))
        })
        .or_else(|| {
            env::var_os("USERPROFILE")
                .or_else(|| env::var_os("HOME"))
                .map(|h| {
                    PathBuf::from(h)
                        .join(".cache")
                        .join("vergil")
                        .join("models")
                })
        })
        .ok_or_else(|| {
            HarnessError::Config(
                "cannot resolve local model cache dir; set LAYA_MODEL_DIR or LOCALAPPDATA"
                    .to_owned(),
            )
        })?;

    Ok((hf_repo.to_owned(), cache_root.join(dir_name)))
}

#[must_use]
pub fn is_checkpoint_complete(dir: &Path) -> bool {
    CHECKPOINT_FILES.iter().all(|rel| dir.join(rel).is_file())
}

#[must_use]
pub fn is_local_laya_checkpoint_ready(cfg: &LayaTriageConfig) -> bool {
    resolve_local_model_dir(cfg).is_ok_and(|(_, dir)| is_checkpoint_complete(&dir))
}

struct LoadedLocalModel {
    dir: PathBuf,
    label: String,
    agent: Arc<RLAgent>,
}

/// Embedded pure-Rust Laya System 1 inference engine (`laya-rs2` on `candle`).
/// Downloads missing checkpoint files atomically once into the local cache directory,
/// loads weights into memory once, and executes non-autoregressive forward passes on
/// `tokio::task::spawn_blocking` with zero external servers or API keys.
#[derive(Default)]
pub struct LocalLayaRuntime {
    loaded: Mutex<Option<LoadedLocalModel>>,
}

impl LocalLayaRuntime {
    #[must_use]
    pub fn new() -> Self {
        Self {
            loaded: Mutex::new(None),
        }
    }

    async fn ensure_loaded(
        &self,
        cfg: &LayaTriageConfig,
    ) -> Result<(String, Arc<RLAgent>), HarnessError> {
        let (label, target_dir) = resolve_local_model_dir(cfg)?;

        let mut guard = self.loaded.lock().await;
        if let Some(existing) = guard.as_ref() {
            if existing.dir == target_dir {
                return Ok((existing.label.clone(), Arc::clone(&existing.agent)));
            }
        }

        if !is_checkpoint_complete(&target_dir) {
            if cfg.model_dir.is_some() {
                return Err(HarnessError::Config(format!(
                    "LAYA_MODEL_DIR '{}' is missing required checkpoint files",
                    target_dir.display()
                )));
            }
            let (hf_repo, _) = resolve_hf_repo(&cfg.variant)?;
            download_checkpoint(hf_repo, &target_dir).await?;
        }

        let load_dir = target_dir.clone();
        tracing::info!(
            event = "laya_local_loading",
            model = %label,
            dir = %load_dir.display(),
            "loading embedded Laya System 1 weights into memory"
        );
        let agent = tokio::task::spawn_blocking(move || RLAgent::load(&load_dir))
            .await
            .map_err(|err| HarnessError::Provider {
                retryable: false,
                message: format!("Laya loader task panicked: {err}"),
            })?
            .map_err(|err| HarnessError::Provider {
                retryable: false,
                message: format!("failed to load local Laya checkpoint: {err}"),
            })?;

        let arc = Arc::new(agent);
        *guard = Some(LoadedLocalModel {
            dir: target_dir,
            label: label.clone(),
            agent: Arc::clone(&arc),
        });
        tracing::info!(
            event = "laya_local_ready",
            model = %label,
            "embedded Laya System 1 engine ready"
        );
        Ok((label, arc))
    }

    pub async fn warmup(&self, cfg: &LayaTriageConfig) -> Result<String, HarnessError> {
        let (label, _) = self.ensure_loaded(cfg).await?;
        Ok(label)
    }

    pub async fn evaluate(
        &self,
        cfg: &LayaTriageConfig,
        input: &LayaTriageInput<'_>,
    ) -> Result<LayaTriageVerdict, HarnessError> {
        let (label, agent) = self.ensure_loaded(cfg).await?;
        let started = Instant::now();
        let state = build_triage_state(input);
        let questions = build_local_questions(input.subject);
        let threshold = cfg.threshold;

        let answers = tokio::task::spawn_blocking(move || agent.system_one(&state, &questions))
            .await
            .map_err(|err| HarnessError::Provider {
                retryable: false,
                message: format!("Laya inference task failed: {err}"),
            })?
            .map_err(|err| HarnessError::Provider {
                retryable: false,
                message: format!("Laya local inference error: {err}"),
            })?;

        let mut site_category = "unknown".to_owned();
        let mut choice_conf: Option<f64> = None;
        let mut benign_prob: Option<f64> = None;

        for (qid, ans) in answers {
            if qid == "site_category" {
                if let Answer::Choice {
                    choice,
                    probabilities,
                    confidence,
                    ..
                } = ans
                {
                    site_category = choice;
                    choice_conf = Some(f64::from(confidence));
                    for (label, prob) in probabilities {
                        if label == "benign_routine" {
                            benign_prob = Some(f64::from(prob).clamp(0.0, 1.0));
                        }
                    }
                }
            }
        }

        let scan_probability = benign_prob
            .map(|p_benign| (1.0 - p_benign).clamp(0.0, 1.0))
            .ok_or_else(|| {
                HarnessError::SchemaViolation(
                    "local Laya inference did not return site_category probabilities".to_owned(),
                )
            })?;
        let confidence = choice_conf
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| (scan_probability - 0.5).abs() * 2.0)
            .clamp(0.0, 1.0);
        let should_scan = scan_probability >= threshold || site_category != "benign_routine";

        Ok(LayaTriageVerdict {
            should_scan,
            scan_probability,
            site_category,
            confidence,
            model: Some(label),
            latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
        })
    }

    pub async fn test_connection(&self, cfg: &LayaTriageConfig) -> TestLayaResponse {
        let started = Instant::now();
        let probe = LayaTriageInput {
            subject: LayaSubject::WebPage,
            url: "https://example.com/docs/getting-started",
            host: "example.com",
            window_title: Some("Getting Started Documentation"),
            browser_name: Some("Brave"),
            page_excerpt: None,
        };
        match self.evaluate(cfg, &probe).await {
            Ok(verdict) => TestLayaResponse {
                ok: true,
                model: verdict.model,
                latency_ms: verdict.latency_ms,
                message: format!(
                    "Embedded Laya local inference OK (risk_prob={:.2}, category={})",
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

async fn download_checkpoint(hf_repo: &str, target_dir: &Path) -> Result<(), HarnessError> {
    if env::var_os("LAYA_OFFLINE").is_some() {
        return Err(HarnessError::Config(format!(
            "local Laya checkpoint missing in '{}' and LAYA_OFFLINE is set",
            target_dir.display()
        )));
    }

    tokio::fs::create_dir_all(target_dir)
        .await
        .map_err(|err| HarnessError::Provider {
            retryable: false,
            message: format!(
                "failed to create Laya cache dir '{}': {err}",
                target_dir.display()
            ),
        })?;

    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent("VergilLayaDownloader/0.1")
        .build()
        .map_err(|err| HarnessError::Config(format!("failed to build downloader client: {err}")))?;

    for rel in CHECKPOINT_FILES {
        let dest = target_dir.join(rel);
        if dest.is_file() {
            continue;
        }
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|err| HarnessError::Provider {
                    retryable: false,
                    message: format!("failed to create '{}': {err}", parent.display()),
                })?;
        }
        let part = dest.with_extension(match dest.extension() {
            Some(ext) => format!("{}.part", ext.to_string_lossy()),
            None => "part".to_owned(),
        });
        let url = format!("https://huggingface.co/{hf_repo}/resolve/main/{rel}");
        tracing::info!(
            event = "laya_checkpoint_downloading",
            repo = %hf_repo,
            file = %rel,
            "downloading Laya checkpoint file"
        );

        let mut resp = client
            .get(&url)
            .send()
            .await
            .map_err(|err| HarnessError::Provider {
                retryable: true,
                message: format!("failed to download {url}: {err}"),
            })?;
        if !resp.status().is_success() {
            return Err(HarnessError::Provider {
                retryable: resp.status().is_server_error(),
                message: format!(
                    "Hugging Face returned HTTP {} for {url}",
                    resp.status().as_u16()
                ),
            });
        }
        let expected_len = resp.content_length();
        let mut file =
            tokio::fs::File::create(&part)
                .await
                .map_err(|err| HarnessError::Provider {
                    retryable: false,
                    message: format!("failed to create '{}': {err}", part.display()),
                })?;
        let mut written: u64 = 0;
        while let Some(chunk) = resp.chunk().await.map_err(|err| HarnessError::Provider {
            retryable: true,
            message: format!("failed while streaming {url}: {err}"),
        })? {
            file.write_all(&chunk)
                .await
                .map_err(|err| HarnessError::Provider {
                    retryable: false,
                    message: format!("failed writing '{}': {err}", part.display()),
                })?;
            written = written.saturating_add(chunk.len() as u64);
        }
        file.flush().await.map_err(|err| HarnessError::Provider {
            retryable: false,
            message: format!("failed flushing '{}': {err}", part.display()),
        })?;
        drop(file);

        if let Some(expected) = expected_len {
            if written != expected {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(HarnessError::Provider {
                    retryable: true,
                    message: format!(
                        "incomplete download for {rel}: got {written} bytes, expected {expected}"
                    ),
                });
            }
        }
        tokio::fs::rename(&part, &dest)
            .await
            .map_err(|err| HarnessError::Provider {
                retryable: false,
                message: format!(
                    "failed renaming checkpoint file '{}': {err}",
                    dest.display()
                ),
            })?;
        tracing::info!(
            event = "laya_checkpoint_file_ready",
            file = %rel,
            bytes = written,
            "downloaded Laya checkpoint file"
        );
    }

    Ok(())
}

fn build_triage_state(input: &LayaTriageInput<'_>) -> Value {
    if input.subject == LayaSubject::ChatMessage {
        let mut lines = Vec::new();
        if let Some(app) = input.browser_name.map(str::trim).filter(|s| !s.is_empty()) {
            lines.push(format!("Chat app: {app}"));
        }
        let text = input.page_excerpt.map(str::trim).unwrap_or_default();
        lines.push(format!("Message: {}", redact_sensitive_text(text)));
        return Value::String(lines.join("\n"));
    }
    let mut lines = vec![
        format!("URL: {}", redact_sensitive_text(input.url)),
        format!("Domain: {}", input.host),
    ];
    if let Some(title) = input.window_title.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("Title: {}", redact_sensitive_text(title)));
    }
    if let Some(excerpt) = input.page_excerpt.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("Content: {}", redact_sensitive_text(excerpt)));
    }
    Value::String(lines.join("\n"))
}

fn build_local_questions(subject: LayaSubject) -> Vec<(String, Question)> {
    if subject == LayaSubject::ChatMessage {
        return build_local_chat_questions();
    }
    vec![(
        "site_category".to_owned(),
        Question {
            qtype: QType::Choice,
            instructions: "What kind of webpage is this?".to_owned(),
            choice_criteria: vec![
                (
                    "benign_routine".to_owned(),
                    Some("Legitimate news reporting, blog post, recipe, technical documentation, wiki, education, or clean video and entertainment without betting or illegal offers".to_owned()),
                ),
                (
                    "sensitive_financial".to_owned(),
                    Some("Login page, online banking, e-wallet, payment checkout, tax portal, or government account".to_owned()),
                ),
                (
                    "scam_or_phishing".to_owned(),
                    Some("Prize giveaway, urgent account suspension warning, OTP or card verification request, urgent money transfer, online gambling, betting, casino, or aggressive gambling popup ads; fake diploma, forged ID, or illegal document services; illegal activity guides; or fraudulent investment and loan schemes".to_owned()),
                ),
            ],
            score_criteria: Vec::new(),
            noul_true: None,
            noul_false: None,
        },
    )]
}

/// Laya question for copied chat text. The category names match the webpage question so the
/// verdict logic (`benign_routine` vs. everything else) is shared.
fn build_local_chat_questions() -> Vec<(String, Question)> {
    vec![(
        "site_category".to_owned(),
        Question {
            qtype: QType::Choice,
            instructions: "What kind of chat message is this?".to_owned(),
            choice_criteria: vec![
                (
                    "benign_routine".to_owned(),
                    Some("Ordinary personal, family, work, or social conversation with no request for money, codes, or credentials".to_owned()),
                ),
                (
                    "sensitive_financial".to_owned(),
                    Some("Talks about bank accounts, payments, transfers, or account details".to_owned()),
                ),
                (
                    "scam_or_phishing".to_owned(),
                    Some("Asks for an OTP, password, or card number; urgent money transfer; prize, refund, or loan offer; impersonates police, a bank, or a government office; or asks to install an app or remote-access tool".to_owned()),
                ),
            ],
            score_criteria: Vec::new(),
            noul_true: None,
            noul_false: None,
        },
    )]
}

fn remote_questions(subject: LayaSubject) -> BTreeMap<String, Value> {
    let (scan_instr, cat_instr, criteria) = match subject {
        LayaSubject::WebPage => (
            "Should a real-time anti-scam scanner inspect this active browser tab? Answer yes if the URL, title, or excerpt suggests banking, e-wallets, login, OTP, payment, checkout, downloads, prizes, refunds, government services, online gambling, betting, gambling popup ads, fake diplomas or forged documents, illegal activity guides, investment or loan scams, or an unfamiliar/suspicious domain; answer no for legitimate news reporting, docs, search, coding, or clean entertainment.",
            "Classify the security triage category of this webpage.",
            json!({
                "benign_routine": "Routine legitimate news reporting, documentation, search, media, or productivity on a regular site without gambling or illegal offers",
                "sensitive_transaction": "Login, banking, e-wallet, payment, OTP verification, or government portal",
                "suspicious_unknown": "Unfamiliar domain, prize/refund claim, urgent verification, download trap, brand impersonation, online gambling/betting, aggressive gambling popups, fake diploma/forged document services, illegal guides, or investment/loan scams"
            }),
        ),
        LayaSubject::ChatMessage => (
            "Should a real-time anti-scam scanner analyse this copied chat message in depth? Answer yes if it mentions OTP or verification codes, passwords, card numbers, bank accounts, money transfers, prizes, refunds, loans, police or government officials, app installs, or remote-access tools; answer no for ordinary conversation.",
            "Classify the security triage category of this chat message.",
            json!({
                "benign_routine": "Ordinary personal, family, work, or social conversation",
                "sensitive_transaction": "Discusses payments, transfers, or account details",
                "suspicious_unknown": "Requests codes or credentials, urgent transfers, prizes or refunds, impersonation, or app/remote-tool installs"
            }),
        ),
    };
    let mut questions = BTreeMap::new();
    questions.insert(
        "needs_scam_scan".to_owned(),
        json!({ "type": "noul", "instructions": scan_instr }),
    );
    questions.insert(
        "site_category".to_owned(),
        json!({ "type": "choice", "instructions": cat_instr, "criteria": criteria }),
    );
    questions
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

/// Optional HTTP client for an external `/v1/systemone` server (`LayaMode::RemoteHttp`).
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
        let state = build_triage_state(input);

        let questions = remote_questions(input.subject);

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
            subject: LayaSubject::WebPage,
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
