pub mod cli_harness;
pub mod manager;
pub mod openai_compat;
pub mod registry;
pub mod store;

pub use cli_harness::{
    parse_agy_models, pick_default_agy_model, probe_cli_harness, resolve_cli_binary,
    spawn_cli_login, unwrap_cli_response_text, CliHarnessKind, CliHarnessProvider,
};
pub use manager::{from_provider_dto, is_binary_available, to_provider_dto, ProviderManager};
pub use openai_compat::{discover_provider_models, OpenAiCompatibleProvider};
pub use registry::ProviderRegistry;
pub use store::{
    default_settings_path, load_persisted_secrets, load_persisted_settings,
    save_persisted_settings, secrets_path_for, PersistedProviderSecrets, PersistedProviderSettings,
};

use crate::error::HarnessError;
use async_trait::async_trait;
use std::time::Duration;

const ALLOWED_IMAGE_MIMES: &[&str] = &["image/png", "image/jpeg", "image/webp"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmImage {
    pub mime_type: String,
    pub base64_data: String,
}

impl LlmImage {
    pub fn new(
        mime_type: impl Into<String>,
        base64_data: impl Into<String>,
    ) -> Result<Self, HarnessError> {
        let mime = mime_type.into().trim().to_ascii_lowercase();
        if !ALLOWED_IMAGE_MIMES.contains(&mime.as_str()) {
            return Err(HarnessError::Config(format!(
                "unsupported image mime type '{mime}'"
            )));
        }
        let data = base64_data.into();
        if data.trim().is_empty() {
            return Err(HarnessError::Config(
                "image base64 payload must not be empty".to_owned(),
            ));
        }
        Ok(Self {
            mime_type: mime,
            base64_data: data,
        })
    }
}

#[derive(Debug, Clone)]
pub struct LlmRequest {
    pub system_prompt: String,
    pub user_prompt: String,
    pub images: Vec<LlmImage>,
    pub json_schema: Option<serde_json::Value>,
    pub use_vision_model: bool,
    pub max_tokens: u32,
    pub temperature: f32,
    pub timeout: Duration,
}

impl LlmRequest {
    #[must_use]
    pub fn text_json(
        system_prompt: impl Into<String>,
        user_prompt: impl Into<String>,
        timeout: Duration,
    ) -> Self {
        Self {
            system_prompt: system_prompt.into(),
            user_prompt: user_prompt.into(),
            images: Vec::new(),
            json_schema: None,
            use_vision_model: false,
            max_tokens: 768,
            temperature: 0.1,
            timeout,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlmJsonResponse {
    pub value: serde_json::Value,
    pub raw_text: String,
    pub model: String,
    pub latency_ms: u32,
}

#[async_trait]
pub trait LlmProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn complete_json(&self, req: &LlmRequest) -> Result<LlmJsonResponse, HarnessError>;
}
