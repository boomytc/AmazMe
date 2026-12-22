use thiserror::Error;

/// Canonical error type shared across core, harness drivers, CLI, and UI.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("harness `{harness}` is not available: {reason}")]
    HarnessUnavailable { harness: String, reason: String },

    #[error("session `{0}` not found")]
    SessionNotFound(String),

    #[error("operation not supported by harness `{harness}`: {operation}")]
    Unsupported { harness: String, operation: String },

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("transport error: {0}")]
    Transport(String),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

pub type CoreResult<T> = Result<T, CoreError>;
