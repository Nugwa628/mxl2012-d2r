//! The facade both frontends use (spec 10): brand, lock, state, install pipeline, play and saves.

mod install;
mod verify;

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::auth;
use crate::brand::{is_safe_segment, Brand, BrandRealm, BRAND_FILE_ENV};
use crate::channel;
use crate::confine;
use crate::datadir::{self, DATA_DIR_ENV};
use crate::detect;
use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::game_end::{GameEnd, LastGame};
use crate::http::Http;
use crate::launch;
use crate::machine;
use crate::platform::{self, platform_key};
use crate::play_linux;
use crate::prefix_setup;
use crate::prefixes;
use crate::report::{self, CrashReport, Facts, Run};
use crate::saves;
use crate::selfupdate;
use crate::state;
use crate::types::{
    AvailableRelease, BackupReason, CleanupReport, D2rInstall, Detection, InstallReport, InstallRequest,
    LauncherEntry, LauncherState, LaunchConfig, Options, PlayMode, PlayReport, PlayRequest, PrefixReport, PrefixSetupRequest,
    PreflightWarning, Runner, RunnerChoice, SaveCopy, SelfUpdateReport, Settings, Status, VerifyDataRequest,
    VerifyReport,
};
use crate::verify as file_verify;
use crate::wine::{self, HostEnv};

pub use verify::verify_data_command;

pub const SITE_ENV: &str = "LAUNCHER_SITE";
pub const CHANNEL_ENV: &str = "LAUNCHER_CHANNEL";
pub const INSTALL_DIR_ENV: &str = "LAUNCHER_INSTALL_DIR";
pub const GAME_DIR_ENV: &str = "LAUNCHER_GAME_DIR";
pub const PREFIX_ENV: &str = "LAUNCHER_PREFIX";
pub const RUNNER_ENV: &str = "LAUNCHER_RUNNER";
pub const COOKIE_PATH_ENV: &str = "LAUNCHER_COOKIE_PATH";
pub const MACHINE_GUID_ENV: &str = "LAUNCHER_MACHINE_GUID";
pub const VOLUME_SERIAL_ENV: &str = "LAUNCHER_VOLUME_SERIAL";

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const WORK_DIR: &str = ".download";
const SAVED_SIGN_INS: &str = "realm-login1300.json";

/// Explicit values (CLI options, then environment); they win over the saved settings and the brand.
#[derive(Clone, Default)]
struct Overrides {
    site: Option<String>,
    channel: Option<String>,
    install_dir: Option<PathBuf>,
    game_dir: Option<PathBuf>,
    prefix: Option<PathBuf>,
    runner: Option<RunnerChoice>,
    cookie_path: Option<PathBuf>,
    machine_guid: Option<String>,
    volume_serial: Option<String>,
}

impl fmt::Debug for Overrides {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Overrides")
            .field("site", &self.site)
            .field("channel", &self.channel)
            .field("install_dir", &self.install_dir)
            .field("game_dir", &self.game_dir)
            .field("prefix", &self.prefix)
            .field("runner", &self.runner)
            .field("cookie_path", &self.cookie_path)
            .field("machine_guid", &auth::redacted_opt(&self.machine_guid))
            .field("volume_serial", &auth::redacted_opt(&self.volume_serial))
            .finish()
    }
}

pub struct Launcher {
    brand: Brand,
    state: LauncherState,
    data_dir: PathBuf,
    default_install_dir: PathBuf,
    overrides: Overrides,
    last_game: Option<LastGame>,
    last_run: Option<Run>,
    last_crash: Option<Run>,
    _lock: state::Lock,
}

/// `--brand FILE`, then `LAUNCHER_BRAND_FILE`, then `<exe dir>/brand.json`, then the embedded brand.
pub fn load_brand(cli_path: Option<&Path>) -> Result<Brand> {
    load_brand_with(cli_path, env_value(BRAND_FILE_ENV).as_deref().map(Path::new))
}

fn load_brand_with(cli_path: Option<&Path>, env_path: Option<&Path>) -> Result<Brand> {
    let exe_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    Brand::load_with(cli_path, env_path, exe_dir.as_deref())
}

