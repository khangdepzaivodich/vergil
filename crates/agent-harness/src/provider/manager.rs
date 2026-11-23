use crate::config::{HarnessConfig, LayaMode, LayaTriageConfig, ProviderKind};
use crate::error::HarnessError;
use crate::provider::{LlmProvider, LlmRequest, ProviderRegistry};
use crate::triage::{
    is_local_laya_checkpoint_ready, LayaSystemOneClient, LayaTriageInput, LayaTriageVerdict,
    LocalLayaRuntime,
};
use shared_contract::{
    mask_api_key_hint, AgentKind, CliHarnessStatus, LayaModeDto, LayaTriageSettingsView,
    OpenAiCompatSettingsView, ProviderKindDto, ProviderSettingsResponse, TestLayaResponse,
    TestProviderResponse, UpdateProviderSettingsRequest,
};
use std::collections::BTreeMap;
use std::env;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[must_use]
pub fn to_provider_dto(kind: ProviderKind) -> ProviderKindDto {
    match kind {
        ProviderKind::OpenAiCompatible => ProviderKindDto::OpenaiCompatible,
        ProviderKind::CliClaude => ProviderKindDto::CliClaude,
        ProviderKind::CliCodex => ProviderKindDto::CliCodex,
        ProviderKind::CliAntigravity => ProviderKindDto::CliAntigravity,
    }
}

#[must_use]
pub fn from_provider_dto(dto: ProviderKindDto) -> ProviderKind {
    match dto {
        ProviderKindDto::OpenaiCompatible => ProviderKind::OpenAiCompatible,
        ProviderKindDto::CliClaude => ProviderKind::CliClaude,
        ProviderKindDto::CliCodex => ProviderKind::CliCodex,
        ProviderKindDto::CliAntigravity => ProviderKind::CliAntigravity,
    }
}

/// Thread-safe runtime manager allowing hot-swapping OpenAI-compatible credentials and
/// switching between external CLI agent harnesses (`claude`, `codex`, `antigravity`) without
/// restarting the backend server. Raw API keys are never exposed via `snapshot()`.
pub struct ProviderManager {
    inner: RwLock<ManagerState>,
    local_laya: Arc<LocalLayaRuntime>,
}

struct ManagerState {
    config: HarnessConfig,
    registry: Arc<ProviderRegistry>,
}

impl ProviderManager {
    pub fn new(config: HarnessConfig) -> Result<Self, HarnessError> {
        let registry = Arc::new(ProviderRegistry::from_config(&config)?);
        Ok(Self {
            inner: RwLock::new(ManagerState { config, registry }),
            local_laya: Arc::new(LocalLayaRuntime::new()),
        })
    }

    #[must_use]
    pub fn current_registry(&self) -> Arc<ProviderRegistry> {
        match self.inner.read() {
            Ok(guard) => Arc::clone(&guard.registry),
            Err(poisoned) => Arc::clone(&poisoned.into_inner().registry),
        }
    }

    #[must_use]
    pub fn for_agent(&self, kind: AgentKind) -> Arc<dyn LlmProvider> {
        self.current_registry().for_agent(kind)
    }

    #[must_use]
    pub fn active_backend_label(&self) -> String {
        match self.inner.read() {
            Ok(guard) => guard.config.default_provider.as_str().to_owned(),
            Err(poisoned) => poisoned
                .into_inner()
                .config
                .default_provider
                .as_str()
                .to_owned(),
        }
    }

    #[must_use]
    pub fn laya_config(&self) -> LayaTriageConfig {
        match self.inner.read() {
            Ok(guard) => guard.config.laya_triage.clone(),
            Err(poisoned) => poisoned.into_inner().config.laya_triage.clone(),
        }
    }

    pub async fn warmup_local_laya(&self) {
        let cfg = self.laya_config();
        if !cfg.enabled || cfg.mode != LayaMode::LocalEmbedded {
            return;
        }
        match self.local_laya.warmup(&cfg).await {
            Ok(label) => {
                tracing::info!(
                    event = "laya_local_warmup_complete",
                    model = %label,
                    "embedded Laya System 1 model warmed up and ready"
                );
            }
            Err(err) => {
                tracing::warn!(
                    event = "laya_local_warmup_failed",
                    error = %err,
                    "embedded Laya System 1 warmup failed"
                );
            }
        }
    }

