use crate::error::HarnessError;
use crate::guardrails::extract_json_value;
use crate::provider::{LlmJsonResponse, LlmProvider, LlmRequest};
use async_trait::async_trait;
use metrics::{counter, histogram};
use shared_contract::{CliAuthStatus, CliHarnessStatus, CliLoginResponse, ProviderKindDto};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use uuid::Uuid;

const DEFAULT_ALLOWED_BINARIES: &[&str] = &["claude", "codex", "antigravity", "agy"];
// `agy models` alone takes ~2.5s and startup probes run alongside Laya warmup, so 3.5s was flaky.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_WINDOWS_ARG_PROMPT_CHARS: usize = 26_000;
const MAX_STDERR_SNIPPET_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliHarnessKind {
    Claude,
    Codex,
    Antigravity,
}

impl CliHarnessKind {
    #[must_use]
    pub const fn provider_name(self) -> &'static str {
        match self {
            Self::Claude => "cli_claude",
            Self::Codex => "cli_codex",
            Self::Antigravity => "cli_antigravity",
        }
    }

    #[must_use]
    pub const fn provider_dto(self) -> ProviderKindDto {
        match self {
            Self::Claude => ProviderKindDto::CliClaude,
            Self::Codex => ProviderKindDto::CliCodex,
            Self::Antigravity => ProviderKindDto::CliAntigravity,
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude CLI",
            Self::Codex => "Codex CLI",
            Self::Antigravity => "Antigravity CLI",
        }
    }

    #[must_use]
    pub fn default_args(self) -> Vec<String> {
        match self {
            Self::Claude => vec![
                "--print".to_owned(),
                "--output-format".to_owned(),
                "json".to_owned(),
            ],
            Self::Codex => vec![
                "exec".to_owned(),
                "-".to_owned(),
                "--ignore-user-config".to_owned(),
                "--skip-git-repo-check".to_owned(),
                "--ephemeral".to_owned(),
                "-s".to_owned(),
                "read-only".to_owned(),
                "-c".to_owned(),
                "model_reasoning_effort=\"low\"".to_owned(),
            ],
            // Antigravity encodes reasoning effort in the model name (`...-low`), and some models
            // reject an explicit `--effort`, so effort is never passed as a separate flag.
            Self::Antigravity => vec![
                "--output-format".to_owned(),
                "json".to_owned(),
                "--disable-slash-commands".to_owned(),
            ],
        }
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn create() -> Result<Self, HarnessError> {
        let dir = env::temp_dir().join(format!("vergil-cli-dir-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).map_err(|err| HarnessError::Provider {
            retryable: false,
            message: format!("failed to create isolated CLI temp dir: {err}"),
        })?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct TempFileGuard(PathBuf);

impl TempFileGuard {
    fn new_path(prefix: &str) -> Self {
        Self(env::temp_dir().join(format!("{prefix}-{}.txt", Uuid::new_v4())))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Resolves an allowlisted CLI binary across explicit path, `PATH`, and known OS install locations.
/// On Windows, strictly prefers native `.exe` binaries so execution never needs `cmd /C`.
#[must_use]
pub fn resolve_cli_binary(kind: CliHarnessKind, configured_bin: &str) -> Option<PathBuf> {
    let trimmed = configured_bin.trim();
    if !trimmed.is_empty() && validate_allowed_binary(trimmed, DEFAULT_ALLOWED_BINARIES).is_ok() {
        let explicit_path = Path::new(trimmed);
        if explicit_path.components().count() > 1 {
            if explicit_path.is_file() && is_direct_executable(explicit_path) {
                return Some(explicit_path.to_path_buf());
            }
            return None;
        }
    }

    let mut candidate_names: Vec<&str> = Vec::new();
    if !trimmed.is_empty() && validate_allowed_binary(trimmed, DEFAULT_ALLOWED_BINARIES).is_ok() {
        candidate_names.push(trimmed);
    }
    match kind {
        CliHarnessKind::Antigravity => {
            push_unique(&mut candidate_names, "agy");
            push_unique(&mut candidate_names, "antigravity");
        }
        CliHarnessKind::Codex => {
            push_unique(&mut candidate_names, "codex");
        }
        CliHarnessKind::Claude => {
            push_unique(&mut candidate_names, "claude");
        }
    }

    if let Some(path_var) = env::var_os("PATH") {
        let exts: &[&str] = if cfg!(windows) { &[".exe", ""] } else { &[""] };
        for name in &candidate_names {
            for dir in env::split_paths(&path_var) {
                for ext in exts {
                    let candidate = if ext.is_empty() || name.to_ascii_lowercase().ends_with(ext) {
                        dir.join(name)
                    } else {
                        dir.join(format!("{name}{ext}"))
                    };
                    if candidate.is_file()
                        && is_direct_executable(&candidate)
                        && candidate.to_str().is_some_and(|s| {
                            validate_allowed_binary(s, DEFAULT_ALLOWED_BINARIES).is_ok()
                        })
                    {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    if let Some(found) = npm_shim_native_binary(kind) {
        return Some(found);
    }

    standard_install_candidates(kind)
        .into_iter()
        .find(|candidate| {
            candidate.is_file()
                && is_direct_executable(candidate)
                && candidate
                    .to_str()
                    .is_some_and(|s| validate_allowed_binary(s, DEFAULT_ALLOWED_BINARIES).is_ok())
        })
}

/// Windows npm installs expose `claude.cmd` whose `bin\claude.exe` is only a tiny launcher stub;
/// the runnable native binary ships in a nested platform package. Resolve that real binary so
/// Claude works without `cmd /C`. The size floor rejects the stub.
fn npm_shim_native_binary(kind: CliHarnessKind) -> Option<PathBuf> {
    const MIN_NATIVE_BYTES: u64 = 1_000_000;
    if !cfg!(windows) || kind != CliHarnessKind::Claude {
        return None;
    }
    let path_var = env::var_os("PATH")?;
    let package = ["node_modules", "@anthropic-ai", "claude-code"];
    for dir in env::split_paths(&path_var) {
        if !dir.join("claude.cmd").is_file() {
            continue;
        }
        let pkg_root: PathBuf = package.iter().fold(dir.clone(), |acc, part| acc.join(part));
        let nested = pkg_root.join("node_modules").join("@anthropic-ai");
        for candidate in [
            nested.join("claude-code-win32-x64").join("claude.exe"),
            nested.join("claude-code-win32-arm64").join("claude.exe"),
            pkg_root.join("bin").join("claude.exe"),
        ] {
            if candidate
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() >= MIN_NATIVE_BYTES)
            {
                return Some(candidate);
            }
        }
    }
    None
}

fn push_unique<'a>(list: &mut Vec<&'a str>, value: &'a str) {
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(value))
    {
        list.push(value);
    }
}

fn is_direct_executable(path: &Path) -> bool {
    if cfg!(windows) {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    } else {
        true
    }
}

fn has_windows_script_shim(kind: CliHarnessKind) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let name = match kind {
        CliHarnessKind::Claude => "claude",
        CliHarnessKind::Codex => "codex",
        CliHarnessKind::Antigravity => "agy",
    };
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&path_var) {
        for ext in [".cmd", ".ps1", ".bat"] {
            if dir.join(format!("{name}{ext}")).is_file() {
                return true;
            }
        }
    }
    false
}

fn standard_install_candidates(kind: CliHarnessKind) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(windows) {
        let local_app_data = env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let user_profile = env::var_os("USERPROFILE").map(PathBuf::from);
        match kind {
            CliHarnessKind::Antigravity => {
                if let Some(local) = &local_app_data {
                    out.push(local.join("agy").join("bin").join("agy.exe"));
                    out.push(local.join("Programs").join("agy").join("agy.exe"));
                }
                if let Some(home) = &user_profile {
                    out.push(home.join(".gemini").join("bin").join("agy.exe"));
                    out.push(home.join(".local").join("bin").join("agy.exe"));
                }
            }
            CliHarnessKind::Codex => {
                if let Some(local) = &local_app_data {
                    out.push(
                        local
                            .join("Programs")
                            .join("OpenAI")
                            .join("Codex")
                            .join("bin")
                            .join("codex.exe"),
                    );
                }
                if let Some(home) = &user_profile {
                    out.push(home.join(".local").join("bin").join("codex.exe"));
                }
            }
            CliHarnessKind::Claude => {
                if let Some(home) = &user_profile {
                    out.push(home.join(".local").join("bin").join("claude.exe"));
                }
                if let Some(local) = &local_app_data {
                    out.push(local.join("Programs").join("claude").join("claude.exe"));
                    out.push(local.join("AnthropicClaude").join("claude.exe"));
                }
            }
        }
    } else {
        let home = env::var_os("HOME").map(PathBuf::from);
        let names: &[&str] = match kind {
            CliHarnessKind::Antigravity => &["agy", "antigravity"],
            CliHarnessKind::Codex => &["codex"],
            CliHarnessKind::Claude => &["claude"],
        };
        for name in names {
            if let Some(h) = &home {
                if kind == CliHarnessKind::Antigravity {
                    out.push(h.join(".gemini").join("bin").join(name));
                }
                out.push(h.join(".local").join("bin").join(name));
            }
            out.push(PathBuf::from("/usr/local/bin").join(name));
            out.push(PathBuf::from("/opt/homebrew/bin").join(name));
        }
    }
    out
}

/// Safe subprocess adapter for external agent harnesses (`claude`, `codex`, `antigravity`, `agy`).
/// Executes directly via OS argument arrays (`kill_on_drop(true)`), never through a shell.
pub struct CliHarnessProvider {
    provider_name: String,
    kind: CliHarnessKind,
    binary: String,
    model: Option<String>,
    custom_args: Option<Vec<String>>,
}

impl CliHarnessProvider {
    pub fn new(kind: CliHarnessKind, binary: impl Into<String>) -> Result<Self, HarnessError> {
        Self::with_model(kind, binary, None)
    }

    pub fn with_model(
        kind: CliHarnessKind,
        binary: impl Into<String>,
        model: Option<String>,
    ) -> Result<Self, HarnessError> {
        let raw = binary.into().trim().to_owned();
        validate_allowed_binary(&raw, DEFAULT_ALLOWED_BINARIES)?;
        let resolved = resolve_cli_binary(kind, &raw)
            .and_then(|p| p.to_str().map(str::to_owned))
            .unwrap_or(raw);
        let cleaned_model = model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
        Ok(Self {
            provider_name: kind.provider_name().to_owned(),
            kind,
            binary: resolved,
            model: cleaned_model,
            custom_args: None,
        })
    }

    pub fn with_custom_allowlist(
        provider_name: impl Into<String>,
        binary: impl Into<String>,
        args: Vec<String>,
        allowed_basenames: &[&str],
    ) -> Result<Self, HarnessError> {
        let bin = binary.into().trim().to_owned();
        validate_allowed_binary(&bin, allowed_basenames)?;
        Ok(Self {
            provider_name: provider_name.into(),
            kind: CliHarnessKind::Claude,
            binary: bin,
            model: None,
            custom_args: Some(args),
        })
    }
}

fn validate_allowed_binary(binary: &str, allowed_basenames: &[&str]) -> Result<(), HarnessError> {
    if binary.is_empty() || binary.contains(['\0', '\n', '\r', '|', ';', '&', '`', '$', '>', '<']) {
        return Err(HarnessError::DisallowedCliBinary(binary.to_owned()));
    }
    let stem = binary
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    let normalized = stem
        .strip_suffix(".exe")
        .or_else(|| stem.strip_suffix(".cmd"))
        .or_else(|| stem.strip_suffix(".bat"))
        .unwrap_or(&stem);

    if allowed_basenames
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(normalized))
    {
        Ok(())
    } else {
        Err(HarnessError::DisallowedCliBinary(binary.to_owned()))
    }
}

/// Unwraps structured JSON envelopes emitted by `agy --output-format json` or
/// `claude --output-format json` into the inner model text before JSON extraction.
pub fn unwrap_cli_response_text(
    kind: CliHarnessKind,
    raw_stdout: &str,
) -> Result<String, HarnessError> {
    let trimmed = raw_stdout.trim();
    if trimmed.is_empty() {
        return Err(HarnessError::InvalidJson(
            "CLI harness returned empty stdout".to_owned(),
        ));
    }

    if let Ok(envelope) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(obj) = envelope.as_object() {
            match kind {
                CliHarnessKind::Antigravity => {
                    if let Some(status) = obj.get("status").and_then(serde_json::Value::as_str) {
                        if !status.eq_ignore_ascii_case("SUCCESS") {
                            let err_msg = obj
                                .get("error")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or(status);
                            return Err(HarnessError::Provider {
                                retryable: false,
                                message: format!("Antigravity CLI returned status {err_msg}"),
                            });
                        }
                    }
                    if let Some(resp) = obj.get("response").and_then(serde_json::Value::as_str) {
                        return Ok(resp.to_owned());
                    }
                }
                CliHarnessKind::Claude => {
                    if obj
                        .get("is_error")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false)
                    {
                        let err_msg = obj
                            .get("result")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("Claude CLI reported an error");
                        return Err(HarnessError::Provider {
                            retryable: false,
                            message: err_msg.to_owned(),
                        });
                    }
                    if let Some(res) = obj.get("result").and_then(serde_json::Value::as_str) {
                        return Ok(res.to_owned());
                    }
                }
                CliHarnessKind::Codex => {}
            }
        }
    }

    Ok(trimmed.to_owned())
}

