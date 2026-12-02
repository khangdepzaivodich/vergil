use std::env;
use std::fmt;
use std::net::SocketAddr;
use thiserror::Error;

pub const DEFAULT_MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
pub const MIN_API_KEY_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    RateLimitedPublic,
    ApiKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Pretty,
    Json,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("invalid environment value for {var}: {reason}")]
    InvalidValue { var: &'static str, reason: String },
    #[error(
        "API_KEY must be set and at least {MIN_API_KEY_LEN} characters when AUTH_MODE=api_key"
    )]
    MissingApiKey,
    #[error("CORS_ALLOWED_ORIGINS must not contain wildcard '*'")]
    WildcardCorsForbidden,
}

#[derive(Clone)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub log_format: LogFormat,
    pub database_url: Option<String>,
    pub db_max_connections: u32,
    pub db_connect_timeout_secs: u64,
    pub auth_mode: AuthMode,
    pub api_key: Option<String>,
    pub cors_allowed_origins: Vec<String>,
    pub rate_limit_requests_per_minute: u32,
    pub rate_limit_burst: u32,
    pub max_body_bytes: usize,
    pub request_timeout_secs: u64,
    pub metrics_enabled: bool,
    pub provider_admin_enabled: bool,
    pub active_llm_backend: String,
}

impl fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("log_format", &self.log_format)
            .field(
                "database_url",
                &self.database_url.as_ref().map(|_| "[REDACTED]"),
            )
            .field("db_max_connections", &self.db_max_connections)
            .field("db_connect_timeout_secs", &self.db_connect_timeout_secs)
            .field("auth_mode", &self.auth_mode)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("cors_allowed_origins", &self.cors_allowed_origins)
            .field(
                "rate_limit_requests_per_minute",
                &self.rate_limit_requests_per_minute,
            )
            .field("rate_limit_burst", &self.rate_limit_burst)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("request_timeout_secs", &self.request_timeout_secs)
            .field("metrics_enabled", &self.metrics_enabled)
            .field("provider_admin_enabled", &self.provider_admin_enabled)
            .field("active_llm_backend", &self.active_llm_backend)
            .finish()
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: 8080,
            log_format: LogFormat::Pretty,
            database_url: None,
            db_max_connections: 10,
            db_connect_timeout_secs: 5,
            auth_mode: AuthMode::RateLimitedPublic,
            api_key: None,
            cors_allowed_origins: vec![
                "http://localhost:5173".to_owned(),
                "http://127.0.0.1:5173".to_owned(),
                "http://tauri.localhost".to_owned(),
                "https://tauri.localhost".to_owned(),
                "tauri://localhost".to_owned(),
            ],
            rate_limit_requests_per_minute: 60,
            rate_limit_burst: 20,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            request_timeout_secs: 50,
            metrics_enabled: true,
            provider_admin_enabled: true,
            active_llm_backend: "openai_compatible".to_owned(),
        }
    }
}

impl ServerConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        let defaults = Self::default();

        let host = env_non_empty("SERVER_HOST").unwrap_or(defaults.host);
        let port = parse_env("SERVER_PORT", defaults.port)?;
        let log_format = match env_non_empty("LOG_FORMAT")
            .unwrap_or_else(|| "pretty".to_owned())
            .to_ascii_lowercase()
            .as_str()
        {
            "pretty" => LogFormat::Pretty,
            "json" => LogFormat::Json,
            other => {
                return Err(ConfigError::InvalidValue {
                    var: "LOG_FORMAT",
                    reason: format!("expected 'pretty' or 'json', got '{other}'"),
                });
            }
        };

        let database_url = env_non_empty("DATABASE_URL");
        let db_max_connections = parse_env("DB_MAX_CONNECTIONS", defaults.db_max_connections)?;
        let db_connect_timeout_secs =
            parse_env("DB_CONNECT_TIMEOUT_SECS", defaults.db_connect_timeout_secs)?;

        let auth_mode = match env_non_empty("AUTH_MODE")
            .unwrap_or_else(|| "rate_limited_public".to_owned())
            .to_ascii_lowercase()
            .as_str()
        {
            "rate_limited_public" => AuthMode::RateLimitedPublic,
            "api_key" => AuthMode::ApiKey,
            other => {
                return Err(ConfigError::InvalidValue {
                    var: "AUTH_MODE",
                    reason: format!("expected 'rate_limited_public' or 'api_key', got '{other}'"),
                });
            }
        };

        let api_key = env_non_empty("API_KEY");
        let cors_allowed_origins = match env_non_empty("CORS_ALLOWED_ORIGINS") {
            Some(raw) => raw
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect(),
            None => defaults.cors_allowed_origins,
        };

        let rate_limit_requests_per_minute = parse_env(
            "RATE_LIMIT_REQUESTS_PER_MINUTE",
            defaults.rate_limit_requests_per_minute,
        )?;
        let rate_limit_burst = parse_env("RATE_LIMIT_BURST", defaults.rate_limit_burst)?;
        let max_body_bytes = parse_env("MAX_BODY_BYTES", defaults.max_body_bytes)?;
        let request_timeout_secs =
            parse_env("REQUEST_TIMEOUT_SECS", defaults.request_timeout_secs)?;
        let metrics_enabled = parse_env("METRICS_ENABLED", defaults.metrics_enabled)?;
        let provider_admin_enabled =
            parse_env("PROVIDER_ADMIN_ENABLED", defaults.provider_admin_enabled)?;
        let active_llm_backend =
            env_non_empty("LLM_PROVIDER").unwrap_or(defaults.active_llm_backend);

        let cfg = Self {
            host,
            port,
            log_format,
            database_url,
            db_max_connections,
            db_connect_timeout_secs,
            auth_mode,
            api_key,
            cors_allowed_origins,
            rate_limit_requests_per_minute,
            rate_limit_burst,
            max_body_bytes,
            request_timeout_secs,
            metrics_enabled,
            provider_admin_enabled,
            active_llm_backend,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.auth_mode == AuthMode::ApiKey {
            let valid = self
                .api_key
                .as_deref()
                .is_some_and(|k| k.len() >= MIN_API_KEY_LEN);
            if !valid {
                return Err(ConfigError::MissingApiKey);
            }
        }
        if self.cors_allowed_origins.iter().any(|origin| origin == "*") {
            return Err(ConfigError::WildcardCorsForbidden);
        }
        if self.rate_limit_requests_per_minute == 0 || self.rate_limit_burst == 0 {
            return Err(ConfigError::InvalidValue {
                var: "RATE_LIMIT_REQUESTS_PER_MINUTE",
                reason: "rate limit values must be >= 1".to_owned(),
            });
        }
        if self.max_body_bytes == 0 {
            return Err(ConfigError::InvalidValue {
                var: "MAX_BODY_BYTES",
                reason: "max body size must be >= 1".to_owned(),
            });
        }
        Ok(())
    }

    pub fn socket_addr(&self) -> Result<SocketAddr, ConfigError> {
        format!("{}:{}", self.host, self.port)
            .parse::<SocketAddr>()
            .map_err(|err| ConfigError::InvalidValue {
                var: "SERVER_HOST",
                reason: err.to_string(),
            })
    }
}

fn env_non_empty(var: &str) -> Option<String> {
    env::var(var)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn parse_env<T>(var: &'static str, default: T) -> Result<T, ConfigError>
where
    T: std::str::FromStr,
    T::Err: fmt::Display,
{
    match env_non_empty(var) {
        Some(raw) => raw.parse::<T>().map_err(|err| ConfigError::InvalidValue {
            var,
            reason: err.to_string(),
        }),
        None => Ok(default),
    }
}
