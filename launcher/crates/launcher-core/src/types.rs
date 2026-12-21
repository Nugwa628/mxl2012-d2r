//! Frozen data types shared by every lane; lanes add private types in their own files.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::brand::BrandRealm;
use crate::error::Error;

// ---------------------------------------------------------------- manifest v3 and channel file (spec 5)

pub const SCHEMA_VERSION: u32 = 3;
pub const RULES_D2R: &str = "d2r";

/// `channels/<channel>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelFile {
    pub schema_version: u32,
    pub product: String,
    pub version: String,
    pub manifest: String,
    pub manifest_sha256: String,
    pub published_at: String,
    /// Keyed by platform: `windows-x64`, `linux-x64`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub launcher: BTreeMap<String, LauncherEntry>,
}

/// `releases/<version>/release-manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub product: String,
    pub name: String,
    pub version: String,
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher_min: Option<String>,
    pub objects_base: String,
    pub components: Components,
    pub launch: LaunchConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d2r: Option<D2rInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub empty_dirs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<ArchiveInfo>,
    /// Keyed by platform: `windows-x64`, `linux-x64`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub launcher: BTreeMap<String, LauncherEntry>,
    pub file_count: u64,
    pub total_size: u64,
    pub files: Vec<ManifestFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Components {
    pub client: ClientComponent,
    pub server: ServerComponent,
    #[serde(default)]
    pub mods: Vec<ModComponent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientComponent {
    pub version: String,
    pub revision: String,
    pub exe: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerComponent {
    pub version: String,
    pub revision: String,
    pub exe: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModComponent {
    pub id: String,
    pub version: String,
    pub dir: String,
}

/// Closed set: no free argv ever comes from the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LaunchConfig {
    pub rules: String,
    #[serde(default)]
    pub shared_stash: bool,
}

impl Default for LaunchConfig {
    fn default() -> Self {
        Self { rules: RULES_D2R.to_string(), shared_stash: false }
    }
}

/// Information only; never compared or blocking.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct D2rInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveInfo {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherEntry {
    pub version: String,
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub executable: bool,
}

/// Result of `check-manifest`; empty `problems` means valid.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyManifestReport {
    pub product: String,
    pub version: String,
    pub complete: bool,
    pub file_count: u64,
    pub total_size: u64,
    pub problems: Vec<String>,
}

impl VerifyManifestReport {
    pub fn is_ok(&self) -> bool {
        self.problems.is_empty()
    }
}

// ---------------------------------------------------------------- plan and install (spec 7)

/// `<install>/.launcher-install.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallMarker {
    pub made_by: String,
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledFileRecord {
    pub path: String,
    pub size: u64,
    /// Unix seconds.
    pub mtime: i64,
    pub sha256: String,
}

/// What the last successful install wrote; the only source of what an update may remove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledRecord {
    pub version: String,
    pub marker_id: String,
    pub launch: LaunchConfig,
    pub files: Vec<InstalledFileRecord>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallMode {
    #[default]
    Install,
    Update,
    Repair,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportVia {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "7z")]
    SevenZ,
    #[serde(rename = "objects")]
    Objects,
}

impl FromStr for TransportVia {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "auto" => Ok(Self::Auto),
            "7z" => Ok(Self::SevenZ),
            "objects" => Ok(Self::Objects),
            other => Err(Error::InvalidArgs(format!("unknown transport '{other}' (auto, 7z or objects)"))),
        }
    }
}

impl fmt::Display for TransportVia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Auto => "auto",
            Self::SevenZ => "7z",
            Self::Objects => "objects",
        })
    }
}

/// Where Play connects: the local offline game, or the brand's online realm.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayMode {
    #[default]
    Offline,
    Online,
}

impl FromStr for PlayMode {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "offline" => Ok(Self::Offline),
            "online" => Ok(Self::Online),
            other => Err(Error::InvalidArgs(format!("unknown play mode '{other}' (offline or online)"))),
        }
    }
}