/// Probes local CLI availability, authentication status, and available models in `<= 3.5s`.
pub async fn probe_cli_harness(
    kind: CliHarnessKind,
    configured_bin: &str,
    selected_model: Option<&str>,
) -> CliHarnessStatus {
    let Some(resolved) = resolve_cli_binary(kind, configured_bin) else {
        let (auth_status, status_message) = if has_windows_script_shim(kind) {
            (
                CliAuthStatus::Unavailable,
                Some(
                    "Chỉ tìm thấy shim npm (.cmd/.ps1); cần cài binary .exe gốc hợp lệ.".to_owned(),
                ),
            )
        } else {
            (CliAuthStatus::NotInstalled, None)
        };
        return CliHarnessStatus {
            provider: kind.provider_dto(),
            binary: configured_bin.to_owned(),
            is_available: false,
            auth_status,
            account_label: None,
            selected_model: selected_model.map(str::to_owned),
            available_models: Vec::new(),
            status_message,
        };
    };

    let binary_display = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(configured_bin)
        .to_owned();

    match kind {
        CliHarnessKind::Antigravity => {
            probe_antigravity(&resolved, &binary_display, selected_model).await
        }
        CliHarnessKind::Codex => probe_codex(&resolved, &binary_display, selected_model).await,
        CliHarnessKind::Claude => probe_claude(&resolved, &binary_display, selected_model).await,
    }
}

