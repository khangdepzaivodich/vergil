use agent_harness::HarnessError;
use shared_contract::FieldViolation;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LearningError {
    #[error("learning resource not found: {0}")]
    NotFound(String),
    #[error("validation error")]
    Validation(Vec<FieldViolation>),
    #[error("blocked by SkillSecurityGuard: {0}")]
    SecurityBlocked(String),
    #[error("invalid proposal or state transition: {0}")]
    InvalidState(String),
    #[error("idempotency key was already used with a different payload")]
    IdempotencyConflict,
    #[error("self-learning LLM budget rate limited")]
    RateLimited,
    #[error("LLM distillation error: {0}")]
    Provider(#[from] HarnessError),
    #[error("learning storage error: {0}")]
    Storage(String),
    #[error("learning database error: {0}")]
    Database(String),
}
