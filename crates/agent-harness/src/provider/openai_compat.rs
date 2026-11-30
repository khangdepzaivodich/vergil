use crate::config::{OpenAiCompatConfig, RetryPolicy, TimeBudgets};
use crate::error::HarnessError;
use crate::guardrails::extract_json_value;
use crate::provider::{LlmJsonResponse, LlmProvider, LlmRequest};
use async_trait::async_trait;
use metrics::{counter, histogram};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Semaphore};

#[derive(Debug)]
struct CircuitState {
    consecutive_failures: u32,
    opened_at: Option<Instant>,
}

pub struct OpenAiCompatibleProvider {
    client: Client,
    config: OpenAiCompatConfig,
    retry: RetryPolicy,
    budgets: TimeBudgets,
    semaphore: Arc<Semaphore>,
    circuit: Mutex<CircuitState>,
    circuit_failure_threshold: u32,
    circuit_cooldown: Duration,
}

impl OpenAiCompatibleProvider {
    pub fn new(
        config: OpenAiCompatConfig,
        retry: RetryPolicy,
        budgets: TimeBudgets,
        max_concurrent_calls: usize,
        circuit_failure_threshold: u32,
        circuit_cooldown: Duration,
    ) -> Result<Self, HarnessError> {
        let client = Client::builder()
            .pool_idle_timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|err| HarnessError::Config(format!("failed to build HTTP client: {err}")))?;

        Ok(Self {
            client,
            config,
            retry,
            budgets,
            semaphore: Arc::new(Semaphore::new(max_concurrent_calls.max(1))),
            circuit: Mutex::new(CircuitState {
                consecutive_failures: 0,
                opened_at: None,
            }),
            circuit_failure_threshold: circuit_failure_threshold.max(1),
            circuit_cooldown,
        })
    }

    fn is_bedrock_converse(&self) -> bool {
        let base = self.config.base_url.trim().trim_end_matches('/');
        base.contains("bedrock-runtime.")
            && !base.contains("/openai")
            && !base.ends_with("/chat/completions")
    }

    fn endpoint_url(&self, model: &str) -> String {
        let base = self.config.base_url.trim().trim_end_matches('/');
        if self.is_bedrock_converse() {
            if base.ends_with("/converse") {
                base.to_owned()
            } else {
                let encoded = encode_bedrock_model_id(model);
                format!("{base}/model/{encoded}/converse")
            }
        } else if base.ends_with("/chat/completions") {
            base.to_owned()
        } else {
            format!("{base}/chat/completions")
        }
    }

    fn build_payload(&self, req: &LlmRequest, model: &str) -> Value {
        if self.is_bedrock_converse() {
            return build_bedrock_converse_payload(req);
        }

        let user_content = if req.images.is_empty() {
            Value::String(req.user_prompt.clone())
        } else {
            let mut parts = Vec::with_capacity(req.images.len() + 1);
            parts.push(json!({
                "type": "text",
                "text": req.user_prompt,
            }));
            for img in &req.images {
                parts.push(json!({
                    "type": "image_url",
                    "image_url": {
                        "url": format!("data:{};base64,{}", img.mime_type, img.base64_data),
                    }
                }));
            }
            Value::Array(parts)
        };

        let response_format = match (&req.json_schema, self.config.use_json_schema_format) {
            (Some(schema), true) => json!({
                "type": "json_schema",
                "json_schema": {
                    "name": "vergil_agent_output",
                    "strict": true,
                    "schema": schema,
                }
            }),
            _ => json!({ "type": "json_object" }),
        };

        json!({
            "model": model,
            "temperature": req.temperature,
            "max_tokens": req.max_tokens,
            "response_format": response_format,
            "messages": [
                { "role": "system", "content": req.system_prompt },
                { "role": "user", "content": user_content }
            ]
        })
    }

    async fn check_circuit(&self) -> Result<(), HarnessError> {
        let mut state = self.circuit.lock().await;
        if let Some(opened_at) = state.opened_at {
            if opened_at.elapsed() < self.circuit_cooldown {
                return Err(HarnessError::CircuitOpen);
            }
            state.opened_at = None;
            state.consecutive_failures = 0;
        }
        Ok(())
    }

    async fn record_success(&self) {
        let mut state = self.circuit.lock().await;
        state.consecutive_failures = 0;
        state.opened_at = None;
    }

    async fn record_failure(&self, err: &HarnessError) {
        if !err.is_circuit_failure() {
            return;
        }
        let mut state = self.circuit.lock().await;
        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
        if state.consecutive_failures >= self.circuit_failure_threshold {
            state.opened_at = Some(Instant::now());
            tracing::warn!(
                event = "llm_circuit_opened",
                provider = "openai_compatible",
                failures = state.consecutive_failures,
                "circuit breaker opened after consecutive upstream failures"
            );
        }
    }

    async fn execute_once(
        &self,
        req: &LlmRequest,
        model: &str,
        attempt_timeout: Duration,
    ) -> Result<LlmJsonResponse, HarnessError> {
        let started = Instant::now();
        let url = self.endpoint_url(model);
        let is_converse = self.is_bedrock_converse();
        let payload = self.build_payload(req, model);

        let mut builder = self
            .client
            .post(&url)
            .timeout(attempt_timeout)
            .json(&payload);

        if !self.config.api_key.trim().is_empty() {
            builder = builder.bearer_auth(&self.config.api_key);
        }

        let response = builder.send().await.map_err(|err| {
            if err.is_timeout() {
                HarnessError::Timeout(
                    u64::try_from(attempt_timeout.as_millis()).unwrap_or(u64::MAX),
                )
            } else {
                HarnessError::Provider {
                    retryable: err.is_connect() || err.is_request(),
                    message: format!("HTTP transport error: {err}"),
                }
            }
        })?;

        let status = response.status();
        if status.as_u16() == 429 {
            return Err(HarnessError::RateLimited);
        }
        if status.is_server_error() {
            return Err(HarnessError::Provider {
                retryable: true,
                message: format!("upstream returned HTTP {}", status.as_u16()),
            });
        }
        if !status.is_success() {
            return Err(HarnessError::Provider {
                retryable: false,
                message: format!("upstream rejected request with HTTP {}", status.as_u16()),
            });
        }

        let (raw_text, resp_model) = if is_converse {
            let body: BedrockConverseResponse = response.json().await.map_err(|err| {
                HarnessError::InvalidJson(format!("bedrock converse decode failed: {err}"))
            })?;
            let text = body.into_text().ok_or_else(|| {
                HarnessError::InvalidJson(
                    "bedrock converse response missing output.message.content[].text".to_owned(),
                )
            })?;
            (text, None)
        } else {
            let body: ChatCompletionResponse = response.json().await.map_err(|err| {
                HarnessError::InvalidJson(format!("response decode failed: {err}"))
            })?;
            let text = body
                .choices
                .into_iter()
                .next()
                .and_then(|c| c.message.content.into_text())
                .ok_or_else(|| {
                    HarnessError::InvalidJson(
                        "completion response missing choices[0].message.content".to_owned(),
                    )
                })?;
            (text, body.model)
        };

        let value = extract_json_value(&raw_text)?;
        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);

        Ok(LlmJsonResponse {
            value,
            raw_text,
            model: resp_model.unwrap_or_else(|| model.to_owned()),
            latency_ms,
        })
    }
}