async fn run_probe_command(binary: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .map_err(|err| format!("không thể chạy binary: {err}"))?;

    match tokio::time::timeout(PROBE_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(err)) => Err(format!("lỗi đọc kết quả CLI: {err}")),
        Err(_) => Err("quá thời gian kiểm tra trạng thái CLI".to_owned()),
    }
}

async fn probe_antigravity(
    binary: &Path,
    binary_display: &str,
    selected_model: Option<&str>,
) -> CliHarnessStatus {
    match run_probe_command(binary, &["models"]).await {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let models = parse_agy_models(&stdout);

            if out.status.success() && !models.is_empty() {
                let chosen = choose_agy_model(selected_model, &models);
                CliHarnessStatus {
                    provider: ProviderKindDto::CliAntigravity,
                    binary: binary_display.to_owned(),
                    is_available: true,
                    auth_status: CliAuthStatus::Authenticated,
                    account_label: Some("Antigravity CLI".to_owned()),
                    selected_model: chosen,
                    available_models: models,
                    status_message: None,
                }
            } else {
                let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
                let auth_status = if combined.contains("login")
                    || combined.contains("auth")
                    || combined.contains("sign in")
                    || combined.contains("unauthorized")
                {
                    CliAuthStatus::NeedsLogin
                } else {
                    CliAuthStatus::Unavailable
                };
                let snippet = short_snippet(&stderr, &stdout);
                CliHarnessStatus {
                    provider: ProviderKindDto::CliAntigravity,
                    binary: binary_display.to_owned(),
                    is_available: auth_status == CliAuthStatus::NeedsLogin,
                    auth_status,
                    account_label: None,
                    selected_model: selected_model.map(str::to_owned),
                    available_models: Vec::new(),
                    status_message: Some(if snippet.is_empty() {
                        "Chưa xác thực Antigravity CLI.".to_owned()
                    } else {
                        snippet
                    }),
                }
            }
        }
        Err(reason) => CliHarnessStatus {
            provider: ProviderKindDto::CliAntigravity,
            binary: binary_display.to_owned(),
            is_available: false,
            auth_status: CliAuthStatus::Unavailable,
            account_label: None,
            selected_model: selected_model.map(str::to_owned),
            available_models: Vec::new(),
            status_message: Some(reason),
        },
    }
}

