//! Windows play planning (spec 8.1); filled by the play-win lane.

use std::path::Path;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::platform::Platform;
use crate::types::{D2rInstall, LaunchCommand, PlayRequest, SignInInfo, VerifyDataRequest};

pub struct WinPlatform;

impl Platform for WinPlatform {
    fn detect_installs(&self, _brand: &Brand) -> Vec<D2rInstall> {
        Vec::new()
    }

    fn game_running(&self, _install_dir: &Path) -> bool {
        false
    }

    fn plan_play(&self, _req: &PlayRequest) -> Result<LaunchCommand> {
        Err(Error::Unimplemented("play_win::WinPlatform::plan_play"))
    }

    fn plan_verify_data(&self, _req: &VerifyDataRequest) -> Result<LaunchCommand> {
        Err(Error::Unimplemented("play_win::WinPlatform::plan_verify_data"))
    }

    fn spawn(&self, _cmd: &LaunchCommand, _log: &Path) -> Result<u32> {
        Err(Error::Unimplemented("play_win::WinPlatform::spawn"))
    }

    fn sign_in_info(&self, _req: &PlayRequest) -> Option<SignInInfo> {
        None
    }

    fn open_url(&self, _url: &str) -> Result<()> {
        Err(Error::Unimplemented("play_win::WinPlatform::open_url"))
    }

    fn open_folder(&self, _dir: &Path) -> Result<()> {
        Err(Error::Unimplemented("play_win::WinPlatform::open_folder"))
    }
}
