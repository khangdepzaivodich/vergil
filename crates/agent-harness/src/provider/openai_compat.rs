use crate::config::{OpenAiCompatConfig, RetryPolicy, TimeBudgets};
use crate::error::HarnessError;
use crate::guardrails::extract_json_value;
use crate::provider::{LlmJsonResponse, LlmProvider, LlmRequest};
use async_trait::async_trait;
use metrics::{counter, histogram};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{json, Value};
use shared_contract::{ApiFormatDto, ListProviderModelsResponse, ProviderModelOption};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Semaphore};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApiProtocol {
    OpenAiChat,
    OpenAiResponses,
    AnthropicMessages,
    GoogleGemini,
    BedrockConverse,
    AzureOpenAi,
}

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
            .connect_timeout(Duration::from_secs(5))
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

    fn detect_protocol(&self) -> ApiProtocol {
        detect_protocol_for(&self.config.base_url, self.config.api_format)
    }

    #[cfg(test)]
    fn is_bedrock_converse(&self) -> bool {
        self.detect_protocol() == ApiProtocol::BedrockConverse
    }

    fn endpoint_url(&self, model: &str) -> String {
        let (path_only, query) = split_url_query(&self.config.base_url);
        let lower = path_only.to_ascii_lowercase();
        match self.detect_protocol() {
            ApiProtocol::BedrockConverse => {
                let endpoint = if lower.ends_with("/converse") {
                    path_only.to_owned()
                } else {
                    let encoded = encode_model_segment(model);
                    format!("{path_only}/model/{encoded}/converse")
                };
                attach_query(endpoint, query)
            }
            ApiProtocol::GoogleGemini => {
                if lower.contains(":generatecontent") {
                    return attach_query(path_only.to_owned(), query);
                }
                let clean_model = model.trim().trim_start_matches("models/");
                let encoded = encode_model_segment(clean_model);
                let endpoint = if lower.ends_with("/v1beta") || lower.ends_with("/v1") {
                    format!("{path_only}/models/{encoded}:generateContent")
                } else if lower.ends_with("/models") {
                    format!("{path_only}/{encoded}:generateContent")
                } else {
                    format!("{path_only}/v1beta/models/{encoded}:generateContent")
                };
                attach_query(endpoint, query)
            }
            ApiProtocol::AnthropicMessages => {
                let endpoint = if lower.ends_with("/messages") {
                    path_only.to_owned()
                } else if lower.ends_with("/v1") {
                    format!("{path_only}/messages")
                } else {
                    format!("{path_only}/v1/messages")
                };
                attach_query(endpoint, query)
            }
            ApiProtocol::OpenAiResponses => attach_query(path_only.to_owned(), query),
            ApiProtocol::AzureOpenAi => {
                let endpoint = if lower.ends_with("/chat/completions") {
                    path_only.to_owned()
                } else if lower.contains("/deployments/")
                    || lower.ends_with("/openai/v1")
                    || lower.ends_with("/v1")
                {
                    format!("{path_only}/chat/completions")
                } else {
                    let encoded = encode_model_segment(model);
                    format!("{path_only}/openai/deployments/{encoded}/chat/completions")
                };
                let effective_query = query.or_else(|| {
                    if lower.ends_with("/openai/v1") || lower.ends_with("/v1") {
                        None
                    } else {
                        Some("api-version=2024-10-21")
                    }
                });
                attach_query(endpoint, effective_query)
            }
            ApiProtocol::OpenAiChat => {
                let endpoint = if lower.ends_with("/chat/completions")
                    || lower.ends_with("/api/chat")
                    || lower.ends_with("/api/generate")
                {
                    path_only.to_owned()
                } else {
                    format!("{path_only}/chat/completions")
                };
                attach_query(endpoint, query)
            }
        }
    }

    fn build_payload(&self, req: &LlmRequest, model: &str) -> Value {
        match self.detect_protocol() {
            ApiProtocol::BedrockConverse => build_bedrock_converse_payload(req),
            ApiProtocol::AnthropicMessages => build_anthropic_messages_payload(req, model),
            ApiProtocol::GoogleGemini => build_gemini_generate_payload(req),
            ApiProtocol::OpenAiResponses => build_openai_responses_payload(req, model),
            ApiProtocol::OpenAiChat | ApiProtocol::AzureOpenAi => {
                build_openai_chat_payload(req, model, self.config.use_json_schema_format)
            }
        }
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

    async fn send_http_payload(
        &self,
        protocol: ApiProtocol,
        url: &str,
        payload: &Value,
        timeout: Duration,
    ) -> Result<(StatusCode, String), HarnessError> {
        let builder = self.client.post(url).timeout(timeout).json(payload);
        let builder = apply_auth_headers(builder, protocol, &self.config.api_key, url);
        let response = builder.send().await.map_err(|err| {
            if err.is_timeout() {
                HarnessError::Timeout(u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX))
            } else {
                HarnessError::Provider {
                    retryable: err.is_connect() || err.is_request(),
                    message: format!("HTTP transport error: {err}"),
                }
            }
        })?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        Ok((status, body))
    }

    async fn execute_once(
        &self,
        req: &LlmRequest,
        model: &str,
        attempt_timeout: Duration,
    ) -> Result<LlmJsonResponse, HarnessError> {
        let started = Instant::now();
        let protocol = self.detect_protocol();
        let url = self.endpoint_url(model);
        let payload = self.build_payload(req, model);

        let (mut status, mut body_text) = self
            .send_http_payload(protocol, &url, &payload, attempt_timeout)
            .await?;

        if matches!(status.as_u16(), 400 | 422) {
            if let Some(fallback_payload) =
                build_compat_fallback_payload(protocol, &payload, &body_text)
            {
                let remaining = attempt_timeout.saturating_sub(started.elapsed());
                if remaining >= Duration::from_millis(100) {
                    let (retry_status, retry_body) = self
                        .send_http_payload(protocol, &url, &fallback_payload, remaining)
                        .await?;
                    status = retry_status;
                    body_text = retry_body;
                }
            }
        }

        if status.as_u16() == 429 {
            return Err(HarnessError::RateLimited);
        }
        if status.is_server_error() {
            return Err(HarnessError::Provider {
                retryable: true,
                message: format_upstream_error(status.as_u16(), &body_text),
            });
        }
        if !status.is_success() {
            return Err(HarnessError::Provider {
                retryable: false,
                message: format_upstream_error(status.as_u16(), &body_text),
            });
        }

        let extracted = extract_universal_response(protocol, model, &body_text)?;
        let resp_model = extracted.model.unwrap_or_else(|| model.to_owned());
        let stop_reason = extracted.stop_reason;

        let (value, raw_text) = match extracted.content {
            ExtractedContent::DirectJson(val) => {
                let serialized = val.to_string();
                (val, serialized)
            }
            ExtractedContent::Text(raw) => match extract_json_value(&raw) {
                Ok(v) => (v, raw),
                Err(err) => {
                    let redacted = shared_contract::redact_sensitive_text(&raw);
                    let preview: String = redacted.chars().take(160).collect();
                    tracing::warn!(
                        event = "llm_invalid_json_output",
                        model = model,
                        protocol = ?protocol,
                        stop_reason = ?stop_reason,
                        raw_len = raw.chars().count(),
                        redacted_preview = %preview,
                        error = %err,
                        "model output did not contain a valid JSON object"
                    );
                    if stop_reason.as_deref() == Some("max_tokens") {
                        return Err(HarnessError::InvalidJson(
                            "model output truncated at max_tokens before closing JSON".to_owned(),
                        ));
                    }
                    return Err(err);
                }
            },
        };

        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
        Ok(LlmJsonResponse {
            value,
            raw_text,
            model: resp_model,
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

fn detect_protocol_for(base_url: &str, api_format: ApiFormatDto) -> ApiProtocol {
    match api_format {
        ApiFormatDto::OpenaiChat => return ApiProtocol::OpenAiChat,
        ApiFormatDto::OpenaiResponses => return ApiProtocol::OpenAiResponses,
        ApiFormatDto::AnthropicMessages => return ApiProtocol::AnthropicMessages,
        ApiFormatDto::GoogleGemini => return ApiProtocol::GoogleGemini,
        ApiFormatDto::AzureOpenai => return ApiProtocol::AzureOpenAi,
        ApiFormatDto::BedrockConverse => return ApiProtocol::BedrockConverse,
        ApiFormatDto::Auto => {}
    }

    let (path_only, _) = split_url_query(base_url);
    let lower = path_only.to_ascii_lowercase();
    let has_openai_compat_path = lower.contains("/openai") || lower.ends_with("/chat/completions");

    if (lower.contains("bedrock-runtime.") && !has_openai_compat_path)
        || lower.ends_with("/converse")
    {
        ApiProtocol::BedrockConverse
    } else if (lower.contains("generativelanguage.googleapis.com") && !has_openai_compat_path)
        || lower.contains(":generatecontent")
    {
        ApiProtocol::GoogleGemini
    } else if (lower.contains("anthropic.com") && !has_openai_compat_path)
        || lower.ends_with("/messages")
    {
        ApiProtocol::AnthropicMessages
    } else if lower.ends_with("/responses") {
        ApiProtocol::OpenAiResponses
    } else if lower.contains(".openai.azure.com") || lower.contains(".cognitiveservices.azure.com")
    {
        ApiProtocol::AzureOpenAi
    } else {
        ApiProtocol::OpenAiChat
    }
}

const fn protocol_label(protocol: ApiProtocol) -> &'static str {
    match protocol {
        ApiProtocol::OpenAiChat => "OpenAI-Compatible JSON",
        ApiProtocol::OpenAiResponses => "OpenAI Responses",
        ApiProtocol::AnthropicMessages => "Anthropic Messages",
        ApiProtocol::GoogleGemini => "Google Gemini Native",
        ApiProtocol::AzureOpenAi => "Azure OpenAI",
        ApiProtocol::BedrockConverse => "Amazon Bedrock",
    }
}

fn split_url_query(raw: &str) -> (&str, Option<&str>) {
    let trimmed = raw.trim();
    match trimmed.split_once('?') {
        Some((path, query)) => (path.trim_end_matches('/'), Some(query)),
        None => (trimmed.trim_end_matches('/'), None),
    }
}

fn attach_query(url: String, query: Option<&str>) -> String {
    match query.map(str::trim).filter(|q| !q.is_empty()) {
        Some(q) => format!("{url}?{q}"),
        None => url,
    }
}

fn encode_model_segment(model: &str) -> String {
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

fn apply_auth_headers(
    mut builder: RequestBuilder,
    protocol: ApiProtocol,
    api_key: &str,
    url: &str,
) -> RequestBuilder {
    let key = api_key.trim();
    match protocol {
        ApiProtocol::AnthropicMessages => {
            builder = builder.header("anthropic-version", "2023-06-01");
            if !key.is_empty() {
                builder = builder.header("x-api-key", key);
            }
            builder
        }
        ApiProtocol::GoogleGemini => {
            if !key.is_empty() && !url.to_ascii_lowercase().contains("key=") {
                builder = builder.header("x-goog-api-key", key);
            }
            builder
        }
        ApiProtocol::AzureOpenAi => {
            if !key.is_empty() {
                builder = builder.header("api-key", key);
            }
            builder
        }
        ApiProtocol::BedrockConverse | ApiProtocol::OpenAiChat | ApiProtocol::OpenAiResponses => {
            if !key.is_empty() {
                builder = builder.bearer_auth(key);
            }
            builder
        }
    }
}

fn build_openai_chat_payload(req: &LlmRequest, model: &str, use_json_schema_format: bool) -> Value {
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

    let response_format = match (&req.json_schema, use_json_schema_format) {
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

fn build_openai_responses_payload(req: &LlmRequest, model: &str) -> Value {
    let mut items = Vec::with_capacity(req.images.len() + 1);
    items.push(json!({
        "type": "input_text",
        "text": req.user_prompt,
    }));
    for img in &req.images {
        items.push(json!({
            "type": "input_image",
            "image_url": format!("data:{};base64,{}", img.mime_type, img.base64_data),
        }));
    }

    json!({
        "model": model,
        "instructions": req.system_prompt,
        "max_output_tokens": req.max_tokens,
        "input": [{
            "role": "user",
            "content": items,
        }]
    })
}

fn build_anthropic_messages_payload(req: &LlmRequest, model: &str) -> Value {
    let mut blocks = Vec::with_capacity(req.images.len() + 1);
    blocks.push(json!({
        "type": "text",
        "text": req.user_prompt,
    }));
    for img in &req.images {
        blocks.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.mime_type,
                "data": img.base64_data,
            }
        }));
    }

    json!({
        "model": model,
        "max_tokens": req.max_tokens,
        "temperature": req.temperature,
        "system": req.system_prompt,
        "messages": [{
            "role": "user",
            "content": blocks,
        }]
    })
}

fn build_gemini_generate_payload(req: &LlmRequest) -> Value {
    let mut parts = Vec::with_capacity(req.images.len() + 1);
    parts.push(json!({ "text": req.user_prompt }));
    for img in &req.images {
        parts.push(json!({
            "inlineData": {
                "mimeType": img.mime_type,
                "data": img.base64_data,
            }
        }));
    }

    json!({
        "systemInstruction": {
            "parts": [{ "text": req.system_prompt }]
        },
        "contents": [{
            "role": "user",
            "parts": parts,
        }],
        "generationConfig": {
            "temperature": req.temperature,
            "maxOutputTokens": req.max_tokens,
            "responseMimeType": "application/json",
        }
    })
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
            },
            {
                "role": "assistant",
                "content": [{ "text": "{" }],
            }
        ],
        "inferenceConfig": {
            "temperature": req.temperature,
            "maxTokens": req.max_tokens,
        }
    })
}