impl fmt::Display for PlayMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Offline => "offline",
            Self::Online => "online",
        })
    }
}

/// `remove`, `foreign` and `empty_dirs` hold install-relative paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlan {
    pub fetch: Vec<ManifestFile>,
    pub keep: Vec<ManifestFile>,
    pub remove: Vec<String>,
    pub foreign: Vec<String>,
    pub empty_dirs: Vec<String>,
    pub bytes_to_fetch: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyResult {
    pub written: u64,
    pub removed: u64,
    pub kept: u64,
    pub foreign: Vec<String>,
}

// ---------------------------------------------------------------- saves and state (spec 7, 12)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupKind {
    Update,
    Play,
    Restore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupReason {
    /// `from` is `none` on a first install.
    Update { from: String, to: String },
    Play { version: String },
    Restore,
}

impl BackupReason {
    pub fn kind(&self) -> BackupKind {
        match self {
            Self::Update { .. } => BackupKind::Update,
            Self::Play { .. } => BackupKind::Play,
            Self::Restore => BackupKind::Restore,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveCopy {
    /// Folder name under `save-copies/`.
    pub name: String,
    pub path: PathBuf,
    /// `YYYYMMDD-HHMMSS`.
    pub timestamp: String,
    pub kind: BackupKind,
    /// `<from> to <to>`, the play version or empty.
    pub detail: String,
    pub file_count: u64,
    pub total_bytes: u64,
}

/// Managed player-hosted game-server node settings in `launcher.json`; unknown keys are preserved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HostNodeSettings {
    pub region: String,
    pub label: String,
    pub max_seats: u16,
    pub game_slots: u16,
    pub listen_port: u16,
    pub auto_start: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_path: Option<PathBuf>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for HostNodeSettings {
    fn default() -> Self {
        Self {
            region: String::new(),
            label: String::new(),
            max_seats: 32,
            game_slots: 8,
            listen_port: 4000,
            auto_start: false,
            bundle_path: None,
            extra: BTreeMap::new(),
        }
    }
}

impl HostNodeSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `launcher.json` settings; unknown keys are preserved.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<RunnerChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_serial: Option<String>,
    #[serde(default)]
    pub close_after_play: bool,
    #[serde(default)]
    pub auto_update_launcher: bool,
    #[serde(default)]
    pub via: TransportVia,
    /// The player's choice between offline and the brand's online realm; unset follows the brand default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_mode: Option<PlayMode>,
    #[serde(default, skip_serializing_if = "HostNodeSettings::is_default")]
    pub host_node: HostNodeSettings,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("site", &self.site)
            .field("channel", &self.channel)
            .field("game_dir", &self.game_dir)
            .field("install_dir", &self.install_dir)
            .field("prefix", &self.prefix)
            .field("runner", &self.runner)
            .field("cookie_path", &self.cookie_path)
            .field("machine_guid", &crate::auth::redacted_opt(&self.machine_guid))
            .field("volume_serial", &crate::auth::redacted_opt(&self.volume_serial))
            .field("close_after_play", &self.close_after_play)
            .field("auto_update_launcher", &self.auto_update_launcher)
            .field("via", &self.via)
            .field("play_mode", &self.play_mode)
            .field("host_node", &self.host_node)
            .field("extra", &self.extra)
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherState {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<InstalledRecord>,
    #[serde(default)]
    pub site_moves_applied: Vec<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupReport {
    pub removed: Vec<PathBuf>,
    pub kept: Vec<PathBuf>,
}

// ---------------------------------------------------------------- detection and platform (spec 8)

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct D2rBuildInfo {
    pub version: String,
    pub build: String,
    pub branch: String,
    /// The `.build.info` text the fields come from.
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct D2rInstall {
    pub path: PathBuf,
    /// Where it was found: `registry`, `steam`, `default`, `prefix`, `settings`, ...
    pub source: String,
    pub build_info: Option<D2rBuildInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignInVerdict {
    Valid,
    Expired,
    ClockSkew,
    Missing,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInInfo {
    pub verdict: SignInVerdict,
    /// `ACCOUNT_TS`, Unix seconds.
    pub account_ts: Option<i64>,
    pub age_days: Option<i64>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunnerKind {
    UmuRun,
    Proton,
    Wine,
}

impl RunnerKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UmuRun => "umu-run",
            Self::Proton => "proton",
            Self::Wine => "wine",
        }
    }
}

impl FromStr for RunnerKind {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "umu-run" => Ok(Self::UmuRun),
            "proton" => Ok(Self::Proton),
            "wine" => Ok(Self::Wine),
            other => Err(Error::InvalidArgs(format!("unknown runner '{other}' (umu-run, proton or wine)"))),
        }
    }
}

impl fmt::Display for RunnerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Text form: `auto`, `umu-run`, `proton`, `wine` or `KIND=PATH`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RunnerChoice {
    #[default]
    Auto,
    Kind(RunnerKind),
    Explicit { kind: RunnerKind, path: PathBuf },
}

impl FromStr for RunnerChoice {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        if s == "auto" {
            return Ok(Self::Auto);
        }
        match s.split_once('=') {
            Some((kind, path)) if !path.is_empty() => {
                Ok(Self::Explicit { kind: kind.parse()?, path: PathBuf::from(path) })
            }
            Some(_) => Err(Error::InvalidArgs(format!("runner '{s}' has an empty path"))),
            None => Ok(Self::Kind(s.parse()?)),
        }
    }
}

impl fmt::Display for RunnerChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Kind(kind) => write!(f, "{kind}"),
            Self::Explicit { kind, path } => write!(f, "{kind}={}", path.display()),
        }
    }
}

