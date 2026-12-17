//! The facade both frontends use (spec 10); filled by the ops-cli lane.

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::events::{Cancel, Sink};
use crate::types::{
    BackupReason, CleanupReport, Detection, InstallReport, InstallRequest, LauncherState, Options, PlayReport,
    PlayRequest, PrefixReport, PrefixSetupRequest, SaveCopy, SelfUpdateReport, Settings, Status, VerifyReport,
};

pub struct Launcher {
    brand: Brand,
    state: LauncherState,
}

impl Launcher {
    /// Brand, lock, state and overrides (CLI > env > state > brand).
    pub fn open(_options: Options) -> Result<Launcher> {
        Err(Error::Unimplemented("ops::Launcher::open"))
    }

    pub fn brand(&self) -> &Brand {
        &self.brand
    }

    /// `net` asks the site for the channel; failures land in `Status::offline_reason`.
    pub fn status(&self, _net: bool) -> Result<Status> {
        Err(Error::Unimplemented("ops::Launcher::status"))
    }

    pub fn detect(&self) -> Detection {
        Detection::default()
    }

    pub fn install(&mut self, _req: InstallRequest, _sink: &dyn Sink, _cancel: &Cancel) -> Result<InstallReport> {
        Err(Error::Unimplemented("ops::Launcher::install"))
    }

    /// `dry_run` plans only.
    pub fn play(&mut self, _req: PlayRequest, _sink: &dyn Sink) -> Result<PlayReport> {
        Err(Error::Unimplemented("ops::Launcher::play"))
    }

    pub fn verify_data(&self, _sink: &dyn Sink, _cancel: &Cancel) -> Result<VerifyReport> {
        Err(Error::Unimplemented("ops::Launcher::verify_data"))
    }

    pub fn uninstall(&mut self, _sink: &dyn Sink) -> Result<()> {
        Err(Error::Unimplemented("ops::Launcher::uninstall"))
    }

    pub fn cleanup(&mut self) -> Result<CleanupReport> {
        Err(Error::Unimplemented("ops::Launcher::cleanup"))
    }

    pub fn clean_cache(&mut self) -> Result<()> {
        Err(Error::Unimplemented("ops::Launcher::clean_cache"))
    }

    pub fn self_update(&mut self, _sink: &dyn Sink, _cancel: &Cancel) -> Result<SelfUpdateReport> {
        Err(Error::Unimplemented("ops::Launcher::self_update"))
    }

    pub fn save_copies(&self) -> Result<Vec<SaveCopy>> {
        Err(Error::Unimplemented("ops::Launcher::save_copies"))
    }

    pub fn backup_saves(&self, _reason: BackupReason) -> Result<Option<SaveCopy>> {
        Err(Error::Unimplemented("ops::Launcher::backup_saves"))
    }

    pub fn restore_save_copy(&self, _name: &str) -> Result<()> {
        Err(Error::Unimplemented("ops::Launcher::restore_save_copy"))
    }

    /// Linux only.
    pub fn setup_prefix(&mut self, _req: PrefixSetupRequest, _sink: &dyn Sink) -> Result<PrefixReport> {
        Err(Error::Unimplemented("ops::Launcher::setup_prefix"))
    }

    pub fn settings(&self) -> Settings {
        self.state.settings.clone()
    }

    pub fn set_settings(&mut self, _settings: Settings) -> Result<()> {
        Err(Error::Unimplemented("ops::Launcher::set_settings"))
    }
}

/// The reason Play is not allowed right now, or `None` when it is (port of `PlayBlocked`).
pub fn play_blocked(status: &Status) -> Option<String> {
    if status.foreign_install {
        return Some("the install folder belongs to another product".to_string());
    }
    if status.installed_version.is_none() {
        return Some("not installed yet".to_string());
    }
    if status.d2r.is_none() {
        return Some("no Diablo II: Resurrected folder selected".to_string());
    }
    if status.game_running {
        return Some("the game is already running".to_string());
    }
    None
}