fn build_compat_fallback_payload(
    protocol: ApiProtocol,
    payload: &Value,
    error_body: &str,
) -> Option<Value> {
    let lower = error_body.to_ascii_lowercase();
    let mut adjusted = payload.clone();
    match protocol {
        ApiProtocol::OpenAiChat | ApiProtocol::AzureOpenAi => {
            let obj = adjusted.as_object_mut()?;
            obj.remove("response_format");
            if lower.contains("max_completion_tokens") {
                if let Some(max_tok) = obj.remove("max_tokens") {
                    obj.insert("max_completion_tokens".to_owned(), max_tok);
                }
            }
            if lower.contains("temperature") {
                obj.remove("temperature");
            }
            if lower.contains("system")
                && (lower.contains("unsupported") || lower.contains("not allowed"))
            {
                merge_system_into_user_message(obj);
            }
        }
        ApiProtocol::GoogleGemini => {
            if lower.contains("responsemimetype")
                || lower.contains("mime")
                || lower.contains("json")
            {
                if let Some(gen_cfg) = adjusted
                    .get_mut("generationConfig")
                    .and_then(Value::as_object_mut)
                {
                    gen_cfg.remove("responseMimeType");
                }
            }
        }
        ApiProtocol::AnthropicMessages => {
            if lower.contains("temperature") {
                if let Some(obj) = adjusted.as_object_mut() {
                    obj.remove("temperature");
                }
            }
        }
        ApiProtocol::BedrockConverse | ApiProtocol::OpenAiResponses => {}
    }

    if adjusted == *payload {
        None
    } else {
        Some(adjusted)
    }
}

