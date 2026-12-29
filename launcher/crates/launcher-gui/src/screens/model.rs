//! The data the screens draw and the actions they emit; no egui state lives here, so the state machine is testable.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

use launcher_core::auth::AuthValueSource;
use launcher_core::brand::Brand;
use launcher_core::game_end::GameEnd;
use launcher_core::ops;
use launcher_core::report::CrashReport;
use launcher_core::send::{Deleted, SentReport};
use launcher_core::types::{
    Detection, HostNodeSettings, InstallRequest, PlayMode, RunnerChoice, SaveCopy, Settings,
    Status, TransportVia,
};
use node_supervisor::{
    EnrollmentMode, NodeStatus, Zeroizing, DEFAULT_GAME_SLOTS, DEFAULT_LISTEN_PORT,
    DEFAULT_MAX_SEATS, MAX_GAME_SLOTS, MAX_SEATS, MIN_GAME_SLOTS, MIN_SEATS,
};

use crate::theme::Tone;
use crate::worker::{Op, ReportNews};

/// The log panel keeps this many lines.
pub const LOG_CAPACITY: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Main,
    Host,
    Saves,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Main, Tab::Host, Tab::Saves, Tab::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Main => "Main",
            Tab::Host => "Host",
            Tab::Saves => "Saves",
            Tab::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingAfterDrain {
    Install(InstallRequest),
    Uninstall,
}

#[derive(Clone)]
pub struct HostUiState {
    pub enrollment_mode: EnrollmentMode,
    pub account: String,
    pub password: Zeroizing<String>,
    pub region: String,
    pub label: String,
    pub max_seats: u16,
    pub game_slots: u16,
    pub listen_port_text: String,
    pub auto_start: bool,
    pub bundle_path_text: String,
    pub status: NodeStatus,
    pub notice: Option<String>,
    pub reachability_probing: bool,
    pub closing_after_drain: bool,
    pub pending_after_drain: Option<PendingAfterDrain>,
    enrollment_mode_user_selected: bool,
}

impl std::fmt::Debug for HostUiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostUiState")
            .field("enrollment_mode", &self.enrollment_mode)
            .field("account", &self.account)
            .field("password", &"<redacted>")
            .field("region", &self.region)
            .field("label", &self.label)
            .field("max_seats", &self.max_seats)
            .field("game_slots", &self.game_slots)
            .field("listen_port_text", &self.listen_port_text)
            .field("auto_start", &self.auto_start)
            .field("bundle_path_text", &self.bundle_path_text)
            .field("status", &self.status)
            .field("notice", &self.notice)
            .field("reachability_probing", &self.reachability_probing)
            .field("closing_after_drain", &self.closing_after_drain)
            .field("pending_after_drain", &self.pending_after_drain)
            .finish()
    }
}

impl Default for HostUiState {
    fn default() -> Self {
        Self {
            enrollment_mode: EnrollmentMode::CommunityAutoEnroll,
            account: String::new(),
            password: Zeroizing::new(String::new()),
            region: String::new(),
            label: String::new(),
            max_seats: DEFAULT_MAX_SEATS,
            game_slots: DEFAULT_GAME_SLOTS,
            listen_port_text: DEFAULT_LISTEN_PORT.to_string(),
            auto_start: false,
            bundle_path_text: String::new(),
            status: NodeStatus::default(),
            notice: None,
            reachability_probing: false,
            closing_after_drain: false,
            pending_after_drain: None,
            enrollment_mode_user_selected: false,
        }
    }
}

impl HostUiState {
    pub fn default_enrollment_mode(bundle_path: Option<&std::path::Path>) -> EnrollmentMode {
        match bundle_path {
            Some(path) if !path.to_string_lossy().trim().is_empty() => EnrollmentMode::BundleFile,
            _ => EnrollmentMode::CommunityAutoEnroll,
        }
    }

    pub fn set_enrollment_mode(&mut self, mode: EnrollmentMode) {
        self.enrollment_mode = mode;
        self.enrollment_mode_user_selected = true;
    }

