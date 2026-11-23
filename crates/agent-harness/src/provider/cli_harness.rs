use crate::error::HarnessError;
use crate::guardrails::extract_json_value;
use crate::provider::{LlmJsonResponse, LlmProvider, LlmRequest};
use async_trait::async_trait;
use metrics::{counter, histogram};
use std::path::Path;
use std::process::Stdio;
use std::time::Instant;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const DEFAULT_ALLOWED_BINARIES: &[&str] = &["claude", "codex", "antigravity"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliHarnessKind {
    Claude,
    Codex,
    Antigravity,
}

impl CliHarnessKind {
    #[must_use]
    pub const fn provider_name(self) -> &'static str {
        match self {
            Self::Claude => "cli_claude",
            Self::Codex => "cli_codex",
            Self::Antigravity => "cli_antigravity",
        }
    }

    #[must_use]
    pub fn default_args(self) -> Vec<String> {
        match self {
            Self::Claude => vec![
                "--print".to_owned(),
                "--output-format".to_owned(),
                "text".to_owned(),
            ],
            Self::Codex => vec!["exec".to_owned(), "-".to_owned()],
            Self::Antigravity => vec!["--print".to_owned()],
        }
    }
}

/// Safe subprocess adapter for external agent harnesses (`claude`, `codex`, `antigravity`).
/// Executes directly via OS argument arrays (`kill_on_drop(true)`), never through a shell.
/// Note: CLI startup latency may exceed the `< 4s` real-time desktop SLA; use `openai_compatible`
/// for real-time production traffic and CLI harnesses for evaluation or fallback workflows.
pub struct CliHarnessProvider {
    provider_name: String,
    binary: String,
    args: Vec<String>,
}

impl CliHarnessProvider {
    pub fn new(kind: CliHarnessKind, binary: impl Into<String>) -> Result<Self, HarnessError> {
        Self::with_custom_allowlist(
            kind.provider_name(),
            binary,
            kind.default_args(),
            DEFAULT_ALLOWED_BINARIES,
        )
    }

    pub fn with_custom_allowlist(
        provider_name: impl Into<String>,
        binary: impl Into<String>,
        args: Vec<String>,
        allowed_basenames: &[&str],
    ) -> Result<Self, HarnessError> {
        let bin = binary.into().trim().to_owned();
        validate_allowed_binary(&bin, allowed_basenames)?;
        Ok(Self {
            provider_name: provider_name.into(),
            binary: bin,
            args,
        })
    }
}

fn validate_allowed_binary(binary: &str, allowed_basenames: &[&str]) -> Result<(), HarnessError> {
    if binary.is_empty() || binary.contains(['\0', '\n', '\r', '|', ';', '&', '`', '$', '>', '<']) {
        return Err(HarnessError::DisallowedCliBinary(binary.to_owned()));
    }
    let stem = Path::new(binary)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let normalized = stem
        .strip_suffix(".exe")
        .or_else(|| stem.strip_suffix(".cmd"))
        .or_else(|| stem.strip_suffix(".bat"))
        .unwrap_or(&stem);

    if allowed_basenames
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(normalized))
    {
        Ok(())
    } else {
        Err(HarnessError::DisallowedCliBinary(binary.to_owned()))
    }
}

#[async_trait]
impl LlmProvider for CliHarnessProvider {
    fn name(&self) -> &str {
        &self.provider_name
    }

    async fn complete_json(&self, req: &LlmRequest) -> Result<LlmJsonResponse, HarnessError> {
        if !req.images.is_empty() {
            return Err(HarnessError::Provider {
                retryable: false,
                message: "CLI harness provider does not support raw base64 image attachments"
                    .to_owned(),
            });
        }

        let started = Instant::now();
        let mut cmd = Command::new(&self.binary);
        cmd.args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|err| HarnessError::Provider {
            retryable: false,
            message: format!("failed to spawn CLI harness '{}': {err}", self.binary),
        })?;

        let combined_prompt = format!(
            "SYSTEM INSTRUCTIONS (STRICT JSON OBJECT ONLY):\n{}\n\nUSER INPUT:\n{}\n",
            req.system_prompt, req.user_prompt
        );

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(combined_prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }

        let output = match tokio::time::timeout(req.timeout, child.wait_with_output()).await {
            Ok(Ok(out)) => out,
            Ok(Err(err)) => {
                record_cli_metrics(&self.provider_name, "io_error", started);
                return Err(HarnessError::Provider {
                    retryable: false,
                    message: format!("CLI harness execution failed: {err}"),
                });
            }
            Err(_) => {
                record_cli_metrics(&self.provider_name, "timeout", started);
                return Err(HarnessError::Timeout(
                    u64::try_from(req.timeout.as_millis()).unwrap_or(u64::MAX),
                ));
            }
        };

        if !output.status.success() {
            record_cli_metrics(&self.provider_name, "exit_error", started);
            return Err(HarnessError::Provider {
                retryable: false,
                message: format!("CLI harness exited with status {:?}", output.status.code()),
            });
        }

        let raw_text = String::from_utf8_lossy(&output.stdout).into_owned();
        let value = match extract_json_value(&raw_text) {
            Ok(v) => v,
            Err(err) => {
                record_cli_metrics(&self.provider_name, err.metric_reason(), started);
                return Err(err);
            }
        };

        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
        record_cli_metrics(&self.provider_name, "ok", started);

        Ok(LlmJsonResponse {
            value,
            raw_text,
            model: self.provider_name.clone(),
            latency_ms,
        })
    }
}

fn record_cli_metrics(provider: &str, outcome: &str, started: Instant) {
    counter!(
        "vergil_llm_requests_total",
        "provider" => provider.to_owned(),
        "outcome" => outcome.to_owned(),
    )
    .increment(1);
    histogram!(
        "vergil_llm_duration_seconds",
        "provider" => provider.to_owned(),
        "outcome" => outcome.to_owned(),
    )
    .record(started.elapsed().as_secs_f64());
}
