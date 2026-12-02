use crate::config::{HarnessConfig, LayaMode, ProviderKind};
use crate::provider::{from_provider_dto, to_provider_dto};
use serde::{Deserialize, Serialize};
use shared_contract::{AgentKind, ApiFormatDto, LayaModeDto, ProviderKindDto};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// Non-secret user provider preferences persisted locally so 1-click CLI connections
/// and model selections survive backend restarts. API keys are intentionally absent
/// from this schema and are never written to disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedProviderSettings {
    pub version: u32,
    pub default_provider: ProviderKindDto,
    #[serde(default)]
    pub agent_overrides: BTreeMap<AgentKind, ProviderKindDto>,
    #[serde(default)]
    pub cli_models: BTreeMap<ProviderKindDto, String>,
    #[serde(default)]
    pub openai_base_url: String,
    #[serde(default)]
    pub openai_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openai_vision_model: Option<String>,
    #[serde(default, skip_serializing_if = "ApiFormatDto::is_auto")]
    pub openai_api_format: ApiFormatDto,
    #[serde(default)]
    pub laya_enabled: bool,
    #[serde(default)]
    pub laya_mode: LayaModeDto,
    #[serde(default)]
    pub laya_variant: String,
    #[serde(default)]
    pub laya_base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laya_model: Option<String>,
    #[serde(default = "default_laya_threshold")]
    pub laya_threshold: f64,
}

const fn default_laya_threshold() -> f64 {
    0.45
}

impl PersistedProviderSettings {
    #[must_use]
    pub fn from_config(cfg: &HarnessConfig) -> Self {
        let mut agent_overrides = BTreeMap::new();
        for (&agent, &kind) in &cfg.agent_provider_overrides {
            agent_overrides.insert(agent, to_provider_dto(kind));
        }

        let mut cli_models = BTreeMap::new();
        for kind in [
            ProviderKind::CliClaude,
            ProviderKind::CliCodex,
            ProviderKind::CliAntigravity,
        ] {
            if let Some(model) = cfg.cli_harness.model_for(kind) {
                let trimmed = model.trim();
                if !trimmed.is_empty() {
                    cli_models.insert(to_provider_dto(kind), trimmed.to_owned());
                }
            }
        }

        Self {
            version: SETTINGS_SCHEMA_VERSION,
            default_provider: to_provider_dto(cfg.default_provider),
            agent_overrides,
            cli_models,
            openai_base_url: cfg.openai_compat.base_url.clone(),
            openai_model: cfg.openai_compat.model.clone(),
            openai_vision_model: cfg.openai_compat.vision_model.clone(),
            openai_api_format: cfg.openai_compat.api_format,
            laya_enabled: cfg.laya_triage.enabled,
            laya_mode: match cfg.laya_triage.mode {
                LayaMode::LocalEmbedded => LayaModeDto::LocalEmbedded,
                LayaMode::RemoteHttp => LayaModeDto::RemoteHttp,
            },
            laya_variant: cfg.laya_triage.variant.clone(),
            laya_base_url: cfg.laya_triage.base_url.clone(),
            laya_model: cfg.laya_triage.model.clone(),
            laya_threshold: cfg.laya_triage.threshold,
        }
    }

    pub fn apply_to(&self, cfg: &mut HarnessConfig) {
        cfg.default_provider = from_provider_dto(self.default_provider);

        cfg.agent_provider_overrides.clear();
        for (&agent, &dto) in &self.agent_overrides {
            cfg.agent_provider_overrides
                .insert(agent, from_provider_dto(dto));
        }

        for (&dto, model) in &self.cli_models {
            if dto.is_cli() {
                let trimmed = model.trim();
                let val = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_owned())
                };
                cfg.cli_harness.set_model(from_provider_dto(dto), val);
            }
        }

        if !self.openai_base_url.trim().is_empty() {
            cfg.openai_compat.base_url = self.openai_base_url.trim().to_owned();
        }
        if !self.openai_model.trim().is_empty() {
            cfg.openai_compat.model = self.openai_model.trim().to_owned();
        }
        if let Some(vision) = &self.openai_vision_model {
            let trimmed = vision.trim();
            if !trimmed.is_empty() {
                cfg.openai_compat.vision_model = Some(trimmed.to_owned());
            }
        }
        cfg.openai_compat.api_format = self.openai_api_format;

        cfg.laya_triage.enabled = self.laya_enabled;
        cfg.laya_triage.mode = match self.laya_mode {
            LayaModeDto::LocalEmbedded => LayaMode::LocalEmbedded,
            LayaModeDto::RemoteHttp => LayaMode::RemoteHttp,
        };
        if !self.laya_variant.trim().is_empty() {
            cfg.laya_triage.variant = self.laya_variant.trim().to_owned();
        }
        if !self.laya_base_url.trim().is_empty() {
            cfg.laya_triage.base_url = self.laya_base_url.trim().to_owned();
        }
        if let Some(model) = &self.laya_model {
            let trimmed = model.trim();
            if !trimmed.is_empty() {
                cfg.laya_triage.model = Some(trimmed.to_owned());
            }
        }
        if self.laya_threshold.is_finite() && (0.05..=0.95).contains(&self.laya_threshold) {
            cfg.laya_triage.threshold = self.laya_threshold;
        }
    }
}

#[must_use]
pub fn default_settings_path() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("VERGIL_PROVIDER_SETTINGS_PATH") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }

    if cfg!(windows) {
        if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
            let trimmed = local_app_data.trim();
            if !trimmed.is_empty() {
                return Some(
                    PathBuf::from(trimmed)
                        .join("vergil")
                        .join("provider-settings.json"),
                );
            }
        }
    }

    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(
                PathBuf::from(trimmed)
                    .join("vergil")
                    .join("provider-settings.json"),
            );
        }
    }

    env::var("HOME")
        .ok()
        .map(|h| h.trim().to_owned())
        .filter(|h| !h.is_empty())
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("vergil")
                .join("provider-settings.json")
        })
}

#[must_use]
pub fn load_persisted_settings(path: &Path) -> Option<PersistedProviderSettings> {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!(
                event = "provider_settings_load_failed",
                path = %path.display(),
                error = %err,
                "failed to read persisted provider settings; using environment defaults"
            );
            return None;
        }
    };

    let parsed: PersistedProviderSettings = match serde_json::from_str(&raw) {
        Ok(val) => val,
        Err(err) => {
            tracing::warn!(
                event = "provider_settings_corrupt",
                path = %path.display(),
                error = %err,
                "persisted provider settings JSON is invalid; falling back to environment defaults"
            );
            return None;
        }
    };

    if parsed.version != SETTINGS_SCHEMA_VERSION {
        tracing::warn!(
            event = "provider_settings_version_mismatch",
            found_version = parsed.version,
            expected_version = SETTINGS_SCHEMA_VERSION,
            "ignoring persisted provider settings with unsupported schema version"
        );
        return None;
    }

    Some(parsed)
}

pub fn save_persisted_settings(path: &Path, cfg: &HarnessConfig) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let snapshot = PersistedProviderSettings::from_config(cfg);
    let payload = serde_json::to_string_pretty(&snapshot)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

    let tmp_name = format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("provider-settings.json"),
        Uuid::new_v4()
    );
    let tmp_path = path
        .parent()
        .map_or_else(|| PathBuf::from(&tmp_name), |p| p.join(&tmp_name));

    fs::write(&tmp_path, payload)?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}
