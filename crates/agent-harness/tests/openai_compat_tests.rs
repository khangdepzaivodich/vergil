use agent_harness::{
    HarnessError, LlmImage, LlmProvider, LlmRequest, OpenAiCompatConfig, OpenAiCompatibleProvider,
    RetryPolicy, TimeBudgets,
};
use serde_json::json;
use std::time::Duration;
use wiremock::matchers::{header, method, path};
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