    pub fn sync_from_settings(&mut self, settings: &HostNodeSettings) {
        self.region = settings.region.clone();
        self.label = settings.label.clone();
        self.max_seats = settings.max_seats.clamp(MIN_SEATS, MAX_SEATS);
        self.game_slots = settings.game_slots.clamp(MIN_GAME_SLOTS, MAX_GAME_SLOTS);
        self.listen_port_text = settings.listen_port.to_string();
        self.auto_start = settings.auto_start;
        self.bundle_path_text = settings
            .bundle_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        if !self.enrollment_mode_user_selected {
            self.enrollment_mode = Self::default_enrollment_mode(settings.bundle_path.as_deref());
        }
    }

    pub fn parsed_listen_port(&self) -> Option<u16> {
        let port = self.listen_port_text.trim().parse::<u16>().ok()?;
        (port >= 1).then_some(port)
    }

    pub fn draft_settings(
        &self,
        existing: &HostNodeSettings,
    ) -> std::result::Result<HostNodeSettings, String> {
        let listen_port = self
            .parsed_listen_port()
            .ok_or_else(|| "UDP port must be a number between 1 and 65535.".to_owned())?;
        let bundle_trimmed = self.bundle_path_text.trim();
        let bundle_path = (!bundle_trimmed.is_empty()).then(|| PathBuf::from(bundle_trimmed));
        Ok(HostNodeSettings {
            region: self.region.trim().to_owned(),
            label: self.label.trim().to_owned(),
            max_seats: self.max_seats.clamp(MIN_SEATS, MAX_SEATS),
            game_slots: self.game_slots.clamp(MIN_GAME_SLOTS, MAX_GAME_SLOTS),
            listen_port,
            auto_start: self.auto_start,
            bundle_path,
            extra: existing.extra.clone(),
        })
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

pub const SEND_STOPPED_TEXT: &str =
    "Stopped. If the upload was already complete, the report may have arrived: Try again then shows its code.";

/// What is under way for a report; one at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportTask {
    Sending { path: PathBuf, progress: Progress },
    Deleting(PathBuf),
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
    /// The game ended early or with an error.
    GameEnded(GameEnd),
    /// Asks what the player was doing, then creates the report.
    ReportAsk,
    /// The report is ready to be looked at and passed on.
    ReportReady(CrashReport),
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
    OpenInstallFolder,
    OpenLauncherLogs,
    OpenClientLogs,
    AskReport,
    DismissCrash,
    CreateReport,
    OpenReport(PathBuf),
    ShowReport(PathBuf),
    SendReport(PathBuf),
    StopReport,
    DeleteReport(PathBuf),
    SetSite(String),
    SetChannel(String),
    SetVia(TransportVia),
    SetCloseAfterPlay(bool),
    SetAutoUpdateLauncher(bool),
    SetPlayMode(PlayMode),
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
    HostStart,
    HostDrainAndStop,
    HostPickBundle,
    HostProbeReachability,
    HostSaveSettings(HostNodeSettings),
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
            Self::OpenInstallFolder => f.write_str("OpenInstallFolder"),
            Self::OpenLauncherLogs => f.write_str("OpenLauncherLogs"),
            Self::OpenClientLogs => f.write_str("OpenClientLogs"),
            Self::AskReport => f.write_str("AskReport"),
            Self::DismissCrash => f.write_str("DismissCrash"),
            Self::CreateReport => f.write_str("CreateReport"),
            Self::OpenReport(v) => f.debug_tuple("OpenReport").field(v).finish(),
            Self::ShowReport(v) => f.debug_tuple("ShowReport").field(v).finish(),
            Self::SendReport(v) => f.debug_tuple("SendReport").field(v).finish(),
            Self::StopReport => f.write_str("StopReport"),
            Self::DeleteReport(v) => f.debug_tuple("DeleteReport").field(v).finish(),
            Self::SetSite(v) => f.debug_tuple("SetSite").field(v).finish(),
            Self::SetChannel(v) => f.debug_tuple("SetChannel").field(v).finish(),
            Self::SetVia(v) => f.debug_tuple("SetVia").field(v).finish(),
            Self::SetCloseAfterPlay(v) => f.debug_tuple("SetCloseAfterPlay").field(v).finish(),
            Self::SetAutoUpdateLauncher(v) => {
                f.debug_tuple("SetAutoUpdateLauncher").field(v).finish()
            }
            Self::SetPlayMode(v) => f.debug_tuple("SetPlayMode").field(v).finish(),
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
            Self::HostStart => f.write_str("HostStart"),
            Self::HostDrainAndStop => f.write_str("HostDrainAndStop"),
            Self::HostPickBundle => f.write_str("HostPickBundle"),
            Self::HostProbeReachability => f.write_str("HostProbeReachability"),
            Self::HostSaveSettings(v) => f.debug_tuple("HostSaveSettings").field(v).finish(),
        }
    }
}

