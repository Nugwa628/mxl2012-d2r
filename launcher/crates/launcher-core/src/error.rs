use crate::types::LauncherEntry;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid brand: {0}")]
    Brand(String),
    #[error("invalid manifest: {0}")]
    Manifest(String),
    /// Carries the launcher entry of the manifest (when readable) so a too old or too new schema can still offer a self-update.
    #[error("unsupported schema version {found} (this launcher reads {expected})")]
    SchemaVersion { found: u32, expected: u32, launcher: Option<Box<LauncherEntry>> },
    #[error("the manifest is for product '{found}', this launcher is for '{expected}'")]
    ProductMismatch { found: String, expected: String },
    #[error("unsafe path: {0}")]
    UnsafePath(String),
    #[error("forbidden content: {0}")]
    ForbiddenContent(String),
    #[error("HTTP {status} for {url}: {message}")]
    Http { status: u16, url: String, message: String },
    #[error("hash mismatch for {path}: expected {expected}, got {actual}")]
    HashMismatch { path: String, expected: String, actual: String },
    #[error("size mismatch for {path}: expected {expected}, got {actual}")]
    SizeMismatch { path: String, expected: u64, actual: u64 },
    /// Every transport of an automatic download failed; carries the technical details.
    #[error("the download failed, try again in a few minutes. Your install was not changed. If it keeps failing, check your internet connection and report it with the launcher log. Details: {0}")]
    DownloadFailed(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("cancelled")]
    Cancelled,
    #[error("refused: {0}")]
    Refused(String),
    #[error("invalid arguments: {0}")]
    InvalidArgs(String),
    #[error("cannot start the game: {0}")]
    Launch(String),
    #[error("another launcher instance is running")]
    LockBusy,
    #[error("not implemented yet: {0}")]
    Unimplemented(&'static str),
}

impl Error {
    /// CLI exit status: 2 usage, 3 refused (foreign install, game running, product mismatch), 130 cancelled, 1 otherwise.
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::InvalidArgs(_) => 2,
            Error::Refused(_) | Error::ProductMismatch { .. } => 3,
            Error::Cancelled => 130,
            _ => 1,
        }
    }
}