    pub async fn evaluate_laya(
        &self,
        input: &LayaTriageInput<'_>,
    ) -> Result<LayaTriageVerdict, HarnessError> {
        let cfg = self.laya_config();
        match cfg.mode {
            LayaMode::LocalEmbedded => self.local_laya.evaluate(&cfg, input).await,
            LayaMode::RemoteHttp => LayaSystemOneClient::new(cfg)?.evaluate(input).await,
        }
    }

    pub async fn test_laya_connection(&self) -> TestLayaResponse {
        let cfg = self.laya_config();
        match cfg.mode {
            LayaMode::LocalEmbedded => self.local_laya.test_connection(&cfg).await,
            LayaMode::RemoteHttp => match LayaSystemOneClient::new(cfg) {
                Ok(client) => client.test_connection().await,
                Err(err) => TestLayaResponse {
                    ok: false,
                    model: None,
                    latency_ms: 0,
                    message: err.to_string(),
                },
            },
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> ProviderSettingsResponse {
        let cfg = match self.inner.read() {
            Ok(guard) => guard.config.clone(),
            Err(poisoned) => poisoned.into_inner().config.clone(),
        };
        build_settings_view(&cfg)
    }

    pub fn update(
        &self,
        patch: &UpdateProviderSettingsRequest,
    ) -> Result<ProviderSettingsResponse, HarnessError> {
        let mut guard = self.inner.write().map_err(|_| HarnessError::Provider {
            retryable: false,
            message: "provider manager lock poisoned".to_owned(),
        })?;

        let mut next = guard.config.clone();

        if let Some(default_dto) = patch.default_provider {
            next.default_provider = from_provider_dto(default_dto);
        }
        if let Some(overrides) = &patch.agent_overrides {
            next.agent_provider_overrides.clear();
            for (&agent, &dto) in overrides {
                next.agent_provider_overrides
                    .insert(agent, from_provider_dto(dto));
            }
        }
        if let Some(compat) = &patch.openai_compat {
            if let Some(base_url) = &compat.base_url {
                next.openai_compat.base_url = base_url.trim().to_owned();
            }
            if let Some(model) = &compat.model {
                next.openai_compat.model = model.trim().to_owned();
            }
            if let Some(vision_model) = &compat.vision_model {
                let trimmed = vision_model.trim();
                next.openai_compat.vision_model = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_owned())
                };
            }
            if let Some(api_key) = &compat.api_key {
                next.openai_compat.api_key = api_key.trim().to_owned();
            }
        }
        if let Some(laya) = &patch.laya_triage {
            if let Some(enabled) = laya.enabled {
                next.laya_triage.enabled = enabled;
            }
            if let Some(mode) = laya.mode {
                next.laya_triage.mode = match mode {
                    LayaModeDto::LocalEmbedded => LayaMode::LocalEmbedded,
                    LayaModeDto::RemoteHttp => LayaMode::RemoteHttp,
                };
            }
            if let Some(variant) = &laya.variant {
                let trimmed = variant.trim();
                if !trimmed.is_empty() {
                    next.laya_triage.variant = trimmed.to_owned();
                }
            }
            if let Some(base_url) = &laya.base_url {
                next.laya_triage.base_url = base_url.trim().to_owned();
            }
            if let Some(api_key) = &laya.api_key {
                next.laya_triage.api_key = api_key.trim().to_owned();
            }
            if let Some(model) = &laya.model {
                let trimmed = model.trim();
                next.laya_triage.model = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_owned())
                };
            }
            if let Some(threshold) = laya.threshold {
                next.laya_triage.threshold = threshold;
            }
        }

        next.validate()?;
        let new_registry = Arc::new(ProviderRegistry::from_config(&next)?);
        let view = build_settings_view(&next);
        guard.config = next;
        guard.registry = new_registry;
        Ok(view)
    }

    pub async fn test_connection(&self, target: Option<ProviderKindDto>) -> TestProviderResponse {
        let (kind, cfg) = {
            let guard = match self.inner.read() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let kind = target.map_or(guard.config.default_provider, from_provider_dto);
            (kind, guard.config.clone())
        };

        let started = Instant::now();
        let dto = to_provider_dto(kind);

        let mut temp_cfg = cfg;
        temp_cfg.default_provider = kind;
        temp_cfg.agent_provider_overrides.clear();

        let registry = match ProviderRegistry::from_config(&temp_cfg) {
            Ok(reg) => reg,
            Err(err) => {
                return TestProviderResponse {
                    ok: false,
                    provider: dto,
                    model: None,
                    latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
                    message: err.to_string(),
                };
            }
        };

        let provider = registry.for_agent(AgentKind::Domain);
        let ping_req = LlmRequest::text_json(
            "Reply ONLY with valid JSON object {\"ok\": true}.",
            "ping",
            Duration::from_secs(6),
        );

        match provider.complete_json(&ping_req).await {
            Ok(resp) => TestProviderResponse {
                ok: true,
                provider: dto,
                model: Some(resp.model),
                latency_ms: resp.latency_ms,
                message: "Connected and verified JSON response".to_owned(),
            },
            Err(err) => TestProviderResponse {
                ok: false,
                provider: dto,
                model: None,
                latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
                message: err.to_string(),
            },
        }
    }
}