async fn probe_codex(
    binary: &Path,
    binary_display: &str,
    selected_model: Option<&str>,
) -> CliHarnessStatus {
    match run_probe_command(binary, &["login", "status"]).await {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let combined = format!("{stdout}\n{stderr}");
            let logged_in_line = combined
                .lines()
                .map(str::trim)
                .find(|line| line.to_ascii_lowercase().contains("logged in"));

            if out.status.success() && logged_in_line.is_some() {
                CliHarnessStatus {
                    provider: ProviderKindDto::CliCodex,
                    binary: binary_display.to_owned(),
                    is_available: true,
                    auth_status: CliAuthStatus::Authenticated,
                    account_label: logged_in_line.map(str::to_owned),
                    selected_model: selected_model.map(str::to_owned),
                    available_models: Vec::new(),
                    status_message: None,
                }
            } else {
                CliHarnessStatus {
                    provider: ProviderKindDto::CliCodex,
                    binary: binary_display.to_owned(),
                    is_available: true,
                    auth_status: CliAuthStatus::NeedsLogin,
                    account_label: None,
                    selected_model: selected_model.map(str::to_owned),
                    available_models: Vec::new(),
                    status_message: Some("Chưa đăng nhập Codex CLI.".to_owned()),
                }
            }
        }
        Err(reason) => CliHarnessStatus {
            provider: ProviderKindDto::CliCodex,
            binary: binary_display.to_owned(),
            is_available: false,
            auth_status: CliAuthStatus::Unavailable,
            account_label: None,
            selected_model: selected_model.map(str::to_owned),
            available_models: Vec::new(),
            status_message: Some(reason),
        },
    }
}