impl Serialize for RunnerChoice {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for RunnerChoice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runner {
    pub kind: RunnerKind,
    /// `umu-run` binary, Proton root directory or `wine` binary.
    pub path: PathBuf,
    /// Display name, for example the Proton folder name.
    pub name: String,
    pub proton_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinePrefix {
    pub path: PathBuf,
    /// `env`, `steam`, `lutris`, `heroic`, `bottles`, `launcher`, ...
    pub source: String,
    pub has_d2r: bool,
}

/// Preflight hints; never blocking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightWarning {
    pub code: String,
    pub message: String,
}

/// A fully resolved process start: the planners are pure, `Platform::spawn` executes it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env_set: Vec<(String, String)>,
    pub env_remove: Vec<String>,
}

impl fmt::Debug for LaunchCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaunchCommand")
            .field("program", &self.program)
            .field("args", &crate::auth::redact_launch_args(&self.args))
            .field("cwd", &self.cwd)
            .field("env_set", &self.env_set)
            .field("env_remove", &self.env_remove)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayRequest {
    pub install_dir: PathBuf,
    pub d2r_dir: PathBuf,
    /// Launcher data folder (logs go to `<data_dir>/logs`).
    pub data_dir: PathBuf,
    pub launch: LaunchConfig,
    pub prefix: Option<PathBuf>,
    pub runner: Option<Runner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_serial: Option<String>,
    /// The brand's online realm to hand off to; `None` starts the local offline game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm: Option<BrandRealm>,
    /// The launcher-owned copy of the realm CA that the client opens; set by `Launcher::play` from a confined read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm_ca: Option<PathBuf>,
    /// The brand's realm handed to an offline client as its realm preset; ignored when `realm` is set. Set by `Launcher::play`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm_preset: Option<BrandRealm>,
    pub dry_run: bool,
}