#[async_trait]
impl LlmProvider for OpenAiCompatibleProvider {
    fn name(&self) -> &str {
        "openai_compatible"
    }

    async fn complete_json(&self, req: &LlmRequest) -> Result<LlmJsonResponse, HarnessError> {
        if !self.config.is_configured() {
            return Err(HarnessError::Config(
                "OPENAI_COMPAT_BASE_URL and OPENAI_COMPAT_MODEL must be configured".to_owned(),
            ));
        }

        self.check_circuit().await?;

        let deadline = Instant::now() + req.timeout;
        let _permit = tokio::time::timeout(req.timeout, self.semaphore.acquire())
            .await
            .map_err(|_| {
                HarnessError::Timeout(u64::try_from(req.timeout.as_millis()).unwrap_or(u64::MAX))
            })?
            .map_err(|_| HarnessError::Provider {
                retryable: false,
                message: "concurrency semaphore closed".to_owned(),
            })?;

        let model = if req.use_vision_model || !req.images.is_empty() {
            self.config.vision_or_default_model()
        } else {
            &self.config.model
        };

        let overall_start = Instant::now();
        let max_attempts = usize::from(self.retry.max_retries) + 1;

        for attempt in 1..=max_attempts {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let err = HarnessError::Timeout(
                    u64::try_from(req.timeout.as_millis()).unwrap_or(u64::MAX),
                );
                self.record_failure(&err).await;
                record_llm_metrics(self.name(), "timeout", overall_start.elapsed());
                return Err(err);
            }

            match self.execute_once(req, model, remaining).await {
                Ok(resp) => {
                    self.record_success().await;
                    record_llm_metrics(self.name(), "ok", overall_start.elapsed());
                    return Ok(resp);
                }
                Err(err) => {
                    self.record_failure(&err).await;
                    let remaining_after = deadline.saturating_duration_since(Instant::now());
                    let can_retry = attempt < max_attempts
                        && err.is_retryable()
                        && remaining_after >= self.budgets.min_retry_margin;

                    if can_retry {
                        counter!(
                            "vergil_llm_retries_total",
                            "provider" => self.name().to_owned(),
                            "reason" => err.metric_reason(),
                        )
                        .increment(1);
                        let backoff = self
                            .retry
                            .base_backoff
                            .saturating_mul(u32::try_from(attempt).unwrap_or(1));
                        tokio::time::sleep(backoff.min(remaining_after)).await;
                        continue;
                    }

                    record_llm_metrics(self.name(), err.metric_reason(), overall_start.elapsed());
                    return Err(err);
                }
            }
        }

        Err(HarnessError::Provider {
            retryable: false,
            message: "exhausted provider attempts".to_owned(),
        })
    }
}

