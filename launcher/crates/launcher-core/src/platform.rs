//! Operating-system seam: detection, play planning, process start. Both implementations compile on every OS.

use std::path::Path;

use crate::brand::Brand;
use crate::error::Result;
use crate::game_end::GameProcess;
use crate::launch::RealmPresetPlan;
use crate::types::{
    D2rInstall, LaunchCommand, PlayRequest, SignInInfo, VerifyDataRequest,
};

pub trait Platform: Send + Sync {
    fn detect_installs(&self, brand: &Brand) -> Vec<D2rInstall>;
    fn game_running(&self, install_dir: &Path) -> bool;
    /// Pure: no side effects.
    fn plan_play(&self, req: &PlayRequest) -> Result<LaunchCommand>;
    /// Pure: the offline realm preset to write beside the command, in this platform's path form.
    fn plan_realm_preset(&self, req: &PlayRequest) -> Result<Option<RealmPresetPlan>>;
    /// Pure: the piped `d2-server serve-control` command.
    fn plan_verify_data(&self, req: &VerifyDataRequest) -> Result<LaunchCommand>;
    /// Starts a detached process; its output goes to `log`.
    fn spawn(&self, cmd: &LaunchCommand, log: &Path) -> Result<GameProcess>;
    fn sign_in_info(&self, req: &PlayRequest) -> Option<SignInInfo>;
    fn open_url(&self, url: &str) -> Result<()>;
    fn open_folder(&self, dir: &Path) -> Result<()>;
    /// Opens the file with the program the system uses for its kind.
    fn open_file(&self, file: &Path) -> Result<()>;
    /// Opens the folder of `file` with the file selected, or just the folder where that is not possible.
    fn show_file(&self, file: &Path) -> Result<()>;
}

/// `WinPlatform` on Windows, `LinuxPlatform` elsewhere.
pub fn current() -> &'static dyn Platform {
    #[cfg(windows)]
    {
        static PLATFORM: crate::play_win::WinPlatform = crate::play_win::WinPlatform;
        &PLATFORM
    }
    #[cfg(not(windows))]
    {
        static PLATFORM: crate::play_linux::LinuxPlatform = crate::play_linux::LinuxPlatform;
        &PLATFORM
    }
}

/// Key of this build in the manifest's `launcher` map.
pub fn platform_key() -> &'static str {
    if cfg!(windows) {
        "windows-x64"
    } else {
        "linux-x64"
    }
}