impl fmt::Debug for PlayRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayRequest")
            .field("install_dir", &self.install_dir)
            .field("d2r_dir", &self.d2r_dir)
            .field("data_dir", &self.data_dir)
            .field("launch", &self.launch)
            .field("prefix", &self.prefix)
            .field("runner", &self.runner)
            .field("cookie_path", &self.cookie_path)
            .field("machine_guid", &crate::auth::redacted_opt(&self.machine_guid))
            .field("volume_serial", &crate::auth::redacted_opt(&self.volume_serial))
            .field("realm", &self.realm)
            .field("realm_ca", &self.realm_ca)
            .field("realm_preset", &self.realm_preset)
            .field("dry_run", &self.dry_run)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyDataRequest {
    pub install_dir: PathBuf,
    pub d2r_dir: PathBuf,
    pub launch: LaunchConfig,
    pub prefix: Option<PathBuf>,
    pub runner: Option<Runner>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefixSetupRequest {
    pub prefix: Option<PathBuf>,
    pub runner: Option<Runner>,
    pub existing_d2r: Option<PathBuf>,
    pub copy_data: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefixReport {
    pub prefix: PathBuf,
    pub d2r_dir: Option<PathBuf>,
    /// Only the folder layout was made (`LAUNCHER_PREFIX_LAYOUT_ONLY=1`).
    pub layout_only: bool,
    pub message: String,
}

// ---------------------------------------------------------------- ops facade (spec 10)

/// Explicit overrides; precedence is CLI > env > state > brand.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Options {
    pub brand: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub install_dir: Option<PathBuf>,
    pub game_dir: Option<PathBuf>,
    pub site: Option<String>,
    pub channel: Option<String>,
    pub prefix: Option<PathBuf>,
    pub runner: Option<RunnerChoice>,
    pub cookie_path: Option<PathBuf>,
    pub machine_guid: Option<String>,
    pub volume_serial: Option<String>,
}

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("brand", &self.brand)
            .field("data_dir", &self.data_dir)
            .field("install_dir", &self.install_dir)
            .field("game_dir", &self.game_dir)
            .field("site", &self.site)
            .field("channel", &self.channel)
            .field("prefix", &self.prefix)
            .field("runner", &self.runner)
            .field("cookie_path", &self.cookie_path)
            .field("machine_guid", &crate::auth::redacted_opt(&self.machine_guid))
            .field("volume_serial", &crate::auth::redacted_opt(&self.volume_serial))
            .finish()
    }
}

/// The release a channel currently offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableRelease {
    pub version: String,
    pub name: String,
    pub complete: bool,
    pub d2r: Option<D2rInfo>,
    pub launch: LaunchConfig,
    pub total_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub launcher_version: String,
    pub product_id: String,
    pub display_name: String,
    pub site: String,
    pub channel: String,
    pub install_dir: PathBuf,
    pub installed_version: Option<String>,
    /// The install folder holds a marker made by another product.
    pub foreign_install: bool,
    pub available: Option<AvailableRelease>,
    /// Why `available` is missing although the network was asked.
    pub offline_reason: Option<String>,
    pub launcher_update: Option<LauncherEntry>,
    pub d2r: Option<D2rInstall>,
    /// Validation error when an explicit or saved `game_dir` was rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d2r_error: Option<String>,
    pub sign_in: Option<SignInInfo>,
    pub game_running: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detection {
    pub installs: Vec<D2rInstall>,
    pub prefixes: Vec<WinePrefix>,
    pub runners: Vec<Runner>,
    pub warnings: Vec<PreflightWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux_auth: Option<crate::auth::LinuxAuthSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallRequest {
    pub mode: InstallMode,
    pub via: TransportVia,
    /// Take over a folder without a marker (still never deletes unknown files).
    pub replace: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallReport {
    pub mode: InstallMode,
    pub from_version: Option<String>,
    pub to_version: String,
    pub via_used: TransportVia,
    pub bytes_fetched: u64,
    pub applied: ApplyResult,
    pub backup: Option<SaveCopy>,
    pub backup_error: Option<String>,
    pub up_to_date: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayReport {
    pub command: LaunchCommand,
    /// `None` for a dry run.
    pub pid: Option<u32>,
    pub log_path: Option<PathBuf>,
    pub warnings: Vec<PreflightWarning>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub data_build: Option<u64>,
    pub load_ms: u64,
    /// Non-JSON lines of the runner wrapper, kept for the log.
    pub wrapper_lines: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfUpdateReport {
    pub current: String,
    pub latest: Option<String>,
    pub updated: bool,
    pub restart_required: bool,
    pub message: String,
}
