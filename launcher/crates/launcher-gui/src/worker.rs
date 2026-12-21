//! The worker thread that owns the launcher backend: the UI sends commands, the worker streams messages back.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use launcher_core::brand::BrandRealm;
use launcher_core::datadir;
use launcher_core::error::{Error, Result};
use launcher_core::events::{Cancel, Event, Sink};
use launcher_core::ops::{self, Launcher};
use launcher_core::platform::{self, Platform};
use launcher_core::types::{
    BackupReason, CleanupReport, Detection, InstallMode, InstallReport, InstallRequest, Options,
    PlayReport, PlayRequest, PrefixReport, PrefixSetupRequest, Runner, RunnerChoice, SaveCopy,
    SelfUpdateReport, Settings, Status, VerifyReport,
};

/// What the worker needs from `ops::Launcher`; tests plug in a fake.
pub trait Backend: Send {
    fn status(&self, net: bool) -> Result<Status>;
    fn detect(&self) -> Detection;
    fn install(
        &mut self,
        req: InstallRequest,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<InstallReport>;
    /// Plans (`dry_run`) or starts the game for the current settings.
    fn play(&mut self, dry_run: bool, sink: &dyn Sink) -> Result<PlayReport>;
    fn verify_data(&self, sink: &dyn Sink, cancel: &Cancel) -> Result<VerifyReport>;
    fn uninstall(&mut self, sink: &dyn Sink) -> Result<()>;
    fn cleanup(&mut self) -> Result<CleanupReport>;
    fn clean_cache(&mut self) -> Result<()>;
    fn self_update(&mut self, sink: &dyn Sink, cancel: &Cancel) -> Result<SelfUpdateReport>;
    fn save_copies(&self) -> Result<Vec<SaveCopy>>;
    fn backup_saves(&self, reason: BackupReason) -> Result<Option<SaveCopy>>;
    fn restore_save_copy(&self, name: &str) -> Result<()>;
    fn setup_prefix(&mut self, req: PrefixSetupRequest, sink: &dyn Sink) -> Result<PrefixReport>;
    fn settings(&self) -> Settings;
    fn set_settings(&mut self, settings: Settings) -> Result<()>;
    fn open_url(&self, url: &str) -> Result<()>;
    fn open_folder(&self, dir: &Path) -> Result<()>;
    fn game_running(&self, install_dir: &Path) -> bool;
    /// The launcher data folder (`save-copies` lives below it).
    fn data_dir(&self) -> PathBuf;
}

/// `ops::Launcher` plus the platform of this build.
pub struct RealBackend {
    launcher: Launcher,
    platform: &'static dyn Platform,
    data_dir: PathBuf,
}

impl RealBackend {
    pub fn open(options: Options) -> Result<Self> {
        let override_dir = options.data_dir.clone();
        let launcher = Launcher::open(options)?;
        let data_dir = datadir::resolve_data_dir(launcher.brand(), override_dir.as_deref())?;
        Ok(Self {
            launcher,
            platform: platform::current(),
            data_dir,
        })
    }

    pub fn brand(&self) -> &launcher_core::brand::Brand {
        self.launcher.brand()
    }

    fn play_request(&self, dry_run: bool) -> Result<PlayRequest> {
        self.launcher.play_request(dry_run)
    }
}

impl Backend for RealBackend {
    fn status(&self, net: bool) -> Result<Status> {
        self.launcher.status(net)
    }

    fn detect(&self) -> Detection {
        self.launcher.detect()
    }

