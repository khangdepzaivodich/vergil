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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApiFormatDto {
    #[default]
    Auto,
    OpenaiChat,
    OpenaiResponses,
    AnthropicMessages,
    GoogleGemini,
    AzureOpenai,
    BedrockConverse,
}

impl ApiFormatDto {
    #[must_use]
    pub const fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAiCompatSettingsView {
    pub base_url: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision_model: Option<String>,
    #[serde(default, skip_serializing_if = "ApiFormatDto::is_auto")]
    pub api_format: ApiFormatDto,
    pub has_api_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_hint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CliAuthStatus {
    Authenticated,
    NeedsLogin,
    #[default]
    NotInstalled,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliHarnessStatus {
    pub provider: ProviderKindDto,
    pub binary: String,
    pub is_available: bool,
    #[serde(default)]
    pub auth_status: CliAuthStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_model: Option<String>,
    #[serde(default)]
    pub available_models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LayaModeDto {
    #[default]
    LocalEmbedded,
    RemoteHttp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayaTriageSettingsView {
    pub enabled: bool,
    #[serde(default)]
    pub mode: LayaModeDto,
    #[serde(default)]
    pub variant: String,
    #[serde(default)]
    pub model_ready: bool,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub threshold: f64,
    pub has_api_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_hint: Option<String>,
}

impl Default for LayaTriageSettingsView {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: LayaModeDto::LocalEmbedded,
            variant: "multilingual".to_owned(),
            model_ready: false,
            base_url: String::new(),
            model: None,
            threshold: 0.45,
            has_api_key: false,
            api_key_hint: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettingsResponse {
    pub default_provider: ProviderKindDto,
    #[serde(default)]
    pub agent_overrides: BTreeMap<AgentKind, ProviderKindDto>,
    pub openai_compat: OpenAiCompatSettingsView,
    pub cli_harnesses: Vec<CliHarnessStatus>,
    #[serde(default)]
    pub laya_triage: LayaTriageSettingsView,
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
    #[serde(default)]
    pub api_format: Option<ApiFormatDto>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayaTriageSettingsUpdate {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub mode: Option<LayaModeDto>,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub threshold: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProviderSettingsRequest {
    #[serde(default)]
    pub default_provider: Option<ProviderKindDto>,
    #[serde(default)]
    pub agent_overrides: Option<BTreeMap<AgentKind, ProviderKindDto>>,
    #[serde(default)]
    pub openai_compat: Option<OpenAiCompatSettingsUpdate>,
    #[serde(default)]
    pub laya_triage: Option<LayaTriageSettingsUpdate>,
    #[serde(default)]
    pub cli_models: Option<BTreeMap<ProviderKindDto, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectCliProviderRequest {
    pub provider: ProviderKindDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectCliProviderResponse {
    pub ok: bool,
    pub provider: ProviderKindDto,
    pub auth_status: CliAuthStatus,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<ProviderSettingsResponse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliLoginRequest {
    pub provider: ProviderKindDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliLoginResponse {
    pub started: bool,
    pub provider: ProviderKindDto,
    pub auth_status: CliAuthStatus,
    pub message: String,
}

impl ProviderKindDto {
    #[must_use]
    pub const fn is_cli(self) -> bool {
        matches!(
            self,
            Self::CliClaude | Self::CliCodex | Self::CliAntigravity
        )
    }
}

fn validate_cli_model_name(field: &str, model: &str) -> Option<FieldViolation> {
    let trimmed = model.trim();
    if trimmed.chars().count() > 200 {
        return Some(FieldViolation::new(
            field,
            "MAX_LENGTH_EXCEEDED",
            "CLI model name must not exceed 200 characters",
        ));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || matches!(c, '|' | ';' | '&' | '`' | '$' | '>' | '<'))
    {
        return Some(FieldViolation::new(
            field,
            "INVALID_CHARACTERS",
            "CLI model name contains disallowed characters",
        ));
    }
    None
}

impl ConnectCliProviderRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        if !self.provider.is_cli() {
            violations.push(FieldViolation::new(
                "provider",
                "INVALID_PROVIDER",
                "provider must be one of CLI_CLAUDE, CLI_CODEX, or CLI_ANTIGRAVITY",
            ));
        }
        if let Some(model) = &self.model {
            if let Some(err) = validate_cli_model_name("model", model) {
                violations.push(err);
            }
        }
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
}

impl CliLoginRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        if !self.provider.is_cli() {
            return Err(vec![FieldViolation::new(
                "provider",
                "INVALID_PROVIDER",
                "provider must be one of CLI_CLAUDE, CLI_CODEX, or CLI_ANTIGRAVITY",
            )]);
        }
        Ok(())
    }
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

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListProviderModelsRequest {
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api_format: ApiFormatDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelOption {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListProviderModelsResponse {
    pub ok: bool,
    pub protocol: String,
    #[serde(default)]
    pub models: Vec<ProviderModelOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl ListProviderModelsRequest {
    pub fn validate(&self) -> Result<(), Vec<FieldViolation>> {
        let mut violations = Vec::new();
        if let Err(err) = validate_http_url(&self.base_url, "baseUrl") {
            violations.push(err);
        }
        if let Some(key) = &self.api_key {
            if key.len() > 4096 {
                violations.push(FieldViolation::new(
                    "apiKey",
                    "MAX_LENGTH_EXCEEDED",
                    "apiKey must not exceed 4096 bytes",
                ));
            }
        }
        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }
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
                if key.len() > 4096 {
                    violations.push(FieldViolation::new(
                        "openaiCompat.apiKey",
                        "MAX_LENGTH_EXCEEDED",
                        "apiKey must not exceed 4096 bytes",
                    ));
                }
            }
        }
        if let Some(laya) = &self.laya_triage {
            if let Some(base_url) = &laya.base_url {
                if !base_url.trim().is_empty() {
                    if let Err(err) = validate_http_url(base_url, "layaTriage.baseUrl") {
                        violations.push(err);
                    }
                }
            }
            if let Some(model) = &laya.model {
                if model.chars().count() > 200 {
                    violations.push(FieldViolation::new(
                        "layaTriage.model",
                        "MAX_LENGTH_EXCEEDED",
                        "layaTriage.model must not exceed 200 characters",
                    ));
                }
            }
            if let Some(key) = &laya.api_key {
                if key.len() > 4096 {
                    violations.push(FieldViolation::new(
                        "layaTriage.apiKey",
                        "MAX_LENGTH_EXCEEDED",
                        "layaTriage.apiKey must not exceed 4096 bytes",
                    ));
                }
            }
            if let Some(threshold) = laya.threshold {
                if !threshold.is_finite() || !(0.05..=0.95).contains(&threshold) {
                    violations.push(FieldViolation::new(
                        "layaTriage.threshold",
                        "OUT_OF_RANGE",
                        "layaTriage.threshold must be between 0.05 and 0.95",
                    ));
                }
            }
        }
        if let Some(cli_models) = &self.cli_models {
            for (&provider, model) in cli_models {
                if !provider.is_cli() {
                    violations.push(FieldViolation::new(
                        "cliModels",
                        "INVALID_PROVIDER",
                        "cliModels keys must be CLI providers",
                    ));
                } else if let Some(err) = validate_cli_model_name("cliModels", model) {
                    violations.push(err);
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