pub struct Model {
    pub brand: Brand,
    pub data_dir: PathBuf,
    pub platform_is_windows: bool,
    pub tab: Tab,
    pub status: Option<Status>,
    pub status_error: Option<String>,
    pub last_action_error: Option<String>,
    pub detection: Detection,
    pub settings: Settings,
    pub host: HostUiState,
    pub save_copies: Vec<SaveCopy>,
    pub saves_error: Option<String>,
    pub busy: Option<Op>,
    pub stage: String,
    pub progress: Option<Progress>,
    pub log: VecDeque<LogLine>,
    pub log_open: bool,
    pub diagnostics_status: Option<(String, Tone)>,
    pub dialog: Option<Dialog>,
    pub game_dir_error: Option<String>,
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
    /// When Play was pressed, until the game has got going or ended.
    pub starting: Option<Instant>,
    pub play_problem: Option<GameEnd>,
    /// The game crashed and the player has not answered the question about a report yet.
    pub crash_question: bool,
    /// What the player was doing, for the report.
    pub report_text: String,
    pub report_task: Option<ReportTask>,
    /// How sending or deleting that report last ended, unless it was sent.
    pub report_notice: Option<(PathBuf, String, Tone)>,
    /// The reports the server still has, newest first.
    pub sent_reports: Vec<SentReport>,
}