fn merge_system_into_user_message(obj: &mut serde_json::Map<String, Value>) {
    let Some(messages) = obj.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    if messages.len() < 2 {
        return;
    }
    let sys_text = messages[0]
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if sys_text.is_empty() {
        return;
    }
    match messages[1].get_mut("content") {
        Some(Value::String(user_str)) => {
            *user_str = format!("{sys_text}\n\n{user_str}");
        }
        Some(Value::Array(parts)) => {
            parts.insert(
                0,
                json!({ "type": "text", "text": format!("{sys_text}\n\n") }),
            );
        }
        _ => {}
    }
    messages.remove(0);
}

fn format_upstream_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|val| {
            val.pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| val.get("message").and_then(Value::as_str))
                .or_else(|| val.get("detail").and_then(Value::as_str))
                .or_else(|| val.get("error").and_then(Value::as_str))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.trim().to_owned());

    let scrubbed = shared_contract::redact_sensitive_text(&detail);
    let compact: String = scrubbed.split_whitespace().collect::<Vec<_>>().join(" ");
    let snippet: String = compact.chars().take(180).collect();
    if snippet.is_empty() {
        format!("upstream returned HTTP {status}")
    } else {
        format!("upstream HTTP {status}: {snippet}")
    }
}

enum ExtractedContent {
    Text(String),
    DirectJson(Value),
}

