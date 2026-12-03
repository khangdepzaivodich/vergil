use crate::config::{HarnessConfig, LayaMode, ProviderKind};
use crate::provider::{from_provider_dto, to_provider_dto};
use serde::{Deserialize, Serialize};
use shared_contract::{AgentKind, ApiFormatDto, LayaModeDto, ProviderKindDto};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use uuid::Uuid;

const SETTINGS_SCHEMA_VERSION: u32 = 1;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Non-secret user provider preferences persisted locally so 1-click CLI connections
/// and model selections survive backend restarts. API keys are intentionally absent
/// from `provider-settings.json` and stored separately in a Windows DPAPI (`CurrentUser`)
/// encrypted companion file (`*.dpapi`).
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedProviderSecrets {
    #[serde(default)]
    pub openai_api_key: String,
    #[serde(default)]
    pub laya_api_key: String,
}

impl PersistedProviderSecrets {
    #[must_use]
    pub fn from_config(cfg: &HarnessConfig) -> Self {
        Self {
            openai_api_key: cfg.openai_compat.api_key.trim().to_owned(),
            laya_api_key: cfg.laya_triage.api_key.trim().to_owned(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.openai_api_key.is_empty() && self.laya_api_key.is_empty()
    }

    pub fn apply_to(&self, cfg: &mut HarnessConfig) {
        let openai = self.openai_api_key.trim();
        if !openai.is_empty() {
            cfg.openai_compat.api_key = openai.to_owned();
        }
        let laya = self.laya_api_key.trim();
        if !laya.is_empty() {
            cfg.laya_triage.api_key = laya.to_owned();
        }
    }
}

#[must_use]
pub fn secrets_path_for(settings_path: &Path) -> PathBuf {
    let file_name = settings_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("provider-settings.json");
    let dpapi_name = format!("{file_name}.dpapi");
    settings_path
        .parent()
        .map_or_else(|| PathBuf::from(&dpapi_name), |p| p.join(&dpapi_name))
}

#[cfg(windows)]
fn run_powershell_dpapi(script: &str, stdin_payload: &str) -> Result<String, std::io::Error> {
    use std::os::windows::process::CommandExt;

    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(stdin_payload.as_bytes())?;
    }

    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(std::io::Error::other(format!(
            "Windows DPAPI PowerShell helper exited with {}: {stderr}",
            output.status
        )));
    }

    String::from_utf8(output.stdout).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("DPAPI output was not valid UTF-8: {err}"),
        )
    })
}

#[cfg(windows)]
fn dpapi_protect(plaintext: &str) -> Result<Option<String>, std::io::Error> {
    const PROTECT_SCRIPT: &str = concat!(
        "Add-Type -AssemblyName System.Security;",
        "[Console]::InputEncoding = [Text.UTF8Encoding]::new($false);",
        "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false);",
        "$raw = [Console]::In.ReadToEnd();",
        "$bytes = [Text.Encoding]::UTF8.GetBytes($raw);",
        "$entropy = [Text.Encoding]::UTF8.GetBytes('vergil-provider-secrets-v1');",
        "$enc = [Security.Cryptography.ProtectedData]::Protect($bytes, $entropy, [Security.Cryptography.DataProtectionScope]::CurrentUser);",
        "[Console]::Out.Write([Convert]::ToBase64String($enc))"
    );
    run_powershell_dpapi(PROTECT_SCRIPT, plaintext).map(Some)
}

#[cfg(windows)]
fn dpapi_unprotect(ciphertext_b64: &str) -> Result<Option<String>, std::io::Error> {
    const UNPROTECT_SCRIPT: &str = concat!(
        "Add-Type -AssemblyName System.Security;",
        "[Console]::InputEncoding = [Text.UTF8Encoding]::new($false);",
        "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false);",
        "$b64 = ([Console]::In.ReadToEnd()).Trim();",
        "$enc = [Convert]::FromBase64String($b64);",
        "$entropy = [Text.Encoding]::UTF8.GetBytes('vergil-provider-secrets-v1');",
        "$bytes = [Security.Cryptography.ProtectedData]::Unprotect($enc, $entropy, [Security.Cryptography.DataProtectionScope]::CurrentUser);",
        "[Console]::Out.Write([Text.Encoding]::UTF8.GetString($bytes))"
    );
    run_powershell_dpapi(UNPROTECT_SCRIPT, ciphertext_b64).map(Some)
}

#[cfg(not(windows))]
fn dpapi_protect(_plaintext: &str) -> Result<Option<String>, std::io::Error> {
    let _ = (Command::new, Stdio::piped, Write::write_all);
    Ok(None)
}

#[cfg(not(windows))]
fn dpapi_unprotect(_ciphertext_b64: &str) -> Result<Option<String>, std::io::Error> {
    Ok(None)
}

fn write_atomic(path: &Path, payload: &str) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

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

#[must_use]
pub fn load_persisted_secrets(settings_path: &Path) -> Option<PersistedProviderSecrets> {
    let secrets_path = secrets_path_for(settings_path);
    let raw = match fs::read_to_string(&secrets_path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!(
                event = "provider_secrets_load_failed",
                path = %secrets_path.display(),
                error = %err,
                "failed to read encrypted provider secrets; continuing without saved keys"
            );
            return None;
        }
    };

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let plaintext = match dpapi_unprotect(trimmed) {
        Ok(Some(json)) => json,
        Ok(None) => return None,
        Err(err) => {
            tracing::warn!(
                event = "provider_secrets_decrypt_failed",
                path = %secrets_path.display(),
                error = %err,
                "failed to decrypt Windows DPAPI provider secrets; continuing without saved keys"
            );
            return None;
        }
    };

    match serde_json::from_str::<PersistedProviderSecrets>(&plaintext) {
        Ok(parsed) => Some(parsed),
        Err(err) => {
            tracing::warn!(
                event = "provider_secrets_corrupt",
                path = %secrets_path.display(),
                error = %err,
                "decrypted provider secrets JSON is invalid; continuing without saved keys"
            );
            None
        }
    }
}

pub fn save_persisted_settings(path: &Path, cfg: &HarnessConfig) -> Result<(), std::io::Error> {
    let snapshot = PersistedProviderSettings::from_config(cfg);
    let payload = serde_json::to_string_pretty(&snapshot)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    write_atomic(path, &payload)?;

    let secrets = PersistedProviderSecrets::from_config(cfg);
    let secrets_path = secrets_path_for(path);
    if secrets.is_empty() {
        if let Err(err) = fs::remove_file(&secrets_path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                return Err(err);
            }
        }
        return Ok(());
    }

    let secrets_json = serde_json::to_string(&secrets)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    if let Some(protected) = dpapi_protect(&secrets_json)? {
        write_atomic(&secrets_path, &protected)?;
    }

    Ok(())
}
