#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("storage_failed: {0}")]
    Storage(#[from] rusqlite::Error),
    #[error("state_conflict: stale revision or invalid transition")]
    Conflict,
    #[error("preflight_failed: {0}")]
    Preflight(String),
    #[error("{}", CODEX_USAGE_LIMIT_REASON)]
    CodexUsageLimit,
    #[error("Routing model: {0}")]
    Routing(#[from] crate::routing::RoutingError),
    #[error("spawn_failed: {0}")]
    Spawn(String),
    #[error("timed_out")]
    TimedOut,
    #[error("resource_limit: {0}")]
    Limit(String),
    #[error("workspace_failed: {0}")]
    Workspace(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0} is not implemented in this batch")]
    NotImplemented(&'static str),
}
pub(crate) const CODEX_USAGE_LIMIT_CODE: &str = "codex_usage_limit";
pub(crate) const CODEX_USAGE_LIMIT_REASON: &str = "Codex 用量已达到上限。";

pub type Result<T> = std::result::Result<T, Error>;
