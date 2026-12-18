//! The data the screens draw and the actions they emit; no egui state lives here, so the state machine is testable.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use launcher_core::auth::AuthValueSource;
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
#[derive(Clone, PartialEq, Eq)]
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
    SetCookiePath(String),
    BrowseCookiePath,
    ClearCookiePath,
    SetMachineGuid(String),
    ClearMachineGuid,
    SetVolumeSerial(String),
    ClearVolumeSerial,
    CleanCache,
    AskUninstall,
    ConfirmUninstall,
    ConfirmCleanup,
    KeepLauncherFiles,
    CancelDialog,
    ToggleLog,
    SetLogOpen(bool),
    OpenLink(String),
}

impl std::fmt::Debug for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SelectTab(v) => f.debug_tuple("SelectTab").field(v).finish(),
            Self::Refresh => f.write_str("Refresh"),
            Self::SelectGameDir(v) => f.debug_tuple("SelectGameDir").field(v).finish(),
            Self::BrowseGameDir => f.write_str("BrowseGameDir"),
            Self::SetInstallDir(v) => f.debug_tuple("SetInstallDir").field(v).finish(),
            Self::BrowseInstallDir => f.write_str("BrowseInstallDir"),
            Self::SelectPrefix(v) => f.debug_tuple("SelectPrefix").field(v).finish(),
            Self::SelectRunner(v) => f.debug_tuple("SelectRunner").field(v).finish(),
            Self::SetupPrefix => f.write_str("SetupPrefix"),
            Self::Install => f.write_str("Install"),
            Self::Repair => f.write_str("Repair"),
            Self::Play => f.write_str("Play"),
            Self::VerifyData => f.write_str("VerifyData"),
            Self::Stop => f.write_str("Stop"),
            Self::UpdateLauncher => f.write_str("UpdateLauncher"),
            Self::CloseLauncher => f.write_str("CloseLauncher"),
            Self::BackupNow => f.write_str("BackupNow"),
            Self::AskRestore(v) => f.debug_tuple("AskRestore").field(v).finish(),
            Self::ConfirmRestore => f.write_str("ConfirmRestore"),
            Self::OpenSavesFolder => f.write_str("OpenSavesFolder"),
            Self::SetSite(v) => f.debug_tuple("SetSite").field(v).finish(),
            Self::SetChannel(v) => f.debug_tuple("SetChannel").field(v).finish(),
            Self::SetVia(v) => f.debug_tuple("SetVia").field(v).finish(),
            Self::SetCloseAfterPlay(v) => f.debug_tuple("SetCloseAfterPlay").field(v).finish(),
            Self::SetCookiePath(v) => f.debug_tuple("SetCookiePath").field(v).finish(),
            Self::BrowseCookiePath => f.write_str("BrowseCookiePath"),
            Self::ClearCookiePath => f.write_str("ClearCookiePath"),
            Self::SetMachineGuid(_) => f.debug_tuple("SetMachineGuid").field(&"<redacted>").finish(),
            Self::ClearMachineGuid => f.write_str("ClearMachineGuid"),
            Self::SetVolumeSerial(_) => f.debug_tuple("SetVolumeSerial").field(&"<redacted>").finish(),
            Self::ClearVolumeSerial => f.write_str("ClearVolumeSerial"),
            Self::CleanCache => f.write_str("CleanCache"),
            Self::AskUninstall => f.write_str("AskUninstall"),
            Self::ConfirmUninstall => f.write_str("ConfirmUninstall"),
            Self::ConfirmCleanup => f.write_str("ConfirmCleanup"),
            Self::KeepLauncherFiles => f.write_str("KeepLauncherFiles"),
            Self::CancelDialog => f.write_str("CancelDialog"),
            Self::ToggleLog => f.write_str("ToggleLog"),
            Self::SetLogOpen(v) => f.debug_tuple("SetLogOpen").field(v).finish(),
            Self::OpenLink(v) => f.debug_tuple("OpenLink").field(v).finish(),
        }
    }
}

