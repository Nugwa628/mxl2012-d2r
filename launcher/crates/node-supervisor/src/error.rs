#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("launcher core error: {0}")]
    LauncherCore(#[from] launcher_core::error::Error),
    #[error("invalid node config: {0}")]
    InvalidConfig(String),
    #[error("node discovery error: {0}")]
    Discovery(String),
    #[error("server staging error: {0}")]
    Staging(String),
    #[error("link bundle error: {0}")]
    Bundle(String),
    #[error("node identity error: {0}")]
    Identity(String),
    #[error("node enrollment error: {0}")]
    Enrollment(String),
    #[error("node enrollment refused: {0}")]
    EnrollmentRefused(String),
    #[error("node process error: {0}")]
    Process(String),
    #[error("node drain timed out: {0}")]
    DrainTimeout(String),
}

pub type Result<T> = std::result::Result<T, Error>;
