use agent_harness::{
    discover_provider_models, HarnessError, LlmImage, LlmProvider, LlmRequest, OpenAiCompatConfig,
    OpenAiCompatibleProvider, RetryPolicy, TimeBudgets,
};
use serde_json::json;
use shared_contract::ApiFormatDto;
use std::time::Duration;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn test_provider(
    base_url: String,
    failure_threshold: u32,
) -> Result<OpenAiCompatibleProvider, HarnessError> {
    OpenAiCompatibleProvider::new(
        OpenAiCompatConfig {
            base_url,
            api_key: "test-api-key-123456".to_owned(),
            model: "test-fast-model".to_owned(),
            vision_model: Some("test-vision-model".to_owned()),
            use_json_schema_format: false,
            ..OpenAiCompatConfig::default()
        },
        RetryPolicy {
            max_retries: 1,
            base_backoff: Duration::from_millis(20),
        },
        TimeBudgets {
            min_retry_margin: Duration::from_millis(200),
            ..TimeBudgets::default()
        },
        4,
        failure_threshold,
        Duration::from_secs(10),
    )
}

#[tokio::test]
async fn openai_compatible_provider_parses_json_and_supports_vision_payload() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer test-api-key-123456"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "test-vision-model",
            "choices": [{
                "message": {
                    "content": "```json\n{\"score\": 91, \"summaryVi\": \"Phát hiện bill giả\"}\n```"
                }
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = test_provider(format!("{}/v1", server.uri()), 5)?;
    let mut req = LlmRequest::text_json("system", "user", Duration::from_secs(2));
    req.images.push(LlmImage::new("image/png", "iVBORw0KGgo=")?);

    let resp = provider.complete_json(&req).await?;
    assert_eq!(resp.model, "test-vision-model");
    assert_eq!(resp.value["score"], 91);
    Ok(())
}

#[tokio::test]
async fn openai_compatible_provider_retries_once_on_503_and_succeeds() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "test-fast-model",
            "choices": [{
                "message": { "content": "{\"score\": 75, \"summaryVi\": \"OK sau retry\"}" }
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = test_provider(format!("{}/v1", server.uri()), 5)?;
    let req = LlmRequest::text_json("system", "user", Duration::from_secs(2));
    let resp = provider.complete_json(&req).await?;
    assert_eq!(resp.value["score"], 75);
    Ok(())
}

#[tokio::test]
async fn openai_compatible_provider_does_not_retry_fatal_401_and_opens_circuit_on_5xx() -> TestResult
{
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;

    let provider = test_provider(format!("{}/v1", server.uri()), 2)?;
    let req = LlmRequest::text_json("system", "user", Duration::from_secs(2));
    let err = provider.complete_json(&req).await.err();
    assert!(matches!(
        err,
        Some(HarnessError::Provider {
            retryable: false,
            ..
        })
    ));

    let server2 = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(502))
        .mount(&server2)
        .await;

    let cb_provider = test_provider(format!("{}/v1", server2.uri()), 2)?;
    let _ = cb_provider.complete_json(&req).await;
    let third = cb_provider.complete_json(&req).await;
    assert!(matches!(third, Err(HarnessError::CircuitOpen)));
    Ok(())
}

fn provider_for_url(
    base_url: String,
    model: &str,
) -> Result<OpenAiCompatibleProvider, HarnessError> {
    OpenAiCompatibleProvider::new(
        OpenAiCompatConfig {
            base_url,
            api_key: "universal-key-999".to_owned(),
            model: model.to_owned(),
            vision_model: None,
            use_json_schema_format: false,
            ..OpenAiCompatConfig::default()
        },
        RetryPolicy {
            max_retries: 0,
            base_backoff: Duration::from_millis(10),
        },
        TimeBudgets::default(),
        4,
        5,
        Duration::from_secs(10),
    )
}

#[tokio::test]
async fn anthropic_messages_protocol_sends_x_api_key_and_parses_content() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "universal-key-999"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "claude-sonnet-4-20250514",
            "stop_reason": "end_turn",
            "content": [
                { "type": "thinking", "thinking": "checking" },
                { "type": "text", "text": "{\"score\": 84, \"summaryVi\": \"Anthropic OK\"}" }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = provider_for_url(
        format!("{}/v1/messages", server.uri()),
        "claude-sonnet-4-20250514",
    )?;
    let mut req = LlmRequest::text_json("system", "user", Duration::from_secs(2));
    req.images.push(LlmImage::new("image/png", "iVBORw0KGgo=")?);

    let resp = provider.complete_json(&req).await?;
    assert_eq!(resp.model, "claude-sonnet-4-20250514");
    assert_eq!(resp.value["score"], 84);
    Ok(())
}

#[tokio::test]
async fn google_gemini_native_protocol_parses_candidates_and_skips_thoughts() -> TestResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-2.5-flash:generateContent"))
        .and(header("x-goog-api-key", "universal-key-999"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "modelVersion": "gemini-2.5-flash",
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "parts": [
                        { "thought": true, "text": "internal thought {ignored}" },
                        { "text": "{\"score\": 90, \"summaryVi\": \"Gemini OK\"}" }
                    ]
                }
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = provider_for_url(
        format!(
            "{}/v1beta/models/gemini-2.5-flash:generateContent",
            server.uri()
        ),
        "gemini-2.5-flash",
    )?;
    let mut req = LlmRequest::text_json("system", "user", Duration::from_secs(2));
    req.images.push(LlmImage::new("image/jpeg", "AAAA")?);

    let resp = provider.complete_json(&req).await?;
    assert_eq!(resp.value["score"], 90);
    assert_eq!(resp.value["summaryVi"], "Gemini OK");
    Ok(())
}

#[tokio::test]
async fn openai_responses_and_azure_query_and_400_fallback_work() -> TestResult {
    // OpenAI Responses API
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", "Bearer universal-key-999"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "gpt-4.1-mini",
            "output": [{
                "type": "message",
                "content": [{ "type": "output_text", "text": "{\"ok\": true, \"score\": 70}" }]
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let resp_provider = provider_for_url(format!("{}/v1/responses", server.uri()), "gpt-4.1-mini")?;
    let resp = resp_provider
        .complete_json(&LlmRequest::text_json("sys", "usr", Duration::from_secs(2)))
        .await?;
    assert_eq!(resp.value["ok"], true);
    assert_eq!(resp.value["score"], 70);

    // HTTP 400 compatibility retry (strips response_format & switches max_tokens -> max_completion_tokens)
    let compat_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(query_param("api-version", "2024-10-21"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "error": { "message": "Unsupported parameter: 'max_tokens'. Use 'max_completion_tokens' instead and remove response_format." }
        })))
        .up_to_n_times(1)
        .mount(&compat_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(query_param("api-version", "2024-10-21"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": { "content": "<think>reasoning</think>\n{\"score\": 82, \"summaryVi\": \"Fallback OK\"}" }
            }]
        })))
        .expect(1)
        .mount(&compat_server)
        .await;

    let fallback_provider = provider_for_url(
        format!("{}/v1?api-version=2024-10-21", compat_server.uri()),
        "o3-mini",
    )?;
    let fallback_resp = fallback_provider
        .complete_json(&LlmRequest::text_json("sys", "usr", Duration::from_secs(2)))
        .await?;
    assert_eq!(fallback_resp.value["score"], 82);
    assert_eq!(fallback_resp.value["summaryVi"], "Fallback OK");

    // Generic custom JSON gateway + direct JSON object
    let gateway_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/custom/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": "<think>check</think>\n{\"score\": 65, \"summaryVi\": \"Gateway OK\"}"
        })))
        .up_to_n_times(1)
        .mount(&gateway_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/custom/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "score": 99
        })))
        .expect(1)
        .mount(&gateway_server)
        .await;

    let gw_provider = provider_for_url(format!("{}/custom", gateway_server.uri()), "custom-model")?;
    let r1 = gw_provider
        .complete_json(&LlmRequest::text_json("sys", "usr", Duration::from_secs(2)))
        .await?;
    assert_eq!(r1.value["summaryVi"], "Gateway OK");
    let r2 = gw_provider
        .complete_json(&LlmRequest::text_json("sys", "usr", Duration::from_secs(2)))
        .await?;
    assert_eq!(r2.value["ok"], true);
    assert_eq!(r2.value["score"], 99);
    Ok(())
}