fn env_value(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

impl Launcher {
    /// Brand, lock, state and overrides (CLI > env > state > brand).
    pub fn open(options: Options) -> Result<Launcher> {
        Self::open_with_env(options, &env_value)
    }

    /// `open` with the environment passed in, so precedence is testable without touching the process environment.
    pub fn open_with_env(options: Options, env: &dyn Fn(&str) -> Option<String>) -> Result<Launcher> {
        let env_brand = env(BRAND_FILE_ENV);
        let brand = load_brand_with(options.brand.as_deref(), env_brand.as_deref().map(Path::new))?;
        if let Some(exe) = std::env::current_exe().ok().filter(|e| e.is_file()) {
            selfupdate::cleanup_old(&exe);
        }
        let env_data = env(DATA_DIR_ENV).map(PathBuf::from);
        let data_dir = datadir::resolve_data_dir_with(&brand, options.data_dir.as_deref(), env_data.as_deref())?;
        fs::create_dir_all(&data_dir)?;
        let lock = state::acquire_lock(&data_dir)?;
        let mut state = state::load_state(&data_dir)?;
        if brand.realm.is_none() {
            state.settings.play_mode = None;
        }
        if state::apply_site_moves(&mut state, &brand)? {
            state::save_state(&data_dir, &state)?;
        }
        let runner = match options.runner {
            Some(choice) => Some(choice),
            None => env(RUNNER_ENV).map(|text| text.parse::<RunnerChoice>()).transpose()?,
        };
        let cookie_path = options
            .cookie_path
            .or_else(|| env(COOKIE_PATH_ENV).map(PathBuf::from))
            .map(|p| auth::validate_cookie_path(&p))
            .transpose()?;
        let machine_guid = options
            .machine_guid
            .or_else(|| env(MACHINE_GUID_ENV))
            .map(|g| auth::normalize_machine_guid(&g))
            .transpose()?;
        let volume_serial = options
            .volume_serial
            .or_else(|| env(VOLUME_SERIAL_ENV))
            .map(|s| auth::normalize_volume_serial(&s))
            .transpose()?;
        let overrides = Overrides {
            site: options.site.or_else(|| env(SITE_ENV)),
            channel: options.channel.or_else(|| env(CHANNEL_ENV)),
            install_dir: options.install_dir.or_else(|| env(INSTALL_DIR_ENV).map(PathBuf::from)),
            game_dir: options.game_dir.or_else(|| env(GAME_DIR_ENV).map(PathBuf::from)),
            prefix: options.prefix.or_else(|| env(PREFIX_ENV).map(PathBuf::from)),
            runner,
            cookie_path,
            machine_guid,
            volume_serial,
        };
        let launcher = Launcher {
            default_install_dir: datadir::default_install_dir(&brand)?,
            brand,
            state,
            data_dir,
            overrides,
            last_game: None,
            last_run: None,
            last_crash: None,
            _lock: lock,
        };
        let channel = launcher.channel();
        if !is_safe_segment(&channel) {
            return Err(Error::InvalidArgs(format!("'{channel}' is not a valid channel name")));
        }
        Ok(launcher)
    }

    pub fn brand(&self) -> &Brand {
        &self.brand
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Effective install folder: option, environment, saved setting, then the brand's default.
    pub fn install_dir(&self) -> PathBuf {
        self.overrides
            .install_dir
            .clone()
            .or_else(|| self.state.settings.install_dir.clone())
            .unwrap_or_else(|| self.default_install_dir.clone())
    }

    /// Effective site: option, environment, saved setting, then the brand's site.
    pub fn site(&self) -> String {
        self.overrides
            .site
            .clone()
            .or_else(|| self.state.settings.site.clone())
            .unwrap_or_else(|| self.brand.site.clone())
    }

    pub fn channel(&self) -> String {
        self.overrides
            .channel
            .clone()
            .or_else(|| self.state.settings.channel.clone())
            .unwrap_or_else(|| self.brand.default_channel.clone())
    }

    pub fn effective_cookie_path(&self) -> Option<PathBuf> {
        self.overrides.cookie_path.clone().or_else(|| self.state.settings.cookie_path.clone())
    }

    pub fn effective_machine_guid(&self) -> Option<String> {
        self.overrides.machine_guid.clone().or_else(|| self.state.settings.machine_guid.clone())
    }

    pub fn effective_volume_serial(&self) -> Option<String> {
        self.overrides.volume_serial.clone().or_else(|| self.state.settings.volume_serial.clone())
    }

    pub fn linux_auth_summary(&self) -> crate::auth::LinuxAuthSummary {
        let d2r_dir = self.effective_d2r().map(|i| i.path).unwrap_or_default();
        let prefix = self.prefix_setting();
        play_linux::summarize_linux_auth_in(
            &HostEnv::from_process(),
            Some(&self.data_dir),
            &d2r_dir,
            prefix.as_deref(),
            self.overrides.cookie_path.as_deref(),
            self.overrides.machine_guid.as_deref(),
            self.overrides.volume_serial.as_deref(),
            self.state.settings.cookie_path.as_deref(),
            self.state.settings.machine_guid.as_deref(),
            self.state.settings.volume_serial.as_deref(),
        )
    }

    fn prefix_setting(&self) -> Option<PathBuf> {
        self.overrides.prefix.clone().or_else(|| self.state.settings.prefix.clone())
    }

    fn runner_setting(&self) -> Option<RunnerChoice> {
        self.overrides.runner.clone().or_else(|| self.state.settings.runner.clone())
    }

    /// The D2R folder named by an option, the environment or the saved setting; never replaced by detection.
    fn game_dir_setting(&self) -> Option<(PathBuf, &'static str)> {
        match (&self.overrides.game_dir, &self.state.settings.game_dir) {
            (Some(dir), _) => Some((dir.clone(), "option")),
            (None, Some(dir)) => Some((dir.clone(), "settings")),
            (None, None) => None,
        }
    }

    fn explicit_install_result(&self) -> Option<Result<D2rInstall>> {
        let (path, source) = self.game_dir_setting()?;
        Some(detect::validate_d2r_dir_for_brand(&path, &self.brand).map(|build_info| D2rInstall {
            path,
            source: source.to_string(),
            build_info,
        }))
    }

    fn explicit_install(&self) -> Option<D2rInstall> {
        self.explicit_install_result().and_then(Result::ok)
    }

    /// The chosen D2R folder plus why an explicit one was rejected; a rejected one is never replaced by detection.
    fn d2r_selection(&self) -> (Option<D2rInstall>, Option<String>) {
        match self.explicit_install_result() {
            Some(Ok(install)) => (Some(install), None),
            Some(Err(error)) => (None, Some(error.to_string())),
            None => (self.detect_installs().into_iter().next(), None),
        }
    }

    fn detect_installs(&self) -> Vec<D2rInstall> {
        let mut installs = if cfg!(windows) {
            platform::current().detect_installs(&self.brand)
        } else {
            play_linux::detect_installs_in(&HostEnv::from_process(), Some(&self.data_dir), &self.brand)
        };
        if let Some(explicit) = self.explicit_install() {
            installs.retain(|i| !same_dir(&i.path, &explicit.path));
            installs.insert(0, explicit);
        }
        installs
    }

    /// The chosen D2R folder: an explicit setting wins and is never replaced by a detected one.
    fn effective_d2r(&self) -> Option<D2rInstall> {
        self.d2r_selection().0
    }

    pub fn detect(&self) -> Detection {
        let installs = self.detect_installs();
        if cfg!(windows) {
            return Detection { installs, ..Detection::default() };
        }
        let env = HostEnv::from_process();
        let prefixes = prefixes::discover_prefixes_in(&env, Some(&self.data_dir));
        let runners = wine::discover_runners();
        let d2r = self.effective_d2r().map(|i| i.path);
        let d2r_dir = d2r.as_deref().unwrap_or(Path::new(""));
        let prefix = self
            .prefix_setting()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| d2r.as_deref().and_then(prefixes::infer_prefix))
            .or_else(|| prefixes.iter().find(|p| p.has_d2r).or_else(|| prefixes.first()).map(|p| p.path.clone()));
        let linux_auth = play_linux::summarize_linux_auth_in(
            &env,
            Some(&self.data_dir),
            d2r_dir,
            self.prefix_setting().as_deref(),
            self.overrides.cookie_path.as_deref(),
            self.overrides.machine_guid.as_deref(),
            self.overrides.volume_serial.as_deref(),
            self.state.settings.cookie_path.as_deref(),
            self.state.settings.machine_guid.as_deref(),
            self.state.settings.volume_serial.as_deref(),
        );
        let warnings = if play_linux::is_wine_install(&self.install_dir()) {
            let runner = self.selected_runner(Some(&runners)).ok().flatten();
            wine::preflight_warnings(prefix.as_deref().unwrap_or(Path::new("")), runner.as_ref())
        } else {
            play_linux::native_auth_warnings(&linux_auth)
        };
        Detection { installs, prefixes, runners, warnings, linux_auth: Some(linux_auth) }
    }

    /// The runner a saved or explicit choice names; `Auto` takes the first of `detected`, or of a fresh discovery.
    fn selected_runner(&self, detected: Option<&[Runner]>) -> Result<Option<Runner>> {
        match self.runner_setting() {
            None | Some(RunnerChoice::Auto) => Ok(match detected {
                Some(list) => list.first().cloned(),
                None => wine::discover_runners().into_iter().next(),
            }),
            Some(choice) => wine::select_runner(&choice).map(Some),
        }
    }

    fn preflight(&self, req: &PlayRequest) -> Vec<PreflightWarning> {
        if cfg!(windows) {
            return Vec::new();
        }
        if play_linux::is_native_linux_install(&req.install_dir) {
            let data_dir = (!req.data_dir.as_os_str().is_empty()).then_some(req.data_dir.as_path());
            let summary = play_linux::summarize_linux_auth_in(
                &HostEnv::from_process(),
                data_dir,
                &req.d2r_dir,
                req.prefix.as_deref(),
                req.cookie_path.as_deref(),
                req.machine_guid.as_deref(),
                req.volume_serial.as_deref(),
                None,
                None,
                None,
            );
            return play_linux::native_auth_warnings(&summary);
        }
        let inferred = req.prefix.clone().or_else(|| prefixes::infer_prefix(&req.d2r_dir));
        wine::preflight_warnings(inferred.as_deref().unwrap_or(Path::new("")), req.runner.as_ref())
    }

    /// `net` asks the site for the channel; failures land in `Status::offline_reason`.
    pub fn status(&self, net: bool) -> Result<Status> {
        let (d2r, d2r_error) = self.d2r_selection();
        let mut status = self.base_status(&self.install_dir(), d2r, d2r_error);
        if !net {
            return Ok(status);
        }
        match channel::fetch_release(&Http::new(&self.brand.user_agent)?, &self.site(), &self.channel(), &self.brand, &Cancel::new()) {
            Ok((channel_file, manifest)) => {
                let launcher_entry = channel_file
                    .launcher
                    .get(platform_key())
                    .or_else(|| manifest.launcher.get(platform_key()));
                status.launcher_update = self.newer_launcher(launcher_entry);
                status.available = Some(AvailableRelease {
                    version: manifest.version,
                    name: manifest.name,
                    complete: manifest.complete,
                    d2r: manifest.d2r,
                    launch: manifest.launch,
                    total_size: manifest.total_size,
                });
            }
            Err(error) => {
                if let Error::SchemaVersion { launcher: Some(entry), .. } = &error {
                    status.launcher_update = self.newer_launcher(Some(entry));
                }
                status.offline_reason = Some(error.to_string());
            }
        }
        Ok(status)
    }

    /// Everything of `Status` that needs no network.
    fn base_status(&self, install_dir: &Path, d2r: Option<D2rInstall>, d2r_error: Option<String>) -> Status {
        let platform = platform::current();
        let marker = state::read_marker(install_dir).ok().flatten();
        let ours = marker.filter(|m| m.made_by == self.brand.product_id);
        let sign_in_request = PlayRequest {
            install_dir: install_dir.to_path_buf(),
            d2r_dir: d2r.as_ref().map(|i| i.path.clone()).unwrap_or_default(),
            data_dir: self.data_dir.clone(),
            launch: LaunchConfig::default(),
            prefix: self.prefix_setting(),
            runner: None,
            cookie_path: self.effective_cookie_path(),
            machine_guid: self.effective_machine_guid(),
            volume_serial: self.effective_volume_serial(),
            realm: None,
            realm_ca: None,
            realm_preset: None,
            dry_run: true,
        };
        Status {
            launcher_version: CURRENT_VERSION.to_string(),
            product_id: self.brand.product_id.clone(),
            display_name: self.brand.display_name.clone(),
            site: self.site(),
            channel: self.channel(),
            install_dir: install_dir.to_path_buf(),
            foreign_install: ours.is_none() && has_content(install_dir),
            installed_version: ours.map(|m| m.version),
            available: None,
            offline_reason: None,
            launcher_update: None,
            sign_in: platform.sign_in_info(&sign_in_request),
            d2r,
            d2r_error,
            game_running: platform.game_running(install_dir),
        }
    }

    /// The entry only when it is newer than this launcher and a different file.
    fn newer_launcher(&self, entry: Option<&LauncherEntry>) -> Option<LauncherEntry> {
        let entry = entry?;
        // An empty hash differs from every entry, so this is the pure version check before hashing the exe.
        if !selfupdate::needs_update(entry, CURRENT_VERSION, "").ok()? {
            return None;
        }
        let hash = std::env::current_exe().ok().and_then(|exe| file_verify::sha256_file(&exe).ok()).unwrap_or_default();
        selfupdate::needs_update(entry, CURRENT_VERSION, &hash).ok()?.then(|| entry.clone())
    }

    pub fn install(&mut self, req: InstallRequest, sink: &dyn Sink, cancel: &Cancel) -> Result<InstallReport> {
        self.install_impl(req, sink, cancel)
    }

    /// The mode Play uses: the saved choice, else the brand's default; offline whenever the brand has no realm.
    pub fn play_mode(&self) -> PlayMode {
        self.brand.play_mode(self.state.settings.play_mode)
    }

    /// The realm Play hands off to in `mode`: `None` offline, an error online when the brand defines no realm.
    pub fn realm_for(&self, mode: PlayMode) -> Result<Option<BrandRealm>> {
        match mode {
            PlayMode::Offline => Ok(None),
            PlayMode::Online => match &self.brand.realm {
                Some(realm) => Ok(Some(realm.clone())),
                None => Err(Error::Refused("this launcher has no online realm configured".to_string())),
            },
        }
    }

    /// A request filled from the effective settings; the folder checks happen in `play`.
    pub fn play_request(&self, dry_run: bool) -> Result<PlayRequest> {
        let blank = PlayRequest {
            install_dir: PathBuf::new(),
            d2r_dir: PathBuf::new(),
            data_dir: PathBuf::new(),
            launch: LaunchConfig::default(),
            prefix: None,
            runner: None,
            cookie_path: None,
            machine_guid: None,
            volume_serial: None,
            realm: self.realm_for(self.play_mode())?,
            realm_ca: None,
            realm_preset: None,
            dry_run,
        };
        self.fill_play_request(blank)
    }

    /// Fills every empty field of `req` from the install record, settings and detection.
    fn fill_play_request(&self, mut req: PlayRequest) -> Result<PlayRequest> {
        if req.install_dir.as_os_str().is_empty() {
            req.install_dir = self.install_dir();
        }
        if req.data_dir.as_os_str().is_empty() {
            req.data_dir = self.data_dir.clone();
        }
        if req.d2r_dir.as_os_str().is_empty() {
            req.d2r_dir = match self.game_dir_setting() {
                Some((dir, _)) => dir,
                None => self.detect_installs().into_iter().next().map(|i| i.path).unwrap_or_default(),
            };
        }
        if req.launch == LaunchConfig::default() {
            if let Some(record) = &self.state.installed {
                req.launch = record.launch.clone();
            }
        }
        if req.prefix.is_none() {
            req.prefix = self.prefix_setting();
        }
        if req.cookie_path.is_none() {
            req.cookie_path = self.effective_cookie_path();
        }
        if req.machine_guid.is_none() {
            req.machine_guid = self.effective_machine_guid();
        }
        if req.volume_serial.is_none() {
            req.volume_serial = self.effective_volume_serial();
        }
        if req.runner.is_none() && !cfg!(windows) && !play_linux::is_native_linux_install(&req.install_dir) {
            req.runner = self.selected_runner(None)?;
        }
        Ok(req)
    }

    /// Starts the game; with `dry_run` it only plans and writes nothing.
    pub fn play(&mut self, req: PlayRequest, sink: &dyn Sink) -> Result<PlayReport> {
        self.play_impl(req, sink, false)
    }

    /// Plans like a dry run, but stages the realm CA copy so the returned command can be run as it is.
    pub fn print_command(&mut self, mut req: PlayRequest, sink: &dyn Sink) -> Result<PlayReport> {
        req.dry_run = true;
        self.play_impl(req, sink, true)
    }

    fn play_impl(&mut self, req: PlayRequest, sink: &dyn Sink, stage_plan: bool) -> Result<PlayReport> {
        let mut req = self.fill_play_request(req)?;
        if req.d2r_dir.as_os_str().is_empty() {
            return Err(Error::Refused("no Diablo II: Resurrected folder selected".to_string()));
        }
        let build_info = detect::validate_d2r_dir_for_brand(&req.d2r_dir, &self.brand)?;
        let d2r = D2rInstall { path: req.d2r_dir.clone(), source: "request".to_string(), build_info };
        let status = self.base_status(&req.install_dir, Some(d2r), None);
        if let Some(reason) = play_blocked(&status) {
            return Err(Error::Refused(reason));
        }
        req.realm_preset = if req.realm.is_none() { self.brand.realm.clone() } else { None };
        let realm_ca = match req.realm.as_ref().or(req.realm_preset.as_ref()).and_then(|realm| realm.ca_cert.as_deref()) {
            Some(rel) => Some(launch::read_realm_ca(&req.install_dir, rel)?),
            None => None,
        };
        if let Some(bytes) = &realm_ca {
            req.realm_ca = Some(launch::realm_ca_copy_path(&req.data_dir, bytes));
        }
        let platform = platform::current();
        let command = platform.plan_play(&req)?;
        let preset = platform.plan_realm_preset(&req)?;
        let warnings = self.preflight(&req);
        for warning in &warnings {
            sink.emit(Event::Warning(warning.message.clone()));
        }
        if req.dry_run {
            if stage_plan {
                Self::stage_realm_files(&req.data_dir, realm_ca.as_deref(), preset.as_ref())?;
            }
            return Ok(PlayReport { command, pid: None, log_path: None, warnings });
        }
        let version = status.installed_version.unwrap_or_default();
        let reason = BackupReason::Play { version: version.clone() };
        if let Err(e) = saves::backup(&req.install_dir, &self.data_dir, &self.brand, &reason, SystemTime::now()) {
            sink.emit(Event::Warning(format!("saves could not be backed up: {e}")));
        }
        let log_path = datadir::alloc_client_log(&self.data_dir, SystemTime::now())?;
        Self::stage_realm_files(&req.data_dir, realm_ca.as_deref(), preset.as_ref())?;
        crate::apply::ensure_native_executables(&req.install_dir)?;
        let process = platform.spawn(&command, &log_path)?;
        let pid = process.pid;
        let run = Run {
            version: version.clone(),
            runner: self.runner_name(&req),
            log: log_path.clone(),
            client_dirs: client_dirs(&req.install_dir, req.prefix.as_deref())?,
            started: process.started_at,
            exit: None,
        };
        self.last_game = Some(LastGame { process, run });
        self.log(sink, &format!("play {version}: started pid {pid}, log {}", log_path.display()));
        Ok(PlayReport { command, pid: Some(pid), log_path: Some(log_path), warnings })
    }

    /// How the game started last ended; reported once.
    pub fn game_end(&mut self, running: bool) -> Option<GameEnd> {
        let last = self.last_game.as_ref()?;
        if running && last.process.exit().is_some_and(|exit| exit.success) {
            self.last_game = None;
            return None;
        }
        let end = last.end()?;
        let exit = last.process.exit();
        let mut run = last.run.clone();
        run.exit = exit;
        self.last_game = None;
        if end == GameEnd::Crashed {
            self.last_crash = Some(run.clone());
        }
        self.last_run = Some(run);
        let line = match end {
            GameEnd::Closed => "the game was closed",
            GameEnd::SignIn => "the game ended: Battle.net sign-in not confirmed",
            GameEnd::Crashed => "the game crashed",
            GameEnd::Failed => "the game ended early or with an error",
        };
        let line = exit.map_or(line.to_string(), |exit| format!("{line}, exit code: {}", report::exit_text(&exit)));
        if let Err(e) = datadir::append_log(&self.data_dir, &line) {
            eprintln!("could not write launcher.log: {e}");
        }
        Some(end)
    }

    /// Packs cleaned logs into one zip: those of the last crash, or of the newest run, or the newest ones there are.
    pub fn create_report(&self, player_text: &str, about_crash: bool) -> Result<CrashReport> {
        let newest = self.last_game.as_ref().map(|game| &game.run).or(self.last_run.as_ref());
        let run = if about_crash { self.last_crash.as_ref() } else { newest };
        let install_dir = self.install_dir();
        let client_dirs = match run {
            Some(run) => run.client_dirs.clone(),
            None => client_dirs(&install_dir, self.prefix_setting().as_deref())?,
        };
        let mut private = machine::private_names();
        private.accounts.extend(client_dirs.iter().flat_map(|dir| saved_accounts(dir)));
        private.secrets.extend([self.effective_machine_guid(), self.effective_volume_serial()].into_iter().flatten());
        let facts = Facts {
            product: self.brand.display_name.clone(),
            launcher_version: CURRENT_VERSION.to_string(),
            game_version: self.state.installed.as_ref().map(|r| r.version.clone()).unwrap_or_default(),
            channel: self.channel(),
            player_text: player_text.to_string(),
            machine: machine::describe(),
        };
        let base = self.brand.report_name_base();
        report::create(&self.data_dir, &client_dirs, &base, run, &facts, &private, SystemTime::now())
    }

    fn runner_name(&self, req: &PlayRequest) -> Option<String> {
        req.runner.as_ref().map(|r| format!("{} ({})", r.name, r.kind))
    }

    /// Writes the owner-only realm CA copy and, for an offline start, the realm preset that names it.
    fn stage_realm_files(data_dir: &Path, ca: Option<&[u8]>, preset: Option<&launch::RealmPresetPlan>) -> Result<()> {
        if let Some(bytes) = ca {
            launch::stage_realm_ca(data_dir, bytes)?;
        }
        if let Some(preset) = preset {
            preset.write()?;
        }
        Ok(())
    }

    pub fn verify_data(&self, sink: &dyn Sink, cancel: &Cancel) -> Result<VerifyReport> {
        let req = self.play_request(true)?;
        if req.d2r_dir.as_os_str().is_empty() {
            return Err(Error::Refused("no Diablo II: Resurrected folder selected".to_string()));
        }
        detect::validate_d2r_dir_for_brand(&req.d2r_dir, &self.brand)?;
        let status = self.base_status(&req.install_dir, None, None);
        if status.foreign_install {
            return Err(Error::Refused("the install folder belongs to another product".to_string()));
        }
        if status.installed_version.is_none() {
            return Err(Error::Refused("not installed yet".to_string()));
        }
        let runner = if !cfg!(windows) && !play_linux::is_native_linux_server(&req.install_dir) {
            match req.runner {
                Some(runner) => Some(runner),
                None => self.selected_runner(None)?,
            }
        } else {
            None
        };
        let command = platform::current().plan_verify_data(&VerifyDataRequest {
            install_dir: req.install_dir.clone(),
            d2r_dir: req.d2r_dir,
            launch: req.launch,
            prefix: req.prefix,
            runner,
        })?;
        crate::apply::ensure_native_executables(&req.install_dir)?;
        verify_data_command(&command, verify::VERIFY_TIMEOUT, sink, cancel)
    }

    /// Removes the files of the install record (player data and unknown files stay) and the marker.
    pub fn uninstall(&mut self, sink: &dyn Sink) -> Result<()> {
        let install_dir = self.install_dir();
        if platform::current().game_running(&install_dir) {
            return Err(Error::Refused("the game is running; close it first".to_string()));
        }
        let marker = state::read_marker(&install_dir)?
            .ok_or_else(|| Error::Refused(format!("nothing is installed in {}", install_dir.display())))?;
        if marker.made_by != self.brand.product_id {
            return Err(Error::Refused(format!("{} belongs to another product", install_dir.display())));
        }
        let record = self
            .state
            .installed
            .clone()
            .filter(|r| r.marker_id == marker.id)
            .ok_or_else(|| Error::Refused("no install record matches this folder; nothing was removed".to_string()))?;
        crate::apply::remove_installed(&install_dir, &record, &self.brand, sink)?;
        self.state.installed = None;
        state::save_state(&self.data_dir, &self.state)?;
        self.log(sink, &format!("uninstall {}", record.version));
        Ok(())
    }

    /// Removes the data folder except `save-copies/`; refused while an install is marked.
    pub fn cleanup(&mut self) -> Result<CleanupReport> {
        let report = datadir::cleanup(&self.data_dir, &self.install_dir(), &self.brand)?;
        self.state = LauncherState::default();
        Ok(report)
    }

    /// Removes the downloaded archives and an interrupted install's work folder.
    pub fn clean_cache(&mut self) -> Result<()> {
        remove_dir_if_present(&datadir::download_dir(&self.data_dir))?;
        let install_dir = self.install_dir();
        let ours = state::read_marker(&install_dir).ok().flatten().is_some_and(|m| m.made_by == self.brand.product_id);
        if ours || !has_content(&install_dir) {
            confine::remove_tree(&install_dir, WORK_DIR)?;
        }
        Ok(())
    }

    pub fn self_update(&mut self, sink: &dyn Sink, cancel: &Cancel) -> Result<SelfUpdateReport> {
        let http = Http::new(&self.brand.user_agent)?;
        let site = self.site();
        let entry = match channel::fetch_release(&http, &site, &self.channel(), &self.brand, cancel) {
            Ok((channel_file, manifest)) => channel_file
                .launcher
                .get(platform_key())
                .or_else(|| manifest.launcher.get(platform_key()))
                .cloned(),
            Err(Error::SchemaVersion { launcher, .. }) => launcher.map(|entry| *entry),
            Err(error) => return Err(error),
        };
        let Some(entry) = entry else {
            return Ok(SelfUpdateReport {
                current: CURRENT_VERSION.to_string(),
                latest: None,
                updated: false,
                restart_required: false,
                message: "no launcher is published for this platform".to_string(),
            });
        };
        let exe = std::env::current_exe()?;
        let report = selfupdate::self_update(&http, &channel::site_root(&site)?, &entry, &exe, sink, cancel)?;
        self.log(sink, &report.message);
        Ok(report)
    }

    pub fn save_copies(&self) -> Result<Vec<SaveCopy>> {
        saves::list(&self.data_dir)
    }

    pub fn backup_saves(&self, reason: BackupReason) -> Result<Option<SaveCopy>> {
        saves::backup(&self.install_dir(), &self.data_dir, &self.brand, &reason, SystemTime::now())
    }

    pub fn restore_save_copy(&self, name: &str) -> Result<()> {
        let install_dir = self.install_dir();
        if platform::current().game_running(&install_dir) {
            return Err(Error::Refused("the game is running; close it first".to_string()));
        }
        saves::restore(&install_dir, &self.data_dir, &self.brand, name, SystemTime::now())
    }

    /// Linux only; remembers the new prefix and the linked D2R folder in the settings.
    pub fn setup_prefix(&mut self, mut req: PrefixSetupRequest, sink: &dyn Sink) -> Result<PrefixReport> {
        if req.prefix.is_none() {
            req.prefix = self.prefix_setting();
        }
        if req.runner.is_none() && !cfg!(windows) {
            req.runner = self.selected_runner(None)?;
        }
        let report = prefix_setup::setup_prefix(&self.brand, &self.data_dir, &req, sink)?;
        self.state.settings.prefix = Some(report.prefix.clone());
        if let Some(d2r) = &report.d2r_dir {
            self.state.settings.game_dir = Some(d2r.clone());
        }
        state::save_state(&self.data_dir, &self.state)?;
        self.log(sink, &report.message);
        Ok(report)
    }

    /// Starts `Battle.net-Setup.exe` inside the effective prefix; returns the pid.
    pub fn start_battlenet_installer(&self, installer: &Path) -> Result<u32> {
        let prefix = self.prefix_setting().unwrap_or_else(|| prefix_setup::default_prefix_dir(&self.data_dir));
        let runner = match self.selected_runner(None)? {
            Some(runner) => runner,
            None => wine::select_runner(&RunnerChoice::Auto)?,
        };
        prefix_setup::start_battlenet_installer(&prefix, &runner, installer)
    }

    pub fn settings(&self) -> Settings {
        self.state.settings.clone()
    }

    pub fn set_settings(&mut self, mut settings: Settings) -> Result<()> {
        settings.site = settings.site.filter(|s| !s.trim().is_empty());
        if let Some(site) = &settings.site {
            crate::http::site_root(site)?;
        }
        settings.channel = settings.channel.filter(|c| !c.trim().is_empty());
        if let Some(channel) = &settings.channel {
            if !is_safe_segment(channel) {
                return Err(Error::InvalidArgs(format!("'{channel}' is not a valid channel name")));
            }
        }
        settings.cookie_path = match settings.cookie_path {
            Some(path) if path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty()) => None,
            Some(path) => Some(auth::validate_cookie_path(&path)?),
            None => None,
        };
        settings.machine_guid = match settings.machine_guid {
            Some(guid) if guid.trim().is_empty() => None,
            Some(guid) => Some(auth::normalize_machine_guid(&guid)?),
            None => None,
        };
        settings.volume_serial = match settings.volume_serial {
            Some(serial) if serial.trim().is_empty() => None,
            Some(serial) => Some(auth::normalize_volume_serial(&serial)?),
            None => None,
        };
        if let Some(mode) = settings.play_mode {
            self.realm_for(mode)?;
        }
        if let Some(path) = &settings.game_dir {
            if settings.game_dir != self.state.settings.game_dir {
                detect::validate_d2r_dir_for_brand(path, &self.brand)?;
            }
        }
        self.state.settings = settings;
        state::save_state(&self.data_dir, &self.state)
    }

    fn log(&self, sink: &dyn Sink, line: &str) {
        if let Err(e) = datadir::append_log(&self.data_dir, line) {
            sink.emit(Event::Warning(format!("could not write launcher.log: {e}")));
        }
    }
}