pub struct Model {
    pub brand: Brand,
    pub data_dir: PathBuf,
    pub tab: Tab,
    pub status: Option<Status>,
    pub status_error: Option<String>,
    pub last_action_error: Option<String>,
    pub detection: Detection,
    pub settings: Settings,
    pub save_copies: Vec<SaveCopy>,
    pub saves_error: Option<String>,
    pub busy: Option<Op>,
    pub stage: String,
    pub progress: Option<Progress>,
    pub log: VecDeque<LogLine>,
    pub log_open: bool,
    pub dialog: Option<Dialog>,
    /// Text field buffers, synced from the backend and committed on focus loss.
    pub install_dir_edit: String,
    pub site_edit: String,
    pub cookie_path_edit: String,
    pub machine_guid_edit: String,
    pub volume_serial_edit: String,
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
            last_action_error: None,
            detection: Detection::default(),
            settings: Settings::default(),
            save_copies: Vec::new(),
            saves_error: None,
            busy: None,
            stage: String::new(),
            progress: None,
            log: VecDeque::new(),
            log_open: false,
            dialog: None,
            install_dir_edit: String::new(),
            site_edit: String::new(),
            cookie_path_edit: String::new(),
            machine_guid_edit: String::new(),
            volume_serial_edit: String::new(),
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
        self.cookie_path_edit = self
            .settings
            .cookie_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.machine_guid_edit = self.settings.machine_guid.clone().unwrap_or_default();
        self.volume_serial_edit = self.settings.volume_serial.clone().unwrap_or_default();
    }
}

