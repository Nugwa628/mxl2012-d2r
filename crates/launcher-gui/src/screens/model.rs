//! The data the screens draw and the actions they emit; no egui state lives here, so the state machine is testable.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use launcher_core::brand::Brand;
use launcher_core::ops;
use launcher_core::types::{Detection, RunnerChoice, SaveCopy, Settings, Status, TransportVia};

use crate::theme::Tone;
use crate::worker::Op;

/// The log panel keeps this many lines.
pub const LOG_CAPACITY: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Main,
    Saves,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Main, Tab::Saves, Tab::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Main => "Main",
            Tab::Saves => "Saves",
            Tab::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub tone: Tone,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub label: String,
}

impl Progress {
    /// `None` while the total is unknown.
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }
}

/// A modal confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    /// Restore the named save copy.
    RestoreConfirm(String),
    /// Step 1: remove the mod files, keep the saves.
    UninstallStep1,
    /// Step 2, after the files are gone: also remove the launcher's own files.
    UninstallStep2,
}

/// Everything a user can ask for; the app turns these into worker commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    SelectTab(Tab),
    Refresh,
    SelectGameDir(PathBuf),
    BrowseGameDir,
    SetInstallDir(PathBuf),
    BrowseInstallDir,
    SelectPrefix(Option<PathBuf>),
    SelectRunner(RunnerChoice),
    SetupPrefix,
    Install,
    Repair,
    Play,
    VerifyData,
    Stop,
    UpdateLauncher,
    CloseLauncher,
    BackupNow,
    AskRestore(String),
    ConfirmRestore,
    OpenSavesFolder,
    SetSite(String),
    SetChannel(String),
    SetVia(TransportVia),
    SetCloseAfterPlay(bool),
    CleanCache,
    AskUninstall,
    ConfirmUninstall,
    ConfirmCleanup,
    KeepLauncherFiles,
    CancelDialog,
    OpenLink(String),
}

pub struct Model {
    pub brand: Brand,
    pub data_dir: PathBuf,
    pub tab: Tab,
    pub status: Option<Status>,
    pub status_error: Option<String>,
    pub detection: Detection,
    pub settings: Settings,
    pub save_copies: Vec<SaveCopy>,
    pub saves_error: Option<String>,
    pub busy: Option<Op>,
    pub stage: String,
    pub progress: Option<Progress>,
    pub log: VecDeque<LogLine>,
    pub dialog: Option<Dialog>,
    /// Text field buffers, synced from the backend and committed on focus loss.
    pub install_dir_edit: String,
    pub site_edit: String,
    /// The launcher swapped its own exe: the new version waits for a restart.
    pub restart_to_version: Option<String>,
    pub wants_close: bool,
    pub last_poll: Instant,
}

impl Model {
    pub fn new(brand: Brand, data_dir: PathBuf, now: Instant) -> Self {
        Self {
            brand,
            data_dir,
            tab: Tab::Main,
            status: None,
            status_error: None,
            detection: Detection::default(),
            settings: Settings::default(),
            save_copies: Vec::new(),
            saves_error: None,
            busy: None,
            stage: String::new(),
            progress: None,
            log: VecDeque::new(),
            dialog: None,
            install_dir_edit: String::new(),
            site_edit: String::new(),
            restart_to_version: None,
            wants_close: false,
            last_poll: now,
        }
    }

    pub fn push_log(&mut self, tone: Tone, text: impl Into<String>) {
        if self.log.len() == LOG_CAPACITY {
            self.log.pop_front();
        }
        self.log.push_back(LogLine {
            tone,
            text: text.into(),
        });
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn channel(&self) -> String {
        self.status
            .as_ref()
            .map(|s| s.channel.clone())
            .or_else(|| self.settings.channel.clone())
            .unwrap_or_else(|| self.brand.default_channel.clone())
    }

    fn busy_reason(&self) -> Option<String> {
        self.busy.map(|op| format!("{} is in progress", op.label()))
    }

    fn need_status(&self) -> Result<&Status, String> {
        self.status
            .as_ref()
            .ok_or_else(|| "the launcher is still loading".to_string())
    }

    pub fn installed_is_current(&self) -> bool {
        match &self.status {
            Some(s) => {
                matches!((&s.installed_version, &s.available), (Some(i), Some(a)) if *i == a.version)
            }
            None => false,
        }
    }

    pub fn install_label(&self) -> &'static str {
        match &self.status {
            Some(s) if s.installed_version.is_some() => "Update",
            _ => "Install",
        }
    }

    /// Why Install / Update is unavailable right now, or `None` when it can start.
    pub fn install_blocked(&self) -> Option<String> {
        if let Some(r) = self.busy_reason() {
            return Some(r);
        }
        let status = match self.need_status() {
            Ok(s) => s,
            Err(e) => return Some(e),
        };
        if status.foreign_install {
            return Some("the install folder belongs to another product".into());
        }
        if status.game_running {
            return Some("the game is running".into());
        }
        let Some(_) = &status.available else {
            return Some(
                status
                    .offline_reason
                    .clone()
                    .unwrap_or_else(|| "no release is available".into()),
            );
        };
        if self.installed_is_current() {
            return Some("already up to date".into());
        }
        None
    }