/// Where the client of this install keeps its settings and logs.
fn client_dirs(install_dir: &Path, prefix: Option<&Path>) -> Result<Vec<PathBuf>> {
    let own = datadir::client_settings_dir()?;
    let set = env_value(datadir::CLIENT_SETTINGS_DIR_ENV).is_some();
    let Some(prefix) = prefix.filter(|_| !cfg!(windows) && !set && play_linux::is_wine_install(install_dir)) else {
        return Ok(vec![own]);
    };
    let home_name = own.file_name().map(PathBuf::from).unwrap_or_default();
    let homes = [prefix.join("drive_c/users"), prefix.join("pfx/drive_c/users")];
    Ok(homes.iter().flat_map(|users| prefixes::child_dirs(users)).map(|home| home.join(&home_name)).collect())
}

/// The account names of the client's saved sign-ins, to take them out of a report; nothing else is read from the file.
fn saved_accounts(client_dir: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(client_dir.join(SAVED_SIGN_INS)) else { return Vec::new() };
    let Ok(saved) = serde_json::from_str::<serde_json::Value>(&text) else { return Vec::new() };
    let servers = saved.get("servers").and_then(serde_json::Value::as_object);
    let accounts = servers.into_iter().flat_map(serde_json::Map::values).filter_map(|entry| entry.get("account")?.as_str());
    accounts.map(str::to_string).collect()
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

/// True when the folder holds anything besides the launcher's own work folder.
fn has_content(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| e.file_name() != WORK_DIR)))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn remove_dir_if_present(dir: &Path) -> Result<()> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// 32 hex characters from the clock, the process id and the install folder.
fn new_marker_id(install_dir: &Path) -> String {
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(install_dir.to_string_lossy().as_bytes());
    hex::encode(hasher.finalize())[..32].to_string()
}