    fn install(
        &mut self,
        req: InstallRequest,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<InstallReport> {
        self.launcher.install(req, sink, cancel)
    }

    fn play(&mut self, dry_run: bool, sink: &dyn Sink) -> Result<PlayReport> {
        let req = self.play_request(dry_run)?;
        self.launcher.play(req, sink)
    }

    fn verify_data(&self, sink: &dyn Sink, cancel: &Cancel) -> Result<VerifyReport> {
        self.launcher.verify_data(sink, cancel)
    }

    fn uninstall(&mut self, sink: &dyn Sink) -> Result<()> {
        self.launcher.uninstall(sink)
    }

    fn cleanup(&mut self) -> Result<CleanupReport> {
        self.launcher.cleanup()
    }

    fn clean_cache(&mut self) -> Result<()> {
        self.launcher.clean_cache()
    }

    fn self_update(&mut self, sink: &dyn Sink, cancel: &Cancel) -> Result<SelfUpdateReport> {
        self.launcher.self_update(sink, cancel)
    }

    fn save_copies(&self) -> Result<Vec<SaveCopy>> {
        self.launcher.save_copies()
    }

    fn backup_saves(&self, reason: BackupReason) -> Result<Option<SaveCopy>> {
        self.launcher.backup_saves(reason)
    }

    fn restore_save_copy(&self, name: &str) -> Result<()> {
        self.launcher.restore_save_copy(name)
    }

    fn setup_prefix(&mut self, req: PrefixSetupRequest, sink: &dyn Sink) -> Result<PrefixReport> {
        self.launcher.setup_prefix(req, sink)
    }

    fn settings(&self) -> Settings {
        self.launcher.settings()
    }

    fn set_settings(&mut self, settings: Settings) -> Result<()> {
        self.launcher.set_settings(settings)
    }

    fn open_url(&self, url: &str) -> Result<()> {
        self.platform.open_url(url)
    }

    fn open_folder(&self, dir: &Path) -> Result<()> {
        self.platform.open_folder(dir)
    }

    fn game_running(&self, install_dir: &Path) -> bool {
        self.platform.game_running(install_dir)
    }

    fn data_dir(&self) -> PathBuf {
        self.data_dir.clone()
    }
}

/// The runner a setting picks among the detected ones; `Auto` takes the first detected.
pub fn resolve_runner(choice: Option<&RunnerChoice>, detected: &[Runner]) -> Option<Runner> {
    match choice.unwrap_or(&RunnerChoice::Auto) {
        RunnerChoice::Auto => detected.first().cloned(),
        RunnerChoice::Kind(kind) => detected.iter().find(|r| r.kind == *kind).cloned(),
        RunnerChoice::Explicit { kind, path } => detected
            .iter()
            .find(|r| r.kind == *kind && r.path == *path)
            .cloned()
            .or_else(|| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Some(Runner {
                    kind: *kind,
                    path: path.clone(),
                    name,
                    proton_path: None,
                })
            }),
    }
}

/// The Wine prefix to play in: the setting, else the detected prefix that holds the chosen D2R folder.
pub fn resolve_prefix(
    settings: &Settings,
    detection: &Detection,
    d2r_dir: &Path,
) -> Option<PathBuf> {
    if let Some(prefix) = &settings.prefix {
        return Some(prefix.clone());
    }
    detection
        .prefixes
        .iter()
        .find(|p| d2r_dir.starts_with(&p.path))
        .map(|p| p.path.clone())
}

/// Pure: everything a play request needs from the current status, detection and settings.
pub fn build_play_request(
    status: &Status,
    detection: &Detection,
    settings: &Settings,
    data_dir: &Path,
    realm: Option<BrandRealm>,
    dry_run: bool,
) -> Result<PlayRequest> {
    if let Some(reason) = ops::play_blocked(status) {
        return Err(Error::Refused(reason));
    }
    let d2r = status
        .d2r
        .as_ref()
        .ok_or_else(|| Error::Refused("no Diablo II: Resurrected folder selected".into()))?;
    let launch = status
        .available
        .as_ref()
        .map(|a| a.launch.clone())
        .unwrap_or_default();
    Ok(PlayRequest {
        install_dir: status.install_dir.clone(),
        d2r_dir: d2r.path.clone(),
        data_dir: data_dir.to_path_buf(),
        launch,
        prefix: resolve_prefix(settings, detection, &d2r.path),
        runner: resolve_runner(settings.runner.as_ref(), &detection.runners),
        cookie_path: settings.cookie_path.clone(),
        machine_guid: settings.machine_guid.clone(),
        volume_serial: settings.volume_serial.clone(),
        realm,
        realm_ca: None,
        realm_preset: None,
        dry_run,
    })
}

/// A long-running operation shown as "busy" in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Refresh,
    Install(InstallMode),
    Play,
    VerifyData,
    Uninstall,
    Cleanup,
    CleanCache,
    SelfUpdate,
    BackupSaves,
    RestoreSave,
    SaveSettings,
    SetupPrefix,
}

impl Op {
    /// Stop only does something for operations that poll the shared cancel token.
    pub fn cancellable(self) -> bool {
        matches!(self, Op::Install(_) | Op::VerifyData | Op::SelfUpdate)
    }

    pub fn label(self) -> &'static str {
        match self {
            Op::Refresh => "Checking for updates",
            Op::Install(InstallMode::Install) => "Installing",
            Op::Install(InstallMode::Update) => "Updating",
            Op::Install(InstallMode::Repair) => "Repairing",
            Op::Play => "Starting the game",
            Op::VerifyData => "Verifying game data",
            Op::Uninstall => "Uninstalling",
            Op::Cleanup => "Removing launcher files",
            Op::CleanCache => "Cleaning the download cache",
            Op::SelfUpdate => "Updating the launcher",
            Op::BackupSaves => "Backing up saves",
            Op::RestoreSave => "Restoring saves",
            Op::SaveSettings => "Saving settings",
            Op::SetupPrefix => "Setting up the Wine prefix",
        }
    }
}

