use crate::error::FieldViolation;
use crate::types::AgentKind;
use crate::validation::validate_http_url;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderKindDto {
    OpenaiCompatible,
    CliClaude,
    CliCodex,
    CliAntigravity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAiCompatSettingsView {
    pub base_url: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision_model: Option<String>,
    pub has_api_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliHarnessStatus {
    pub provider: ProviderKindDto,
    pub binary: String,
    pub is_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettingsResponse {
    pub default_provider: ProviderKindDto,
    #[serde(default)]
    pub agent_overrides: BTreeMap<AgentKind, ProviderKindDto>,
    pub openai_compat: OpenAiCompatSettingsView,
    pub cli_harnesses: Vec<CliHarnessStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAiCompatSettingsUpdate {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub vision_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProviderSettingsRequest {
    #[serde(default)]
    pub default_provider: Option<ProviderKindDto>,
    #[serde(default)]
    pub agent_overrides: Option<BTreeMap<AgentKind, ProviderKindDto>>,
    #[serde(default)]
    pub openai_compat: Option<OpenAiCompatSettingsUpdate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestProviderRequest {
    #[serde(default)]
    pub provider: Option<ProviderKindDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestProviderResponse {
    pub ok: bool,
    pub provider: ProviderKindDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub latency_ms: u32,
    pub message: String,
}

impl UpdateProviderSettingsRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        if let Some(compat) = &self.openai_compat {
            if let Some(base_url) = &compat.base_url {
                if !base_url.trim().is_empty() {
                    if let Err(err) = validate_http_url(base_url, "openaiCompat.baseUrl") {
                        violations.push(err);
                    }
                }
            }
            if let Some(model) = &compat.model {
                if model.chars().count() > 200 {
                    violations.push(FieldViolation::new(
                        "openaiCompat.model",
                        "MAX_LENGTH_EXCEEDED",
                        "model name must not exceed 200 characters",
                    ));
                }
            }
            if let Some(vision) = &compat.vision_model {
                if vision.chars().count() > 200 {
                    violations.push(FieldViolation::new(
                        "openaiCompat.visionModel",
                        "MAX_LENGTH_EXCEEDED",
                        "visionModel name must not exceed 200 characters",
                    ));
                }
            }
            if let Some(key) = &compat.api_key {
                if key.len() > 512 {
                    violations.push(FieldViolation::new(
                        "openaiCompat.apiKey",
                        "MAX_LENGTH_EXCEEDED",
                        "apiKey must not exceed 512 bytes",
                    ));
                }
            }
        }
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

/// Formats a safe, irreversible display hint for an API key without exposing secret entropy.
#[must_use]
pub fn mask_api_key_hint(key: &str) -> Option<String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return Some("****".to_owned());
    }
    let prefix: String = chars.iter().take(3).collect();
    let suffix: String = chars.iter().skip(chars.len().saturating_sub(4)).collect();
    Some(format!("{prefix}...{suffix}"))
}