    fn installed_blocked(&self) -> Option<String> {
        if let Some(r) = self.busy_reason() {
            return Some(r);
        }
        let status = match self.need_status() {
            Ok(s) => s,
            Err(e) => return Some(e),
        };
        if status.foreign_install {
            return Some("the install folder belongs to another product".into());
        }
        if status.installed_version.is_none() {
            return Some("not installed yet".into());
        }
        if status.game_running {
            return Some("the game is running".into());
        }
        None
    }

    /// Repair re-downloads whatever differs from the installed release.
    pub fn repair_blocked(&self) -> Option<String> {
        self.installed_blocked().or_else(|| match &self.status {
            Some(s) if s.available.is_none() => Some(
                s.offline_reason
                    .clone()
                    .unwrap_or_else(|| "no release is available".into()),
            ),
            _ => None,
        })
    }

    pub fn verify_blocked(&self) -> Option<String> {
        self.installed_blocked().or_else(|| match &self.status {
            Some(s) if s.d2r.is_none() => Some("no Diablo II: Resurrected folder selected".into()),
            _ => None,
        })
    }

    /// Port of `PlayBlocked`: the core's reason, or a busy / loading reason.
    pub fn play_blocked(&self) -> Option<String> {
        if let Some(r) = self.busy_reason() {
            return Some(r);
        }
        match self.need_status() {
            Ok(status) => ops::play_blocked(status),
            Err(e) => Some(e),
        }
    }

    pub fn stop_visible(&self) -> bool {
        self.busy.is_some()
    }

    pub fn stop_enabled(&self) -> bool {
        self.busy.is_some_and(Op::cancellable)
    }

    /// Linux section: always off Windows, and on Windows only when prefixes or runners were found.
    pub fn show_linux_section(&self) -> bool {
        !cfg!(windows) || !self.detection.prefixes.is_empty() || !self.detection.runners.is_empty()
    }

    /// Info line about the selected D2R folder; never blocking.
    pub fn d2r_info(&self) -> String {
        let Some(d2r) = self.status.as_ref().and_then(|s| s.d2r.as_ref()) else {
            return "No Diablo II: Resurrected folder found yet. Pick one with Browse.".into();
        };
        match &d2r.build_info {
            Some(b) => format!(
                "Diablo II: Resurrected {} (build {}, {})",
                b.version, b.build, d2r.source
            ),
            None => format!(
                "Diablo II: Resurrected found via {} (version unknown)",
                d2r.source
            ),
        }
    }

    pub fn sign_in_line(&self) -> (String, Tone) {
        use launcher_core::types::SignInVerdict::*;
        let Some(info) = self.status.as_ref().and_then(|s| s.sign_in.as_ref()) else {
            return ("Battle.net sign-in: not checked".into(), Tone::Muted);
        };
        let tone = match info.verdict {
            Valid => Tone::Ok,
            Expired | ClockSkew | Missing => Tone::Warn,
            Unknown => Tone::Muted,
        };
        (format!("Battle.net sign-in: {}", info.message), tone)
    }

    pub fn selected_runner(&self) -> RunnerChoice {
        self.settings.runner.clone().unwrap_or_default()
    }

    /// Sync the text buffers after the backend reported new state.
    pub fn sync_edits(&mut self) {
        if let Some(status) = &self.status {
            self.install_dir_edit = status.install_dir.display().to_string();
        }
        self.site_edit = self
            .settings
            .site
            .clone()
            .or_else(|| self.status.as_ref().map(|s| s.site.clone()))
            .unwrap_or_else(|| self.brand.site.clone());
    }
}

/// `20261217-133605` as `2026-12-17 13:36:05`; anything else is returned unchanged.
pub fn format_stamp(stamp: &str) -> String {
    let b = stamp.as_bytes();
    let ok = b.len() == 15
        && b[8] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 8 || c.is_ascii_digit());
    if !ok {
        return stamp.to_string();
    }
    format!(
        "{}-{}-{} {}:{}:{}",
        &stamp[0..4],
        &stamp[4..6],
        &stamp[6..8],
        &stamp[9..11],
        &stamp[11..13],
        &stamp[13..15]
    )
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// One line for the Saves list: what the copy was made for.
pub fn describe_copy(copy: &SaveCopy) -> String {
    use launcher_core::types::BackupKind::*;
    let detail = copy.detail.replace(" to ", " \u{2192} ");
    match copy.kind {
        Update if detail.is_empty() => "Before an update".to_string(),
        Update => format!("Update {detail}"),
        Play if detail.is_empty() => "Before play".to_string(),
        Play => format!("Before play {detail}"),
        Restore => "Before a restore".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_and_sizes_are_formatted() {
        assert_eq!(format_stamp("20261217-133605"), "2026-12-17 13:36:05");
        assert_eq!(format_stamp("not-a-stamp"), "not-a-stamp");
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn progress_fraction_is_unknown_without_a_total() {
        assert_eq!(
            Progress {
                done: 3,
                total: 0,
                label: String::new()
            }
            .fraction(),
            None
        );
        assert_eq!(
            Progress {
                done: 5,
                total: 10,
                label: String::new()
            }
            .fraction(),
            Some(0.5)
        );
        assert_eq!(
            Progress {
                done: 50,
                total: 10,
                label: String::new()
            }
            .fraction(),
            Some(1.0)
        );
    }
}
