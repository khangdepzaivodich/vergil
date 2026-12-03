use crate::config::{HarnessConfig, LayaMode, LayaTriageConfig, ProviderKind, TimeBudgets};
use crate::error::HarnessError;
use crate::orchestrator::BudgetProvider;
use crate::provider::cli_harness::{
    probe_cli_harness, resolve_cli_binary, spawn_cli_login, CliHarnessKind,
};
use crate::provider::openai_compat::discover_provider_models;
use crate::provider::store::{
    default_settings_path, load_persisted_secrets, load_persisted_settings, save_persisted_settings,
};
use crate::provider::{LlmProvider, LlmRequest, ProviderRegistry};
use crate::triage::{
    is_local_laya_checkpoint_ready, LayaSystemOneClient, LayaTriageInput, LayaTriageVerdict,
    LocalLayaRuntime,
};
use shared_contract::{
    mask_api_key_hint, AgentKind, CliAuthStatus, CliHarnessStatus, CliLoginRequest,
    CliLoginResponse, ConnectCliProviderRequest, ConnectCliProviderResponse, LayaModeDto,
    LayaTriageSettingsView, ListProviderModelsRequest, ListProviderModelsResponse,
    OpenAiCompatSettingsView, ProviderKindDto, ProviderSettingsResponse, TestLayaResponse,
    TestProviderResponse, UpdateProviderSettingsRequest,
};
use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const CLI_PROBE_CACHE_TTL: Duration = Duration::from_secs(30);
const HTTP_TEST_TIMEOUT: Duration = Duration::from_secs(6);
const CLI_TEST_TIMEOUT: Duration = Duration::from_secs(20);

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

fn dto_to_cli_kind(dto: ProviderKindDto) -> Option<CliHarnessKind> {
    match dto {
        ProviderKindDto::CliClaude => Some(CliHarnessKind::Claude),
        ProviderKindDto::CliCodex => Some(CliHarnessKind::Codex),
        ProviderKindDto::CliAntigravity => Some(CliHarnessKind::Antigravity),
        ProviderKindDto::OpenaiCompatible => None,
    }
}

struct CachedCliProbe {
    probed_at: Instant,
    statuses: Vec<CliHarnessStatus>,
}

/// Thread-safe runtime manager allowing hot-swapping OpenAI-compatible credentials,
/// 1-click connecting local CLI agent harnesses (`agy`, `codex`, `claude`), and persisting
/// non-secret provider preferences across restarts. Raw API keys are never exposed or stored.
pub struct ProviderManager {
    inner: RwLock<ManagerState>,
    probe_cache: RwLock<Option<CachedCliProbe>>,
    persistence_path: Option<PathBuf>,
    local_laya: Arc<LocalLayaRuntime>,
}

struct ManagerState {
    config: HarnessConfig,
    registry: Arc<ProviderRegistry>,
}

impl ProviderManager {
    pub fn new(config: HarnessConfig) -> Result<Self, HarnessError> {
        Self::with_persistence_path(config, None)
    }

    pub fn with_default_persistence(config: HarnessConfig) -> Result<Self, HarnessError> {
        Self::with_persistence_path(config, default_settings_path())
    }