async fn probe_claude(
    binary: &Path,
    binary_display: &str,
    selected_model: Option<&str>,
) -> CliHarnessStatus {
    match run_probe_command(binary, &["auth", "status"]).await {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let combined = format!("{stdout}\n{stderr}");
            let lower = combined.to_ascii_lowercase();
            let logged_in = out.status.success()
                && (lower.contains("\"loggedin\": true")
                    || lower.contains("\"loggedin\":true")
                    || (lower.contains("logged in") && !lower.contains("not logged in")));

            if logged_in {
                CliHarnessStatus {
                    provider: ProviderKindDto::CliClaude,
                    binary: binary_display.to_owned(),
                    is_available: true,
                    auth_status: CliAuthStatus::Authenticated,
                    account_label: Some("Claude CLI".to_owned()),
                    selected_model: selected_model.map(str::to_owned),
                    available_models: Vec::new(),
                    status_message: None,
                }
            } else if lower.contains("not logged in")
                || lower.contains("\"loggedin\": false")
                || lower.contains("\"loggedin\":false")
                || lower.contains("login")
            {
                CliHarnessStatus {
                    provider: ProviderKindDto::CliClaude,
                    binary: binary_display.to_owned(),
                    is_available: true,
                    auth_status: CliAuthStatus::NeedsLogin,
                    account_label: None,
                    selected_model: selected_model.map(str::to_owned),
                    available_models: Vec::new(),
                    status_message: Some("Chưa đăng nhập Claude CLI.".to_owned()),
                }
            } else {
                let snippet = short_snippet(&stderr, &stdout);
                CliHarnessStatus {
                    provider: ProviderKindDto::CliClaude,
                    binary: binary_display.to_owned(),
                    is_available: false,
                    auth_status: CliAuthStatus::Unavailable,
                    account_label: None,
                    selected_model: selected_model.map(str::to_owned),
                    available_models: Vec::new(),
                    status_message: Some(if snippet.is_empty() {
                        "Claude CLI không phản hồi trạng thái hợp lệ.".to_owned()
                    } else {
                        snippet
                    }),
                }
            }
        }
        Err(reason) => CliHarnessStatus {
            provider: ProviderKindDto::CliClaude,
            binary: binary_display.to_owned(),
            is_available: false,
            auth_status: CliAuthStatus::Unavailable,
            account_label: None,
            selected_model: selected_model.map(str::to_owned),
            available_models: Vec::new(),
            status_message: Some(reason),
        },
    }
}