impl Model {
    pub fn new(brand: Brand, data_dir: PathBuf, now: Instant) -> Self {
        Self {
            brand,
            data_dir,
            platform_is_windows: cfg!(windows),
            tab: Tab::Main,
            status: None,
            status_error: None,
            last_action_error: None,
            detection: Detection::default(),
            settings: Settings::default(),
            host: HostUiState::default(),
            save_copies: Vec::new(),
            saves_error: None,
            busy: None,
            stage: String::new(),
            progress: None,
            log: VecDeque::new(),
            log_open: false,
            diagnostics_status: None,
            dialog: None,
            game_dir_error: None,
            install_dir_edit: String::new(),
            site_edit: String::new(),
            cookie_path_edit: String::new(),
            machine_guid_edit: String::new(),
            volume_serial_edit: String::new(),
            restart_to_version: None,
            wants_close: false,
            last_poll: now,
            starting: None,
            play_problem: None,
            crash_question: false,
            report_text: String::new(),
            report_task: None,
            report_notice: None,
            sent_reports: Vec::new(),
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

    /// The server's copy of the report at `path`.
    pub fn sent_report(&self, path: &std::path::Path) -> Option<&SentReport> {
        self.sent_reports.iter().find(|r| r.path == path)
    }

    pub fn report_news(&mut self, news: ReportNews) {
        let (path, tone, text) = match news {
            ReportNews::Progress { done, total } => {
                if let Some(ReportTask::Sending { progress, .. }) = &mut self.report_task {
                    (progress.done, progress.total) = (done, total);
                }
                return;
            }
            ReportNews::List(sent) => {
                self.sent_reports = sent;
                return;
            }
            ReportNews::Sent(sent) => {
                self.report_task = None;
                self.push_log(Tone::Ok, format!("Sent the report. Its code: {}", sent.code));
                self.sent_reports.retain(|r| r.path != sent.path);
                self.sent_reports.insert(0, sent);
                return;
            }
            ReportNews::SendCancelled(path) => (path, Tone::Warn, SEND_STOPPED_TEXT.to_string()),
            ReportNews::SendFailed(path, why) => (path, Tone::Error, format!("The report was not sent. {why}")),
            ReportNews::DeleteFailed(path, why) => (path, Tone::Error, format!("The report was not deleted. {why}")),
            ReportNews::Deleted(path, deleted) => {
                self.sent_reports.retain(|r| r.path != path);
                let text = match deleted {
                    Deleted::Done => "The report was deleted.",
                    Deleted::Soon => "The report is being deleted from our Discord.",
                    Deleted::Unknown => "The report is no longer on our server.",
                };
                (path, Tone::Ok, text.to_string())
            }
        };
        self.report_task = None;
        self.push_log(tone, text.clone());
        self.report_notice = Some((path, text, tone));
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
            || self.host.closing_after_drain
            || self.host.pending_after_drain.is_some()
    }

    pub fn channel(&self) -> String {
        self.status
            .as_ref()
            .map(|s| s.channel.clone())
            .or_else(|| self.settings.channel.clone())
            .unwrap_or_else(|| self.brand.default_channel.clone())
    }

    pub fn busy_reason(&self) -> Option<String> {
        self.busy
            .map(|op| format!("{} is in progress", op.label()))
            .or_else(|| {
                self.host
                    .closing_after_drain
                    .then(|| "draining hosted game node before exit".to_owned())
            })
            .or_else(|| {
                self.host
                    .pending_after_drain
                    .is_some()
                    .then(|| "draining hosted game node".to_owned())
            })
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

    pub fn install_dir(&self) -> Option<PathBuf> {
        self.status
            .as_ref()
            .map(|s| s.install_dir.clone())
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                self.settings
                    .install_dir
                    .clone()
                    .filter(|p| !p.as_os_str().is_empty())
            })
            .or_else(|| launcher_core::datadir::default_install_dir(&self.brand).ok())
    }

    pub fn open_install_folder_blocked(&self) -> Option<String> {
        if let Some(reason) = self.busy_reason() {
            return Some(reason);
        }
        let Some(dir) = self.install_dir() else {
            return Some("no install folder is configured".into());
        };
        if !dir.is_dir() {
            return Some("install folder does not exist yet".into());
        }
        None
    }

    pub fn host_start_blocked(&self) -> Option<String> {
        if self.host.status.state.is_active() {
            return Some(format!(
                "hosted node is {}",
                self.host.status.state.label().to_ascii_lowercase()
            ));
        }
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
        if status.d2r.is_none() {
            return Some("no Diablo II: Resurrected folder selected".into());
        }
        if self.host.parsed_listen_port().is_none() {
            return Some("UDP port must be between 1 and 65535".into());
        }
        None
    }

    /// Offline unless the brand defines an online realm and the player (or the brand default) picked it.
    pub fn play_mode(&self) -> PlayMode {
        self.brand.play_mode(self.settings.play_mode)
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

    /// Linux section: hidden on Windows unless Wine prefixes or runners were explicitly supplied.
    pub fn show_linux_section(&self) -> bool {
        !self.platform_is_windows
            || !self.detection.prefixes.is_empty()
            || !self.detection.runners.is_empty()
    }

    /// Legacy Wine controls: only on Linux when the install folder has a Windows-only `.exe` client without the native binary.
    pub fn show_legacy_wine_controls(&self) -> bool {
        self.show_linux_section()
            && self
                .status
                .as_ref()
                .is_some_and(|s| launcher_core::play_linux::is_wine_install(&s.install_dir))
    }

    /// Compact D2R line for the Main screen; never blocking.
    pub fn d2r_summary(&self) -> String {
        let Some(d2r) = self.status.as_ref().and_then(|s| s.d2r.as_ref()) else {
            return "No Diablo II: Resurrected folder found yet. Pick one with Browse.".into();
        };
        match &d2r.build_info {
            Some(b) => format!("Diablo II: Resurrected {}", b.version),
            None => "Diablo II: Resurrected found (version unknown)".into(),
        }
    }

    /// Info line about the selected D2R folder; never blocking.
    pub fn d2r_info(&self) -> String {
        let Some(d2r) = self.status.as_ref().and_then(|s| s.d2r.as_ref()) else {
            return "No Diablo II: Resurrected folder found yet. Pick one with Browse.".into();
        };
        match &d2r.build_info {
            Some(b) => format!("Diablo II: Resurrected {} (build {})", b.version, b.build),
            None => "Diablo II: Resurrected found (version unknown)".into(),
        }
    }

    /// Validation error from the last D2R folder pick or explicit/saved `game_dir`.
    pub fn d2r_error(&self) -> Option<&str> {
        self.game_dir_error
            .as_deref()
            .or_else(|| self.status.as_ref().and_then(|s| s.d2r_error.as_deref()))
    }

    pub fn main_sign_in_line(&self) -> (String, Tone) {
        use launcher_core::types::SignInVerdict::*;
        let Some(info) = self.status.as_ref().and_then(|s| s.sign_in.as_ref()) else {
            return ("D2R ownership: not checked".into(), Tone::Muted);
        };
        match info.verdict {
            Valid => ("D2R ownership: Verified".into(), Tone::Ok),
            Expired | ClockSkew | Missing => {
                (format!("D2R ownership: {}", info.message), Tone::Warn)
            }
            Unknown => (format!("D2R ownership: {}", info.message), Tone::Muted),
        }
    }

    pub fn sign_in_line(&self) -> (String, Tone) {
        use launcher_core::types::SignInVerdict::*;
        let Some(info) = self.status.as_ref().and_then(|s| s.sign_in.as_ref()) else {
            return ("D2R ownership: not checked".into(), Tone::Muted);
        };
        let tone = match info.verdict {
            Valid => Tone::Ok,
            Expired | ClockSkew | Missing => Tone::Warn,
            Unknown => Tone::Muted,
        };
        (format!("D2R ownership: {}", info.message), tone)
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
        self.host.sync_from_settings(&self.settings.host_node);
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
            ("D2R ownership: not checked".into(), Tone::Muted)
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
            d2r_error: None,
        };
        model.status = Some(base_status);
        assert_eq!(
            model.sign_in_line(),
            ("D2R ownership: not checked".into(), Tone::Muted)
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
            assert_eq!(line, format!("D2R ownership: {message}"));
            assert_eq!(tone, expected_tone, "{verdict:?}");
        }
    }

    fn test_brand() -> Brand {
        Brand::from_str(
            r#"{
                "schemaVersion": 1, "productId": "example-mod", "displayName": "Example Mod",
                "launcherName": "Example Mod Launcher", "exeBaseName": "Example-Mod-Launcher",
                "userAgent": "Example-Mod-Launcher", "site": "https://example.invalid/example-mod/",
                "defaultChannel": "stable", "channels": ["stable"], "dataFolder": "example-mod-launcher",
                "installFolder": "Example Mod", "archiveBase": "example-mod", "requiredMods": ["example-mod"],
                "links": { "homepage": "https://example.invalid/", "issues": "", "source": "" }
            }"#,
        )
        .unwrap()
    }

