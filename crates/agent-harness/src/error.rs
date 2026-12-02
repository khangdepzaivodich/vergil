use thiserror::Error;

#[derive(Debug, Error)]
pub enum HarnessError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("provider timed out after {0}ms")]
    Timeout(u64),

    #[error("provider rate limited (HTTP 429)")]
    RateLimited,

    #[error("provider circuit breaker is open")]
    CircuitOpen,

    #[error("provider returned invalid JSON: {0}")]
    InvalidJson(String),

    #[error("provider JSON failed schema validation: {0}")]
    SchemaViolation(String),

    #[error("provider request failed (retryable={retryable}): {message}")]
    Provider { retryable: bool, message: String },

    #[error("CLI binary '{0}' is not in the allowlist")]
    DisallowedCliBinary(String),
}

impl HarnessError {
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited
                | Self::InvalidJson(_)
                | Self::SchemaViolation(_)
                | Self::Provider {
                    retryable: true,
                    ..
                }
        )
    }

    #[must_use]
    pub const fn is_circuit_failure(&self) -> bool {
        matches!(
            self,
            Self::Timeout(_)
                | Self::RateLimited
                | Self::Provider {
                    retryable: true,
                    ..
                }
        )
    }

    #[must_use]
    pub fn is_content_filtered(&self) -> bool {
        matches!(
            self,
            Self::Provider {
                retryable: false,
                message,
            } if {
                let lower = message.to_ascii_lowercase();
                lower.contains("content_filtered") || lower.contains("guardrail_intervened")
            }
        )
    }

    #[must_use]
    pub const fn metric_reason(&self) -> &'static str {
        match self {
            Self::Config(_) => "config",
            Self::Timeout(_) => "timeout",
            Self::RateLimited => "rate_limited",
            Self::CircuitOpen => "circuit_open",
            Self::InvalidJson(_) => "invalid_json",
            Self::SchemaViolation(_) => "schema_violation",
            Self::Provider {
                retryable: true, ..
            } => "provider_transient",
            Self::Provider {
                retryable: false, ..
            } => "provider_fatal",
            Self::DisallowedCliBinary(_) => "disallowed_cli",
        }
    }
}
