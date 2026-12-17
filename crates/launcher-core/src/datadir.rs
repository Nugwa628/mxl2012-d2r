//! Data folder and install folder resolution (spec 7); filled by the saves-state lane.

use std::path::{Path, PathBuf};

use crate::brand::Brand;
use crate::error::{Error, Result};

pub const DATA_DIR_ENV: &str = "LAUNCHER_DATA_DIR";

/// `--data-dir` > `LAUNCHER_DATA_DIR` > `%LOCALAPPDATA%\<dataFolder>` / `$XDG_DATA_HOME/<dataFolder>`.
pub fn resolve_data_dir(_brand: &Brand, _override_dir: Option<&Path>) -> Result<PathBuf> {
    Err(Error::Unimplemented("datadir::resolve_data_dir"))
}

/// `--install-dir` > state > `%LOCALAPPDATA%\Programs\<installFolder>` / `$XDG_DATA_HOME/<installFolder>`.
pub fn resolve_install_dir(_brand: &Brand, _override_dir: Option<&Path>) -> Result<PathBuf> {
    Err(Error::Unimplemented("datadir::resolve_install_dir"))
}

pub fn state_file(data_dir: &Path) -> PathBuf {
    data_dir.join("launcher.json")
}

pub fn lock_file(data_dir: &Path) -> PathBuf {
    data_dir.join("launcher.lock")
}

pub fn log_file(data_dir: &Path) -> PathBuf {
    data_dir.join("launcher.log")
}

pub fn download_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("download")
}

pub fn logs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

pub fn save_copies_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("save-copies")
}
