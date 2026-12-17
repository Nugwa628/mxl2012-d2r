//! Windows syscall shims (registry, Toolhelp, CreateProcess); every function compiles on all OSes. Filled by the play-win lane.

use std::path::Path;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::types::{D2rInstall, LaunchCommand};

/// Attach to the parent console so CLI output shows up when started from a terminal (no-op off Windows).
pub fn attach_parent_console() {}

pub fn registry_installs(_brand: &Brand) -> Vec<D2rInstall> {
    Vec::new()
}

/// `ACCOUNT_TS` from the Battle.net launch options, when present.
pub fn account_ts() -> Option<i64> {
    None
}

/// Toolhelp scan for client/server processes whose image is under `<install>\client\` or the stable-path junction.
pub fn game_process_running(_install_dir: &Path) -> bool {
    false
}

/// `CreateProcessW`, detached, no console window, output to `log`; returns the pid.
pub fn spawn_detached(_cmd: &LaunchCommand, _log: &Path) -> Result<u32> {
    Err(Error::Unimplemented("platform_win::spawn_detached"))
}

pub fn shell_open(_target: &str) -> Result<()> {
    Err(Error::Unimplemented("platform_win::shell_open"))
}
