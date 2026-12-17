//! Linux play planning through Wine/Proton (spec 8.2); filled by the play-linux lane.

use std::path::Path;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::platform::Platform;
use crate::types::{D2rInstall, LaunchCommand, PlayRequest, SignInInfo, VerifyDataRequest};

pub struct LinuxPlatform;

impl Platform for LinuxPlatform {
    fn detect_installs(&self, _brand: &Brand) -> Vec<D2rInstall> {
        Vec::new()
    }

    fn game_running(&self, _install_dir: &Path) -> bool {
        false
    }

    fn plan_play(&self, _req: &PlayRequest) -> Result<LaunchCommand> {
        Err(Error::Unimplemented("play_linux::LinuxPlatform::plan_play"))
    }

    fn plan_verify_data(&self, _req: &VerifyDataRequest) -> Result<LaunchCommand> {
        Err(Error::Unimplemented("play_linux::LinuxPlatform::plan_verify_data"))
    }

    fn spawn(&self, _cmd: &LaunchCommand, _log: &Path) -> Result<u32> {
        Err(Error::Unimplemented("play_linux::LinuxPlatform::spawn"))
    }

    fn sign_in_info(&self, _req: &PlayRequest) -> Option<SignInInfo> {
        None
    }

    fn open_url(&self, _url: &str) -> Result<()> {
        Err(Error::Unimplemented("play_linux::LinuxPlatform::open_url"))
    }

    fn open_folder(&self, _dir: &Path) -> Result<()> {
        Err(Error::Unimplemented("play_linux::LinuxPlatform::open_folder"))
    }
}