/// UI to worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Settings, detection and the (networked) status.
    Refresh,
    /// Cheap `game_running` poll for the 3 s timer.
    PollGame(PathBuf),
    RefreshSaves,
    Install(InstallRequest),
    Play {
        dry_run: bool,
    },
    VerifyData,
    Uninstall,
    Cleanup,
    CleanCache,
    SelfUpdate,
    BackupSaves,
    RestoreSave(String),
    SaveSettings(Settings),
    SetupPrefix(PrefixSetupRequest),
    OpenUrl(String),
    OpenFolder(PathBuf),
}

impl Command {
    /// `None` for silent commands that never make the UI busy.
    pub fn op(&self) -> Option<Op> {
        Some(match self {
            Command::Refresh => Op::Refresh,
            Command::Install(req) => Op::Install(req.mode),
            Command::Play { .. } => Op::Play,
            Command::VerifyData => Op::VerifyData,
            Command::Uninstall => Op::Uninstall,
            Command::Cleanup => Op::Cleanup,
            Command::CleanCache => Op::CleanCache,
            Command::SelfUpdate => Op::SelfUpdate,
            Command::BackupSaves => Op::BackupSaves,
            Command::RestoreSave(_) => Op::RestoreSave,
            Command::SaveSettings(_) => Op::SaveSettings,
            Command::SetupPrefix(_) => Op::SetupPrefix,
            Command::PollGame(_)
            | Command::RefreshSaves
            | Command::OpenUrl(_)
            | Command::OpenFolder(_) => return None,
        })
    }
}

/// What a finished operation produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    Refreshed,
    Install(InstallReport),
    Play(PlayReport),
    Verified(VerifyReport),
    Uninstalled,
    CleanedUp(CleanupReport),
    CacheCleaned,
    SelfUpdated(SelfUpdateReport),
    BackedUp(Option<SaveCopy>),
    Restored(String),
    SettingsSaved,
    PrefixReady(PrefixReport),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done(Box<Done>),
    Cancelled,
    Failed(String),
}

/// Worker to UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    Event(Event),
    Status(Box<Status>),
    StatusFailed(String),
    Detection(Box<Detection>),
    Settings(Box<Settings>),
    SaveCopies(Vec<SaveCopy>),
    SaveCopiesFailed(String),
    GameRunning(bool),
    /// A silent command failed.
    Notice(String),
    Finished {
        op: Op,
        outcome: Outcome,
    },
    /// The worker finished one command (silent or not).
    Idle,
}

type Emit<'a> = &'a (dyn Fn(Msg) + Send + Sync);

struct MsgSink<'a>(Emit<'a>);

impl Sink for MsgSink<'_> {
    fn emit(&self, event: Event) {
        (self.0)(Msg::Event(event));
    }
}