    fn test_status(install_dir: PathBuf) -> Status {
        Status {
            launcher_version: "0.1.0".into(),
            product_id: "example-mod".into(),
            display_name: "Example Mod".into(),
            site: "https://example.invalid/example-mod/".into(),
            channel: "stable".into(),
            install_dir,
            installed_version: None,
            foreign_install: false,
            available: None,
            offline_reason: None,
            launcher_update: None,
            d2r: None,
            sign_in: None,
            game_running: false,
            d2r_error: None,
        }
    }

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn platform_is_windows_controls_show_linux_section() {
        use launcher_core::types::{Runner, RunnerKind, WinePrefix};

        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        assert_eq!(model.platform_is_windows, cfg!(windows));

        model.platform_is_windows = true;
        assert!(!model.show_linux_section());

        model.platform_is_windows = false;
        assert!(model.show_linux_section());

        model.platform_is_windows = true;
        model.detection.prefixes.push(WinePrefix {
            path: PathBuf::from("/opt/pfx"),
            source: "lutris".into(),
            has_d2r: false,
        });
        assert!(model.show_linux_section());

        model.detection.prefixes.clear();
        model.detection.runners.push(Runner {
            kind: RunnerKind::Wine,
            path: PathBuf::from("/usr/bin/wine"),
            name: "wine".into(),
            proton_path: None,
        });
        assert!(model.show_linux_section());
    }

