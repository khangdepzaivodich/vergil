use thiserror::Error;

#[derive(Debug, Error)]
pub enum IntelError {
    #[error("PostgreSQL database is not configured")]
    DatabaseNotConfigured,

    #[error("referenced scan was not found")]
    ScanNotFound,

    #[error("Idempotency-Key was already used with a different request payload")]
    IdempotencyKeyReused,

    #[error("database operation failed: {0}")]
    Database(String),
}