/// Launches the CLI's native browser OAuth login command detached without a shell.
pub async fn spawn_cli_login(kind: CliHarnessKind, configured_bin: &str) -> CliLoginResponse {
    let status = probe_cli_harness(kind, configured_bin, None).await;
    if status.auth_status == CliAuthStatus::Authenticated {
        return CliLoginResponse {
            started: false,
            provider: kind.provider_dto(),
            auth_status: CliAuthStatus::Authenticated,
            message: format!("{} đã đăng nhập sẵn.", kind.display_name()),
        };
    }

    let Some(resolved) = resolve_cli_binary(kind, configured_bin) else {
        return CliLoginResponse {
            started: false,
            provider: kind.provider_dto(),
            auth_status: status.auth_status,
            message: status
                .status_message
                .unwrap_or_else(|| format!("Chưa cài đặt {} trên máy.", kind.display_name())),
        };
    };

    let login_args: &[&str] = match kind {
        CliHarnessKind::Codex => &["login"],
        CliHarnessKind::Claude => &["auth", "login"],
        CliHarnessKind::Antigravity => {
            return CliLoginResponse {
                started: false,
                provider: kind.provider_dto(),
                auth_status: CliAuthStatus::NeedsLogin,
                message:
                    "Mở terminal chạy lệnh 'agy' để đăng nhập Antigravity, sau đó bấm Quét lại."
                        .to_owned(),
            };
        }
    };

    let mut cmd = Command::new(&resolved);
    cmd.args(login_args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    match cmd.spawn() {
        Ok(_child) => CliLoginResponse {
            started: true,
            provider: kind.provider_dto(),
            auth_status: CliAuthStatus::NeedsLogin,
            message: format!(
                "Đã mở trình duyệt đăng nhập {}. Hoàn tất để Vergil tự kết nối.",
                kind.display_name()
            ),
        },
        Err(err) => CliLoginResponse {
            started: false,
            provider: kind.provider_dto(),
            auth_status: CliAuthStatus::Unavailable,
            message: format!(
                "Không thể khởi chạy đăng nhập {}: {err}",
                kind.display_name()
            ),
        },
    }
}

#[must_use]
pub fn parse_agy_models(stdout: &str) -> Vec<String> {
    let mut models = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(token) = trimmed.split_whitespace().next() else {
            continue;
        };
        let valid = token.len() >= 3
            && token.len() <= 120
            && token.contains('-')
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        if valid && !models.iter().any(|m| m == token) {
            models.push(token.to_owned());
        }
    }
    models
}

/// Keeps the stored model only while the CLI still lists it. A stale model makes every scan fail,
/// so otherwise fall back to a live default.
#[must_use]
pub fn choose_agy_model(selected: Option<&str>, available: &[String]) -> Option<String> {
    selected
        .map(str::trim)
        .filter(|m| available.iter().any(|known| known == m))
        .map(str::to_owned)
        .or_else(|| pick_default_agy_model(available))
}