struct ExtractedProviderResponse {
    content: ExtractedContent,
    model: Option<String>,
    stop_reason: Option<String>,
}

fn extract_universal_response(
    protocol: ApiProtocol,
    model: &str,
    body_text: &str,
) -> Result<ExtractedProviderResponse, HarnessError> {
    let Ok(val) = serde_json::from_str::<Value>(body_text) else {
        let trimmed = body_text.trim();
        if trimmed.is_empty() {
            return Err(HarnessError::InvalidJson(
                "provider returned empty response".to_owned(),
            ));
        }
        return Ok(ExtractedProviderResponse {
            content: ExtractedContent::Text(trimmed.to_owned()),
            model: None,
            stop_reason: None,
        });
    };

    let resp_model = val
        .get("model")
        .or_else(|| val.get("modelVersion"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let stop_reason = check_stop_and_safety(&val, protocol, model)?;

    if let Some(text) = extract_bedrock_text(&val) {
        let normalized = if protocol == ApiProtocol::BedrockConverse {
            restore_bedrock_prefill_json(text)
        } else {
            text
        };
        return Ok(ExtractedProviderResponse {
            content: ExtractedContent::Text(normalized),
            model: resp_model,
            stop_reason,
        });
    }

    if let Some(text) = extract_openai_chat_text(&val)
        .or_else(|| extract_openai_responses_text(&val))
        .or_else(|| extract_anthropic_text(&val))
        .or_else(|| extract_gemini_text(&val))
        .or_else(|| extract_generic_text(&val))
    {
        return Ok(ExtractedProviderResponse {
            content: ExtractedContent::Text(text),
            model: resp_model,
            stop_reason,
        });
    }

    if val.is_object() {
        return Ok(ExtractedProviderResponse {
            content: ExtractedContent::DirectJson(val),
            model: resp_model,
            stop_reason,
        });
    }

    Err(HarnessError::InvalidJson(
        "response did not contain extractable content or JSON object".to_owned(),
    ))
}

fn check_stop_and_safety(
    val: &Value,
    _protocol: ApiProtocol,
    model: &str,
) -> Result<Option<String>, HarnessError> {
    if let Some(reason) = val.get("stopReason").and_then(Value::as_str) {
        if matches!(reason, "content_filtered" | "guardrail_intervened") {
            tracing::warn!(
                event = "llm_content_filtered",
                model = model,
                stop_reason = %reason,
                "bedrock blocked model output via content filter"
            );
            return Err(HarnessError::Provider {
                retryable: false,
                message: format!("bedrock content_filtered (stopReason={reason})"),
            });
        }
        return Ok(Some(reason.to_owned()));
    }

    if let Some(reason) = val
        .pointer("/candidates/0/finishReason")
        .and_then(Value::as_str)
    {
        if matches!(
            reason,
            "SAFETY" | "PROHIBITED_CONTENT" | "RECITATION" | "BLOCKLIST"
        ) {
            return Err(HarnessError::Provider {
                retryable: false,
                message: format!("gemini blocked model output (finishReason={reason})"),
            });
        }
        if reason == "MAX_TOKENS" {
            return Ok(Some("max_tokens".to_owned()));
        }
        return Ok(Some(reason.to_owned()));
    }

    if let Some(reason) = val
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str)
    {
        if reason == "content_filter" {
            return Err(HarnessError::Provider {
                retryable: false,
                message: "upstream blocked model output via content_filter".to_owned(),
            });
        }
        if reason == "length" {
            return Ok(Some("max_tokens".to_owned()));
        }
        return Ok(Some(reason.to_owned()));
    }

    if let Some(reason) = val.get("stop_reason").and_then(Value::as_str) {
        return Ok(Some(reason.to_owned()));
    }

    Ok(None)
}

fn join_text_parts(parts: &[Value]) -> Option<String> {
    let joined: String = parts
        .iter()
        .filter_map(|p| {
            p.get("text")
                .or_else(|| p.get("content"))
                .and_then(Value::as_str)
        })
        .collect::<Vec<_>>()
        .join("\n");
    if joined.trim().is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn extract_bedrock_text(val: &Value) -> Option<String> {
    val.pointer("/output/message/content")
        .and_then(Value::as_array)
        .and_then(|parts| join_text_parts(parts))
}

fn extract_openai_chat_text(val: &Value) -> Option<String> {
    let choice = val.pointer("/choices/0")?;
    if let Some(content) = choice.pointer("/message/content") {
        if let Some(s) = content.as_str().filter(|s| !s.trim().is_empty()) {
            return Some(s.to_owned());
        }
        if let Some(parts) = content.as_array() {
            if let Some(joined) = join_text_parts(parts) {
                return Some(joined);
            }
        }
    }
    if let Some(args) = choice
        .pointer("/message/tool_calls/0/function/arguments")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(args.to_owned());
    }
    if let Some(text) = choice
        .get("text")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(text.to_owned());
    }
    choice
        .pointer("/message/reasoning_content")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn extract_openai_responses_text(val: &Value) -> Option<String> {
    if let Some(s) = val
        .get("output_text")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(s.to_owned());
    }
    let output = val.get("output")?.as_array()?;
    let mut chunks = Vec::new();
    for item in output {
        if let Some(parts) = item.get("content").and_then(Value::as_array) {
            if let Some(text) = join_text_parts(parts) {
                chunks.push(text);
            }
        }
    }
    if chunks.is_empty() {
        None
    } else {
        Some(chunks.join("\n"))
    }
}

