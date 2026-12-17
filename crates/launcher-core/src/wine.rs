//! Wine/Proton/umu runners and command wrapping (spec 8.2); filled by the play-linux lane, reused by the setup lane.

use std::path::Path;

use crate::error::{Error, Result};
use crate::types::{LaunchCommand, Runner, RunnerChoice};

/// Runners found on this machine, in selection order: `umu-run`, newest Proton, `wine`.
pub fn discover_runners() -> Vec<Runner> {
    Vec::new()
}

/// Resolve a choice (saved or explicit) to a runner; `Auto` picks the first discovered one.
pub fn select_runner(_choice: &RunnerChoice) -> Result<Runner> {
    Err(Error::Unimplemented("wine::select_runner"))
}

/// Unix path to a Windows path through the prefix: `drive_c` first, then the longest matching `dosdevices` link; unmapped is an error.
pub fn to_windows_path(_prefix: &Path, _unix_path: &Path) -> Result<String> {
    Err(Error::Unimplemented("wine::to_windows_path"))
}

/// Wrap `program args` in the runner's command line (`WINEPREFIX`, runner env, `extra_env`, `remove_env`); `args` are passed through unchanged.
pub fn wrap_command(
    _prefix: &Path,
    _runner: &Runner,
    _program: &Path,
    _args: &[String],
    _cwd: &Path,
    _extra_env: &[(String, String)],
    _remove_env: &[String],
) -> Result<LaunchCommand> {
    Err(Error::Unimplemented("wine::wrap_command"))
}