fn outcome<T>(result: Result<T>, done: impl FnOnce(T) -> Done) -> Outcome {
    match result {
        Ok(value) => Outcome::Done(Box::new(done(value))),
        Err(Error::Cancelled) => Outcome::Cancelled,
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

fn refresh_status(backend: &dyn Backend, emit: Emit) {
    emit(Msg::Settings(Box::new(backend.settings())));
    emit(Msg::Detection(Box::new(backend.detect())));
    match backend.status(true) {
        Ok(status) => emit(Msg::Status(Box::new(status))),
        Err(e) => emit(Msg::StatusFailed(e.to_string())),
    }
}

fn refresh_saves(backend: &dyn Backend, emit: Emit) {
    match backend.save_copies() {
        Ok(copies) => emit(Msg::SaveCopies(copies)),
        Err(e) => emit(Msg::SaveCopiesFailed(e.to_string())),
    }
}

/// Run one command on `backend`, streaming messages through `emit`; ends with `Msg::Idle`.
pub fn execute(backend: &mut dyn Backend, cmd: Command, cancel: &Cancel, emit: Emit) {
    let op = cmd.op();
    let result = run_command(backend, cmd, cancel, emit);
    if let (Some(op), Some(outcome)) = (op, result) {
        emit(Msg::Finished { op, outcome });
    }
    emit(Msg::Idle);
}

fn run_command(
    backend: &mut dyn Backend,
    cmd: Command,
    cancel: &Cancel,
    emit: Emit,
) -> Option<Outcome> {
    let sink = MsgSink(emit);
    Some(match cmd {
        Command::Refresh => {
            refresh_status(backend, emit);
            refresh_saves(backend, emit);
            Outcome::Done(Box::new(Done::Refreshed))
        }
        Command::PollGame(dir) => {
            emit(Msg::GameRunning(backend.game_running(&dir)));
            return None;
        }
        Command::RefreshSaves => {
            refresh_saves(backend, emit);
            return None;
        }
        Command::Install(req) => {
            let result = outcome(backend.install(req, &sink, cancel), Done::Install);
            refresh_status(backend, emit);
            refresh_saves(backend, emit);
            result
        }
        Command::Play { dry_run } => outcome(backend.play(dry_run, &sink), Done::Play),
        Command::VerifyData => outcome(backend.verify_data(&sink, cancel), Done::Verified),
        Command::Uninstall => {
            let result = outcome(backend.uninstall(&sink), |()| Done::Uninstalled);
            refresh_status(backend, emit);
            refresh_saves(backend, emit);
            result
        }
        Command::Cleanup => outcome(backend.cleanup(), Done::CleanedUp),
        Command::CleanCache => outcome(backend.clean_cache(), |()| Done::CacheCleaned),
        Command::SelfUpdate => {
            let result = outcome(backend.self_update(&sink, cancel), Done::SelfUpdated);
            refresh_status(backend, emit);
            result
        }
        Command::BackupSaves => {
            let result = outcome(backend.backup_saves(BackupReason::Restore), Done::BackedUp);
            refresh_saves(backend, emit);
            result
        }
        Command::RestoreSave(name) => {
            let result = outcome(backend.restore_save_copy(&name), |()| {
                Done::Restored(name.clone())
            });
            refresh_saves(backend, emit);
            result
        }
        Command::SaveSettings(settings) => {
            let result = outcome(backend.set_settings(settings), |()| Done::SettingsSaved);
            refresh_status(backend, emit);
            result
        }
        Command::SetupPrefix(req) => {
            let result = outcome(backend.setup_prefix(req, &sink), Done::PrefixReady);
            refresh_status(backend, emit);
            result
        }
        Command::OpenUrl(url) => {
            if let Err(e) = backend.open_url(&url) {
                emit(Msg::Notice(format!("Cannot open {url}: {e}")));
            }
            return None;
        }
        Command::OpenFolder(dir) => {
            if let Err(e) = backend.open_folder(&dir) {
                emit(Msg::Notice(format!("Cannot open {}: {e}", dir.display())));
            }
            return None;
        }
    })
}

enum Job {
    Run(Box<Command>, Cancel),
    Shutdown,
}

type RepaintHook = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

/// Handle to the worker thread; dropping it cancels the running job and joins the thread.
pub struct Worker {
    jobs: Sender<Job>,
    msgs: Receiver<Msg>,
    current: Option<Cancel>,
    in_flight: usize,
    repaint: RepaintHook,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn(mut backend: Box<dyn Backend>) -> Worker {
        let (jobs, job_rx) = mpsc::channel::<Job>();
        let (msg_tx, msgs) = mpsc::channel::<Msg>();
        let repaint: RepaintHook = Arc::new(Mutex::new(None));
        let hook = Arc::clone(&repaint);
        let thread = std::thread::Builder::new()
            .name("launcher-worker".into())
            .spawn(move || {
                let emit = move |msg: Msg| {
                    let _ = msg_tx.send(msg);
                    if let Some(wake) = hook.lock().ok().and_then(|g| g.clone()) {
                        wake();
                    }
                };
                while let Ok(Job::Run(cmd, cancel)) = job_rx.recv() {
                    let op = cmd.op();
                    let ran = catch_unwind(AssertUnwindSafe(|| {
                        execute(backend.as_mut(), *cmd, &cancel, &emit)
                    }));
                    if ran.is_err() {
                        if let Some(op) = op {
                            emit(Msg::Finished {
                                op,
                                outcome: Outcome::Failed(
                                    "internal error: the operation crashed".into(),
                                ),
                            });
                        }
                        emit(Msg::Idle);
                    }
                }
            })
            .expect("spawn the launcher worker thread");
        Worker {
            jobs,
            msgs,
            current: None,
            in_flight: 0,
            repaint,
            thread: Some(thread),
        }
    }

    /// Called by the worker thread after every message so the UI repaints promptly.
    pub fn set_repaint(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.repaint.lock() {
            *slot = Some(wake);
        }
    }

    pub fn submit(&mut self, cmd: Command) {
        let cancel = Cancel::new();
        self.current = Some(cancel.clone());
        self.in_flight += 1;
        if self.jobs.send(Job::Run(Box::new(cmd), cancel)).is_err() {
            self.in_flight -= 1;
        }
    }

    /// Signal the token of the most recent job; every cancellable backend call polls it.
    pub fn stop(&self) {
        if let Some(cancel) = &self.current {
            cancel.cancel();
        }
    }

    /// Commands sent whose `Msg::Idle` has not been received yet.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    pub fn try_recv(&mut self) -> Option<Msg> {
        let msg = self.msgs.try_recv().ok()?;
        self.seen(&msg);
        Some(msg)
    }

    /// Block for the next message; used by tests to wait without polling.
    pub fn recv_timeout(&mut self, timeout: Duration) -> Option<Msg> {
        match self.msgs.recv_timeout(timeout) {
            Ok(msg) => {
                self.seen(&msg);
                Some(msg)
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }

    fn seen(&mut self, msg: &Msg) {
        if matches!(msg, Msg::Idle) {
            self.in_flight = self.in_flight.saturating_sub(1);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        let _ = self.jobs.send(Job::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use launcher_core::auth::{
        normalize_machine_guid, normalize_volume_serial, validate_cookie_path, AuthValueSource,
        LinuxAuthSummary,
    };
    use launcher_core::types::*;

    use super::*;

    /// Everything the fake records and every result a test can script.
    pub struct FakeState {
        pub status: Status,
        pub detection: Detection,
        pub prefix_auth: LinuxAuthSummary,
        pub settings: Settings,
        pub copies: Vec<SaveCopy>,
        pub calls: Vec<String>,
        pub fail: Option<&'static str>,
        pub install_requests: Vec<InstallRequest>,
        pub restored: Vec<String>,
        pub saved_settings: Vec<Settings>,
        pub opened_urls: Vec<String>,
        pub opened_folders: Vec<PathBuf>,
        pub block_install: bool,
        pub install_cancelled: bool,
        pub self_update_report: SelfUpdateReport,
    }

    pub struct FakeBackend {
        pub state: Arc<Mutex<FakeState>>,
        pub started: Sender<&'static str>,
    }

    pub fn status() -> Status {
        Status {
            launcher_version: "1.0.0".into(),
            product_id: "example-mod".into(),
            display_name: "Example Mod".into(),
            site: "https://example.invalid/example-mod/".into(),
            channel: "stable".into(),
            install_dir: PathBuf::from("/games/example"),
            installed_version: Some("1.0.0".into()),
            foreign_install: false,
            available: Some(AvailableRelease {
                version: "1.1.0".into(),
                name: "Example 1.1".into(),
                complete: true,
                d2r: None,
                launch: LaunchConfig::default(),
                total_size: 10,
            }),
            offline_reason: None,
            launcher_update: None,
            d2r: Some(D2rInstall {
                path: PathBuf::from("/d2r"),
                source: "settings".into(),
                build_info: None,
            }),
            sign_in: None,
            game_running: false,
            d2r_error: None,
        }
    }

    pub fn copy(name: &str) -> SaveCopy {
        SaveCopy {
            name: name.into(),
            path: PathBuf::from("/data/save-copies").join(name),
            timestamp: "20261217-133605".into(),
            kind: BackupKind::Update,
            detail: "1.0.0 to 1.1.0".into(),
            file_count: 3,
            total_bytes: 2048,
        }
    }

    pub fn new() -> (FakeBackend, Arc<Mutex<FakeState>>, Receiver<&'static str>) {
        let state = Arc::new(Mutex::new(FakeState {
            status: status(),
            detection: Detection::default(),
            prefix_auth: LinuxAuthSummary::default(),
            settings: Settings::default(),
            copies: vec![copy("20261217-133605 1.0.0 to 1.1.0")],
            calls: Vec::new(),
            fail: None,
            install_requests: Vec::new(),
            restored: Vec::new(),
            saved_settings: Vec::new(),
            opened_urls: Vec::new(),
            opened_folders: Vec::new(),
            block_install: false,
            install_cancelled: false,
            self_update_report: SelfUpdateReport::default(),
        }));
        let (started, rx) = channel();
        (
            FakeBackend {
                state: Arc::clone(&state),
                started,
            },
            state,
            rx,
        )
    }

    impl FakeBackend {
        fn note(&self, call: &str) -> Result<()> {
            let mut s = self.state.lock().unwrap();
            s.calls.push(call.to_string());
            match s.fail {
                Some(op) if call.starts_with(op) => Err(Error::Refused(format!("{op} refused"))),
                _ => Ok(()),
            }
        }
    }

    impl Backend for FakeBackend {
        fn status(&self, _net: bool) -> Result<Status> {
            self.note("status")?;
            Ok(self.state.lock().unwrap().status.clone())
        }

        fn detect(&self) -> Detection {
            let s = self.state.lock().unwrap();
            let mut detection = s.detection.clone();
            if detection.linux_auth.is_none()
                && (!cfg!(windows)
                    || !detection.prefixes.is_empty()
                    || !detection.runners.is_empty())
            {
                let resolve = |saved: bool, prefix: AuthValueSource| {
                    if saved {
                        AuthValueSource::Saved
                    } else {
                        prefix
                    }
                };
                detection.linux_auth = Some(LinuxAuthSummary {
                    cookie_path: resolve(
                        s.settings.cookie_path.is_some(),
                        s.prefix_auth.cookie_path,
                    ),
                    machine_guid: resolve(
                        s.settings.machine_guid.is_some(),
                        s.prefix_auth.machine_guid,
                    ),
                    volume_serial: resolve(
                        s.settings.volume_serial.is_some(),
                        s.prefix_auth.volume_serial,
                    ),
                });
            }
            detection
        }

        fn install(
            &mut self,
            req: InstallRequest,
            sink: &dyn Sink,
            cancel: &Cancel,
        ) -> Result<InstallReport> {
            self.note("install")?;
            let block = {
                let mut s = self.state.lock().unwrap();
                s.install_requests.push(req.clone());
                s.block_install
            };
            sink.emit(Event::Stage("Downloading".into()));
            sink.emit(Event::Progress {
                done: 5,
                total: 10,
                label: "files".into(),
            });
            if block {
                let _ = self.started.send("install");
                let deadline = Instant::now() + Duration::from_secs(10);
                while !cancel.is_cancelled() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if cancel.is_cancelled() {
                    self.state.lock().unwrap().install_cancelled = true;
                    return Err(Error::Cancelled);
                }
            }
            Ok(InstallReport {
                mode: req.mode,
                from_version: Some("1.0.0".into()),
                to_version: "1.1.0".into(),
                via_used: req.via,
                bytes_fetched: 10,
                applied: ApplyResult::default(),
                backup: None,
                backup_error: None,
                up_to_date: false,
            })
        }

        fn play(&mut self, dry_run: bool, _sink: &dyn Sink) -> Result<PlayReport> {
            self.note("play")?;
            self.state
                .lock()
                .unwrap()
                .calls
                .push(format!("play dry_run={dry_run}"));
            Ok(PlayReport {
                command: LaunchCommand::default(),
                pid: Some(7),
                log_path: None,
                warnings: Vec::new(),
            })
        }

        fn verify_data(&self, _sink: &dyn Sink, _cancel: &Cancel) -> Result<VerifyReport> {
            self.note("verify_data")?;
            Ok(VerifyReport {
                data_build: Some(99),
                load_ms: 12,
                wrapper_lines: Vec::new(),
            })
        }

        fn uninstall(&mut self, _sink: &dyn Sink) -> Result<()> {
            self.note("uninstall")?;
            self.state.lock().unwrap().status.installed_version = None;
            Ok(())
        }

        fn cleanup(&mut self) -> Result<CleanupReport> {
            self.note("cleanup")?;
            Ok(CleanupReport::default())
        }

        fn clean_cache(&mut self) -> Result<()> {
            self.note("clean_cache")
        }

        fn self_update(&mut self, _sink: &dyn Sink, _cancel: &Cancel) -> Result<SelfUpdateReport> {
            self.note("self_update")?;
            let report = self.state.lock().unwrap().self_update_report.clone();
            Ok(report)
        }

        fn save_copies(&self) -> Result<Vec<SaveCopy>> {
            self.note("save_copies")?;
            Ok(self.state.lock().unwrap().copies.clone())
        }

        fn backup_saves(&self, reason: BackupReason) -> Result<Option<SaveCopy>> {
            self.note(&format!("backup_saves {reason:?}"))?;
            Ok(Some(copy("20261217-140000 restore")))
        }

        fn restore_save_copy(&self, name: &str) -> Result<()> {
            self.note("restore_save_copy")?;
            self.state.lock().unwrap().restored.push(name.to_string());
            Ok(())
        }

        fn setup_prefix(
            &mut self,
            _req: PrefixSetupRequest,
            _sink: &dyn Sink,
        ) -> Result<PrefixReport> {
            self.note("setup_prefix")?;
            Ok(PrefixReport {
                prefix: PathBuf::from("/pfx"),
                d2r_dir: None,
                layout_only: true,
                message: "ok".into(),
            })
        }

        fn settings(&self) -> Settings {
            self.state.lock().unwrap().settings.clone()
        }

        fn set_settings(&mut self, mut settings: Settings) -> Result<()> {
            self.note("set_settings")?;
            if let Some(path) = settings.cookie_path.take() {
                settings.cookie_path = Some(validate_cookie_path(&path)?);
            }
            if let Some(guid) = settings.machine_guid.take() {
                settings.machine_guid = Some(normalize_machine_guid(&guid)?);
            }
            if let Some(serial) = settings.volume_serial.take() {
                settings.volume_serial = Some(normalize_volume_serial(&serial)?);
            }
            let mut s = self.state.lock().unwrap();
            s.saved_settings.push(settings.clone());
            s.settings = settings;
            Ok(())
        }

        fn open_url(&self, url: &str) -> Result<()> {
            self.note("open_url")?;
            self.state.lock().unwrap().opened_urls.push(url.to_string());
            Ok(())
        }

        fn open_folder(&self, dir: &Path) -> Result<()> {
            self.note("open_folder")?;
            self.state
                .lock()
                .unwrap()
                .opened_folders
                .push(dir.to_path_buf());
            Ok(())
        }

        fn game_running(&self, _install_dir: &Path) -> bool {
            self.state.lock().unwrap().status.game_running
        }

        fn data_dir(&self) -> PathBuf {
            PathBuf::from("/data")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use launcher_core::types::*;

    use super::fake;
    use super::*;

    fn run(cmd: Command, fail: Option<&'static str>) -> (Vec<Msg>, Arc<Mutex<fake::FakeState>>) {
        let (mut backend, state, _rx) = fake::new();
        state.lock().unwrap().fail = fail;
        let out = Mutex::new(Vec::new());
        execute(&mut backend, cmd, &Cancel::new(), &|m| {
            out.lock().unwrap().push(m)
        });
        (out.into_inner().unwrap(), state)
    }

    #[test]
    fn refresh_sends_settings_detection_status_and_saves_then_idle() {
        let (msgs, _) = run(Command::Refresh, None);
        let kinds: Vec<&str> = msgs
            .iter()
            .map(|m| match m {
                Msg::Settings(_) => "settings",
                Msg::Detection(_) => "detection",
                Msg::Status(_) => "status",
                Msg::SaveCopies(_) => "saves",
                Msg::Finished {
                    op: Op::Refresh, ..
                } => "finished",
                Msg::Idle => "idle",
                _ => "other",
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "settings",
                "detection",
                "status",
                "saves",
                "finished",
                "idle"
            ]
        );
    }

    #[test]
    fn silent_commands_never_finish_an_op() {
        let (msgs, _) = run(Command::PollGame(PathBuf::from("/x")), None);
        assert_eq!(msgs, vec![Msg::GameRunning(false), Msg::Idle]);
        let (msgs, state) = run(Command::OpenUrl("https://example.invalid/".into()), None);
        assert_eq!(msgs, vec![Msg::Idle]);
        assert_eq!(
            state.lock().unwrap().opened_urls,
            ["https://example.invalid/"]
        );
    }

    #[test]
    fn silent_failure_becomes_a_notice() {
        let (msgs, _) = run(
            Command::OpenUrl("https://example.invalid/".into()),
            Some("open_url"),
        );
        assert!(matches!(&msgs[0], Msg::Notice(n) if n.contains("refused")));
    }

    #[test]
    fn install_streams_events_then_refreshes_status_and_saves() {
        let (msgs, state) = run(Command::Install(InstallRequest::default()), None);
        assert!(msgs.contains(&Msg::Event(Event::Stage("Downloading".into()))));
        let finished = msgs
            .iter()
            .position(|m| matches!(m, Msg::Finished { .. }))
            .unwrap();
        assert!(msgs[..finished].iter().any(|m| matches!(m, Msg::Status(_))));
        assert!(msgs[..finished]
            .iter()
            .any(|m| matches!(m, Msg::SaveCopies(_))));
        assert_eq!(state.lock().unwrap().install_requests.len(), 1);
    }

    #[test]
    fn cancelled_error_maps_to_cancelled_outcome() {
        let out = outcome::<()>(Err(Error::Cancelled), |()| Done::Uninstalled);
        assert_eq!(out, Outcome::Cancelled);
        let out = outcome::<()>(Err(Error::LockBusy), |()| Done::Uninstalled);
        assert!(matches!(out, Outcome::Failed(m) if m.contains("another launcher")));
    }

    #[test]
    fn failed_status_is_reported_not_swallowed() {
        let (msgs, _) = run(Command::Refresh, Some("status"));
        assert!(msgs
            .iter()
            .any(|m| matches!(m, Msg::StatusFailed(e) if e.contains("status refused"))));
    }

    #[test]
    fn stop_trips_the_token_of_the_running_job_and_it_ends_cancelled() {
        let (backend, state, started) = fake::new();
        state.lock().unwrap().block_install = true;
        let mut worker = Worker::spawn(Box::new(backend));
        worker.submit(Command::Install(InstallRequest::default()));
        assert_eq!(started.recv_timeout(Duration::from_secs(10)), Ok("install"));
        worker.stop();
        let mut outcome = None;
        while worker.in_flight() > 0 {
            if let Some(Msg::Finished { outcome: o, .. }) =
                worker.recv_timeout(Duration::from_secs(10))
            {
                outcome = Some(o);
            }
        }
        assert_eq!(outcome, Some(Outcome::Cancelled));
        assert!(state.lock().unwrap().install_cancelled);
    }

    #[test]
    fn a_new_job_gets_a_fresh_token() {
        let (backend, state, _rx) = fake::new();
        let mut worker = Worker::spawn(Box::new(backend));
        worker.submit(Command::CleanCache);
        worker.stop();
        while worker.in_flight() > 0 {
            worker
                .recv_timeout(Duration::from_secs(10))
                .expect("worker answers");
        }
        worker.submit(Command::Install(InstallRequest::default()));
        let mut outcome = None;
        while worker.in_flight() > 0 {
            if let Some(Msg::Finished { outcome: o, .. }) =
                worker.recv_timeout(Duration::from_secs(10))
            {
                outcome = Some(o);
            }
        }
        assert!(matches!(outcome, Some(Outcome::Done(_))));
        assert!(state.lock().unwrap().calls.iter().any(|c| c == "install"));
    }

    #[test]
    fn dropping_the_worker_joins_the_thread() {
        let (backend, _state, _rx) = fake::new();
        let worker = Worker::spawn(Box::new(backend));
        drop(worker);
    }

    #[test]
    fn runner_resolution_follows_the_choice() {
        let umu = Runner {
            kind: RunnerKind::UmuRun,
            path: "/usr/bin/umu-run".into(),
            name: "umu".into(),
            proton_path: None,
        };
        let wine = Runner {
            kind: RunnerKind::Wine,
            path: "/usr/bin/wine".into(),
            name: "wine".into(),
            proton_path: None,
        };
        let all = [umu.clone(), wine.clone()];
        assert_eq!(resolve_runner(None, &all), Some(umu.clone()));
        assert_eq!(
            resolve_runner(Some(&RunnerChoice::Kind(RunnerKind::Wine)), &all),
            Some(wine)
        );
        assert_eq!(
            resolve_runner(Some(&RunnerChoice::Kind(RunnerKind::Proton)), &all),
            None
        );
        let explicit = RunnerChoice::Explicit {
            kind: RunnerKind::Wine,
            path: "/opt/wine/bin/wine".into(),
        };
        assert_eq!(resolve_runner(Some(&explicit), &all).unwrap().name, "wine");
        assert_eq!(resolve_runner(None, &[]), None);
    }

    #[test]
    fn play_request_uses_status_settings_and_detected_prefix() {
        let status = fake::status();
        let detection = Detection {
            prefixes: vec![WinePrefix {
                path: "/d2r".into(),
                source: "env".into(),
                has_d2r: true,
            }],
            ..Default::default()
        };
        let req = build_play_request(
            &status,
            &detection,
            &Settings::default(),
            Path::new("/data"),
            None,
            true,
        )
        .unwrap();
        assert_eq!(req.realm, None);
        assert_eq!(req.install_dir, PathBuf::from("/games/example"));
        assert_eq!(req.d2r_dir, PathBuf::from("/d2r"));
        assert_eq!(req.data_dir, PathBuf::from("/data"));
        assert_eq!(req.prefix, Some(PathBuf::from("/d2r")));
        assert_eq!(req.cookie_path, None);
        assert_eq!(req.machine_guid, None);
        assert_eq!(req.volume_serial, None);
        assert!(req.dry_run);
        let settings = Settings {
            prefix: Some("/mine".into()),
            cookie_path: Some("/opt/pfx/cookie.bin".into()),
            machine_guid: Some("00112233-4455-6677-8899-aabbccddeeff".into()),
            volume_serial: Some("1A2B3C4D".into()),
            ..Default::default()
        };
        let req =
            build_play_request(&status, &detection, &settings, Path::new("/data"), None, false)
                .unwrap();
        assert_eq!(req.prefix, Some(PathBuf::from("/mine")));
        assert_eq!(req.cookie_path, Some(PathBuf::from("/opt/pfx/cookie.bin")));
        assert_eq!(
            req.machine_guid.as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );
        assert_eq!(req.volume_serial.as_deref(), Some("1A2B3C4D"));
    }

    #[test]
    fn play_request_is_refused_when_play_is_blocked() {
        let mut status = fake::status();
        status.game_running = true;
        let err = build_play_request(
            &status,
            &Detection::default(),
            &Settings::default(),
            Path::new("/d"),
            None,
            false,
        )
        .unwrap_err();
        assert!(matches!(err, Error::Refused(m) if m.contains("already running")));
    }
}