fn extract_anthropic_text(val: &Value) -> Option<String> {
    let parts = val.get("content")?.as_array()?;
    let non_thinking: Vec<Value> = parts
        .iter()
        .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
        .cloned()
        .collect();
    if let Some(joined) = join_text_parts(&non_thinking) {
        return Some(joined);
    }
    join_text_parts(parts)
}

fn extract_gemini_text(val: &Value) -> Option<String> {
    let parts = val.pointer("/candidates/0/content/parts")?.as_array()?;
    let non_thought: Vec<Value> = parts
        .iter()
        .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
        .cloned()
        .collect();
    if let Some(joined) = join_text_parts(&non_thought) {
        return Some(joined);
    }
    join_text_parts(parts)
}

fn extract_generic_text(val: &Value) -> Option<String> {
    if let Some(s) = val
        .pointer("/message/content")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(s.to_owned());
    }
    for key in ["text", "response", "result", "output", "content", "answer"] {
        if let Some(s) = val
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            return Some(s.to_owned());
        }
    }
    None
}

fn is_prefilled_json_object(prefilled: &str) -> bool {
    let trimmed = prefilled.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return val.is_object();
    }
    let after_brace = trimmed.strip_prefix('{').map(str::trim_start).unwrap_or("");
    (after_brace.starts_with('"') || after_brace.starts_with('}'))
        && !trimmed.contains("```")
        && extract_json_value(trimmed).is_ok()
}

fn restore_bedrock_prefill_json(text: String) -> String {
    let trimmed = text.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with("```") {
        return text;
    }
    let prefilled = format!("{{{trimmed}");
    if is_prefilled_json_object(&prefilled) {
        return prefilled;
    }
    if extract_json_value(&text).is_ok() {
        return text;
    }
    prefilled
}

fn extract_url_origin(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let scheme_end = trimmed.find("://")?;
    let after_scheme = &trimmed[scheme_end + 3..];
    let path_start = after_scheme.find(['/', '?']).unwrap_or(after_scheme.len());
    Some(&trimmed[..scheme_end + 3 + path_start])
}

fn append_query_param(url: String, query: Option<&str>, extra: &str) -> String {
    let mut base = attach_query(url, query);
    if !base
        .to_ascii_lowercase()
        .contains(&extra.to_ascii_lowercase())
    {
        if base.contains('?') {
            base.push('&');
        } else {
            base.push('?');
        }
        base.push_str(extra);
    }
    base
}

fn strip_known_openai_suffix(path_only: &str) -> &str {
    let lower = path_only.to_ascii_lowercase();
    for suffix in [
        "/chat/completions",
        "/responses",
        "/api/chat",
        "/api/generate",
    ] {
        if lower.ends_with(suffix) {
            return path_only[..path_only.len() - suffix.len()].trim_end_matches('/');
        }
    }
    path_only
}

fn strip_gemini_model_suffix(path_only: &str) -> String {
    let lower = path_only.to_ascii_lowercase();
    if let Some(pos) = lower.find("/models/") {
        return path_only[..pos].trim_end_matches('/').to_owned();
    }
    if let Some(pos) = lower.find(":generatecontent") {
        let before = path_only[..pos].trim_end_matches('/');
        if let Some(mpos) = before.to_ascii_lowercase().rfind("/models") {
            return before[..mpos].trim_end_matches('/').to_owned();
        }
        return before.to_owned();
    }
    path_only.trim_end_matches('/').to_owned()
}

