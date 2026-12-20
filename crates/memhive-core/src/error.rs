use std::path::PathBuf;

/// Recoverable MemHive failures.
#[derive(Debug, thiserror::Error)]
pub enum MemHiveError {
    #[error("{0}")]
    Message(String),
    #[error("not implemented: {0}")]
    Unsupported(&'static str),
    #[error("knowledge root is not configured")]
    NotConfigured,
    #[error("path is outside the authorised root: {0}")]
    PathEscape(PathBuf),
    #[error("project identity is ambiguous: {0}")]
    AmbiguousProject(String),
    #[error("unknown project: {0}")]
    UnknownProject(String),
    #[error("command is not allowed: {0}")]
    DisallowedCommand(String),
    #[error("command timed out: {0}")]
    Timeout(String),
    #[error("execution failed: {0}")]
    Execution(String),
    #[error("git error: {0}")]
    Git(String),
    #[error("validation failed: {0}")]
    Validation(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, MemHiveError>;

impl MemHiveError {
    pub fn msg(text: impl Into<String>) -> Self {
        Self::Message(text.into())
    }
}