#[tokio::test]
async fn discovers_models_across_openai_gemini_anthropic_ollama_and_custom_headers() -> TestResult {
    // 1. OpenAI-Compatible: filters embeddings/whisper/tts and sorts newest created first
    let openai_srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", "Bearer sk-openai-test"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": "text-embedding-3-small", "created": 1750000000 },
                { "id": "whisper-1", "created": 1750000000 },
                { "id": "tts-1", "created": 1750000000 },
                { "id": "gpt-4o-mini", "created": 1720000000 },
                { "id": "gpt-5-mini", "created": 1760000000 }
            ]
        })))
        .expect(1)
        .mount(&openai_srv)
        .await;

    let res = discover_provider_models(
        &format!("{}/v1", openai_srv.uri()),
        "sk-openai-test",
        ApiFormatDto::Auto,
        Duration::from_secs(2),
    )
    .await;
    assert!(res.ok);
    let ids: Vec<&str> = res.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["gpt-5-mini", "gpt-4o-mini"]);

    // 2. Google Gemini Native: strips `models/`, keeps generateContent only
    let gemini_srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(header("x-goog-api-key", "AIzaTest"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "models": [
                {
                    "name": "models/gemini-2.5-flash",
                    "displayName": "Gemini 2.5 Flash",
                    "supportedGenerationMethods": ["generateContent"]
                },
                {
                    "name": "models/text-embedding-004",
                    "supportedGenerationMethods": ["embedContent"]
                }
            ]
        })))
        .expect(1)
        .mount(&gemini_srv)
        .await;

    let gemini_res = discover_provider_models(
        &format!("{}/v1beta", gemini_srv.uri()),
        "AIzaTest",
        ApiFormatDto::GoogleGemini,
        Duration::from_secs(2),
    )
    .await;
    assert!(gemini_res.ok);
    assert_eq!(gemini_res.models.len(), 1);
    assert_eq!(gemini_res.models[0].id, "gemini-2.5-flash");
    assert_eq!(
        gemini_res.models[0].label.as_deref(),
        Some("Gemini 2.5 Flash")
    );

    // 3. Anthropic Messages
    let claude_srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("x-api-key", "sk-ant-test"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                { "id": "claude-3-5-haiku-20241022", "created_at": "2024-10-22T00:00:00Z" },
                { "id": "claude-sonnet-4-20250514", "display_name": "Claude Sonnet 4", "created_at": "2025-05-14T00:00:00Z" }
            ]
        })))
        .expect(1)
        .mount(&claude_srv)
        .await;

    let claude_res = discover_provider_models(
        &format!("{}/v1/messages", claude_srv.uri()),
        "sk-ant-test",
        ApiFormatDto::Auto,
        Duration::from_secs(2),
    )
    .await;
    assert!(claude_res.ok);
    assert_eq!(claude_res.models[0].id, "claude-sonnet-4-20250514");

    // 4. Ollama local fallback: /v1/models 404 -> /api/tags 200
    let ollama_srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&ollama_srv)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "models": [{ "name": "qwen2.5:7b" }, { "name": "llama3.2:latest" }]
        })))
        .expect(1)
        .mount(&ollama_srv)
        .await;

    let ollama_res = discover_provider_models(
        &format!("{}/v1", ollama_srv.uri()),
        "",
        ApiFormatDto::Auto,
        Duration::from_secs(2),
    )
    .await;
    assert!(ollama_res.ok);
    let ollama_ids: Vec<&str> = ollama_res.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ollama_ids, vec!["qwen2.5:7b", "llama3.2:latest"]);

    // 5. Unknown custom domain probing alternative auth header (Bearer 401 -> x-api-key 200)
    let custom_srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .and(header("authorization", "Bearer custom-key"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&custom_srv)
        .await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .and(header("x-api-key", "custom-key"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!(["new-model-x1", "new-model-pro"])),
        )
        .expect(1)
        .mount(&custom_srv)
        .await;

    let custom_res = discover_provider_models(
        &custom_srv.uri(),
        "custom-key",
        ApiFormatDto::Auto,
        Duration::from_secs(2),
    )
    .await;
    assert!(custom_res.ok);
    assert_eq!(custom_res.models[0].id, "new-model-x1");

    // 6. Unauthorized explicit protocol returns ok=false with message
    let bad_key_srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": { "message": "Invalid API key sk-secret12345" }
        })))
        .mount(&bad_key_srv)
        .await;

    let bad_res = discover_provider_models(
        &format!("{}/v1", bad_key_srv.uri()),
        "bad-key",
        ApiFormatDto::OpenaiChat,
        Duration::from_secs(2),
    )
    .await;
    assert!(!bad_res.ok);
    assert!(bad_res
        .message
        .as_deref()
        .is_some_and(|m| m.contains("API Key")));
    Ok(())
}