fn build_model_probe_candidates(
    base_url: &str,
    protocol: ApiProtocol,
) -> Vec<(String, ApiProtocol)> {
    let (path_only, query) = split_url_query(base_url);
    let lower = path_only.to_ascii_lowercase();
    let origin = extract_url_origin(base_url).unwrap_or(path_only);
    let mut out = Vec::new();

    match protocol {
        ApiProtocol::GoogleGemini => {
            let root = strip_gemini_model_suffix(path_only);
            let root_lower = root.to_ascii_lowercase();
            let models_url = if root_lower.ends_with("/v1beta") || root_lower.ends_with("/v1") {
                format!("{root}/models")
            } else if root_lower.ends_with("/models") {
                root
            } else {
                format!("{root}/v1beta/models")
            };
            out.push((
                append_query_param(models_url, query, "pageSize=100"),
                ApiProtocol::GoogleGemini,
            ));
        }
        ApiProtocol::AnthropicMessages => {
            let trimmed = if lower.ends_with("/messages") {
                path_only[..path_only.len() - "/messages".len()].trim_end_matches('/')
            } else {
                path_only
            };
            let models_url = if trimmed.to_ascii_lowercase().ends_with("/v1") {
                format!("{trimmed}/models")
            } else {
                format!("{trimmed}/v1/models")
            };
            out.push((
                append_query_param(models_url, query, "limit=100"),
                ApiProtocol::AnthropicMessages,
            ));
        }
        ApiProtocol::AzureOpenAi => {
            let q = query.or(Some("api-version=2024-10-21"));
            out.push((
                attach_query(format!("{origin}/openai/models"), q),
                ApiProtocol::AzureOpenAi,
            ));
            out.push((
                attach_query(format!("{origin}/openai/v1/models"), query),
                ApiProtocol::AzureOpenAi,
            ));
        }
        ApiProtocol::BedrockConverse => {
            if origin.to_ascii_lowercase().contains("bedrock-runtime.") {
                let control_origin = origin.replacen("bedrock-runtime.", "bedrock.", 1);
                out.push((
                    format!("{control_origin}/inference-profiles?maxResults=100"),
                    ApiProtocol::BedrockConverse,
                ));
                out.push((
                    format!("{control_origin}/foundation-models?byOutputModality=TEXT"),
                    ApiProtocol::BedrockConverse,
                ));
            } else {
                let clean = strip_known_openai_suffix(path_only);
                out.push((
                    attach_query(format!("{clean}/models"), query),
                    ApiProtocol::BedrockConverse,
                ));
            }
        }
        ApiProtocol::OpenAiChat | ApiProtocol::OpenAiResponses => {
            let clean = strip_known_openai_suffix(path_only);
            let clean_lower = clean.to_ascii_lowercase();
            let primary = if clean_lower.ends_with("/models") {
                clean.to_owned()
            } else {
                format!("{clean}/models")
            };
            out.push((attach_query(primary, query), ApiProtocol::OpenAiChat));
            if !clean_lower.ends_with("/v1") && !clean_lower.ends_with("/models") {
                out.push((
                    attach_query(format!("{clean}/v1/models"), query),
                    ApiProtocol::OpenAiChat,
                ));
            }
            out.push((format!("{origin}/api/tags"), ApiProtocol::OpenAiChat));
        }
    }

    out
}

fn is_non_chat_model(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    const EXCLUDE_SUBSTRINGS: &[&str] = &[
        "embedding",
        "embed-",
        "text-embedding",
        "whisper",
        "tts-",
        "-tts",
        "dall-e",
        "moderation",
        "realtime",
        "transcribe",
        "sora",
        "babbage",
        "davinci",
        "imagen",
        "veo-",
        "text-similarity",
        "code-search",
        "audio-preview",
        "speech-",
    ];
    lower == "aqa"
        || lower.starts_with("models/aqa")
        || EXCLUDE_SUBSTRINGS
            .iter()
            .any(|needle| lower.contains(needle))
}

fn extract_timestamp_score(item: &Value) -> i64 {
    if let Some(secs) = item.get("created").and_then(Value::as_i64) {
        return secs;
    }
    if let Some(iso) = item.get("created_at").and_then(Value::as_str) {
        // Parse YYYY-MM-DD prefix into numeric YYYYMMDD for descending recency sort
        let digits: String = iso.chars().filter(char::is_ascii_digit).take(8).collect();
        if digits.len() == 8 {
            if let Ok(day_num) = digits.parse::<i64>() {
                return day_num;
            }
        }
    }
    0
}