    pub fn with_persistence_path(
        mut config: HarnessConfig,
        persistence_path: Option<PathBuf>,
    ) -> Result<Self, HarnessError> {
        if let Some(path) = &persistence_path {
            let mut candidate = config.clone();
            let mut changed = false;
            if let Some(persisted) = load_persisted_settings(path) {
                persisted.apply_to(&mut candidate);
                changed = true;
            }
            if let Some(secrets) = load_persisted_secrets(path) {
                secrets.apply_to(&mut candidate);
                changed = true;
            }
            if changed && candidate.validate().is_ok() {
                config = candidate;
            }
        }
        let registry = Arc::new(ProviderRegistry::from_config(&config)?);
        Ok(Self {
            inner: RwLock::new(ManagerState { config, registry }),
            probe_cache: RwLock::new(None),
            persistence_path,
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
    pub fn effective_budgets(&self) -> TimeBudgets {
        match self.inner.read() {
            Ok(guard) => guard.config.effective_budgets(),
            Err(poisoned) => poisoned.into_inner().config.effective_budgets(),
        }
    }

    #[must_use]
    pub fn max_pipeline_budget(&self) -> Duration {
        match self.inner.read() {
            Ok(guard) => guard
                .config
                .budgets
                .total_pipeline_budget
                .max(guard.config.cli_budgets.total_pipeline_budget),
            Err(poisoned) => {
                let cfg = &poisoned.into_inner().config;
                cfg.budgets
                    .total_pipeline_budget
                    .max(cfg.cli_budgets.total_pipeline_budget)
            }
        }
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

    pub async fn warmup_cli_probes(&self) {
        let cfg = self.current_config();
        let statuses = self.probe_all_clis(&cfg).await;
        self.heal_stale_cli_models(&cfg, &statuses);
        let ready_count = statuses
            .iter()
            .filter(|s| s.auth_status == CliAuthStatus::Authenticated)
            .count();
        tracing::info!(
            event = "cli_probes_warmup_complete",
            ready_count,
            "probed local CLI harnesses at startup"
        );
    }

    /// A persisted CLI model that the CLI no longer lists makes every scan fail. Replace it with
    /// the model the probe validated.
    fn heal_stale_cli_models(&self, cfg: &HarnessConfig, statuses: &[CliHarnessStatus]) {
        let mut fixes = BTreeMap::new();
        for status in statuses {
            if status.auth_status != CliAuthStatus::Authenticated
                || status.available_models.is_empty()
            {
                continue;
            }
            let stored = cfg
                .cli_harness
                .model_for(from_provider_dto(status.provider));
            let is_stale = stored.is_some_and(|m| !status.available_models.iter().any(|k| k == m));
            if let (true, Some(valid)) = (is_stale, status.selected_model.as_ref()) {
                tracing::warn!(
                    event = "cli_model_stale_replaced",
                    provider = ?status.provider,
                    stale = stored.unwrap_or_default(),
                    replacement = %valid,
                    "persisted CLI model is no longer offered by the CLI"
                );
                fixes.insert(status.provider, valid.clone());
            }
        }
        if fixes.is_empty() {
            return;
        }
        let patch = UpdateProviderSettingsRequest {
            default_provider: None,
            agent_overrides: None,
            openai_compat: None,
            laya_triage: None,
            cli_models: Some(fixes),
        };
        if let Err(err) = self.update(&patch) {
            tracing::warn!(event = "cli_model_heal_failed", error = %err, "could not persist CLI model fix");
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

    /// Synchronous snapshot using cached CLI probe statuses (or fast binary discovery if unprobed).
    #[must_use]
    pub fn snapshot(&self) -> ProviderSettingsResponse {
        let cfg = self.current_config();
        let cached = self.cached_cli_statuses();
        build_settings_view(&cfg, cached.as_deref())
    }

    /// Async snapshot that probes live CLI auth/models in parallel (cached for 30s unless `force_refresh`).
    pub async fn snapshot_async(&self, force_refresh: bool) -> ProviderSettingsResponse {
        let cfg = self.current_config();
        let statuses = if !force_refresh {
            if let Some(cached) = self.fresh_cached_cli_statuses() {
                cached
            } else {
                self.probe_all_clis(&cfg).await
            }
        } else {
            self.probe_all_clis(&cfg).await
        };
        build_settings_view(&cfg, Some(&statuses))
    }

    pub async fn connect_cli(&self, req: &ConnectCliProviderRequest) -> ConnectCliProviderResponse {
        let Some(cli_kind) = dto_to_cli_kind(req.provider) else {
            return ConnectCliProviderResponse {
                ok: false,
                provider: req.provider,
                auth_status: CliAuthStatus::Unavailable,
                message: "Provider này không phải CLI harness.".to_owned(),
                settings: None,
            };
        };

        let cfg = self.current_config();
        let configured_bin = configured_bin_for(&cfg, cli_kind);
        let requested_model = req
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .or_else(|| cfg.cli_harness.model_for(from_provider_dto(req.provider)));

        let status = probe_cli_harness(cli_kind, configured_bin, requested_model).await;
        if status.auth_status != CliAuthStatus::Authenticated {
            self.invalidate_probe_cache();
            let message = match status.auth_status {
                CliAuthStatus::NeedsLogin => format!(
                    "{} chưa đăng nhập. Bấm Đăng nhập để xác thực trên trình duyệt.",
                    cli_kind.display_name()
                ),
                CliAuthStatus::NotInstalled => {
                    format!("Chưa cài đặt {} trên máy.", cli_kind.display_name())
                }
                CliAuthStatus::Unavailable => status.status_message.unwrap_or_else(|| {
                    format!("{} không khả dụng trên máy.", cli_kind.display_name())
                }),
                CliAuthStatus::Authenticated => String::new(),
            };
            return ConnectCliProviderResponse {
                ok: false,
                provider: req.provider,
                auth_status: status.auth_status,
                message,
                settings: None,
            };
        }

        let mut cli_models = BTreeMap::new();
        if let Some(model) = &status.selected_model {
            cli_models.insert(req.provider, model.clone());
        } else if let Some(explicit) = &req.model {
            cli_models.insert(req.provider, explicit.trim().to_owned());
        }

        // Authentication alone does not prove scans will work (bad model, broken flags), so
        // run one real request with the exact model before persisting the provider.
        let mut verify_cfg = cfg.clone();
        if let Some(model) = cli_models.get(&req.provider) {
            verify_cfg
                .cli_harness
                .set_model(from_provider_dto(req.provider), Some(model.clone()));
        }
        let verification = Self::ping_provider(from_provider_dto(req.provider), verify_cfg).await;
        if !verification.ok {
            return ConnectCliProviderResponse {
                ok: false,
                provider: req.provider,
                auth_status: CliAuthStatus::Unavailable,
                message: format!(
                    "{} đã đăng nhập nhưng không trả lời được yêu cầu thử: {}",
                    cli_kind.display_name(),
                    verification.message
                ),
                settings: None,
            };
        }

        let patch = UpdateProviderSettingsRequest {
            default_provider: Some(req.provider),
            agent_overrides: Some(BTreeMap::new()),
            openai_compat: None,
            laya_triage: None,
            cli_models: if cli_models.is_empty() {
                None
            } else {
                Some(cli_models)
            },
        };

        if let Err(err) = self.update(&patch) {
            return ConnectCliProviderResponse {
                ok: false,
                provider: req.provider,
                auth_status: CliAuthStatus::Unavailable,
                message: format!("Không thể kích hoạt {}: {err}", cli_kind.display_name()),
                settings: None,
            };
        }

        let fresh_settings = self.snapshot_async(true).await;
        ConnectCliProviderResponse {
            ok: true,
            provider: req.provider,
            auth_status: CliAuthStatus::Authenticated,
            message: format!("Đã kết nối {}.", cli_kind.display_name()),
            settings: Some(fresh_settings),
        }
    }

    pub async fn start_cli_login(&self, req: &CliLoginRequest) -> CliLoginResponse {
        let Some(cli_kind) = dto_to_cli_kind(req.provider) else {
            return CliLoginResponse {
                started: false,
                provider: req.provider,
                auth_status: CliAuthStatus::Unavailable,
                message: "Provider này không phải CLI harness.".to_owned(),
            };
        };
        let cfg = self.current_config();
        let configured_bin = configured_bin_for(&cfg, cli_kind);
        self.invalidate_probe_cache();
        spawn_cli_login(cli_kind, configured_bin).await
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
        if let Some(cli_models) = &patch.cli_models {
            for (&dto, model) in cli_models {
                if dto.is_cli() {
                    let trimmed = model.trim();
                    let val = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_owned())
                    };
                    next.cli_harness.set_model(from_provider_dto(dto), val);
                }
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
            if let Some(api_format) = compat.api_format {
                next.openai_compat.api_format = api_format;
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
        let cached = self.cached_cli_statuses();
        let view = build_settings_view(&next, cached.as_deref());
        guard.config = next.clone();
        guard.registry = new_registry;
        drop(guard);

        if let Some(path) = &self.persistence_path {
            if let Err(err) = save_persisted_settings(path, &next) {
                tracing::warn!(
                    event = "provider_settings_save_failed",
                    path = %path.display(),
                    error = %err,
                    "failed to persist provider settings to local file"
                );
            }
        }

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

        Self::ping_provider(kind, cfg).await
    }

    pub async fn list_remote_models(
        &self,
        req: &ListProviderModelsRequest,
    ) -> ListProviderModelsResponse {
        let cfg = self.current_config();
        let explicit_key = req
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());

        let effective_key = match explicit_key {
            Some(k) => k.to_owned(),
            None if same_provider_origin(&req.base_url, &cfg.openai_compat.base_url) => {
                cfg.openai_compat.api_key
            }
            None => String::new(),
        };

        discover_provider_models(
            &req.base_url,
            &effective_key,
            req.api_format,
            Duration::from_secs(10),
        )
        .await
    }

    /// Sends one real JSON request through `kind` so a "connected" state means a model answered.
    async fn ping_provider(kind: ProviderKind, cfg: HarnessConfig) -> TestProviderResponse {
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
        let timeout = if kind.is_cli() {
            CLI_TEST_TIMEOUT
        } else {
            HTTP_TEST_TIMEOUT
        };
        let ping_req = LlmRequest::text_json(
            "Reply ONLY with valid JSON object {\"ok\": true}.",
            "ping",
            timeout,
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

    fn current_config(&self) -> HarnessConfig {
        match self.inner.read() {
            Ok(guard) => guard.config.clone(),
            Err(poisoned) => poisoned.into_inner().config.clone(),
        }
    }

    fn cached_cli_statuses(&self) -> Option<Vec<CliHarnessStatus>> {
        match self.probe_cache.read() {
            Ok(guard) => guard.as_ref().map(|c| c.statuses.clone()),
            Err(poisoned) => poisoned.into_inner().as_ref().map(|c| c.statuses.clone()),
        }
    }

    fn fresh_cached_cli_statuses(&self) -> Option<Vec<CliHarnessStatus>> {
        match self.probe_cache.read() {
            Ok(guard) => guard
                .as_ref()
                .filter(|c| c.probed_at.elapsed() < CLI_PROBE_CACHE_TTL)
                .map(|c| c.statuses.clone()),
            Err(poisoned) => poisoned
                .into_inner()
                .as_ref()
                .filter(|c| c.probed_at.elapsed() < CLI_PROBE_CACHE_TTL)
                .map(|c| c.statuses.clone()),
        }
    }

    fn invalidate_probe_cache(&self) {
        if let Ok(mut guard) = self.probe_cache.write() {
            *guard = None;
        }
    }

    async fn probe_all_clis(&self, cfg: &HarnessConfig) -> Vec<CliHarnessStatus> {
        let (claude, codex, agy) = tokio::join!(
            probe_cli_harness(
                CliHarnessKind::Claude,
                &cfg.cli_harness.claude_bin,
                cfg.cli_harness.claude_model.as_deref(),
            ),
            probe_cli_harness(
                CliHarnessKind::Codex,
                &cfg.cli_harness.codex_bin,
                cfg.cli_harness.codex_model.as_deref(),
            ),
            probe_cli_harness(
                CliHarnessKind::Antigravity,
                &cfg.cli_harness.antigravity_bin,
                cfg.cli_harness.antigravity_model.as_deref(),
            ),
        );
        let statuses = vec![claude, codex, agy];
        if let Ok(mut guard) = self.probe_cache.write() {
            *guard = Some(CachedCliProbe {
                probed_at: Instant::now(),
                statuses: statuses.clone(),
            });
        }
        statuses
    }
}

impl BudgetProvider for ProviderManager {
    fn time_budgets(&self) -> TimeBudgets {
        self.effective_budgets()
    }
}

fn configured_bin_for(cfg: &HarnessConfig, kind: CliHarnessKind) -> &str {
    match kind {
        CliHarnessKind::Claude => &cfg.cli_harness.claude_bin,
        CliHarnessKind::Codex => &cfg.cli_harness.codex_bin,
        CliHarnessKind::Antigravity => &cfg.cli_harness.antigravity_bin,
    }
}

fn build_settings_view(
    cfg: &HarnessConfig,
    probed_clis: Option<&[CliHarnessStatus]>,
) -> ProviderSettingsResponse {
    let mut agent_overrides = BTreeMap::new();
    for (&agent, &kind) in &cfg.agent_provider_overrides {
        agent_overrides.insert(agent, to_provider_dto(kind));
    }

    let api_key_hint = mask_api_key_hint(&cfg.openai_compat.api_key);
    let has_api_key = api_key_hint.is_some();

    let cli_harnesses = if let Some(cached) = probed_clis {
        cached
            .iter()
            .map(|item| {
                let mut entry = item.clone();
                if let Some(model) = cfg.cli_harness.model_for(from_provider_dto(entry.provider)) {
                    let still_offered = entry.available_models.is_empty()
                        || entry.available_models.iter().any(|m| m == model);
                    if still_offered {
                        entry.selected_model = Some(model.to_owned());
                    }
                }
                entry
            })
            .collect()
    } else {
        vec![
            quick_cli_status(
                CliHarnessKind::Claude,
                &cfg.cli_harness.claude_bin,
                cfg.cli_harness.claude_model.as_deref(),
            ),
            quick_cli_status(
                CliHarnessKind::Codex,
                &cfg.cli_harness.codex_bin,
                cfg.cli_harness.codex_model.as_deref(),
            ),
            quick_cli_status(
                CliHarnessKind::Antigravity,
                &cfg.cli_harness.antigravity_bin,
                cfg.cli_harness.antigravity_model.as_deref(),
            ),
        ]
    };

    let laya_key_hint = mask_api_key_hint(&cfg.laya_triage.api_key);

    ProviderSettingsResponse {
        default_provider: to_provider_dto(cfg.default_provider),
        agent_overrides,
        openai_compat: OpenAiCompatSettingsView {
            base_url: cfg.openai_compat.base_url.clone(),
            model: cfg.openai_compat.model.clone(),
            vision_model: cfg.openai_compat.vision_model.clone(),
            api_format: cfg.openai_compat.api_format,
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

fn same_provider_origin(a: &str, b: &str) -> bool {
    let origin_of = |raw: &str| -> Option<String> {
        let trimmed = raw.trim();
        let scheme_end = trimmed.find("://")?;
        let after = &trimmed[scheme_end + 3..];
        let end = after.find(['/', '?']).unwrap_or(after.len());
        Some(trimmed[..scheme_end + 3 + end].to_ascii_lowercase())
    };
    matches!((origin_of(a), origin_of(b)), (Some(x), Some(y)) if x == y)
}

fn quick_cli_status(
    kind: CliHarnessKind,
    configured_bin: &str,
    selected_model: Option<&str>,
) -> CliHarnessStatus {
    let resolved = resolve_cli_binary(kind, configured_bin);
    let is_available = resolved.is_some();
    let binary = resolved
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or(configured_bin)
        .to_owned();
    CliHarnessStatus {
        provider: kind.provider_dto(),
        binary,
        is_available,
        auth_status: if is_available {
            CliAuthStatus::NeedsLogin
        } else {
            CliAuthStatus::NotInstalled
        },
        account_label: None,
        selected_model: selected_model.map(str::to_owned),
        available_models: Vec::new(),
        status_message: None,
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