#[must_use]
pub fn pick_default_agy_model(models: &[String]) -> Option<String> {
    for preferred in ["gemini-3.8-flash-low", "gemini-4-hydrogen-low"] {
        if let Some(found) = models.iter().find(|m| m.eq_ignore_ascii_case(preferred)) {
            return Some(found.clone());
        }
    }
    models
        .iter()
        .find(|m| m.contains("flash") && m.ends_with("-low"))
        .or_else(|| models.iter().find(|m| m.contains("flash")))
        .or_else(|| models.first())
        .cloned()
}

fn short_snippet(stderr: &str, stdout: &str) -> String {
    let source = if !stderr.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    let one_line = source
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(2)
        .collect::<Vec<_>>()
        .join(" | ");
    one_line.chars().take(MAX_STDERR_SNIPPET_CHARS).collect()
}

#[async_trait]
impl LlmProvider for CliHarnessProvider {
    fn name(&self) -> &str {
        &self.provider_name
    }

    async fn complete_json(&self, req: &LlmRequest) -> Result<LlmJsonResponse, HarnessError> {
        if !req.images.is_empty() {
            return Err(HarnessError::Provider {
                retryable: false,
                message: "CLI harness provider does not support raw base64 image attachments"
                    .to_owned(),
            });
        }

        let started = Instant::now();
        let combined_prompt = format!(
            "SYSTEM INSTRUCTIONS (STRICT JSON OBJECT ONLY):\n{}\n\nUSER INPUT:\n{}\n",
            req.system_prompt, req.user_prompt
        );

        let _temp_dir_guard: Option<TempDirGuard>;
        let codex_out_guard: Option<TempFileGuard>;
        let mut pipe_stdin = true;

        let mut cmd = Command::new(&self.binary);
        if let Some(custom_args) = &self.custom_args {
            _temp_dir_guard = None;
            codex_out_guard = None;
            cmd.args(custom_args);
        } else {
            let isolated_dir = TempDirGuard::create()?;
            cmd.current_dir(isolated_dir.path());
            _temp_dir_guard = Some(isolated_dir);

            match self.kind {
                CliHarnessKind::Antigravity => {
                    if combined_prompt.chars().count() > MAX_WINDOWS_ARG_PROMPT_CHARS {
                        return Err(HarnessError::Provider {
                            retryable: false,
                            message: "Prompt exceeds safe CLI argument length for Antigravity"
                                .to_owned(),
                        });
                    }
                    codex_out_guard = None;
                    pipe_stdin = false;
                    let mut args = self.kind.default_args();
                    if let Some(model) = &self.model {
                        args.push("--model".to_owned());
                        args.push(model.clone());
                    }
                    args.push(format!("-p={combined_prompt}"));
                    cmd.args(args);
                }
                CliHarnessKind::Codex => {
                    let out_guard = TempFileGuard::new_path("vergil-codex-out");
                    let mut args = self.kind.default_args();
                    if let Some(model) = &self.model {
                        args.push("-m".to_owned());
                        args.push(model.clone());
                    }
                    args.push("-o".to_owned());
                    args.push(out_guard.path().to_string_lossy().into_owned());
                    cmd.args(args);
                    codex_out_guard = Some(out_guard);
                }
                CliHarnessKind::Claude => {
                    codex_out_guard = None;
                    let mut args = self.kind.default_args();
                    if let Some(model) = &self.model {
                        args.push("--model".to_owned());
                        args.push(model.clone());
                    }
                    cmd.args(args);
                }
            }
        }

        cmd.stdin(if pipe_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|err| HarnessError::Provider {
            retryable: false,
            message: format!("failed to spawn CLI harness '{}': {err}", self.binary),
        })?;

        if pipe_stdin {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(combined_prompt.as_bytes()).await;
                let _ = stdin.shutdown().await;
            }
        }