fn record_llm_metrics(provider: &str, outcome: &str, duration: Duration) {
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
    .record(duration.as_secs_f64());
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    #[serde(default)]
    content: MessageContent,
}

#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
enum MessageContent {
    Text(String),
    Parts(Vec<ContentPart>),
    #[default]
    Null,
}

impl MessageContent {
    fn into_text(self) -> Option<String> {
        match self {
            Self::Text(s) => Some(s),
            Self::Parts(parts) => {
                let joined: String = parts
                    .into_iter()
                    .filter_map(|p| p.text)
                    .collect::<Vec<_>>()
                    .join("\n");
                if joined.is_empty() {
                    None
                } else {
                    Some(joined)
                }
            }
            Self::Null => None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ContentPart {
    #[serde(default)]
    text: Option<String>,
}

fn encode_bedrock_model_id(model: &str) -> String {
    model.trim().replace(':', "%3A").replace('/', "%2F")
}

fn bedrock_image_format(mime_type: &str) -> &'static str {
    match mime_type.trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => "jpeg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    }
}

fn build_bedrock_converse_payload(req: &LlmRequest) -> Value {
    let mut blocks = Vec::with_capacity(req.images.len() + 1);
    blocks.push(json!({ "text": req.user_prompt }));
    for img in &req.images {
        blocks.push(json!({
            "image": {
                "format": bedrock_image_format(&img.mime_type),
                "source": {
                    "bytes": img.base64_data,
                }
            }
        }));
    }

    json!({
        "system": [{ "text": req.system_prompt }],
        "messages": [
            {
                "role": "user",
                "content": blocks,
            }
        ],
        "inferenceConfig": {
            "temperature": req.temperature,
            "maxTokens": req.max_tokens,
        }
    })
}

#[derive(Debug, Deserialize)]
struct BedrockConverseResponse {
    #[serde(default)]
    output: Option<BedrockConverseOutput>,
}

impl BedrockConverseResponse {
    fn into_text(self) -> Option<String> {
        let parts = self.output?.message?.content;
        let joined: String = parts
            .into_iter()
            .filter_map(|p| p.text)
            .collect::<Vec<_>>()
            .join("\n");
        if joined.is_empty() {
            None
        } else {
            Some(joined)
        }
    }
}

#[derive(Debug, Deserialize)]
struct BedrockConverseOutput {
    #[serde(default)]
    message: Option<BedrockConverseMessage>,
}

#[derive(Debug, Deserialize)]
struct BedrockConverseMessage {
    #[serde(default)]
    content: Vec<ContentPart>,
}

#[cfg(test)]
mod tests {
    use super::{BedrockConverseResponse, OpenAiCompatibleProvider};
    use crate::config::{OpenAiCompatConfig, RetryPolicy, TimeBudgets};
    use crate::provider::{LlmImage, LlmRequest};
    use std::time::Duration;

    #[test]
    fn bedrock_converse_builds_encoded_url_and_multimodal_payload() -> Result<(), String> {
        let provider = OpenAiCompatibleProvider::new(
            OpenAiCompatConfig {
                base_url: "https://bedrock-runtime.ap-southeast-1.amazonaws.com".to_owned(),
                api_key: "bedrock-api-key-test".to_owned(),
                model: "global.anthropic.claude-haiku-4-5-20251001-v1:0".to_owned(),
                vision_model: Some("global.anthropic.claude-haiku-4-5-20251001-v1:0".to_owned()),
                use_json_schema_format: false,
            },
            RetryPolicy::default(),
            TimeBudgets::default(),
            4,
            5,
            Duration::from_secs(15),
        )
        .map_err(|e| e.to_string())?;

        assert!(provider.is_bedrock_converse());
        assert_eq!(
            provider.endpoint_url("global.anthropic.claude-haiku-4-5-20251001-v1:0"),
            "https://bedrock-runtime.ap-southeast-1.amazonaws.com/model/global.anthropic.claude-haiku-4-5-20251001-v1%3A0/converse"
        );

        let mut req = LlmRequest::text_json("sys", "usr", Duration::from_secs(2));
        req.images.push(LlmImage {
            mime_type: "image/jpeg".to_owned(),
            base64_data: "AAAA".to_owned(),
        });
        let payload =
            provider.build_payload(&req, "global.anthropic.claude-haiku-4-5-20251001-v1:0");
        assert_eq!(payload["system"][0]["text"], "sys");
        assert_eq!(payload["messages"][0]["content"][0]["text"], "usr");
        assert_eq!(
            payload["messages"][0]["content"][1]["image"]["format"],
            "jpeg"
        );
        assert_eq!(
            payload["messages"][0]["content"][1]["image"]["source"]["bytes"],
            "AAAA"
        );
        assert!(payload["inferenceConfig"]["maxTokens"].as_u64().is_some());

        let parsed: BedrockConverseResponse = serde_json::from_str(
            r#"{"output":{"message":{"content":[{"text":"{\"ok\":true}"}]}}}"#,
        )
        .map_err(|e| e.to_string())?;
        assert_eq!(parsed.into_text().as_deref(), Some("{\"ok\":true}"));
        Ok(())
    }
}