    #[test]
    fn show_legacy_wine_controls_only_for_linux_wine_only_install() {
        let dir = std::env::temp_dir().join(format!(
            "launcher-gui-model-wine-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _guard = TempDirGuard(dir.clone());
        let client_dir = dir.join("client");
        std::fs::create_dir_all(&client_dir).unwrap();

        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        model.platform_is_windows = false;
        assert!(!model.show_legacy_wine_controls());

        model.status = Some(test_status(dir.clone()));
        assert!(!model.show_legacy_wine_controls());

        let native_bin = client_dir.join("d2r-client");
        let wine_exe = client_dir.join("d2r-client.exe");

        std::fs::write(&native_bin, b"").unwrap();
        assert!(!model.show_legacy_wine_controls());

        std::fs::write(&wine_exe, b"").unwrap();
        assert!(!model.show_legacy_wine_controls());

        std::fs::remove_file(&native_bin).unwrap();
        assert!(model.show_legacy_wine_controls());

        model.platform_is_windows = true;
        assert!(!model.show_legacy_wine_controls());
    }

    #[test]
    fn d2r_summary_and_info_omit_source_suffix() {
        use launcher_core::types::{D2rBuildInfo, D2rInstall};

        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        assert_eq!(
            model.d2r_summary(),
            "No Diablo II: Resurrected folder found yet. Pick one with Browse."
        );
        assert_eq!(
            model.d2r_info(),
            "No Diablo II: Resurrected folder found yet. Pick one with Browse."
        );

        let mut status = test_status(PathBuf::from("/install"));
        status.d2r = Some(D2rInstall {
            path: PathBuf::from("/games/d2r"),
            source: "settings".into(),
            build_info: None,
        });
        model.status = Some(status);
        assert_eq!(
            model.d2r_summary(),
            "Diablo II: Resurrected found (version unknown)"
        );
        assert_eq!(
            model.d2r_info(),
            "Diablo II: Resurrected found (version unknown)"
        );

        model.status.as_mut().unwrap().d2r.as_mut().unwrap().build_info = Some(D2rBuildInfo {
            version: "1.6.78901".into(),
            build: "78901".into(),
            branch: "osi".into(),
            raw: String::new(),
        });
        assert_eq!(model.d2r_summary(), "Diablo II: Resurrected 1.6.78901");
        assert_eq!(
            model.d2r_info(),
            "Diablo II: Resurrected 1.6.78901 (build 78901)"
        );
        assert!(!model.d2r_summary().contains("settings"));
        assert!(!model.d2r_info().contains("settings"));
    }

    #[test]
    fn main_sign_in_line_normalizes_valid_and_keeps_warnings() {
        use launcher_core::types::{SignInInfo, SignInVerdict};

        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        assert_eq!(
            model.main_sign_in_line(),
            ("D2R ownership: not checked".into(), Tone::Muted)
        );

        model.status = Some(test_status(PathBuf::from("/install")));
        assert_eq!(
            model.main_sign_in_line(),
            ("D2R ownership: not checked".into(), Tone::Muted)
        );

        for message in ["Signed in to Battle.net today.", "Ready", "signed in (2 days old)"] {
            model.status.as_mut().unwrap().sign_in = Some(SignInInfo {
                verdict: SignInVerdict::Valid,
                account_ts: None,
                age_days: None,
                message: message.into(),
            });
            assert_eq!(
                model.main_sign_in_line(),
                ("D2R ownership: Verified".into(), Tone::Ok),
                "{message}"
            );
        }

        let cases = [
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
            assert_eq!(
                model.main_sign_in_line(),
                (format!("D2R ownership: {message}"), expected_tone),
                "{verdict:?}"
            );
        }
    }

    #[test]
    fn d2r_error_prefers_game_dir_error_over_status_error() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        assert_eq!(model.d2r_error(), None);

        let mut status = test_status(PathBuf::from("/install"));
        status.d2r_error = Some("status refusal".into());
        model.status = Some(status);
        assert_eq!(model.d2r_error(), Some("status refusal"));

        model.game_dir_error = Some("pick refusal".into());
        assert_eq!(model.d2r_error(), Some("pick refusal"));

        model.game_dir_error = None;
        assert_eq!(model.d2r_error(), Some("status refusal"));
    }

    #[test]
    fn is_busy_and_busy_reason_cover_pending_and_closing_drains() {
        let mut model = Model::new(test_brand(), PathBuf::from("/data"), Instant::now());
        assert!(!model.is_busy());
        assert_eq!(model.busy_reason(), None);

        model.host.pending_after_drain = Some(PendingAfterDrain::Uninstall);
        assert!(model.is_busy());
        assert_eq!(
            model.busy_reason().as_deref(),
            Some("draining hosted game node")
        );

        model.host.closing_after_drain = true;
        assert!(model.is_busy());
        assert_eq!(
            model.busy_reason().as_deref(),
            Some("draining hosted game node before exit")
        );

        model.host.closing_after_drain = false;
        model.host.pending_after_drain = None;
        assert!(!model.is_busy());
        assert_eq!(model.busy_reason(), None);
    }

    #[test]
    fn host_ui_state_debug_redacts_password_and_draft_settings_never_serializes_it() {
        let sample_pw = "Ex4mpl3-Host-Fixture-99!";
        let host = HostUiState {
            account: "player-one".into(),
            password: Zeroizing::new(sample_pw.into()),
            region: "us-west".into(),
            label: "My Home Server".into(),
            ..Default::default()
        };

        let dbg = format!("{host:?}");
        assert!(dbg.contains("<redacted>"), "{dbg}");
        assert!(!dbg.contains(sample_pw), "{dbg}");

        let draft = host.draft_settings(&HostNodeSettings::default()).unwrap();
        let json = serde_json::to_string(&draft).unwrap();
        assert!(!json.contains(sample_pw), "{json}");
        assert!(!json.contains("player-one"), "{json}");
        assert!(!json.contains("password"), "{json}");
    }

    #[test]
    fn host_ui_state_enrollment_mode_defaults_from_bundle_path_and_preserves_credentials() {
        let mut host = HostUiState::default();
        assert_eq!(host.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);

        host.account = "player-one".into();
        host.password = Zeroizing::new("in-memory-secret".into());

        host.sync_from_settings(&HostNodeSettings {
            bundle_path: Some(PathBuf::from("   ")),
            ..Default::default()
        });
        assert_eq!(host.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);
        assert_eq!(host.account, "player-one");
        assert_eq!(host.password.as_str(), "in-memory-secret");

        host.sync_from_settings(&HostNodeSettings {
            bundle_path: Some(PathBuf::from("/tmp/node.bundle")),
            ..Default::default()
        });
        assert_eq!(host.enrollment_mode, EnrollmentMode::BundleFile);
        assert_eq!(host.account, "player-one");
        assert_eq!(host.password.as_str(), "in-memory-secret");

        host.sync_from_settings(&HostNodeSettings {
            bundle_path: None,
            ..Default::default()
        });
        assert_eq!(host.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);

        host.set_enrollment_mode(EnrollmentMode::CommunityAutoEnroll);
        host.sync_from_settings(&HostNodeSettings {
            bundle_path: Some(PathBuf::from("/tmp/node.bundle")),
            ..Default::default()
        });
        assert_eq!(host.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);
        assert_eq!(host.account, "player-one");
        assert_eq!(host.password.as_str(), "in-memory-secret");
    }
}