        let output = match tokio::time::timeout(req.timeout, child.wait_with_output()).await {
            Ok(Ok(out)) => out,
            Ok(Err(err)) => {
                record_cli_metrics(&self.provider_name, "io_error", started);
                return Err(HarnessError::Provider {
                    retryable: false,
                    message: format!("CLI harness execution failed: {err}"),
                });
            }
            Err(_) => {
                record_cli_metrics(&self.provider_name, "timeout", started);
                return Err(HarnessError::Timeout(
                    u64::try_from(req.timeout.as_millis()).unwrap_or(u64::MAX),
                ));
            }
        };

        if !output.status.success() {
            record_cli_metrics(&self.provider_name, "exit_error", started);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let detail = short_snippet(&stderr, &stdout);
            return Err(HarnessError::Provider {
                retryable: false,
                message: if detail.is_empty() {
                    format!("CLI harness exited with status {:?}", output.status.code())
                } else {
                    format!(
                        "CLI harness exited with status {:?}: {detail}",
                        output.status.code()
                    )
                },
            });
        }

        let stdout_text = String::from_utf8_lossy(&output.stdout).into_owned();
        let raw_text = if let Some(out_guard) = &codex_out_guard {
            match fs::read_to_string(out_guard.path()) {
                Ok(file_text) if !file_text.trim().is_empty() => file_text,
                _ => stdout_text,
            }
        } else if self.custom_args.is_some() {
            stdout_text
        } else {
            match unwrap_cli_response_text(self.kind, &stdout_text) {
                Ok(inner) => inner,
                Err(err) => {
                    record_cli_metrics(&self.provider_name, err.metric_reason(), started);
                    return Err(err);
                }
            }
        };

        let value = match extract_json_value(&raw_text) {
            Ok(v) => v,
            Err(err) => {
                record_cli_metrics(&self.provider_name, err.metric_reason(), started);
                return Err(err);
            }
        };

        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
        record_cli_metrics(&self.provider_name, "ok", started);

        Ok(LlmJsonResponse {
            value,
            raw_text,
            model: self
                .model
                .clone()
                .unwrap_or_else(|| self.provider_name.clone()),
            latency_ms,
        })
    }
}

fn record_cli_metrics(provider: &str, outcome: &str, started: Instant) {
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
    .record(started.elapsed().as_secs_f64());
}

#[cfg(test)]
mod tests {
    use super::{choose_agy_model, standard_install_candidates, CliHarnessKind};
    use std::path::PathBuf;

    #[test]
    fn antigravity_never_passes_effort_flag_which_some_models_reject() {
        let args = CliHarnessKind::Antigravity.default_args();
        assert!(!args.iter().any(|a| a == "--effort"), "args: {args:?}");
    }

    #[test]
    fn stale_antigravity_model_is_replaced_by_a_listed_one() {
        let live: Vec<String> = ["gemini-4-hydrogen-low", "gemini-4-neon-high"]
            .map(str::to_owned)
            .to_vec();
        // Still listed: keep the user choice.
        assert_eq!(
            choose_agy_model(Some("gemini-4-neon-high"), &live).as_deref(),
            Some("gemini-4-neon-high")
        );
        // No longer listed (the real regression): must not be kept.
        assert_eq!(
            choose_agy_model(Some("gemini-3.8-flash-low"), &live).as_deref(),
            Some("gemini-4-hydrogen-low")
        );
        assert_eq!(
            choose_agy_model(None, &live).as_deref(),
            Some("gemini-4-hydrogen-low")
        );
    }

    #[test]
    fn antigravity_candidates_include_dot_gemini_bin_location() {
        let candidates = standard_install_candidates(CliHarnessKind::Antigravity);
        let expected_suffix = if cfg!(windows) {
            PathBuf::from(".gemini").join("bin").join("agy.exe")
        } else {
            PathBuf::from(".gemini").join("bin").join("agy")
        };
        assert!(
            candidates.iter().any(|p| p.ends_with(&expected_suffix)),
            "expected candidates {candidates:?} to include suffix {}",
            expected_suffix.display()
        );
    }
}