fn parse_model_item(item: &Value, protocol: ApiProtocol) -> Option<(ProviderModelOption, i64)> {
    if let Some(s) = item.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() || is_non_chat_model(trimmed) {
            return None;
        }
        return Some((
            ProviderModelOption {
                id: trimmed.to_owned(),
                label: None,
                owned_by: None,
            },
            0,
        ));
    }

    let obj = item.as_object()?;
    if protocol == ApiProtocol::GoogleGemini {
        if let Some(methods) = obj
            .get("supportedGenerationMethods")
            .and_then(Value::as_array)
        {
            let supports_generate = methods
                .iter()
                .filter_map(Value::as_str)
                .any(|m| m.eq_ignore_ascii_case("generateContent"));
            if !supports_generate {
                return None;
            }
        }
    }

    let raw_id = obj
        .get("id")
        .or_else(|| obj.get("inferenceProfileId"))
        .or_else(|| obj.get("modelId"))
        .or_else(|| obj.get("model"))
        .or_else(|| obj.get("name"))
        .and_then(Value::as_str)?
        .trim();
    if raw_id.is_empty() {
        return None;
    }
    let clean_id = if protocol == ApiProtocol::GoogleGemini {
        raw_id.strip_prefix("models/").unwrap_or(raw_id)
    } else {
        raw_id
    };
    if clean_id.is_empty() || is_non_chat_model(clean_id) {
        return None;
    }

    let label = obj
        .get("displayName")
        .or_else(|| obj.get("display_name"))
        .or_else(|| obj.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != clean_id && *l != raw_id)
        .map(str::to_owned);

    let owned_by = obj
        .get("owned_by")
        .or_else(|| obj.get("providerName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|o| !o.is_empty())
        .map(str::to_owned);

    let ts = extract_timestamp_score(item);
    Some((
        ProviderModelOption {
            id: clean_id.to_owned(),
            label,
            owned_by,
        },
        ts,
    ))
}

fn parse_model_list_json(raw: &str, protocol: ApiProtocol) -> Option<Vec<ProviderModelOption>> {
    let val = serde_json::from_str::<Value>(raw).ok()?;
    let array = val
        .as_array()
        .or_else(|| val.get("data").and_then(Value::as_array))
        .or_else(|| val.get("models").and_then(Value::as_array))
        .or_else(|| val.get("items").and_then(Value::as_array))
        .or_else(|| val.get("results").and_then(Value::as_array))
        .or_else(|| {
            val.get("inferenceProfileSummaries")
                .and_then(Value::as_array)
        })
        .or_else(|| val.get("modelSummaries").and_then(Value::as_array))?;

    let mut seen = HashSet::new();
    let mut entries: Vec<(i64, usize, ProviderModelOption)> = Vec::new();
    for (idx, item) in array.iter().enumerate() {
        if let Some((option, ts)) = parse_model_item(item, protocol) {
            if seen.insert(option.id.clone()) {
                entries.push((ts, idx, option));
            }
        }
    }

    if entries.iter().any(|(ts, _, _)| *ts > 0) {
        entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    }

    Some(
        entries
            .into_iter()
            .take(150)
            .map(|(_, _, opt)| opt)
            .collect(),
    )
}

async fn send_probe_get(
    client: &Client,
    url: &str,
    protocol: ApiProtocol,
    api_key: &str,
    timeout: Duration,
) -> Result<(StatusCode, String), String> {
    let builder = apply_auth_headers(client.get(url).timeout(timeout), protocol, api_key, url);
    let resp = builder.send().await.map_err(|err| err.to_string())?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    Ok((status, body))
}

/// Discovers currently available chat/vision models directly from any configured AI provider.
pub async fn discover_provider_models(
    base_url: &str,
    api_key: &str,
    api_format: ApiFormatDto,
    timeout: Duration,
) -> ListProviderModelsResponse {
    let detected = detect_protocol_for(base_url, api_format);
    let label = protocol_label(detected).to_owned();
    let client = match Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .build()
    {
        Ok(c) => c,
        Err(err) => {
            return ListProviderModelsResponse {
                ok: false,
                protocol: label,
                models: Vec::new(),
                message: Some(format!("Không tạo được HTTP client: {err}")),
            };
        }
    };

    let candidates = build_model_probe_candidates(base_url, detected);
    let mut last_error: Option<String> = None;
    let is_custom_auto = api_format == ApiFormatDto::Auto
        && !base_url.to_ascii_lowercase().contains("api.openai.com");
    let mut merged_bedrock: Vec<ProviderModelOption> = Vec::new();
    let mut bedrock_seen: HashSet<String> = HashSet::new();

    for (idx, (url, probe_proto)) in candidates.iter().enumerate() {
        let Ok((status, body)) = send_probe_get(&client, url, *probe_proto, api_key, timeout).await
        else {
            last_error = Some(
                "Không kết nối được tới máy chủ nhà cung cấp AI. Kiểm tra Base URL hoặc mạng."
                    .to_owned(),
            );
            continue;
        };

        if status.is_success() {
            if let Some(models) = parse_model_list_json(&body, *probe_proto) {
                if detected == ApiProtocol::BedrockConverse {
                    for m in models {
                        if bedrock_seen.insert(m.id.clone()) {
                            merged_bedrock.push(m);
                        }
                    }
                    continue;
                }
                return ListProviderModelsResponse {
                    ok: true,
                    protocol: protocol_label(*probe_proto).to_owned(),
                    models,
                    message: None,
                };
            }
            last_error = Some("Nhà cung cấp trả về định dạng không có danh sách model.".to_owned());
            continue;
        }

        if idx == 0
            && matches!(status.as_u16(), 401 | 403)
            && is_custom_auto
            && detected == ApiProtocol::OpenAiChat
            && !api_key.trim().is_empty()
        {
            for alt_proto in [
                ApiProtocol::AnthropicMessages,
                ApiProtocol::GoogleGemini,
                ApiProtocol::AzureOpenAi,
            ] {
                if let Ok((alt_status, alt_body)) =
                    send_probe_get(&client, url, alt_proto, api_key, timeout).await
                {
                    if alt_status.is_success() {
                        if let Some(models) = parse_model_list_json(&alt_body, alt_proto) {
                            return ListProviderModelsResponse {
                                ok: true,
                                protocol: protocol_label(alt_proto).to_owned(),
                                models,
                                message: None,
                            };
                        }
                    }
                }
            }
        }

        if matches!(status.as_u16(), 401 | 403) {
            let upstream = format_upstream_error(status.as_u16(), &body);
            return ListProviderModelsResponse {
                ok: false,
                protocol: label,
                models: Vec::new(),
                message: Some(format!(
                    "API Key không hợp lệ hoặc thiếu quyền liệt kê model ({upstream})."
                )),
            };
        }

        last_error = Some(format_upstream_error(status.as_u16(), &body));
    }

    if !merged_bedrock.is_empty() {
        return ListProviderModelsResponse {
            ok: true,
            protocol: label,
            models: merged_bedrock.into_iter().take(150).collect(),
            message: None,
        };
    }

    ListProviderModelsResponse {
        ok: false,
        protocol: label,
        models: Vec::new(),
        message: Some(last_error.unwrap_or_else(|| {
            "Nhà cung cấp không hỗ trợ tự động liệt kê model; hãy nhập tên model thủ công."
                .to_owned()
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_universal_response, ApiProtocol, OpenAiCompatibleProvider};
    use crate::config::{OpenAiCompatConfig, RetryPolicy, TimeBudgets};
    use crate::provider::{LlmImage, LlmRequest};
    use std::time::Duration;

    fn make_provider(base_url: &str, model: &str) -> Result<OpenAiCompatibleProvider, String> {
        OpenAiCompatibleProvider::new(
            OpenAiCompatConfig {
                base_url: base_url.to_owned(),
                api_key: "test-key".to_owned(),
                model: model.to_owned(),
                vision_model: None,
                use_json_schema_format: false,
                ..OpenAiCompatConfig::default()
            },
            RetryPolicy::default(),
            TimeBudgets::default(),
            4,
            5,
            Duration::from_secs(15),
        )
        .map_err(|e| e.to_string())
    }

    #[test]
    fn detects_universal_protocols_and_builds_endpoints() -> Result<(), String> {
        let gemini = make_provider(
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.5-flash",
        )?;
        assert_eq!(gemini.detect_protocol(), ApiProtocol::GoogleGemini);
        assert_eq!(
            gemini.endpoint_url("gemini-2.5-flash"),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );

        let gemini_openai = make_provider(
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "gemini-2.5-flash",
        )?;
        assert_eq!(gemini_openai.detect_protocol(), ApiProtocol::OpenAiChat);
        assert_eq!(
            gemini_openai.endpoint_url("gemini-2.5-flash"),
            "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
        );

        let anthropic = make_provider("https://api.anthropic.com/v1", "claude-sonnet-4-20250514")?;
        assert_eq!(anthropic.detect_protocol(), ApiProtocol::AnthropicMessages);
        assert_eq!(
            anthropic.endpoint_url("claude-sonnet-4-20250514"),
            "https://api.anthropic.com/v1/messages"
        );

        let azure = make_provider(
            "https://demo.openai.azure.com/openai/deployments/gpt4?api-version=2024-10-21",
            "gpt-4o-mini",
        )?;
        assert_eq!(azure.detect_protocol(), ApiProtocol::AzureOpenAi);
        assert_eq!(
            azure.endpoint_url("gpt-4o-mini"),
            "https://demo.openai.azure.com/openai/deployments/gpt4/chat/completions?api-version=2024-10-21"
        );
        Ok(())
    }

    #[test]
    fn bedrock_converse_builds_encoded_url_and_multimodal_payload() -> Result<(), String> {
        let provider = OpenAiCompatibleProvider::new(
            OpenAiCompatConfig {
                base_url: "https://bedrock-runtime.ap-southeast-1.amazonaws.com".to_owned(),
                api_key: "bedrock-api-key-test".to_owned(),
                model: "global.anthropic.claude-haiku-4-5-20251001-v1:0".to_owned(),
                vision_model: Some("global.anthropic.claude-haiku-4-5-20251001-v1:0".to_owned()),
                use_json_schema_format: false,
                ..OpenAiCompatConfig::default()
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
        assert_eq!(payload["messages"][1]["role"], "assistant");
        assert_eq!(payload["messages"][1]["content"][0]["text"], "{");
        assert!(payload["inferenceConfig"]["maxTokens"].as_u64().is_some());

        assert_eq!(
            super::restore_bedrock_prefill_json(r#""ok":true}"#.to_owned()),
            r#"{"ok":true}"#
        );
        assert_eq!(
            super::restore_bedrock_prefill_json(r#"{"ok":true}"#.to_owned()),
            r#"{"ok":true}"#
        );
        assert_eq!(
            super::restore_bedrock_prefill_json("```json\n{\"ok\":true}\n```".to_owned()),
            "```json\n{\"ok\":true}\n```"
        );
        assert_eq!(
            super::restore_bedrock_prefill_json("Kết quả phân tích:\n{\"ok\":true}".to_owned()),
            "Kết quả phân tích:\n{\"ok\":true}"
        );

        let parsed = extract_universal_response(
            ApiProtocol::BedrockConverse,
            "m",
            r#"{"output":{"message":{"content":[{"text":"{\"ok\":true}"}]}},"stopReason":"max_tokens"}"#,
        )
        .map_err(|e| e.to_string())?;
        assert_eq!(parsed.stop_reason.as_deref(), Some("max_tokens"));

        let filtered = extract_universal_response(
            ApiProtocol::BedrockConverse,
            "m",
            r#"{"output":{"message":{"content":[{"text":"Blocked"}]}},"stopReason":"content_filtered"}"#,
        );
        assert!(filtered.is_err());
        Ok(())
    }

    #[test]
    fn restore_bedrock_prefill_handles_nested_objects_like_explainer() -> Result<(), String> {
        let nested = r#""headlineVi":"Canh bao","explanationVi":"Ly do","reasonsVi":["R1"],"verifyQuestions":[{"questionVi":"Q?","safeAnswerHintVi":"H"}]}"#;
        let restored = super::restore_bedrock_prefill_json(nested.to_owned());
        assert!(restored.starts_with('{'));
        let parsed = crate::guardrails::extract_json_value(&restored).map_err(|e| e.to_string())?;
        assert_eq!(parsed["headlineVi"], "Canh bao");
        assert_eq!(parsed["verifyQuestions"][0]["questionVi"], "Q?");

        let with_leading_ws = format!("\n  {nested}");
        let restored_ws = super::restore_bedrock_prefill_json(with_leading_ws);
        assert!(restored_ws.starts_with('{'));
        let parsed_ws =
            crate::guardrails::extract_json_value(&restored_ws).map_err(|e| e.to_string())?;
        assert_eq!(parsed_ws["headlineVi"], "Canh bao");

        let fenced_after_prose = "Kết quả:\n```json\n{\"ok\":true}\n```";
        let kept_fenced = super::restore_bedrock_prefill_json(fenced_after_prose.to_owned());
        assert_eq!(kept_fenced, fenced_after_prose);
        let parsed_fenced =
            crate::guardrails::extract_json_value(&kept_fenced).map_err(|e| e.to_string())?;
        assert_eq!(parsed_fenced["ok"], true);
        Ok(())
    }
}
