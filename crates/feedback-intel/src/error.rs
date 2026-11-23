use thiserror::Error;

#[derive(Debug, Error)]
pub enum IntelError {
    #[error("referenced scan was not found")]
    ScanNotFound,

    #[error("Idempotency-Key was already used with a different request payload")]
    IdempotencyKeyReused,

    #[error("database operation failed: {0}")]
    Database(String),
}