pub fn linux_auth_status_label(source: AuthValueSource) -> &'static str {
    match source {
        AuthValueSource::Override => "CLI / environment override",
        AuthValueSource::Saved => "Custom override saved",
        AuthValueSource::Prefix => "Detected from prefix",
        AuthValueSource::Missing => "Not set",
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

    #[test]
    fn linux_auth_status_labels_are_redacted_and_clear() {
        assert_eq!(
            linux_auth_status_label(AuthValueSource::Override),
            "CLI / environment override"
        );
        assert_eq!(
            linux_auth_status_label(AuthValueSource::Saved),
            "Custom override saved"
        );
        assert_eq!(
            linux_auth_status_label(AuthValueSource::Prefix),
            "Detected from prefix"
        );
        assert_eq!(linux_auth_status_label(AuthValueSource::Missing), "Not set");
    }

    #[test]
    fn sync_edits_reflects_only_saved_linux_auth_overrides() {
        let brand = Brand::from_str(
            r#"{
                "schemaVersion": 1, "productId": "example-mod", "displayName": "Example Mod",
                "launcherName": "Example Mod Launcher", "exeBaseName": "Example-Mod-Launcher",
                "userAgent": "Example-Mod-Launcher", "site": "https://example.invalid/example-mod/",
                "defaultChannel": "stable", "channels": ["stable"], "dataFolder": "example-mod-launcher",
                "installFolder": "Example Mod", "archiveBase": "example-mod", "requiredMods": ["example-mod"],
                "links": { "homepage": "https://example.invalid/", "issues": "", "source": "" }
            }"#,
        )
        .unwrap();
        let mut model = Model::new(brand, PathBuf::from("/data"), Instant::now());
        model.detection.linux_auth = Some(launcher_core::auth::LinuxAuthSummary {
            cookie_path: AuthValueSource::Prefix,
            machine_guid: AuthValueSource::Prefix,
            volume_serial: AuthValueSource::Override,
        });
        model.sync_edits();
        assert!(model.cookie_path_edit.is_empty());
        assert!(model.machine_guid_edit.is_empty());
        assert!(model.volume_serial_edit.is_empty());

        model.settings.cookie_path = Some(PathBuf::from("/opt/pfx/cookie.bin"));
        model.settings.machine_guid = Some("00112233-4455-6677-8899-aabbccddeeff".into());
        model.settings.volume_serial = Some("12345678".into());
        model.sync_edits();
        assert_eq!(model.cookie_path_edit, "/opt/pfx/cookie.bin");
        assert_eq!(
            model.machine_guid_edit,
            "00112233-4455-6677-8899-aabbccddeeff"
        );
        assert_eq!(model.volume_serial_edit, "12345678");

        model.settings.cookie_path = None;
        model.settings.machine_guid = None;
        model.settings.volume_serial = None;
        model.sync_edits();
        assert!(model.cookie_path_edit.is_empty());
        assert!(model.machine_guid_edit.is_empty());
        assert!(model.volume_serial_edit.is_empty());
    }

    #[test]
    fn action_debug_redacts_linux_auth_secrets() {
        let guid_dbg = format!(
            "{:?}",
            Action::SetMachineGuid("00112233-4455-6677-8899-aabbccddeeff".into())
        );
        assert!(guid_dbg.contains("<redacted>"), "{guid_dbg}");
        assert!(
            !guid_dbg.contains("00112233-4455-6677-8899-aabbccddeeff"),
            "{guid_dbg}"
        );

        let serial_dbg = format!("{:?}", Action::SetVolumeSerial("DEADBEEF".into()));
        assert!(serial_dbg.contains("<redacted>"), "{serial_dbg}");
        assert!(!serial_dbg.contains("DEADBEEF"), "{serial_dbg}");
    }

    #[test]
    fn sign_in_line_maps_every_verdict_and_missing_status() {
        use launcher_core::types::{SignInInfo, SignInVerdict, Status};

        let brand = Brand::from_str(
            r#"{
                "schemaVersion": 1, "productId": "example-mod", "displayName": "Example Mod",
                "launcherName": "Example Mod Launcher", "exeBaseName": "Example-Mod-Launcher",
                "userAgent": "Example-Mod-Launcher", "site": "https://example.invalid/example-mod/",
                "defaultChannel": "stable", "channels": ["stable"], "dataFolder": "example-mod-launcher",
                "installFolder": "Example Mod", "archiveBase": "example-mod", "requiredMods": ["example-mod"],
                "links": { "homepage": "https://example.invalid/", "issues": "", "source": "" }
            }"#,
        )
        .unwrap();
        let mut model = Model::new(brand, PathBuf::from("/data"), Instant::now());
        assert!(!model.log_open);

        assert_eq!(
            model.sign_in_line(),
            ("Battle.net sign-in: not checked".into(), Tone::Muted)
        );

        let base_status = Status {
            launcher_version: "0.1.0".into(),
            product_id: "example-mod".into(),
            display_name: "Example Mod".into(),
            site: "https://example.invalid/example-mod/".into(),
            channel: "stable".into(),
            install_dir: PathBuf::from("/install"),
            installed_version: None,
            foreign_install: false,
            available: None,
            offline_reason: None,
            launcher_update: None,
            d2r: None,
            sign_in: None,
            game_running: false,
        };
        model.status = Some(base_status);
        assert_eq!(
            model.sign_in_line(),
            ("Battle.net sign-in: not checked".into(), Tone::Muted)
        );

        let cases = [
            (SignInVerdict::Valid, "signed in (2 days old)", Tone::Ok),
            (SignInVerdict::Missing, "no cookie found", Tone::Warn),
            (SignInVerdict::Expired, "sign-in expired", Tone::Warn),
            (SignInVerdict::ClockSkew, "system clock mismatch", Tone::Warn),
            (SignInVerdict::Unknown, "could not read cookie", Tone::Muted),
        ];
        for (verdict, message, expected_tone) in cases {
            model.status.as_mut().unwrap().sign_in = Some(SignInInfo {
                verdict,
                account_ts: None,
                age_days: None,
                message: message.into(),
            });
            let (line, tone) = model.sign_in_line();
            assert_eq!(line, format!("Battle.net sign-in: {message}"));
            assert_eq!(tone, expected_tone, "{verdict:?}");
        }
    }
}