fn build_settings_view(cfg: &HarnessConfig) -> ProviderSettingsResponse {
    let mut agent_overrides = BTreeMap::new();
    for (&agent, &kind) in &cfg.agent_provider_overrides {
        agent_overrides.insert(agent, to_provider_dto(kind));
    }

    let api_key_hint = mask_api_key_hint(&cfg.openai_compat.api_key);
    let has_api_key = api_key_hint.is_some();

    let cli_harnesses = vec![
        CliHarnessStatus {
            provider: ProviderKindDto::CliClaude,
            binary: cfg.cli_harness.claude_bin.clone(),
            is_available: is_binary_available(&cfg.cli_harness.claude_bin),
        },
        CliHarnessStatus {
            provider: ProviderKindDto::CliCodex,
            binary: cfg.cli_harness.codex_bin.clone(),
            is_available: is_binary_available(&cfg.cli_harness.codex_bin),
        },
        CliHarnessStatus {
            provider: ProviderKindDto::CliAntigravity,
            binary: cfg.cli_harness.antigravity_bin.clone(),
            is_available: is_binary_available(&cfg.cli_harness.antigravity_bin),
        },
    ];

    let laya_key_hint = mask_api_key_hint(&cfg.laya_triage.api_key);

    ProviderSettingsResponse {
        default_provider: to_provider_dto(cfg.default_provider),
        agent_overrides,
        openai_compat: OpenAiCompatSettingsView {
            base_url: cfg.openai_compat.base_url.clone(),
            model: cfg.openai_compat.model.clone(),
            vision_model: cfg.openai_compat.vision_model.clone(),
            has_api_key,
            api_key_hint,
        },
        cli_harnesses,
        laya_triage: LayaTriageSettingsView {
            enabled: cfg.laya_triage.enabled,
            mode: match cfg.laya_triage.mode {
                LayaMode::LocalEmbedded => LayaModeDto::LocalEmbedded,
                LayaMode::RemoteHttp => LayaModeDto::RemoteHttp,
            },
            variant: cfg.laya_triage.variant.clone(),
            model_ready: is_local_laya_checkpoint_ready(&cfg.laya_triage),
            base_url: cfg.laya_triage.base_url.clone(),
            model: cfg.laya_triage.model.clone(),
            threshold: cfg.laya_triage.threshold,
            has_api_key: laya_key_hint.is_some(),
            api_key_hint: laya_key_hint,
        },
    }
}

/// Checks if a configured CLI harness executable exists on disk or in `PATH` without spawning a shell.
#[must_use]
pub fn is_binary_available(binary: &str) -> bool {
    let trimmed = binary.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    if path.components().count() > 1 {
        return path.is_file();
    }
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    let exts: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    for dir in env::split_paths(&path_var) {
        for ext in exts {
            let candidate = if ext.is_empty() {
                dir.join(trimmed)
            } else {
                dir.join(format!("{trimmed}{ext}"))
            };
            if candidate.is_file() {
                return true;
            }
        }
    }
    false
}
