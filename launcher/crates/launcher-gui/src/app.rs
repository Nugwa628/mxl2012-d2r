//! Launcher application state: the worker, the model and the action handling behind the screens.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use egui::{Frame, Id, LayerId, Margin, Panel, UiBuilder};
use launcher_core::brand::Brand;
use launcher_core::datadir;
use launcher_core::error::Result;
use launcher_core::events::Event;
use launcher_core::game_end::{GameEnd, EARLY_EXIT};
use launcher_core::types::{
    InstallMode, InstallRequest, Options, PrefixSetupRequest, RunnerChoice, Settings,
};
use node_supervisor::{
    CookieProofInputs, DiscoveryOverrides, EnrollmentCredentials, EnrollmentMode, NodeConfig,
    NodeSupervisor, ReachabilityReport, ReachabilityStatus, StartParams, DEFAULT_LISTEN_PORT,
};

use crate::assets::{self, BrandTextures, EmbeddedBrandAssets};
use crate::screens::{self, Action, Dialog, Model, PendingAfterDrain, Progress, ReportTask, Tab};
use crate::theme::{self, Tone};
use crate::worker::{self, Backend, Command, Done, Msg, Op, Outcome, RealBackend, Worker};
use crate::UiApp;

/// How often `game_running` is polled while idle (port of `GameStateChanged`).
pub const GAME_POLL_INTERVAL: Duration = Duration::from_secs(3);
/// The poll while a started game has not got going yet.
const START_POLL_INTERVAL: Duration = Duration::from_millis(500);

type FolderPicker = Box<dyn FnMut(&str) -> Option<PathBuf>>;
type FilePicker = Box<dyn FnMut(&str) -> Option<PathBuf>>;
type RepaintSlot = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

enum PickTarget {
    GameDir,
    InstallDir,
    CookiePath,
    HostBundle,
}

struct PendingPick {
    target: PickTarget,
    title: &'static str,
}

static NEXT_CTX_TOKEN: AtomicU64 = AtomicU64::new(1);

pub struct LauncherApp {
    model: Model,
    worker: Worker,
    node_supervisor: NodeSupervisor,
    node_was_active: bool,
    node_repaint: RepaintSlot,
    reachability_probed: bool,
    reachability_probing: Arc<AtomicBool>,
    host_auto_start_attempted: bool,
    picker: Option<FolderPicker>,
    file_picker: Option<FilePicker>,
    pending_pick: Option<PendingPick>,
    saving_game_dir: bool,
    auto_self_update_attempted: Option<(String, String, String, String)>,
    brand_assets: EmbeddedBrandAssets,
    textures: BrandTextures,
    ctx_token: u64,
    active_ctx_id: Option<u64>,
}

/// Open the real launcher; the host drives the returned app.
pub fn make_app(options: Options) -> Result<Box<dyn UiApp>> {
    let backend = RealBackend::open(options)?;
    let brand = backend.brand().clone();
    Ok(Box::new(LauncherApp::with_backend(
        brand,
        Box::new(backend),
    )))
}

fn native_folder_picker(title: &str, parent: Option<&winit::window::Window>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if let Some(parent) = parent {
        dialog = dialog.set_parent(parent);
    }
    dialog.pick_folder()
}

fn native_file_picker(title: &str, parent: Option<&winit::window::Window>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if let Some(parent) = parent {
        dialog = dialog.set_parent(parent);
    }
    dialog.pick_file()
}

impl LauncherApp {
    /// An app over any backend; the unit tests use a fake one.
    pub fn with_backend(brand: Brand, backend: Box<dyn Backend>) -> LauncherApp {
        let brand_assets = assets::active_embedded_assets(&brand.product_id);
        let model = Model::new(brand, backend.data_dir(), Instant::now());
        let node_repaint: RepaintSlot = Arc::new(Mutex::new(None));
        let repaint_slot = Arc::clone(&node_repaint);
        let node_supervisor = NodeSupervisor::with_on_change(Arc::new(move || {
            if let Some(cb) = repaint_slot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                cb();
            }
        }));
        let mut app = LauncherApp {
            model,
            worker: Worker::spawn(backend),
            node_supervisor,
            node_was_active: false,
            node_repaint,
            reachability_probed: false,
            reachability_probing: Arc::new(AtomicBool::new(false)),
            host_auto_start_attempted: false,
            picker: None,
            file_picker: None,
            pending_pick: None,
            saving_game_dir: false,
            auto_self_update_attempted: None,
            brand_assets,
            textures: BrandTextures::new(),
            ctx_token: NEXT_CTX_TOKEN.fetch_add(1, Ordering::Relaxed),
            active_ctx_id: None,
        };
        app.start(Command::Refresh);
        app
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut Model {
        &mut self.model
    }

    pub fn set_folder_picker(&mut self, picker: impl FnMut(&str) -> Option<PathBuf> + 'static) {
        self.picker = Some(Box::new(picker));
    }

    pub fn set_file_picker(&mut self, picker: impl FnMut(&str) -> Option<PathBuf> + 'static) {
        self.file_picker = Some(Box::new(picker));
    }

    /// Submit a command; an operation is refused while another one runs or a node drain is pending.
    fn start(&mut self, cmd: Command) -> bool {
        if let Some(op) = cmd.op() {
            if let Some(reason) = self.model.busy_reason() {
                self.model.push_log(
                    Tone::Warn,
                    format!("{} is not possible while {reason}.", op.label()),
                );
                return false;
            }
            self.model.busy = Some(op);
            self.model.stage.clear();
            self.model.progress = None;
            self.model.last_action_error = None;
        }
        self.worker.submit(cmd);
        true
    }

    /// Apply everything the worker has sent so far.
    pub fn drain(&mut self) {
        while let Some(msg) = self.worker.try_recv() {
            self.handle(msg);
        }
        self.sync_host_state();
    }

    fn sync_host_state(&mut self) {
        let was_active = self.node_was_active;
        self.model.host.status = self.node_supervisor.status_snapshot();
        self.model.host.reachability_probing = self.reachability_probing.load(Ordering::SeqCst);
        let is_active = self.node_supervisor.is_active();
        self.node_was_active = is_active;
        if is_active {
            return;
        }
        if self.model.host.closing_after_drain {
            self.model.host.closing_after_drain = false;
            self.model.host.notice = None;
            self.model.wants_close = true;
            return;
        }
        if self.model.host.pending_after_drain.is_some() {
            if self.model.busy.is_none() {
                if let Some(pending) = self.model.host.pending_after_drain.take() {
                    self.model.host.notice = None;
                    match pending {
                        PendingAfterDrain::Install(req) => {
                            self.start(Command::Install(req));
                        }
                        PendingAfterDrain::Uninstall => {
                            self.start(Command::Uninstall);
                        }
                    }
                }
            }
            return;
        }
        if was_active {
            self.model.host.notice = None;
        }
    }

    fn spawn_reachability_probe(&mut self) {
        self.reachability_probed = true;
        if self
            .reachability_probing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let port = self
            .model
            .host
            .parsed_listen_port()
            .or_else(|| {
                (self.model.settings.host_node.listen_port > 0)
                    .then_some(self.model.settings.host_node.listen_port)
            })
            .unwrap_or(DEFAULT_LISTEN_PORT);
        self.model.host.reachability_probing = true;
        self.node_supervisor.set_reachability(ReachabilityReport {
            status: ReachabilityStatus::Checking,
            global_ipv6_addrs: Vec::new(),
            listen_port: port,
            detail: "Checking reachability...".to_owned(),
        });
        self.model.host.status = self.node_supervisor.status_snapshot();

        let status_handle = self.node_supervisor.status_handle();
        let probing = Arc::clone(&self.reachability_probing);
        let repaint_slot = Arc::clone(&self.node_repaint);
        let spawned = thread::Builder::new()
            .name("host-reachability".to_owned())
            .spawn(move || {
                let report = node_supervisor::probe_reachability(port);
                {
                    let mut st = status_handle.lock().unwrap_or_else(|e| e.into_inner());
                    st.reachability = report;
                }
                probing.store(false, Ordering::SeqCst);
                if let Some(cb) = repaint_slot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    cb();
                }
            });
        if spawned.is_err() {
            self.reachability_probing.store(false, Ordering::SeqCst);
            self.model.host.reachability_probing = false;
        }
    }

    fn build_host_start_params(&self) -> std::result::Result<StartParams, String> {
        let host_settings = self.model.host.draft_settings(&self.model.settings.host_node)?;
        let mut config = NodeConfig::from(&host_settings);
        let install_dir = self
            .model
            .status
            .as_ref()
            .map(|s| s.install_dir.clone())
            .or_else(|| self.model.settings.install_dir.clone());
        let d2r_dir = self
            .model
            .status
            .as_ref()
            .and_then(|s| s.d2r.as_ref())
            .map(|d| d.path.clone())
            .or_else(|| self.model.settings.game_dir.clone());
        let overrides = DiscoveryOverrides {
            data_dir: Some(self.model.data_dir.clone()),
            install_dir: install_dir.clone(),
            d2r_dir: d2r_dir.clone(),
            mods_dir: None,
        };
        let discovered = node_supervisor::discover(&self.model.brand, &overrides)
            .map_err(|err| format!("Could not prepare hosted node: {err}"))?;

        let enrollment_mode = self.model.host.enrollment_mode;
        let credentials = match enrollment_mode {
            EnrollmentMode::CommunityAutoEnroll => {
                config.bundle_path = None;
                let account = self.model.host.account.trim();
                let password = self.model.host.password.as_str();
                (!account.is_empty() || !password.is_empty())
                    .then(|| EnrollmentCredentials::new(account, password))
            }
            EnrollmentMode::BundleFile => None,
        };

        let mut params = StartParams::new(config, discovered);
        params.enrollment_mode = enrollment_mode;
        params.credentials = credentials;
        if params.realm.is_none() {
            params.realm = self.model.brand.realm.clone();
        }
        if install_dir.is_some() {
            params.install_dir = install_dir;
        }
        let wine_prefix = self
            .model
            .settings
            .prefix
            .clone()
            .or_else(|| {
                d2r_dir.as_deref().and_then(|dir| {
                    worker::resolve_prefix(&self.model.settings, &self.model.detection, dir)
                })
            })
            .or(params.cookie_inputs.wine_prefix);
        params.cookie_inputs = CookieProofInputs {
            cookie_path: self
                .model
                .settings
                .cookie_path
                .clone()
                .or(params.cookie_inputs.cookie_path),
            machine_guid: self
                .model
                .settings
                .machine_guid
                .clone()
                .or(params.cookie_inputs.machine_guid),
            volume_serial: self
                .model
                .settings
                .volume_serial
                .clone()
                .or(params.cookie_inputs.volume_serial),
            wine_prefix,
            d2r_dir: d2r_dir.or(params.cookie_inputs.d2r_dir),
        };
        Ok(params)
    }

    fn start_host_node(&mut self) {
        if self.model.host_start_blocked().is_some() || self.node_supervisor.is_active() {
            return;
        }
        let params = match self.build_host_start_params() {
            Ok(p) => p,
            Err(err) => {
                self.model.host.notice = Some(err.clone());
                self.model.push_log(Tone::Error, err);
                return;
            }
        };
        match self.node_supervisor.start(params) {
            Ok(()) => {
                self.node_was_active = true;
                self.model.host.notice = None;
                self.model.host.status = self.node_supervisor.status_snapshot();
                self.model
                    .push_log(Tone::Info, "Starting hosted game node...");
            }
            Err(err) => {
                let msg = format!("Could not start hosted game node: {err}");
                self.model.host.notice = Some(msg.clone());
                self.model.push_log(Tone::Error, msg);
            }
        }
    }

    fn maybe_auto_start_host(&mut self) {
        if self.host_auto_start_attempted
            || !self.model.settings.host_node.auto_start
            || self.node_supervisor.is_active()
            || self.model.host_start_blocked().is_some()
        {
            return;
        }
        self.host_auto_start_attempted = true;
        self.start_host_node();
    }

    /// The game-state timer: only while nothing else is running.
    pub fn tick(&mut self, now: Instant) {
        let interval = if self.model.starting.is_some() {
            START_POLL_INTERVAL
        } else {
            GAME_POLL_INTERVAL
        };
        if now.duration_since(self.model.last_poll) < interval {
            return;
        }
        if self.model.is_busy() || self.worker.in_flight() > 0 {
            return;
        }
        let Some(status) = &self.model.status else {
            return;
        };
        let dir = status.install_dir.clone();
        self.model.last_poll = now;
        self.start(Command::PollGame(dir));
    }

    fn settings_with(&self, change: impl FnOnce(&mut Settings)) -> Settings {
        let mut settings = self.model.settings.clone();
        change(&mut settings);
        settings
    }

    fn save_settings(&mut self, change: impl FnOnce(&mut Settings)) -> bool {
        let settings = self.settings_with(change);
        self.start(Command::SaveSettings(settings))
    }

    fn install_with(&mut self, mode: InstallMode) {
        if self.model.is_busy() {
            return;
        }
        let req = InstallRequest {
            mode,
            via: self.model.settings.via,
            replace: false,
        };
        if self.node_supervisor.is_active() {
            self.node_supervisor.request_drain_and_stop();
            self.model.host.pending_after_drain = Some(PendingAfterDrain::Install(req));
            let verb = match mode {
                InstallMode::Install => "installing",
                InstallMode::Update => "updating",
                InstallMode::Repair => "repairing",
            };
            let notice = format!("Draining hosted game node before {verb}...");
            self.model.host.notice = Some(notice.clone());
            self.model.push_log(Tone::Info, notice);
            return;
        }
        self.start(Command::Install(req));
    }

    fn queue_pick(&mut self, target: PickTarget, title: &'static str) {
        if self.pending_pick.is_none() {
            self.pending_pick = Some(PendingPick { target, title });
        }
    }

    /// Runs the picker queued by `apply` outside `ctx.run_ui`, with the host window as parent; true if one ran.
    pub fn run_pending_pick(&mut self, parent: Option<&winit::window::Window>) -> bool {
        let Some(req) = self.pending_pick.take() else {
            return false;
        };
        match req.target {
            PickTarget::GameDir | PickTarget::InstallDir => {
                let picked = match self.picker.as_mut() {
                    Some(picker) => picker(req.title),
                    None => native_folder_picker(req.title, parent),
                };
                if let Some(path) = picked {
                    self.apply(match req.target {
                        PickTarget::GameDir => Action::SelectGameDir(path),
                        _ => Action::SetInstallDir(path),
                    });
                }
            }
            PickTarget::CookiePath => {
                let picked = match self.file_picker.as_mut() {
                    Some(picker) => picker(req.title),
                    None => native_file_picker(req.title, parent),
                };
                if let Some(path) = picked {
                    let display = path.display().to_string();
                    if self.save_settings(|s| s.cookie_path = Some(path)) {
                        self.model.cookie_path_edit = display;
                    }
                }
            }
            PickTarget::HostBundle => {
                let picked = match self.file_picker.as_mut() {
                    Some(picker) => picker(req.title),
                    None => native_file_picker(req.title, parent),
                };
                if let Some(path) = picked {
                    self.model.host.bundle_path_text = path.display().to_string();
                    self.model.host.set_enrollment_mode(EnrollmentMode::BundleFile);
                }
            }
        }
        true
    }

    /// One user action; blocked actions are ignored exactly like their disabled buttons.
    pub fn apply(&mut self, action: Action) {
        match action {
            Action::SelectTab(tab) => {
                self.model.tab = tab;
                if tab == Tab::Host && !self.reachability_probed {
                    self.spawn_reachability_probe();
                }
            }
            Action::Refresh => {
                if self.start(Command::Refresh) {
                    self.model.game_dir_error = None;
                }
            }
            Action::SelectGameDir(path) => {
                if self.save_settings(|s| s.game_dir = Some(path)) {
                    self.model.game_dir_error = None;
                    self.saving_game_dir = true;
                }
            }
            Action::BrowseGameDir => {
                if !self.model.is_busy() {
                    self.queue_pick(PickTarget::GameDir, "Choose the Diablo II: Resurrected folder");
                }
            }
            Action::SetInstallDir(path) => {
                self.save_settings(|s| s.install_dir = Some(path));
            }
            Action::BrowseInstallDir => {
                if !self.model.is_busy() {
                    self.queue_pick(PickTarget::InstallDir, "Choose the install folder");
                }
            }
            Action::SelectPrefix(prefix) => {
                self.save_settings(|s| s.prefix = prefix);
            }
            Action::SelectRunner(choice) => {
                self.save_settings(|s| s.runner = (choice != RunnerChoice::Auto).then_some(choice));
            }
            Action::SetupPrefix => {
                let settings = &self.model.settings;
                let req = PrefixSetupRequest {
                    prefix: settings.prefix.clone(),
                    runner: worker::resolve_runner(
                        settings.runner.as_ref(),
                        &self.model.detection.runners,
                    ),
                    existing_d2r: None,
                    copy_data: false,
                };
                self.start(Command::SetupPrefix(req));
            }
            Action::Install => {
                if self.model.install_blocked().is_none() {
                    let mode = if self
                        .model
                        .status
                        .as_ref()
                        .is_some_and(|s| s.installed_version.is_some())
                    {
                        InstallMode::Update
                    } else {
                        InstallMode::Install
                    };
                    self.install_with(mode);
                }
            }
            Action::Repair => {
                if self.model.repair_blocked().is_none() {
                    self.install_with(InstallMode::Repair);
                }
            }
            Action::Play => {
                if self.model.play_blocked().is_none() {
                    self.model.play_problem = None;
                    self.start(Command::Play { dry_run: false });
                }
            }
            Action::VerifyData => {
                if self.model.verify_blocked().is_none() {
                    self.start(Command::VerifyData);
                }
            }
            Action::Stop => {
                if self.model.stop_enabled() {
                    self.worker.stop();
                    self.model.push_log(Tone::Warn, "Stopping...");
                }
            }
            Action::UpdateLauncher => {
                if self
                    .model
                    .status
                    .as_ref()
                    .is_some_and(|s| s.launcher_update.is_some())
                {
                    self.start(Command::SelfUpdate);
                }
            }
            Action::CloseLauncher => {
                if self.on_close_requested() {
                    self.model.wants_close = true;
                }
            }
            Action::BackupNow => {
                self.start(Command::BackupSaves);
            }
            Action::AskRestore(name) => {
                if !self.model.is_busy()
                    && !self.model.status.as_ref().is_some_and(|s| s.game_running)
                {
                    self.model.dialog = Some(Dialog::RestoreConfirm(name));
                }
            }
            Action::ConfirmRestore => {
                if !self.model.is_busy() {
                    if let Some(Dialog::RestoreConfirm(name)) = self.model.dialog.take() {
                        self.start(Command::RestoreSave(name));
                    }
                }
            }
            Action::OpenSavesFolder => {
                let dir = datadir::save_copies_dir(&self.model.data_dir);
                self.start(Command::OpenFolder(dir));
            }
            Action::OpenInstallFolder => {
                if self.model.open_install_folder_blocked().is_none() {
                    if let Some(dir) = self.model.install_dir() {
                        self.start(Command::OpenFolder(dir));
                    }
                }
            }
            Action::OpenLauncherLogs => {
                self.start(Command::OpenLauncherLogs);
            }
            Action::OpenClientLogs => {
                self.start(Command::OpenClientLogs);
            }
            Action::AskReport => {
                if !self.model.is_busy() {
                    self.model.dialog = Some(Dialog::ReportAsk);
                }
            }
            Action::DismissCrash => {
                self.model.crash_question = false;
                if self.model.play_problem == Some(GameEnd::Crashed) {
                    self.model.play_problem = None;
                }
            }
            Action::CreateReport => {
                if self.start(Command::CreateReport {
                    player_text: self.model.report_text.clone(),
                    about_crash: self.model.crash_question,
                }) {
                    self.model.dialog = None;
                    self.model.diagnostics_status = None;
                }
            }
            Action::OpenReport(file) => {
                self.start(Command::OpenFile(file));
            }
            Action::ShowReport(file) => {
                self.start(Command::ShowFile(file));
            }
            Action::SendReport(path) => {
                if self.model.report_task.is_none() && !self.model.brand.links.report_upload.is_empty() {
                    let progress = Progress::default();
                    self.model.report_notice = None;
                    self.model.report_task = Some(ReportTask::Sending { path: path.clone(), progress });
                    self.worker.submit(Command::SendReport(path));
                }
            }
            Action::StopReport => self.worker.stop_report(),
            Action::DeleteReport(path) => {
                if self.model.report_task.is_none() && !self.model.brand.links.report_upload.is_empty() {
                    self.model.report_notice = None;
                    self.model.report_task = Some(ReportTask::Deleting(path.clone()));
                    self.worker.submit(Command::DeleteReport(path));
                }
            }
            Action::SetSite(site) => {
                self.save_settings(|s| s.site = Some(site));
            }
            Action::SetChannel(channel) => {
                self.save_settings(|s| s.channel = Some(channel));
            }
            Action::SetVia(via) => {
                self.save_settings(|s| s.via = via);
            }
            Action::SetCloseAfterPlay(on) => {
                self.save_settings(|s| s.close_after_play = on);
            }
            Action::SetAutoUpdateLauncher(on) => {
                if self.save_settings(|s| s.auto_update_launcher = on) && !on {
                    self.auto_self_update_attempted = None;
                }
            }
            Action::SetPlayMode(mode) => {
                if self.model.brand.realm.is_some() && self.model.play_mode() != mode {
                    self.save_settings(|s| s.play_mode = Some(mode));
                }
            }
            Action::SetCookiePath(text) => {
                let trimmed = text.trim();
                let next = (!trimmed.is_empty()).then(|| PathBuf::from(trimmed));
                if self.model.settings.cookie_path != next {
                    self.save_settings(|s| s.cookie_path = next);
                }
            }
            Action::BrowseCookiePath => {
                if !self.model.is_busy() {
                    self.queue_pick(PickTarget::CookiePath, "Choose Battle.net cookie.bin");
                }
            }
            Action::ClearCookiePath => {
                if !self.model.is_busy() {
                    self.model.cookie_path_edit.clear();
                    if self.model.settings.cookie_path.is_some() {
                        self.save_settings(|s| s.cookie_path = None);
                    }
                }
            }
            Action::SetMachineGuid(text) => {
                let trimmed = text.trim();
                let next = (!trimmed.is_empty()).then(|| trimmed.to_string());
                if self.model.settings.machine_guid != next {
                    self.save_settings(|s| s.machine_guid = next);
                }
            }
            Action::ClearMachineGuid => {
                if !self.model.is_busy() {
                    self.model.machine_guid_edit.clear();
                    if self.model.settings.machine_guid.is_some() {
                        self.save_settings(|s| s.machine_guid = None);
                    }
                }
            }
            Action::SetVolumeSerial(text) => {
                let trimmed = text.trim();
                let next = (!trimmed.is_empty()).then(|| trimmed.to_string());
                if self.model.settings.volume_serial != next {
                    self.save_settings(|s| s.volume_serial = next);
                }
            }
            Action::ClearVolumeSerial => {
                if !self.model.is_busy() {
                    self.model.volume_serial_edit.clear();
                    if self.model.settings.volume_serial.is_some() {
                        self.save_settings(|s| s.volume_serial = None);
                    }
                }
            }
            Action::CleanCache => {
                self.start(Command::CleanCache);
            }
            Action::AskUninstall => {
                if !self.model.is_busy() {
                    self.model.dialog = Some(Dialog::UninstallStep1);
                }
            }
            Action::ConfirmUninstall => {
                if self.model.dialog == Some(Dialog::UninstallStep1) && !self.model.is_busy() {
                    self.model.dialog = None;
                    if self.node_supervisor.is_active() {
                        self.node_supervisor.request_drain_and_stop();
                        self.model.host.pending_after_drain = Some(PendingAfterDrain::Uninstall);
                        let notice = "Draining hosted game node before uninstalling...";
                        self.model.host.notice = Some(notice.to_owned());
                        self.model.push_log(Tone::Info, notice);
                    } else {
                        self.start(Command::Uninstall);
                    }
                }
            }
            Action::ConfirmCleanup => {
                if self.model.dialog == Some(Dialog::UninstallStep2) && !self.model.is_busy() {
                    self.model.dialog = None;
                    self.start(Command::Cleanup);
                }
            }
            Action::KeepLauncherFiles | Action::CancelDialog => self.model.dialog = None,
            Action::ToggleLog => {
                self.model.log_open = !self.model.log_open;
                if self.model.log_open {
                    self.model.last_action_error = None;
                }
            }
            Action::SetLogOpen(open) => {
                self.model.log_open = open;
                if open {
                    self.model.last_action_error = None;
                }
            }
            Action::OpenLink(url) => {
                self.start(Command::OpenUrl(url));
            }
            Action::HostStart => {
                self.start_host_node();
            }
            Action::HostDrainAndStop => {
                if self.node_supervisor.is_active() {
                    self.node_supervisor.request_drain_and_stop();
                    if !self.model.host.closing_after_drain
                        && self.model.host.pending_after_drain.is_none()
                    {
                        let notice = "Draining hosted game node...";
                        self.model.host.notice = Some(notice.to_owned());
                        self.model.push_log(Tone::Info, notice);
                    }
                }
            }
            Action::HostPickBundle => {
                self.queue_pick(PickTarget::HostBundle, "Select Link Bundle");
            }
            Action::HostProbeReachability => {
                self.spawn_reachability_probe();
            }
            Action::HostSaveSettings(host_settings) => {
                if self.node_supervisor.is_active() || self.model.is_busy() {
                    return;
                }
                if host_settings.listen_port == 0 {
                    let msg = "UDP port must be a number between 1 and 65535.";
                    self.model.host.notice = Some(msg.to_owned());
                    self.model.push_log(Tone::Error, msg);
                    return;
                }
                let mut normalized = NodeConfig::from(&host_settings).to_host_node_settings();
                normalized.extra = host_settings.extra;
                if self.save_settings(|s| s.host_node = normalized.clone()) {
                    self.model.host.sync_from_settings(&normalized);
                    self.model.host.notice = None;
                }
            }
        }
    }

    pub fn handle(&mut self, msg: Msg) {
        let m = &mut self.model;
        match msg {
            Msg::Event(Event::Stage(stage)) => {
                m.push_log(Tone::Info, stage.clone());
                m.stage = stage;
            }
            Msg::Event(Event::Progress { done, total, label }) => {
                m.progress = Some(Progress { done, total, label })
            }
            Msg::Event(Event::Log(text)) => m.push_log(Tone::Muted, text),
            Msg::Event(Event::Warning(text)) => m.push_log(Tone::Warn, format!("Warning: {text}")),
            Msg::Status(status) => {
                m.status = Some(*status);
                m.status_error = None;
                m.sync_edits();
            }
            Msg::StatusFailed(error) => {
                m.push_log(Tone::Error, format!("Status failed: {error}"));
                m.status_error = Some(error);
            }
            Msg::Detection(detection) => m.detection = *detection,
            Msg::Settings(settings) => {
                m.settings = *settings;
                m.sync_edits();
            }
            Msg::SaveCopies(copies) => {
                m.save_copies = copies;
                m.saves_error = None;
            }
            Msg::SaveCopiesFailed(error) => m.saves_error = Some(error),
            Msg::GameEnded(end) => {
                m.starting = None;
                if let Some(status) = &mut m.status {
                    status.game_running = false;
                }
                match screens::game_end_text(end, m.platform_is_windows) {
                    None => {
                        m.push_log(Tone::Info, "The game was closed.");
                        self.close_after_play();
                    }
                    Some(text) => {
                        let line = match end {
                            GameEnd::Failed => format!("{}. {text}", screens::GAME_FAILED_TITLE),
                            _ => text,
                        };
                        m.push_log(Tone::Error, line);
                        m.play_problem = Some(end);
                        if end == GameEnd::Crashed {
                            m.crash_question = true;
                        } else if m.dialog.is_none() {
                            m.dialog = Some(Dialog::GameEnded(end));
                        }
                    }
                }
            }
            Msg::GameRunning(running) if m.starting.is_some() => {
                if let Some(status) = &mut m.status {
                    status.game_running = running;
                }
                let early = m
                    .starting
                    .is_some_and(|t| m.last_poll.saturating_duration_since(t) < EARLY_EXIT);
                if !early {
                    m.starting = None;
                    if running {
                        m.push_log(Tone::Info, "The game is running.");
                    }
                    self.close_after_play();
                }
            }
            Msg::GameRunning(running) => {
                let explained = m.play_problem.is_some();
                if let Some(status) = &mut m.status {
                    let changed = status.game_running != running;
                    status.game_running = running;
                    if changed && !explained {
                        m.push_log(
                            Tone::Info,
                            if running {
                                "The game is running."
                            } else {
                                "The game was closed."
                            },
                        );
                    }
                }
            }
            Msg::Notice(text) => {
                m.push_log(Tone::Error, text.clone());
                m.last_action_error = Some(text);
            }
            Msg::Report(news) => m.report_news(news),
            Msg::Finished { op, outcome } => self.finished(op, outcome),
            Msg::Idle | Msg::ReportIdle => {}
        }
    }

    fn close_after_play(&mut self) {
        let sending = self.model.report_task.is_some();
        if self.model.settings.close_after_play && !sending && !self.node_supervisor.is_active() {
            self.model.wants_close = true;
        }
    }

    fn finished(&mut self, op: Op, outcome: Outcome) {
        let was_game_dir = op == Op::SaveSettings && std::mem::take(&mut self.saving_game_dir);
        let m = &mut self.model;
        if m.busy == Some(op) {
            m.busy = None;
        }
        m.stage.clear();
        m.progress = None;
        if was_game_dir {
            match &outcome {
                Outcome::Failed(error) => m.game_dir_error = Some(error.clone()),
                Outcome::Done(done) if matches!(**done, Done::SettingsSaved) => {
                    m.game_dir_error = None;
                }
                _ => {}
            }
        }
        match outcome {
            Outcome::Cancelled => m.push_log(Tone::Warn, format!("{} was cancelled.", op.label())),
            Outcome::Failed(error) => {
                let message = format!("{} failed: {error}", op.label());
                m.push_log(Tone::Error, message.clone());
                m.last_action_error = Some(message.clone());
                if op == Op::CreateReport {
                    m.diagnostics_status = Some((message, Tone::Error));
                }
            }
            Outcome::Done(done) => self.done(*done),
        }
    }

    fn done(&mut self, done: Done) {
        let node_active = self.node_supervisor.is_active();
        let m = &mut self.model;
        match done {
            Done::Refreshed => {
                self.maybe_auto_self_update();
                self.maybe_auto_start_host();
            }
            Done::SettingsSaved => self.maybe_auto_self_update(),
            Done::Install(report) => {
                if report.up_to_date {
                    m.push_log(
                        Tone::Ok,
                        format!("Already up to date ({}).", report.to_version),
                    );
                } else {
                    m.push_log(
                        Tone::Ok,
                        format!("Installed version {}.", report.to_version),
                    );
                }
                if let Some(error) = &report.backup_error {
                    m.push_log(
                        Tone::Warn,
                        format!("The save copy could not be made: {error}"),
                    );
                }
            }
            Done::Play(report) => {
                match report.pid {
                    Some(_) => {
                        m.push_log(Tone::Ok, "Starting the game\u{2026}");
                        m.starting = Some(Instant::now());
                    }
                    None => m.push_log(Tone::Info, "The game command was planned."),
                }
                if m.settings.close_after_play && node_active {
                    let notice = "Keeping launcher open while hosting a game node";
                    m.host.notice = Some(notice.to_owned());
                    m.push_log(Tone::Info, notice);
                }
                if let Some(dir) = m.status.as_ref().map(|s| s.install_dir.clone()) {
                    self.start(Command::PollGame(dir));
                }
            }
            Done::Verified(report) => {
                let build = report
                    .data_build
                    .map(|b| format!("build {b}"))
                    .unwrap_or_else(|| "unknown build".into());
                m.push_log(
                    Tone::Ok,
                    format!("The game data loads fine ({build}, {} ms).", report.load_ms),
                );
                for line in &report.wrapper_lines {
                    m.push_log(Tone::Muted, line.clone());
                }
            }
            Done::Uninstalled => {
                m.push_log(
                    Tone::Ok,
                    "The game files were removed. Your saves were kept.",
                );
                m.dialog = Some(Dialog::UninstallStep2);
            }
            Done::CleanedUp(report) => {
                m.push_log(
                    Tone::Ok,
                    format!("Removed {} launcher files.", report.removed.len()),
                );
                m.wants_close = true;
            }
            Done::CacheCleaned => m.push_log(Tone::Ok, "The download cache was cleaned."),
            Done::SelfUpdated(report) => {
                if !report.message.is_empty() {
                    m.push_log(Tone::Info, report.message.clone());
                }
                if report.updated && report.restart_required {
                    m.restart_to_version = Some(
                        report
                            .latest
                            .clone()
                            .unwrap_or_else(|| "the latest version".to_string()),
                    );
                }
            }
            Done::BackedUp(Some(copy)) => m.push_log(
                Tone::Ok,
                format!("Saved a copy of your saves ({} files).", copy.file_count),
            ),
            Done::BackedUp(None) => m.push_log(Tone::Info, "There are no save files to copy yet."),
            Done::Restored(name) => {
                m.push_log(Tone::Ok, format!("Restored the saves from {name}."))
            }
            Done::PrefixReady(report) => m.push_log(Tone::Ok, report.message),
            Done::ReportCreated { report, open_error } => {
                let summary = format!("Created the report {}.", launcher_core::platform_win::plain_path(&report.path));
                match open_error {
                    None => {
                        m.push_log(Tone::Ok, summary.clone());
                        m.diagnostics_status = Some((summary, Tone::Ok));
                    }
                    Some(err) => {
                        let message = format!("{summary} Its folder could not be opened: {err}");
                        m.push_log(Tone::Warn, message.clone());
                        m.diagnostics_status = Some((message, Tone::Warn));
                    }
                }
                m.crash_question = false;
                m.report_text.clear();
                m.dialog = Some(Dialog::ReportReady(report));
            }
        }
    }

    fn maybe_auto_self_update(&mut self) {
        if !self.model.settings.auto_update_launcher
            || self.model.is_busy()
            || self.model.restart_to_version.is_some()
        {
            return;
        }
        let Some(status) = self.model.status.as_ref() else {
            return;
        };
        let Some(entry) = status.launcher_update.as_ref() else {
            return;
        };
        let key = (
            status.site.clone(),
            status.channel.clone(),
            entry.version.clone(),
            entry.sha256.clone(),
        );
        if self.auto_self_update_attempted.as_ref() == Some(&key) {
            return;
        }
        let authenticated = launcher_core::channel::site_root(&status.site)
            .is_ok_and(|root| root.starts_with("https://") || root.starts_with("file://"));
        if !authenticated {
            self.auto_self_update_attempted = Some(key);
            self.model.push_log(
                Tone::Warn,
                "Automatic launcher update skipped: remote updates require HTTPS (update manually or switch to an HTTPS site).",
            );
            return;
        }
        self.auto_self_update_attempted = Some(key);
        self.start(Command::SelfUpdate);
    }
}

impl UiApp for LauncherApp {
    fn title(&self) -> String {
        self.model.brand.launcher_name.clone()
    }

    fn update(&mut self, ctx: &egui::Context) {
        let init_id = Id::new(("launcher_app_ctx_init", self.ctx_token));
        let (ctx_id, newly_themed) = ctx.data_mut(|d| {
            if let Some(existing) = d.get_temp::<u64>(init_id) {
                (existing, false)
            } else {
                let fresh = NEXT_CTX_TOKEN.fetch_add(1, Ordering::Relaxed);
                d.insert_temp(init_id, fresh);
                (fresh, true)
            }
        });
        if newly_themed {
            theme::apply_with_assets(ctx, &self.brand_assets);
        }
        if self.active_ctx_id != Some(ctx_id) {
            self.active_ctx_id = Some(ctx_id);
            let wake_ctx = ctx.clone();
            let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake_ctx.request_repaint());
            self.worker.set_repaint(Arc::clone(&wake));
            *self
                .node_repaint
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(wake);
            self.textures = BrandTextures::new();
        }
        self.textures.ensure_loaded(ctx, &self.brand_assets);
        if self.model.tab == Tab::Host && !self.reachability_probed {
            self.spawn_reachability_probe();
        }
        self.drain();
        self.tick(Instant::now());

        let mut out = Vec::new();
        let mut root = egui::Ui::new(
            ctx.clone(),
            Id::new("launcher_root"),
            UiBuilder::new()
                .layer_id(LayerId::background())
                .max_rect(ctx.content_rect()),
        );
        if self.model.tab == Tab::Main {
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(theme::BG))
                .show(&mut root, |ui| {
                    screens::show_tab(ui, &mut self.model, &self.textures, &mut out)
                });
        } else {
            Panel::top("header")
                .frame(
                    Frame::NONE
                        .fill(theme::CARD)
                        .inner_margin(Margin::symmetric(16, 8)),
                )
                .show(&mut root, |ui| screens::header(ui, &self.model, &mut out));
            Panel::bottom("footer")
                .frame(
                    Frame::NONE
                        .fill(theme::BG)
                        .inner_margin(Margin::symmetric(16, 6)),
                )
                .show(&mut root, |ui| screens::footer(ui, &self.model, &mut out));
            egui::CentralPanel::default()
                .frame(
                    Frame::NONE
                        .fill(theme::BG)
                        .inner_margin(Margin::symmetric(18, 12)),
                )
                .show(&mut root, |ui| {
                    screens::show_tab(ui, &mut self.model, &self.textures, &mut out)
                });
        }
        screens::show_dialog(ctx, &mut self.model, &mut out);
        for action in out {
            self.apply(action);
        }

        ctx.request_repaint_after(if self.is_busy() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(1)
        });
    }

    fn poll(&mut self) {
        self.drain();
        self.sync_host_state();
        if self.model.starting.is_some() {
            self.tick(Instant::now());
        }
    }

    fn is_busy(&self) -> bool {
        self.model.is_busy()
            || self.model.starting.is_some()
            || self.worker.in_flight() > 0
            || self.model.report_task.is_some()
            || self.node_supervisor.is_active()
    }

    fn run_pending_pick(&mut self, parent: Option<&winit::window::Window>) -> bool {
        LauncherApp::run_pending_pick(self, parent)
    }

    fn wants_close(&self) -> bool {
        self.model.wants_close
            || (self.model.host.closing_after_drain && !self.node_supervisor.is_active())
    }

    fn on_close_requested(&mut self) -> bool {
        if self.node_supervisor.is_active() {
            self.node_supervisor.request_drain_and_stop();
            self.model.host.pending_after_drain = None;
            if !self.model.host.closing_after_drain {
                let notice = "Draining hosted game node before exit...";
                self.model.host.closing_after_drain = true;
                self.model.host.notice = Some(notice.to_owned());
                self.model.push_log(Tone::Info, notice);
            }
            false
        } else {
            if self.model.host.closing_after_drain {
                self.model.host.closing_after_drain = false;
                self.model.host.notice = None;
                self.model.wants_close = true;
            }
            true
        }
    }

    fn initial_size(&self) -> (u32, u32) {
        (960, 640)
    }

    fn window_icon(&self) -> Option<(Vec<u8>, u32, u32)> {
        self.brand_assets.icon_ico.and_then(assets::decode_ico_rgba)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, Mutex};

    use launcher_core::auth::{AuthValueSource, LinuxAuthSummary};
    use launcher_core::types::*;

    use launcher_core::error::Error;

    use super::*;
    use crate::screens::LOG_CAPACITY;
    use crate::worker::fake::{self, FakeState};

    const BRAND: &str = r#"{
        "schemaVersion": 1, "productId": "example-mod", "displayName": "Example Mod",
        "launcherName": "Example Mod Launcher", "exeBaseName": "Example-Mod-Launcher",
        "userAgent": "Example-Mod-Launcher", "site": "https://example.invalid/example-mod/",
        "defaultChannel": "stable", "channels": ["stable", "test"], "dataFolder": "example-mod-launcher",
        "installFolder": "Example Mod", "archiveBase": "example-mod", "requiredMods": ["example-mod"],
        "links": { "homepage": "https://example.invalid/", "issues": "https://example.invalid/issues", "source": "" }
    }"#;

    const REALM: &str = r#"{ "name": "Example Realm", "host": "realm.example.invalid", "port": 6112 }"#;

    struct Harness {
        app: LauncherApp,
        state: Arc<Mutex<FakeState>>,
        started: Receiver<&'static str>,
    }

    impl Harness {
        fn new() -> Harness {
            Self::with(|_| {})
        }

        fn with(tweak: impl FnOnce(&mut FakeState)) -> Harness {
            Self::with_brand(BRAND, tweak)
        }

        fn with_realm() -> Harness {
            Self::with_brand(&BRAND.replacen('{', &format!("{{ \"realm\": {REALM},"), 1), |_| {})
        }

        fn with_brand(brand: &str, tweak: impl FnOnce(&mut FakeState)) -> Harness {
            let (backend, state, started) = fake::new();
            tweak(&mut state.lock().unwrap());
            let brand = Brand::from_str(brand).unwrap();
            let mut h = Harness {
                app: LauncherApp::with_backend(brand, Box::new(backend)),
                state,
                started,
            };
            h.settle();
            h
        }

        /// Wait (blocking on the channel, no polling) until every submitted command is answered.
        fn settle(&mut self) {
            while self.app.worker.in_flight() + self.app.worker.reports_in_flight() > 0 {
                let msg = self
                    .app
                    .worker
                    .recv_timeout(Duration::from_secs(10))
                    .expect("the worker answers");
                self.app.handle(msg);
            }
        }

        fn act(&mut self, action: Action) {
            self.app.apply(action);
            self.app.run_pending_pick(None);
            self.settle();
        }

        fn game_got_going(&mut self) {
            self.app.tick(Instant::now() + EARLY_EXIT);
            self.settle();
        }

        fn calls(&self) -> Vec<String> {
            self.state.lock().unwrap().calls.clone()
        }

        fn called(&self, name: &str) -> bool {
            self.calls().iter().any(|c| c.starts_with(name))
        }

        fn log_has(&self, needle: &str) -> bool {
            self.app.model.log.iter().any(|l| l.text.contains(needle))
        }

        fn m(&self) -> &Model {
            &self.app.model
        }
    }

    #[test]
    fn startup_refresh_fills_status_settings_saves_and_goes_idle() {
        let h = Harness::new();
        assert!(h.m().status.is_some());
        assert_eq!(h.m().save_copies.len(), 1);
        assert_eq!(h.m().install_dir_edit, "/games/example");
        assert_eq!(h.m().site_edit, "https://example.invalid/example-mod/");
        assert!(!h.app.is_busy());
        assert!(!h.app.wants_close());
        assert_eq!(h.app.title(), "Example Mod Launcher");
    }

    #[test]
    fn play_is_enabled_only_when_the_core_allows_it() {
        let mut h = Harness::new();
        assert_eq!(h.m().play_blocked(), None);

        h.state.lock().unwrap().status.installed_version = None;
        h.act(Action::Refresh);
        assert_eq!(h.m().play_blocked().as_deref(), Some("not installed yet"));

        h.state.lock().unwrap().status.installed_version = Some("1.0.0".into());
        h.state.lock().unwrap().status.d2r = None;
        h.act(Action::Refresh);
        assert!(h.m().play_blocked().unwrap().contains("Diablo II"));

        h.state.lock().unwrap().status = fake::status();
        h.state.lock().unwrap().status.game_running = true;
        h.act(Action::Refresh);
        assert!(h.m().play_blocked().unwrap().contains("already running"));

        h.state.lock().unwrap().status = fake::status();
        h.state.lock().unwrap().status.foreign_install = true;
        h.act(Action::Refresh);
        assert!(h.m().play_blocked().unwrap().contains("another product"));
    }

    #[test]
    fn blocked_play_does_nothing_and_allowed_play_starts_the_game() {
        let mut h = Harness::with(|s| s.status.game_running = true);
        h.act(Action::Play);
        assert!(!h.called("play"));

        let mut h = Harness::new();
        h.act(Action::Play);
        assert!(h.called("play dry_run=false"));
        assert!(h.log_has("Starting the game"));
    }

    #[test]
    fn nothing_starts_while_an_operation_runs() {
        let mut h = Harness::with(|s| s.block_install = true);
        h.app.apply(Action::Install);
        assert_eq!(
            h.started.recv_timeout(Duration::from_secs(10)),
            Ok("install")
        );
        assert!(h.m().play_blocked().unwrap().contains("in progress"));
        assert!(h.m().install_blocked().unwrap().contains("in progress"));
        assert!(h.m().verify_blocked().is_some());
        h.app.apply(Action::Play);
        h.app.apply(Action::BackupNow);
        h.app.apply(Action::AskUninstall);
        assert_eq!(h.m().dialog, None);
        h.app.apply(Action::Stop);
        h.settle();
        assert!(!h.called("play"));
        assert!(!h.called("backup_saves"));
    }

    #[test]
    fn install_button_follows_the_available_release() {
        let mut h = Harness::new();
        assert_eq!(h.m().install_label(), "Update");
        assert_eq!(h.m().install_blocked(), None);

        h.state.lock().unwrap().status.installed_version = Some("1.1.0".into());
        h.act(Action::Refresh);
        assert_eq!(
            h.m().install_blocked().as_deref(),
            Some("already up to date")
        );

        h.state.lock().unwrap().status.installed_version = None;
        h.act(Action::Refresh);
        assert_eq!(h.m().install_label(), "Install");
        assert_eq!(h.m().install_blocked(), None);

        h.state.lock().unwrap().status.available = None;
        h.state.lock().unwrap().status.offline_reason = Some("no network".into());
        h.act(Action::Refresh);
        assert_eq!(h.m().install_blocked().as_deref(), Some("no network"));
    }

    #[test]
    fn install_update_and_repair_send_the_right_mode_and_transport() {
        let mut h = Harness::new();
        h.act(Action::SetVia(TransportVia::Objects));
        h.act(Action::Install);
        h.act(Action::Repair);
        h.state.lock().unwrap().status.installed_version = None;
        h.act(Action::Refresh);
        h.act(Action::Install);
        let reqs = h.state.lock().unwrap().install_requests.clone();
        let modes: Vec<InstallMode> = reqs.iter().map(|r| r.mode).collect();
        assert_eq!(
            modes,
            [
                InstallMode::Update,
                InstallMode::Repair,
                InstallMode::Install
            ]
        );
        assert!(reqs
            .iter()
            .all(|r| r.via == TransportVia::Objects && !r.replace));
        assert!(h.log_has("Installed version 1.1.0"));
    }

    #[test]
    fn the_test_package_badge_state_comes_from_complete_false() {
        let mut h = Harness::new();
        assert!(
            h.m()
                .status
                .as_ref()
                .unwrap()
                .available
                .as_ref()
                .unwrap()
                .complete
        );
        h.state
            .lock()
            .unwrap()
            .status
            .available
            .as_mut()
            .unwrap()
            .complete = false;
        h.act(Action::Refresh);
        assert!(
            !h.m()
                .status
                .as_ref()
                .unwrap()
                .available
                .as_ref()
                .unwrap()
                .complete
        );
    }

    #[test]
    fn stop_is_only_enabled_while_a_cancellable_operation_runs() {
        let mut h = Harness::new();
        assert!(!h.m().stop_visible());
        h.app.apply(Action::Stop);
        assert!(h.m().log.iter().all(|l| !l.text.contains("Stopping")));
        h.act(Action::Stop);
    }

    #[test]
    fn stop_cancels_the_running_install_cleanly() {
        let mut h = Harness::with(|s| s.block_install = true);
        h.app.apply(Action::Install);
        assert_eq!(
            h.started.recv_timeout(Duration::from_secs(10)),
            Ok("install")
        );
        assert!(h.m().stop_visible() && h.m().stop_enabled());
        h.app.apply(Action::Stop);
        h.settle();
        assert!(h.state.lock().unwrap().install_cancelled);
        assert_eq!(h.m().busy, None);
        assert!(h.m().stage.is_empty() && h.m().progress.is_none());
        assert!(h.log_has("was cancelled"));
        assert!(!h.log_has("failed"));
        // the next job is not cancelled by the old token
        h.state.lock().unwrap().block_install = false;
        h.act(Action::Install);
        assert!(h.log_has("Installed version"));
    }

    #[test]
    fn install_streams_stage_and_progress_into_the_model() {
        let mut h = Harness::with(|s| s.block_install = true);
        h.app.apply(Action::Install);
        assert_eq!(
            h.started.recv_timeout(Duration::from_secs(10)),
            Ok("install")
        );
        while h.m().progress.is_none() {
            let msg = h.app.worker.recv_timeout(Duration::from_secs(10)).unwrap();
            h.app.handle(msg);
        }
        assert_eq!(h.m().stage, "Downloading");
        assert_eq!(h.m().progress.as_ref().unwrap().fraction(), Some(0.5));
        h.app.apply(Action::Stop);
        h.settle();
    }

    #[test]
    fn play_mode_is_offline_and_not_selectable_without_a_brand_realm() {
        let mut h = Harness::new();
        assert_eq!(h.m().play_mode(), PlayMode::Offline);
        h.act(Action::SetPlayMode(PlayMode::Online));
        assert_eq!(h.m().play_mode(), PlayMode::Offline);
        assert_eq!(h.m().settings.play_mode, None);
        assert!(!h.called("set_settings"));
    }

    #[test]
    fn play_mode_is_saved_through_the_worker_and_follows_the_realm_default() {
        let mut h = Harness::with_realm();
        assert_eq!(h.m().play_mode(), PlayMode::Offline);
        h.act(Action::SetPlayMode(PlayMode::Online));
        assert_eq!(h.m().play_mode(), PlayMode::Online);
        assert_eq!(h.m().settings.play_mode, Some(PlayMode::Online));
        assert_eq!(h.state.lock().unwrap().saved_settings.last().unwrap().play_mode, Some(PlayMode::Online));

        let saves = h.state.lock().unwrap().saved_settings.len();
        h.act(Action::SetPlayMode(PlayMode::Online));
        assert_eq!(h.state.lock().unwrap().saved_settings.len(), saves, "an unchanged choice is not saved again");

        h.act(Action::SetPlayMode(PlayMode::Offline));
        assert_eq!(h.m().settings.play_mode, Some(PlayMode::Offline));
        h.act(Action::Play);
        assert!(h.called("play dry_run=false"));
    }

    #[test]
    fn close_after_play_closes_only_when_enabled_and_play_succeeds() {
        let mut h = Harness::new();
        h.act(Action::Play);
        assert!(!h.app.wants_close());

        let mut h = Harness::new();
        h.act(Action::SetCloseAfterPlay(true));
        assert!(h.m().settings.close_after_play);
        assert!(!h.app.wants_close());
        h.act(Action::Play);
        assert!(!h.app.wants_close(), "the game may still end right away");
        h.game_got_going();
        assert!(h.app.wants_close());

        let mut h = Harness::new();
        h.act(Action::SetCloseAfterPlay(true));
        h.act(Action::Play);
        h.state.lock().unwrap().game_end = Some(GameEnd::SignIn);
        h.game_got_going();
        assert!(!h.app.wants_close());

        let mut h = Harness::new();
        h.act(Action::SetCloseAfterPlay(true));
        h.state.lock().unwrap().fail = Some("play");
        h.act(Action::Play);
        assert!(!h.app.wants_close());
        assert!(h.log_has("failed"));
    }

    #[test]
    fn a_game_that_ends_right_after_play_is_explained() {
        for (end, text) in [
            (GameEnd::SignIn, screens::SIGN_IN_TEXT),
            (GameEnd::Failed, screens::GAME_FAILED_TEXT),
        ] {
            let mut h = Harness::with(|s| s.game_end = Some(end));
            h.act(Action::Play);
            assert_eq!(h.m().dialog, Some(Dialog::GameEnded(end)));
            assert_eq!(h.m().play_problem, Some(end));
            assert_eq!(h.m().starting, None);
            assert!(h.log_has(text));
            assert!(!h.log_has("The game is running."));
            assert!(!h.log_has("The game was closed."));
            assert_eq!(h.m().play_blocked(), None);

            h.act(Action::CancelDialog);
            assert_eq!(h.m().dialog, None);
            h.act(Action::Play);
            assert_eq!(h.m().play_problem, None);
        }
    }

    #[test]
    fn a_game_that_keeps_running_is_reported_after_the_early_window() {
        let mut h = Harness::new();
        h.act(Action::Play);
        h.state.lock().unwrap().status.game_running = true;
        h.app.tick(Instant::now() + Duration::from_secs(1));
        h.settle();
        assert!(h.m().starting.is_some());
        assert!(!h.log_has("The game is running."));
        h.game_got_going();
        assert!(h.log_has("The game is running."));

        let mut state = h.state.lock().unwrap();
        state.status.game_running = false;
        state.game_end = Some(GameEnd::Closed);
        drop(state);
        h.app.tick(Instant::now() + EARLY_EXIT + GAME_POLL_INTERVAL);
        h.settle();
        assert!(h.log_has("The game was closed."));
        assert_eq!(h.m().dialog, None);
        assert_eq!(h.m().play_problem, None);
    }

    #[test]
    fn uninstall_needs_two_confirmations_and_cleanup_closes_the_launcher() {
        let mut h = Harness::new();
        h.act(Action::AskUninstall);
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep1));
        h.act(Action::CancelDialog);
        assert_eq!(h.m().dialog, None);
        assert!(!h.called("uninstall"));

        h.act(Action::AskUninstall);
        h.act(Action::ConfirmUninstall);
        assert!(h.called("uninstall"));
        assert!(!h.called("cleanup"));
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep2));
        assert_eq!(h.m().status.as_ref().unwrap().installed_version, None);

        h.act(Action::ConfirmCleanup);
        assert!(h.called("cleanup"));
        assert_eq!(h.m().dialog, None);
        assert!(h.app.wants_close());
    }

    #[test]
    fn keeping_the_launcher_after_uninstall_skips_cleanup() {
        let mut h = Harness::new();
        h.act(Action::AskUninstall);
        h.act(Action::ConfirmUninstall);
        h.act(Action::KeepLauncherFiles);
        assert!(!h.called("cleanup"));
        assert!(!h.app.wants_close());
        assert_eq!(h.m().dialog, None);
    }

    #[test]
    fn confirmations_cannot_be_skipped_and_a_failed_uninstall_has_no_step_two() {
        let mut h = Harness::new();
        h.act(Action::ConfirmUninstall);
        h.act(Action::ConfirmCleanup);
        h.act(Action::ConfirmRestore);
        assert!(!h.called("uninstall") && !h.called("cleanup") && !h.called("restore"));

        h.state.lock().unwrap().fail = Some("uninstall");
        h.act(Action::AskUninstall);
        h.act(Action::ConfirmUninstall);
        assert_eq!(h.m().dialog, None);
        assert!(h.log_has("failed"));
    }

    #[test]
    fn restore_asks_first_and_names_the_copy() {
        let mut h = Harness::new();
        let name = h.m().save_copies[0].name.clone();
        h.act(Action::AskRestore(name.clone()));
        assert_eq!(h.m().dialog, Some(Dialog::RestoreConfirm(name.clone())));
        assert!(!h.called("restore_save_copy"));
        h.act(Action::CancelDialog);
        assert!(!h.called("restore_save_copy"));

        h.act(Action::AskRestore(name.clone()));
        h.act(Action::ConfirmRestore);
        assert_eq!(h.state.lock().unwrap().restored, [name]);
        assert_eq!(h.m().dialog, None);
        assert!(h.log_has("Restored the saves"));
        assert_eq!(
            screens::RESTORE_TEXT,
            "Your current saves will be copied first before restoring."
        );
    }

    #[test]
    fn restore_is_refused_while_the_game_runs() {
        let mut h = Harness::with(|s| s.status.game_running = true);
        let name = h.m().save_copies[0].name.clone();
        h.act(Action::AskRestore(name));
        assert_eq!(h.m().dialog, None);
    }

    #[test]
    fn backup_now_and_open_folder_use_the_data_folder() {
        let mut h = Harness::new();
        h.act(Action::BackupNow);
        assert!(h.called("backup_saves"));
        assert!(h.log_has("Saved a copy"));
        h.act(Action::OpenSavesFolder);
        assert_eq!(
            h.state.lock().unwrap().opened_folders,
            [Path::new("/data/save-copies")]
        );
    }

    #[test]
    fn open_install_folder_resolves_active_dir_and_guards_missing_and_busy() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let make_temp = |label: &str| {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "launcher-gui-open-install-{label}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            TempDirGuard(dir)
        };

        let status_dir = make_temp("status");
        let settings_dir = make_temp("settings");
        let missing_dir = status_dir.0.join("not-installed-yet");

        let mut h = Harness::with(|s| {
            s.status.install_dir = status_dir.0.clone();
            s.settings.install_dir = Some(settings_dir.0.clone());
        });
        assert_eq!(h.m().install_dir().as_deref(), Some(status_dir.0.as_path()));
        assert_eq!(h.m().open_install_folder_blocked(), None);
        h.act(Action::OpenInstallFolder);
        assert_eq!(
            h.state.lock().unwrap().opened_folders,
            vec![status_dir.0.clone()]
        );

        h.app.model.status = None;
        assert_eq!(
            h.m().install_dir().as_deref(),
            Some(settings_dir.0.as_path())
        );
        assert_eq!(h.m().open_install_folder_blocked(), None);
        h.act(Action::OpenInstallFolder);
        assert_eq!(
            h.state.lock().unwrap().opened_folders,
            vec![status_dir.0.clone(), settings_dir.0.clone()]
        );

        h.app.model.settings.install_dir = None;
        assert_eq!(
            h.m().install_dir(),
            datadir::default_install_dir(&h.m().brand).ok()
        );

        h.state.lock().unwrap().status.install_dir = missing_dir.clone();
        h.state.lock().unwrap().status.installed_version = None;
        h.act(Action::Refresh);
        assert_eq!(
            h.m().open_install_folder_blocked().as_deref(),
            Some("install folder does not exist yet")
        );
        let opened_before = h.state.lock().unwrap().opened_folders.len();
        h.act(Action::OpenInstallFolder);
        assert_eq!(h.state.lock().unwrap().opened_folders.len(), opened_before);
        assert_eq!(h.m().last_action_error, None);

        let mut busy_h = Harness::with(|s| {
            s.status.install_dir = status_dir.0.clone();
            s.block_install = true;
        });
        busy_h.app.apply(Action::Install);
        assert_eq!(
            busy_h.started.recv_timeout(Duration::from_secs(10)),
            Ok("install")
        );
        assert!(busy_h
            .m()
            .open_install_folder_blocked()
            .as_deref()
            .is_some_and(|r| r.contains("in progress")));
        busy_h.app.apply(Action::OpenInstallFolder);
        busy_h.app.apply(Action::Stop);
        busy_h.settle();
        assert!(busy_h.state.lock().unwrap().opened_folders.is_empty());

        h.state.lock().unwrap().status.install_dir = status_dir.0.clone();
        h.state.lock().unwrap().status.installed_version = Some("1.0.0".into());
        h.act(Action::Refresh);
        h.state.lock().unwrap().fail = Some("open_folder");
        h.act(Action::OpenInstallFolder);
        assert!(h
            .m()
            .last_action_error
            .as_deref()
            .is_some_and(|e| e.contains("Cannot open")));
    }

    #[test]
    fn self_update_banner_then_restart_prompt() {
        let mut h = Harness::new();
        h.act(Action::UpdateLauncher);
        assert!(!h.called("self_update"), "no banner, no update");

        let entry = LauncherEntry {
            version: "2.0.0".into(),
            path: "launcher/x".into(),
            size: 1,
            sha256: "0".repeat(64),
        };
        h.state.lock().unwrap().status.launcher_update = Some(entry);
        h.state.lock().unwrap().self_update_report = SelfUpdateReport {
            current: "1.0.0".into(),
            latest: Some("2.0.0".into()),
            updated: true,
            restart_required: true,
            message: String::new(),
        };
        h.act(Action::Refresh);
        assert_eq!(
            h.m()
                .status
                .as_ref()
                .unwrap()
                .launcher_update
                .as_ref()
                .unwrap()
                .version,
            "2.0.0"
        );
        assert_eq!(h.m().restart_to_version, None);

        h.act(Action::UpdateLauncher);
        assert!(h.called("self_update"));
        assert_eq!(h.m().restart_to_version.as_deref(), Some("2.0.0"));
        assert!(!h.app.wants_close());
        h.act(Action::CloseLauncher);
        assert!(h.app.wants_close());
    }

    #[test]
    fn auto_update_launcher_is_off_by_default_and_triggers_once_when_enabled() {
        let entry = LauncherEntry {
            version: "2.0.0".into(),
            path: "launcher/2.0.0/bin".into(),
            size: 123,
            sha256: "a".repeat(64),
        };
        let report = SelfUpdateReport {
            current: "1.0.0".into(),
            latest: Some("2.0.0".into()),
            updated: true,
            restart_required: true,
            message: "updated 1.0.0 to 2.0.0; restart to use it".into(),
        };

        // OFF by default: startup Refresh fetches game status and shows manual update without self-updating.
        let mut h = Harness::with(|s| {
            s.status.launcher_update = Some(entry.clone());
            s.self_update_report = report.clone();
        });
        assert!(!h.m().settings.auto_update_launcher);
        assert!(h.called("status"));
        assert!(h.m().status.as_ref().unwrap().available.is_some());
        assert_eq!(
            h.m()
                .status
                .as_ref()
                .unwrap()
                .launcher_update
                .as_ref()
                .unwrap()
                .version,
            "2.0.0"
        );
        assert!(!h.called("self_update"));
        assert_eq!(h.m().restart_to_version, None);

        // Toggling OFF -> ON triggers self_update immediately when an update is already known.
        h.act(Action::SetAutoUpdateLauncher(true));
        assert!(h.m().settings.auto_update_launcher);
        assert_eq!(
            h.calls().iter().filter(|c| *c == "self_update").count(),
            1
        );
        assert_eq!(h.m().restart_to_version.as_deref(), Some("2.0.0"));

        // Further Refresh does not re-trigger self_update.
        h.act(Action::Refresh);
        assert_eq!(
            h.calls().iter().filter(|c| *c == "self_update").count(),
            1
        );
    }

    #[test]
    fn auto_update_launcher_on_at_startup_does_not_loop_on_failure_and_retries_after_toggle() {
        let entry = LauncherEntry {
            version: "2.0.0".into(),
            path: "launcher/2.0.0/bin".into(),
            size: 123,
            sha256: "b".repeat(64),
        };
        let report = SelfUpdateReport {
            current: "1.0.0".into(),
            latest: Some("2.0.0".into()),
            updated: true,
            restart_required: true,
            message: "updated 1.0.0 to 2.0.0; restart to use it".into(),
        };

        let mut h = Harness::with(|s| {
            s.settings.auto_update_launcher = true;
            s.status.launcher_update = Some(entry.clone());
            s.self_update_report = report.clone();
            s.fail = Some("self_update");
        });
        assert_eq!(
            h.calls().iter().filter(|c| *c == "self_update").count(),
            1
        );
        assert_eq!(h.m().restart_to_version, None);
        assert!(h.log_has("Updating the launcher failed:"));

        // Refreshing again does not loop on the same failed (version, sha256).
        h.act(Action::Refresh);
        assert_eq!(
            h.calls().iter().filter(|c| *c == "self_update").count(),
            1
        );

        // Toggling OFF clears the failed-attempt guard without triggering an update.
        h.state.lock().unwrap().fail = None;
        h.act(Action::SetAutoUpdateLauncher(false));
        assert!(!h.m().settings.auto_update_launcher);
        assert_eq!(
            h.calls().iter().filter(|c| *c == "self_update").count(),
            1
        );

        // Toggling OFF -> ON again retries cleanly now that the failure is resolved.
        h.act(Action::SetAutoUpdateLauncher(true));
        assert_eq!(
            h.calls().iter().filter(|c| *c == "self_update").count(),
            2
        );
        assert_eq!(h.m().restart_to_version.as_deref(), Some("2.0.0"));

        // Manual UpdateLauncher still works after an auto-update attempt failed.
        let mut h2 = Harness::with(|s| {
            s.settings.auto_update_launcher = true;
            s.status.launcher_update = Some(entry);
            s.self_update_report = report;
            s.fail = Some("self_update");
        });
        assert_eq!(h2.m().restart_to_version, None);
        h2.state.lock().unwrap().fail = None;
        h2.act(Action::UpdateLauncher);
        assert_eq!(
            h2.calls().iter().filter(|c| *c == "self_update").count(),
            2
        );
        assert_eq!(h2.m().restart_to_version.as_deref(), Some("2.0.0"));

        // Switching to a different site or channel resets the failed-attempt key and retries automatically.
        let mut h3 = Harness::with(|s| {
            s.settings.auto_update_launcher = true;
            s.status.site = "https://mirror1.invalid/".into();
            s.status.launcher_update = Some(LauncherEntry {
                version: "2.0.0".into(),
                path: "launcher/2.0.0/bin".into(),
                size: 123,
                sha256: "c".repeat(64),
            });
            s.self_update_report = SelfUpdateReport {
                current: "1.0.0".into(),
                latest: Some("2.0.0".into()),
                updated: true,
                restart_required: true,
                message: "updated 1.0.0 to 2.0.0; restart to use it".into(),
            };
            s.fail = Some("self_update");
        });
        assert_eq!(h3.calls().iter().filter(|c| *c == "self_update").count(), 1);
        {
            let mut st = h3.state.lock().unwrap();
            st.fail = None;
            st.status.site = "https://mirror2.invalid/".into();
        }
        h3.act(Action::Refresh);
        assert_eq!(h3.calls().iter().filter(|c| *c == "self_update").count(), 2);
        assert_eq!(h3.m().restart_to_version.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn auto_update_launcher_skips_plaintext_http_sites() {
        let h = Harness::with(|s| {
            s.settings.auto_update_launcher = true;
            s.status.site = "http://insecure.invalid/".into();
            s.status.launcher_update = Some(LauncherEntry {
                version: "2.0.0".into(),
                path: "launcher/2.0.0/bin".into(),
                size: 123,
                sha256: "d".repeat(64),
            });
        });
        assert!(!h.called("self_update"));
        assert!(h.log_has("remote updates require HTTPS"));
    }

    #[test]
    fn log_keeps_the_last_200_lines() {
        let mut h = Harness::new();
        for i in 0..350 {
            h.app.model.push_log(Tone::Info, format!("line {i}"));
        }
        assert_eq!(h.m().log.len(), LOG_CAPACITY);
        assert_eq!(h.m().log.front().unwrap().text, "line 150");
        assert_eq!(h.m().log.back().unwrap().text, "line 349");
    }

    #[test]
    fn settings_edits_are_saved_through_the_backend() {
        let mut h = Harness::new();
        h.act(Action::SetChannel("test".into()));
        h.act(Action::SetSite("https://example.invalid/other/".into()));
        h.act(Action::SetVia(TransportVia::SevenZ));
        h.act(Action::SelectGameDir("/other/d2r".into()));
        h.act(Action::SetInstallDir("/other/install".into()));
        h.act(Action::SelectPrefix(Some("/pfx".into())));
        let wine = RunnerChoice::Explicit {
            kind: RunnerKind::Wine,
            path: "/usr/bin/wine".into(),
        };
        h.act(Action::SelectRunner(wine.clone()));
        let s = h.m().settings.clone();
        assert_eq!(s.channel.as_deref(), Some("test"));
        assert_eq!(s.site.as_deref(), Some("https://example.invalid/other/"));
        assert_eq!(s.via, TransportVia::SevenZ);
        assert_eq!(s.game_dir, Some(PathBuf::from("/other/d2r")));
        assert_eq!(s.install_dir, Some(PathBuf::from("/other/install")));
        assert_eq!(s.prefix, Some(PathBuf::from("/pfx")));
        assert_eq!(s.runner, Some(wine));
        h.act(Action::SelectRunner(RunnerChoice::Auto));
        assert_eq!(h.m().settings.runner, None);
        assert_eq!(h.state.lock().unwrap().saved_settings.len(), 8);
    }

    #[test]
    fn browse_uses_the_folder_picker_and_a_cancelled_dialog_changes_nothing() {
        let mut h = Harness::new();
        h.app.set_folder_picker(|_| Some(PathBuf::from("/picked")));
        h.act(Action::BrowseGameDir);
        h.act(Action::BrowseInstallDir);
        let s = h.m().settings.clone();
        assert_eq!(
            (s.game_dir, s.install_dir),
            (Some("/picked".into()), Some("/picked".into()))
        );

        let mut h = Harness::new();
        h.app.set_folder_picker(|_| None);
        h.act(Action::BrowseGameDir);
        assert!(h.state.lock().unwrap().saved_settings.is_empty());
    }

    #[test]
    fn browse_queues_the_picker_and_runs_it_only_from_run_pending_pick() {
        let mut h = Harness::new();
        let calls = Arc::new(Mutex::new(0usize));
        let seen = Arc::clone(&calls);
        h.app.set_folder_picker(move |_| {
            *seen.lock().unwrap() += 1;
            Some(PathBuf::from("/picked"))
        });
        h.app.apply(Action::BrowseGameDir);
        h.app.apply(Action::BrowseInstallDir);
        assert_eq!(*calls.lock().unwrap(), 0, "apply never opens a dialog");
        assert!(h.app.run_pending_pick(None));
        h.settle();
        assert_eq!(*calls.lock().unwrap(), 1, "a second click in the same frame is dropped");
        assert_eq!(h.m().settings.game_dir, Some(PathBuf::from("/picked")));
        assert!(!h.app.run_pending_pick(None));
    }

    #[test]
    fn game_dir_refusal_is_kept_on_the_model_until_a_valid_pick() {
        let mut h = Harness::new();
        h.state.lock().unwrap().fail = Some("set_settings");
        h.act(Action::SelectGameDir(PathBuf::from("/not-d2r")));
        assert_eq!(
            h.m().game_dir_error.as_deref(),
            Some("refused: set_settings refused")
        );
        h.state.lock().unwrap().fail = None;
        h.act(Action::SelectGameDir(PathBuf::from("/d2r")));
        assert_eq!(h.m().game_dir_error, None);
        assert_eq!(h.m().settings.game_dir, Some(PathBuf::from("/d2r")));

        h.state.lock().unwrap().fail = Some("set_settings");
        h.act(Action::SelectGameDir(PathBuf::from("/not-d2r")));
        assert!(h.m().game_dir_error.is_some());
        h.act(Action::SetInstallDir(PathBuf::from("/other")));
        assert!(h.m().game_dir_error.is_some(), "other saves keep the game folder error");
        h.state.lock().unwrap().fail = None;
        h.act(Action::Refresh);
        assert_eq!(h.m().game_dir_error, None);
    }

    #[test]
    fn overlapping_actions_while_saving_game_dir_preserve_the_inline_error() {
        let mut h = Harness::new();
        h.state.lock().unwrap().fail = Some("set_settings");
        h.app.apply(Action::SelectGameDir(PathBuf::from("/not-d2r")));
        assert!(h.m().busy.is_some());
        // While the first SaveSettings is still running, overlapping actions are refused and must not
        // clobber `saving_game_dir` or drop the inline error.
        h.app.apply(Action::SelectGameDir(PathBuf::from("/second")));
        h.app.apply(Action::Refresh);
        h.settle();
        assert_eq!(
            h.m().game_dir_error.as_deref(),
            Some("refused: set_settings refused")
        );
    }

    #[test]
    fn game_timer_polls_every_three_seconds_and_only_when_idle() {
        let mut h = Harness::new();
        let t0 = h.m().last_poll;
        h.app.tick(t0 + Duration::from_secs(2));
        assert_eq!(h.app.worker.in_flight(), 0);

        h.state.lock().unwrap().status.game_running = true;
        h.app.tick(t0 + Duration::from_secs(3));
        assert_eq!(h.app.worker.in_flight(), 1);
        h.settle();
        assert!(h.m().status.as_ref().unwrap().game_running);
        assert!(h.log_has("The game is running."));
        assert!(h.m().play_blocked().unwrap().contains("already running"));
        assert!(!h.app.is_busy());

        h.state.lock().unwrap().status.game_running = false;
        h.app.tick(t0 + Duration::from_secs(5));
        assert_eq!(
            h.app.worker.in_flight(),
            0,
            "the interval restarts at the last poll"
        );
        h.app.tick(t0 + Duration::from_secs(6));
        h.settle();
        assert!(!h.m().status.as_ref().unwrap().game_running);
        assert!(h.log_has("The game was closed."));
    }

    #[test]
    fn game_timer_skips_while_an_operation_runs() {
        let mut h = Harness::with(|s| s.block_install = true);
        h.app.apply(Action::Install);
        assert_eq!(
            h.started.recv_timeout(Duration::from_secs(10)),
            Ok("install")
        );
        let t0 = h.m().last_poll;
        h.app.tick(t0 + Duration::from_secs(10));
        assert_eq!(h.app.worker.in_flight(), 1);
        h.app.apply(Action::Stop);
        h.settle();
    }

    #[test]
    fn links_open_through_the_backend() {
        let mut h = Harness::new();
        h.act(Action::OpenLink("https://example.invalid/issues".into()));
        assert_eq!(
            h.state.lock().unwrap().opened_urls,
            ["https://example.invalid/issues"]
        );
        assert!(!h.app.is_busy());
        h.state.lock().unwrap().fail = Some("open_url");
        h.act(Action::OpenLink("https://example.invalid/".into()));
        assert!(h.log_has("Cannot open"));
    }

    #[test]
    fn every_screen_and_dialog_renders_without_panicking() {
        let mut h = Harness::new();
        h.state.lock().unwrap().detection = Detection {
            installs: vec![D2rInstall {
                path: "/d2r".into(),
                source: "steam".into(),
                build_info: None,
            }],
            prefixes: vec![WinePrefix {
                path: "/pfx".into(),
                source: "env".into(),
                has_d2r: true,
            }],
            runners: vec![Runner {
                kind: RunnerKind::Wine,
                path: "/usr/bin/wine".into(),
                name: "wine".into(),
                proton_path: None,
            }],
            warnings: vec![PreflightWarning {
                code: "x".into(),
                message: "something to know".into(),
            }],
            linux_auth: None,
        };
        h.act(Action::Refresh);
        let ctx = egui::Context::default();
        let frame = |h: &mut Harness| {
            ctx.run_ui(egui::RawInput::default(), |_ui| h.app.update(&ctx))
                .drop_without_applying_deltas();
        };
        for tab in Tab::ALL {
            h.app.apply(Action::SelectTab(tab));
            frame(&mut h);
        }
        let report = h.state.lock().unwrap().report.clone();
        for dialog in [
            Dialog::UninstallStep1,
            Dialog::UninstallStep2,
            Dialog::RestoreConfirm("copy".into()),
            Dialog::GameEnded(GameEnd::SignIn),
            Dialog::GameEnded(GameEnd::Failed),
            Dialog::ReportAsk,
            Dialog::ReportReady(report),
        ] {
            h.app.model.dialog = Some(dialog);
            frame(&mut h);
        }
        h.app.model.dialog = None;
        h.app.model.crash_question = true;
        h.app.model.restart_to_version = Some("2.0.0".into());
        h.app.model.last_action_error = Some("Saving settings failed: bad value".into());
        h.app.apply(Action::SelectTab(Tab::Settings));
        frame(&mut h);
        h.app.apply(Action::SelectTab(Tab::Main));
        frame(&mut h);
        h.app.apply(Action::SetLogOpen(true));
        frame(&mut h);
        assert!(h.app.model.show_linux_section());
    }

    #[test]
    fn initial_size_is_960_by_640() {
        let h = Harness::new();
        assert_eq!(h.app.initial_size(), (960, 640));
    }

    #[test]
    fn log_modal_actions_toggle_without_disturbing_dialogs() {
        let mut h = Harness::new();
        assert!(!h.m().log_open);

        h.act(Action::AskUninstall);
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep1));

        h.act(Action::ToggleLog);
        assert!(h.m().log_open);
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep1));

        h.act(Action::ToggleLog);
        assert!(!h.m().log_open);
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep1));

        h.act(Action::SetLogOpen(true));
        assert!(h.m().log_open);
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep1));

        h.act(Action::SetLogOpen(true));
        assert!(h.m().log_open);

        h.act(Action::SetLogOpen(false));
        assert!(!h.m().log_open);
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep1));
    }

    #[test]
    fn linux_auth_overrides_save_normalize_browse_and_clear() {
        let mut h = Harness::with(|s| {
            s.prefix_auth = LinuxAuthSummary {
                cookie_path: AuthValueSource::Prefix,
                machine_guid: AuthValueSource::Prefix,
                volume_serial: AuthValueSource::Missing,
            };
        });
        assert!(h.m().cookie_path_edit.is_empty());
        assert!(h.m().machine_guid_edit.is_empty());
        assert!(h.m().volume_serial_edit.is_empty());
        if !cfg!(windows) {
            assert_eq!(
                h.m().detection.linux_auth,
                Some(LinuxAuthSummary {
                    cookie_path: AuthValueSource::Prefix,
                    machine_guid: AuthValueSource::Prefix,
                    volume_serial: AuthValueSource::Missing,
                })
            );
        }

        h.act(Action::SetCookiePath("  /opt/pfx/cookie.bin  ".into()));
        h.act(Action::SetMachineGuid(
            "  {a1B2c3D4-e5F6-7890-aBcD-Ef0123456789}  ".into(),
        ));
        h.act(Action::SetVolumeSerial("  0x1a2b-3c4d  ".into()));

        assert_eq!(
            h.m().settings.cookie_path,
            Some(PathBuf::from("/opt/pfx/cookie.bin"))
        );
        assert_eq!(h.m().cookie_path_edit, "/opt/pfx/cookie.bin");
        assert_eq!(
            h.m().settings.machine_guid.as_deref(),
            Some("a1B2c3D4-e5F6-7890-aBcD-Ef0123456789")
        );
        assert_eq!(
            h.m().machine_guid_edit,
            "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789"
        );
        assert_eq!(h.m().settings.volume_serial.as_deref(), Some("1A2B3C4D"));
        assert_eq!(h.m().volume_serial_edit, "1A2B3C4D");
        if !cfg!(windows) {
            assert_eq!(
                h.m().detection.linux_auth,
                Some(LinuxAuthSummary {
                    cookie_path: AuthValueSource::Saved,
                    machine_guid: AuthValueSource::Saved,
                    volume_serial: AuthValueSource::Saved,
                })
            );
        }

        let saves_before = h.state.lock().unwrap().saved_settings.len();
        h.act(Action::SetCookiePath("/opt/pfx/cookie.bin".into()));
        h.act(Action::SetMachineGuid(
            "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789".into(),
        ));
        h.act(Action::SetVolumeSerial("1A2B3C4D".into()));
        assert_eq!(h.state.lock().unwrap().saved_settings.len(), saves_before);

        h.app.set_file_picker(|_| None);
        h.act(Action::BrowseCookiePath);
        assert_eq!(
            h.m().settings.cookie_path,
            Some(PathBuf::from("/opt/pfx/cookie.bin"))
        );

        h.app
            .set_file_picker(|_| Some(PathBuf::from("/opt/picked/cookie.bin")));
        h.act(Action::BrowseCookiePath);
        assert_eq!(
            h.m().settings.cookie_path,
            Some(PathBuf::from("/opt/picked/cookie.bin"))
        );
        assert_eq!(h.m().cookie_path_edit, "/opt/picked/cookie.bin");

        h.act(Action::ClearCookiePath);
        h.act(Action::ClearMachineGuid);
        h.act(Action::ClearVolumeSerial);
        assert_eq!(h.m().settings.cookie_path, None);
        assert_eq!(h.m().settings.machine_guid, None);
        assert_eq!(h.m().settings.volume_serial, None);
        assert!(h.m().cookie_path_edit.is_empty());
        assert!(h.m().machine_guid_edit.is_empty());
        assert!(h.m().volume_serial_edit.is_empty());
        if !cfg!(windows) {
            assert_eq!(
                h.m().detection.linux_auth,
                Some(LinuxAuthSummary {
                    cookie_path: AuthValueSource::Prefix,
                    machine_guid: AuthValueSource::Prefix,
                    volume_serial: AuthValueSource::Missing,
                })
            );
        }
    }

    #[test]
    fn malformed_linux_auth_values_error_without_mutating_or_echoing() {
        let mut h = Harness::new();
        h.act(Action::SetCookiePath("/opt/valid/cookie.bin".into()));
        h.act(Action::SetMachineGuid(
            "00112233-4455-6677-8899-aabbccddeeff".into(),
        ));
        h.act(Action::SetVolumeSerial("12345678".into()));
        let saved_count = h.state.lock().unwrap().saved_settings.len();

        let bad_guid = "bad-secret-guid-value-9999";
        let bad_serial = "ZZZZ-9999-SECRET";
        let bad_cookie = "-secret-flag-path";

        h.act(Action::SetMachineGuid(bad_guid.into()));
        h.act(Action::SetVolumeSerial(bad_serial.into()));
        h.act(Action::SetCookiePath(bad_cookie.into()));

        assert_eq!(h.state.lock().unwrap().saved_settings.len(), saved_count);
        assert_eq!(
            h.m().settings.cookie_path,
            Some(PathBuf::from("/opt/valid/cookie.bin"))
        );
        assert_eq!(
            h.m().settings.machine_guid.as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );
        assert_eq!(h.m().settings.volume_serial.as_deref(), Some("12345678"));
        assert_eq!(h.m().cookie_path_edit, "/opt/valid/cookie.bin");
        assert_eq!(
            h.m().machine_guid_edit,
            "00112233-4455-6677-8899-aabbccddeeff"
        );
        assert_eq!(h.m().volume_serial_edit, "12345678");
        assert!(h.log_has("Saving settings failed:"));
        assert!(!h.log_has(bad_guid));
        assert!(!h.log_has(bad_serial));
        assert!(!h.log_has(bad_cookie));
    }

    #[test]
    fn failed_action_and_notice_populate_last_action_error_and_clear_on_log_or_new_op() {
        let mut h = Harness::new();
        assert_eq!(h.m().last_action_error, None);

        h.state.lock().unwrap().fail = Some("play");
        h.act(Action::Play);
        assert!(h
            .m()
            .last_action_error
            .as_deref()
            .is_some_and(|e| e.contains("Starting the game failed:")));
        assert!(h.log_has("Starting the game failed:"));

        h.act(Action::SetLogOpen(true));
        assert!(h.m().log_open);
        assert_eq!(h.m().last_action_error, None);

        h.act(Action::SetLogOpen(false));
        h.state.lock().unwrap().fail = Some("open_url");
        h.act(Action::OpenLink("https://example.invalid/".into()));
        assert!(h
            .m()
            .last_action_error
            .as_deref()
            .is_some_and(|e| e.contains("Cannot open")));
        assert!(h.log_has("Cannot open"));

        h.state.lock().unwrap().fail = None;
        h.act(Action::Refresh);
        assert_eq!(h.m().last_action_error, None);

        h.act(Action::SetMachineGuid("not-a-valid-guid".into()));
        assert!(h
            .m()
            .last_action_error
            .as_deref()
            .is_some_and(|e| e.contains("Saving settings failed:")));
        h.act(Action::ToggleLog);
        assert!(h.m().log_open);
        assert_eq!(h.m().last_action_error, None);
    }

    #[test]
    fn settings_screen_renders_all_linux_auth_states_and_windows_cleanly() {
        let mut h = Harness::new();
        h.app.apply(Action::SelectTab(Tab::Settings));
        let ctx = egui::Context::default();
        let frame = |h: &mut Harness| {
            ctx.run_ui(egui::RawInput::default(), |_ui| h.app.update(&ctx))
                .drop_without_applying_deltas();
        };

        assert_eq!(h.m().show_linux_section(), !cfg!(windows));
        frame(&mut h);

        h.state.lock().unwrap().detection.prefixes.push(WinePrefix {
            path: "/pfx".into(),
            source: "env".into(),
            has_d2r: true,
        });
        for summary in [
            LinuxAuthSummary {
                cookie_path: AuthValueSource::Prefix,
                machine_guid: AuthValueSource::Prefix,
                volume_serial: AuthValueSource::Prefix,
            },
            LinuxAuthSummary {
                cookie_path: AuthValueSource::Saved,
                machine_guid: AuthValueSource::Saved,
                volume_serial: AuthValueSource::Saved,
            },
            LinuxAuthSummary {
                cookie_path: AuthValueSource::Override,
                machine_guid: AuthValueSource::Override,
                volume_serial: AuthValueSource::Override,
            },
            LinuxAuthSummary {
                cookie_path: AuthValueSource::Missing,
                machine_guid: AuthValueSource::Missing,
                volume_serial: AuthValueSource::Missing,
            },
        ] {
            h.state.lock().unwrap().detection.linux_auth = Some(summary);
            h.act(Action::Refresh);
            assert!(h.m().show_linux_section());
            frame(&mut h);
        }
    }

    #[test]
    fn windows_mode_hides_linux_section_and_renders_main_and_settings() {
        let mut h = Harness::new();
        assert!(h.m().detection.prefixes.is_empty());
        assert!(h.m().detection.runners.is_empty());
        h.app.model_mut().platform_is_windows = true;
        assert!(!h.m().show_linux_section());
        assert!(!h.m().show_legacy_wine_controls());

        let ctx = egui::Context::default();
        for tab in [Tab::Main, Tab::Settings] {
            h.app.apply(Action::SelectTab(tab));
            ctx.run_ui(egui::RawInput::default(), |_ui| h.app.update(&ctx))
                .drop_without_applying_deltas();
        }
        assert_eq!(
            ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
            theme::CARD
        );

        let second_ctx = egui::Context::default();
        second_ctx
            .run_ui(egui::RawInput::default(), |_ui| h.app.update(&second_ctx))
            .drop_without_applying_deltas();
        assert_eq!(
            second_ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
            theme::CARD
        );
    }

    fn collect_text_shapes(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos)),
            egui::Shape::Vec(shapes) => {
                for child in shapes {
                    collect_text_shapes(child, out);
                }
            }
            _ => {}
        }
    }

    fn rendered_texts(app: &mut LauncherApp) -> Vec<(String, egui::Pos2)> {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 640.0),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(raw_input, |_ui| app.update(&ctx));
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect_text_shapes(&clipped.shape, &mut texts);
        }
        output.drop_without_applying_deltas();
        texts
    }

    #[test]
    fn main_screen_omits_top_tab_bar_while_saves_and_settings_keep_it() {
        let mut h = Harness::with(|s| s.status.channel = "test".into());

        h.app.apply(Action::SelectTab(Tab::Main));
        let main_texts = rendered_texts(&mut h.app);
        assert!(main_texts
            .iter()
            .any(|(text, pos)| text == "Channel: test" && pos.x < 220.0 && pos.y < 80.0));
        for tab in Tab::ALL {
            let top_hit = main_texts
                .iter()
                .any(|(text, pos)| text == tab.label() && pos.y < 100.0);
            assert!(
                !top_hit,
                "Main screen must not render top nav tab {:?}",
                tab.label()
            );
        }
        assert!(
            !main_texts.iter().any(|(text, _)| text == "Main"),
            "Main screen must not render a redundant Main tab label"
        );
        for label in ["Install Folder", "Host", "Saves", "Settings"] {
            let bottom_hit = main_texts
                .iter()
                .any(|(text, pos)| text == label && pos.y > 500.0);
            assert!(
                bottom_hit,
                "Main screen must keep {label} in the bottom action row"
            );
        }

        for tab in [Tab::Host, Tab::Saves, Tab::Settings] {
            h.app.apply(Action::SelectTab(tab));
            let texts = rendered_texts(&mut h.app);
            for nav in Tab::ALL {
                let header_hit = texts
                    .iter()
                    .any(|(text, pos)| text == nav.label() && pos.y < 60.0);
                assert!(
                    header_hit,
                    "{tab:?} screen must keep {:?} in the top navigation bar",
                    nav.label()
                );
            }
        }
    }

    fn set_mock_node_state(app: &mut LauncherApp, state: node_supervisor::NodeState) {
        {
            let handle = app.node_supervisor.status_handle();
            let mut st = handle.lock().unwrap();
            st.state = state;
        }
        app.drain();
    }

    #[test]
    fn close_after_play_stays_open_while_hosting_and_closes_when_idle() {
        let mut h = Harness::new();
        h.act(Action::SetCloseAfterPlay(true));
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        assert!(h.app.is_busy());

        h.act(Action::Play);
        assert!(!h.app.wants_close());
        assert_eq!(
            h.m().host.notice.as_deref(),
            Some("Keeping launcher open while hosting a game node")
        );
        assert!(h.log_has("Keeping launcher open while hosting a game node"));

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        h.state.lock().unwrap().status.game_running = false;
        h.act(Action::Refresh);
        h.act(Action::Play);
        h.game_got_going();
        assert!(h.app.wants_close());
    }

    #[test]
    fn on_close_requested_allows_idle_exit_and_defers_while_draining() {
        let mut h = Harness::new();
        assert!(h.app.on_close_requested());
        assert!(!h.m().host.closing_after_drain);
        assert!(!h.app.wants_close());

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        assert!(!h.app.on_close_requested());
        assert!(h.m().host.closing_after_drain);
        assert!(h.app.is_busy());
        assert!(!h.app.wants_close());
        assert_eq!(
            h.m().host.notice.as_deref(),
            Some("Draining hosted game node before exit...")
        );

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Draining);
        assert!(!h.app.wants_close());
        assert!(h.app.is_busy());

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        assert!(!h.m().host.closing_after_drain);
        assert!(h.app.wants_close());
        assert!(!h.app.is_busy());
    }

    #[test]
    fn update_repair_and_uninstall_drain_hosted_node_before_dispatching() {
        let mut h = Harness::new();
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);

        h.app.apply(Action::Install);
        assert!(!h.called("install"));
        assert!(matches!(
            h.m().host.pending_after_drain,
            Some(PendingAfterDrain::Install(ref req)) if req.mode == InstallMode::Update
        ));
        assert!(h
            .m()
            .host
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("Draining hosted game node before updating")));
        assert!(h.app.is_busy());

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        h.settle();
        assert!(h.called("install"));
        assert_eq!(h.m().host.pending_after_drain, None);

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        h.app.apply(Action::Repair);
        assert!(matches!(
            h.m().host.pending_after_drain,
            Some(PendingAfterDrain::Install(ref req)) if req.mode == InstallMode::Repair
        ));
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        h.settle();
        assert_eq!(
            h.state
                .lock()
                .unwrap()
                .install_requests
                .last()
                .map(|r| r.mode),
            Some(InstallMode::Repair)
        );

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        h.app.apply(Action::AskUninstall);
        h.app.apply(Action::ConfirmUninstall);
        assert!(!h.called("uninstall"));
        assert_eq!(
            h.m().host.pending_after_drain,
            Some(PendingAfterDrain::Uninstall)
        );
        assert!(h
            .m()
            .host
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("Draining hosted game node before uninstalling")));

        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        h.settle();
        assert!(h.called("uninstall"));
        assert_eq!(h.m().host.pending_after_drain, None);
    }

    #[test]
    fn host_tab_navigation_bundle_picker_and_settings_save() {
        let mut h = Harness::new();
        h.app.apply(Action::SelectTab(Tab::Host));
        assert_eq!(h.m().tab, Tab::Host);

        h.app
            .set_file_picker(|_| Some(PathBuf::from("/tmp/realm-node.bundle")));
        h.act(Action::HostPickBundle);
        assert_eq!(h.m().host.bundle_path_text, "/tmp/realm-node.bundle");

        let host_settings = HostNodeSettings {
            region: "eu-west".into(),
            label: "sanctuary-node".into(),
            max_seats: 48,
            game_slots: 12,
            listen_port: 4123,
            auto_start: true,
            bundle_path: Some(PathBuf::from("/tmp/realm-node.bundle")),
            extra: Default::default(),
        };
        h.act(Action::HostSaveSettings(host_settings.clone()));
        assert_eq!(h.m().settings.host_node, host_settings);
        assert_eq!(
            h.state
                .lock()
                .unwrap()
                .saved_settings
                .last()
                .unwrap()
                .host_node,
            host_settings
        );
        assert_eq!(h.m().host.region, "eu-west");
        assert_eq!(h.m().host.label, "sanctuary-node");
        assert_eq!(h.m().host.max_seats, 48);
        assert_eq!(h.m().host.game_slots, 12);
        assert_eq!(h.m().host.listen_port_text, "4123");
        assert!(h.m().host.auto_start);

        h.app.apply(Action::SelectTab(Tab::Main));
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        let live_main_texts = rendered_texts(&mut h.app);
        assert!(live_main_texts
            .iter()
            .any(|(text, pos)| text == "Host (Live)" && pos.y > 500.0));
    }

    #[test]
    fn poll_completes_deferred_close_without_rendering_and_wants_close_observes_stop() {
        let mut h = Harness::new();
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        assert!(!h.app.on_close_requested());
        assert!(h.m().host.closing_after_drain);
        assert!(!h.app.wants_close());

        {
            let handle = h.app.node_supervisor.status_handle();
            handle.lock().unwrap().state = node_supervisor::NodeState::Stopped;
        }
        assert!(h.app.wants_close());
        h.app.poll();
        assert!(!h.m().host.closing_after_drain);
        assert_eq!(h.m().host.notice, None);
        assert!(h.m().wants_close);
        assert!(h.app.wants_close());
    }

    #[test]
    fn pending_after_drain_blocks_other_actions_and_dispatches_once_stopped() {
        let mut h = Harness::new();
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);

        h.app.apply(Action::Install);
        assert!(matches!(
            h.m().host.pending_after_drain,
            Some(PendingAfterDrain::Install(ref req)) if req.mode == InstallMode::Update
        ));
        assert!(h.m().is_busy());
        assert_eq!(
            h.m().busy_reason().as_deref(),
            Some("draining hosted game node")
        );

        let calls_before = h.calls().len();
        h.app.apply(Action::Refresh);
        h.app.apply(Action::BackupNow);
        h.app.apply(Action::CleanCache);
        h.app.apply(Action::SetVia(TransportVia::Objects));
        h.app.apply(Action::AskUninstall);
        assert_eq!(h.m().dialog, None);
        h.app.model.dialog = Some(Dialog::UninstallStep1);
        h.app.apply(Action::ConfirmUninstall);
        assert_eq!(h.m().dialog, Some(Dialog::UninstallStep1));
        h.app.model.dialog = None;
        h.app.apply(Action::Repair);
        assert_eq!(h.app.worker.in_flight(), 0);
        assert_eq!(h.calls().len(), calls_before);
        assert!(matches!(
            h.m().host.pending_after_drain,
            Some(PendingAfterDrain::Install(ref req)) if req.mode == InstallMode::Update
        ));

        h.app.model.busy = Some(Op::Refresh);
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        assert!(matches!(
            h.m().host.pending_after_drain,
            Some(PendingAfterDrain::Install(ref req)) if req.mode == InstallMode::Update
        ));
        assert!(!h.called("install"));

        h.app.model.busy = None;
        h.app.poll();
        h.settle();
        assert!(h.called("install"));
        assert_eq!(h.m().host.pending_after_drain, None);
        assert_eq!(h.m().host.notice, None);
    }

    #[test]
    fn stale_host_notices_clear_when_hosted_node_stops() {
        let mut h = Harness::new();
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        h.app.apply(Action::HostDrainAndStop);
        assert_eq!(
            h.m().host.notice.as_deref(),
            Some("Draining hosted game node...")
        );
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        assert_eq!(h.m().host.notice, None);

        h.act(Action::SetCloseAfterPlay(true));
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Running);
        h.act(Action::Play);
        assert_eq!(
            h.m().host.notice.as_deref(),
            Some("Keeping launcher open while hosting a game node")
        );
        set_mock_node_state(&mut h.app, node_supervisor::NodeState::Stopped);
        assert_eq!(h.m().host.notice, None);

        let bad_port = HostNodeSettings {
            listen_port: 0,
            ..Default::default()
        };
        h.app.apply(Action::HostSaveSettings(bad_port));
        assert!(h.m().host.notice.is_some());
        h.app.poll();
        assert!(h.m().host.notice.is_some());
    }

    #[test]
    fn build_host_start_params_wires_community_bundle_realm_and_cookie_inputs() {
        let mut h = Harness::with_realm();
        h.app.model.settings.cookie_path = Some(PathBuf::from("/opt/pfx/cookie.bin"));
        h.app.model.settings.machine_guid =
            Some("00112233-4455-6677-8899-aabbccddeeff".into());
        h.app.model.settings.volume_serial = Some("DEADBEEF".into());
        h.app.model.settings.prefix = Some(PathBuf::from("/opt/pfx"));
        h.app.model.host.bundle_path_text = "/tmp/saved-operator.bundle".into();
        h.app
            .model
            .host
            .set_enrollment_mode(EnrollmentMode::CommunityAutoEnroll);

        let empty_params = h.app.build_host_start_params().unwrap();
        assert_eq!(
            empty_params.enrollment_mode,
            EnrollmentMode::CommunityAutoEnroll
        );
        assert_eq!(empty_params.config.bundle_path, None);
        assert!(empty_params.credentials.is_none());
        assert_eq!(
            empty_params.realm.as_ref().map(|r| r.host.as_str()),
            Some("realm.example.invalid")
        );
        assert_eq!(
            empty_params.install_dir,
            Some(PathBuf::from("/games/example"))
        );
        assert_eq!(
            empty_params.cookie_inputs.cookie_path,
            Some(PathBuf::from("/opt/pfx/cookie.bin"))
        );
        assert_eq!(
            empty_params.cookie_inputs.machine_guid.as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );
        assert_eq!(
            empty_params.cookie_inputs.volume_serial.as_deref(),
            Some("DEADBEEF")
        );
        assert_eq!(
            empty_params.cookie_inputs.wine_prefix,
            Some(PathBuf::from("/opt/pfx"))
        );
        assert_eq!(
            empty_params.cookie_inputs.d2r_dir,
            Some(PathBuf::from("/d2r"))
        );

        let sample_pw = "My-Example-Fixture-Pass-123!";
        h.app.model.host.account = "  player-one  ".into();
        h.app.model.host.password = node_supervisor::Zeroizing::new(sample_pw.into());

        let community_params = h.app.build_host_start_params().unwrap();
        assert_eq!(
            community_params.enrollment_mode,
            EnrollmentMode::CommunityAutoEnroll
        );
        assert_eq!(community_params.config.bundle_path, None);
        let creds = community_params.credentials.as_ref().unwrap();
        assert_eq!(creds.account, "player-one");
        assert_eq!(creds.password.as_str(), sample_pw);
        let dbg = format!("{community_params:?}");
        assert!(!dbg.contains(sample_pw), "{dbg}");
        assert!(!dbg.contains("00112233-4455-6677-8899-aabbccddeeff"), "{dbg}");
        assert!(!dbg.contains("DEADBEEF"), "{dbg}");

        h.app
            .model
            .host
            .set_enrollment_mode(EnrollmentMode::BundleFile);
        let bundle_params = h.app.build_host_start_params().unwrap();
        assert_eq!(bundle_params.enrollment_mode, EnrollmentMode::BundleFile);
        assert_eq!(
            bundle_params.config.bundle_path,
            Some(PathBuf::from("/tmp/saved-operator.bundle"))
        );
        assert!(bundle_params.credentials.is_none());

        let host_settings = h
            .app
            .model
            .host
            .draft_settings(&h.app.model.settings.host_node)
            .unwrap();
        h.act(Action::HostSaveSettings(host_settings));
        assert_eq!(h.m().host.account, "  player-one  ");
        assert_eq!(h.m().host.password.as_str(), sample_pw);
        let saved_json =
            serde_json::to_string(h.state.lock().unwrap().saved_settings.last().unwrap()).unwrap();
        assert!(!saved_json.contains(sample_pw), "{saved_json}");
    }

    #[test]
    fn diagnostics_open_log_folders_and_surface_errors() {
        let mut h = Harness::new();
        h.act(Action::OpenLauncherLogs);
        h.act(Action::OpenClientLogs);
        assert_eq!(
            h.state.lock().unwrap().opened_folders,
            vec![
                PathBuf::from("/data/logs"),
                PathBuf::from("/home/user/.d2r-client"),
            ]
        );
        assert!(!h.app.is_busy());
        assert_eq!(h.m().last_action_error, None);

        h.state.lock().unwrap().fail = Some("client_settings_dir");
        h.act(Action::OpenClientLogs);
        assert!(h
            .m()
            .last_action_error
            .as_deref()
            .is_some_and(|e| e.contains("Cannot locate client logs folder")));
        assert!(h.log_has("Cannot locate client logs folder"));

        h.state.lock().unwrap().fail = Some("open_folder");
        h.act(Action::OpenLauncherLogs);
        assert!(h
            .m()
            .last_action_error
            .as_deref()
            .is_some_and(|e| e.contains("/data/logs") && e.contains("refused")));
    }

    #[test]
    fn a_crash_asks_without_a_dialog_and_leaves_play_free() {
        let mut h = Harness::with(|s| s.game_end = Some(GameEnd::Crashed));
        h.act(Action::Play);
        assert!(h.m().crash_question);
        assert_eq!(h.m().dialog, None);
        assert_eq!(h.m().play_problem, Some(GameEnd::Crashed));
        assert_eq!(h.m().play_blocked(), None);
        assert!(h.log_has(screens::CRASH_TEXT));

        h.act(Action::Play);
        assert!(h.m().crash_question, "playing again does not take the question away");
        h.act(Action::DismissCrash);
        assert!(!h.m().crash_question);
        assert_eq!(h.m().play_problem, None);

        for end in [GameEnd::Closed, GameEnd::SignIn, GameEnd::Failed] {
            let mut h = Harness::with(|s| s.game_end = Some(end));
            h.act(Action::Play);
            assert!(!h.m().crash_question, "{end:?}");
        }
    }

    #[test]
    fn the_report_runs_in_the_background_and_then_shows_its_files() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut h = Harness::with(|s| s.report_gate = Some(rx));
        h.app.model.crash_question = true;
        h.act(Action::AskReport);
        assert_eq!(h.m().dialog, Some(Dialog::ReportAsk));
        h.app.model.report_text = "opened the stash".into();
        h.app.apply(Action::CreateReport);
        assert_eq!(h.started.recv_timeout(Duration::from_secs(10)), Ok("create_report"));
        assert_eq!(h.m().busy, Some(Op::CreateReport));
        assert_eq!(h.m().dialog, None);

        tx.send(()).unwrap();
        h.settle();
        let report = h.state.lock().unwrap().report.clone();
        assert_eq!(h.m().dialog, Some(Dialog::ReportReady(report.clone())));
        assert_eq!(h.state.lock().unwrap().report_requests, vec![("opened the stash".to_string(), true)]);
        assert_eq!(h.state.lock().unwrap().shown_files, vec![report.path.clone()]);
        assert!(!h.m().crash_question && h.m().report_text.is_empty());
        assert!(h.log_has("Created the report /data/logs/EX-report-20261220-120000.zip."));

        h.act(Action::OpenReport(report.path.clone()));
        h.act(Action::ShowReport(report.path.clone()));
        assert_eq!(h.state.lock().unwrap().shown_files.len(), 3);
        h.act(Action::OpenLink("https://chat.example.invalid/x".into()));
        assert_eq!(h.state.lock().unwrap().opened_urls, vec!["https://chat.example.invalid/x".to_string()]);

        h.state.lock().unwrap().fail = Some("show_file");
        h.act(Action::CreateReport);
        let (text, tone) = h.m().diagnostics_status.clone().unwrap();
        assert!(tone == Tone::Warn && text.contains("could not be opened"), "{text}");
        assert!(matches!(h.m().dialog, Some(Dialog::ReportReady(_))));

        h.state.lock().unwrap().fail = Some("create_report");
        h.app.model.dialog = None;
        h.app.model.crash_question = true;
        h.act(Action::CreateReport);
        let (text, tone) = h.m().diagnostics_status.clone().unwrap();
        assert!(tone == Tone::Error && text.contains("Creating the report failed:"), "{text}");
        assert!(h.m().crash_question && h.m().dialog.is_none());
    }

    #[test]
    fn a_report_is_sent_while_play_stays_free_and_can_be_stopped_and_deleted() {
        let mut h = Harness::new();
        let path = h.state.lock().unwrap().report.path.clone();
        h.act(Action::SendReport(path.clone()));
        assert!(h.m().report_task.is_none() && h.m().sent_reports.is_empty(), "no upload address, nothing is sent");

        h.app.model.brand.links.report_upload = "https://example.invalid/reports/".into();
        h.app.model.settings.close_after_play = true;
        let (tx, rx) = std::sync::mpsc::channel();
        h.state.lock().unwrap().send_gate = Some(rx);
        h.app.apply(Action::SendReport(path.clone()));
        h.app.apply(Action::SendReport(path.clone()));
        h.app.apply(Action::DeleteReport(path.clone()));
        assert!(matches!(h.m().report_task, Some(ReportTask::Sending { .. })));
        assert_eq!((h.m().busy, h.m().play_blocked()), (None, None));
        h.app.apply(Action::Play);
        while !h.called("play") || h.m().busy.is_some() {
            let msg = h.app.worker.recv_timeout(Duration::from_secs(10)).expect("Play must not wait for the upload");
            h.app.handle(msg);
        }
        h.app.close_after_play();
        assert!(!h.m().wants_close, "closing would break the upload off");
        tx.send(()).unwrap();
        h.settle();
        assert_eq!(h.m().report_task, None);
        assert_eq!(h.m().sent_report(&path).map(|r| r.code.as_str()), Some("EX-7KQ4-M2XD"));
        assert_eq!(h.m().sent_reports.len(), 1);
        assert!(h.log_has("EX-7KQ4-M2XD"));

        h.state.lock().unwrap().send_problem = Some(Error::Http { status: 0, url: String::new(), message: String::new() });
        h.act(Action::DeleteReport(path.clone()));
        assert!(h.m().sent_report(&path).is_some() && h.log_has("The report was not deleted. The server could not be reached."));
        h.act(Action::DeleteReport(path.clone()));
        assert!(h.m().sent_reports.is_empty() && h.log_has("being deleted from our Discord"));

        let (_tx, rx) = std::sync::mpsc::channel();
        h.state.lock().unwrap().send_gate = Some(rx);
        h.app.apply(Action::SendReport(path.clone()));
        h.app.apply(Action::StopReport);
        h.settle();
        assert_eq!(h.m().report_task, None);
        assert_eq!(h.m().report_notice.as_ref().map(|(p, _, tone)| (p, *tone)), Some((&path, Tone::Warn)));
    }

    #[test]
    fn the_game_is_polled_while_a_report_is_on_its_way() {
        let mut h = Harness::new();
        h.app.model.brand.links.report_upload = "https://example.invalid/reports/".into();
        let path = h.state.lock().unwrap().report.path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        h.state.lock().unwrap().send_gate = Some(rx);
        assert!(!h.app.is_busy());
        h.app.apply(Action::SendReport(path));
        assert_eq!((h.app.worker.in_flight(), h.app.worker.reports_in_flight()), (0, 1));
        assert!(h.app.is_busy(), "the progress bar needs frequent repaints");

        h.state.lock().unwrap().status.game_running = true;
        h.app.tick(Instant::now() + Duration::from_secs(4));
        assert_eq!(h.app.worker.in_flight(), 1, "the poll was sent");
        while h.app.worker.in_flight() > 0 {
            let msg = h.app.worker.recv_timeout(Duration::from_secs(10)).expect("the poll must not wait for the upload");
            h.app.handle(msg);
        }
        assert!(h.m().status.as_ref().unwrap().game_running);
        assert!(matches!(h.m().report_task, Some(ReportTask::Sending { .. })), "still uploading");
        tx.send(()).unwrap();
        h.settle();
        assert!(h.m().sent_reports.len() == 1 && !h.app.is_busy());
    }

    #[test]
    fn a_crash_while_sending_or_deleting_is_shown_and_can_be_tried_again() {
        let mut h = Harness::new();
        h.app.model.brand.links.report_upload = "https://example.invalid/reports/".into();
        let path = h.state.lock().unwrap().report.path.clone();
        h.state.lock().unwrap().courier_panics = true;
        h.act(Action::SendReport(path.clone()));
        assert!(h.m().report_task.is_none() && h.log_has("The report was not sent. Internal error"));
        h.act(Action::SendReport(path.clone()));
        assert!(h.m().sent_report(&path).is_some());

        h.state.lock().unwrap().courier_panics = true;
        h.act(Action::DeleteReport(path.clone()));
        assert!(h.m().report_task.is_none() && h.log_has("The report was not deleted. Internal error"));
        assert!(h.m().sent_report(&path).is_some());
        h.act(Action::DeleteReport(path));
        assert!(h.m().sent_reports.is_empty());
    }

    #[test]
    fn opening_logs_while_install_runs_succeeds_immediately_and_preserves_stop() {
        let mut h = Harness::with(|s| s.block_install = true);
        h.app.apply(Action::Install);
        assert_eq!(
            h.started.recv_timeout(Duration::from_secs(10)),
            Ok("install")
        );

        h.app.apply(Action::OpenLauncherLogs);
        h.app.apply(Action::OpenClientLogs);
        while h.app.worker.in_flight() > 1 {
            let msg = h
                .app
                .worker
                .recv_timeout(Duration::from_secs(5))
                .expect("silent log opens must not stall behind install");
            h.app.handle(msg);
        }
        assert_eq!(
            h.state.lock().unwrap().opened_folders,
            vec![
                PathBuf::from("/data/logs"),
                PathBuf::from("/home/user/.d2r-client"),
            ]
        );
        assert_eq!(h.m().busy, Some(Op::Install(InstallMode::Update)));

        h.app.apply(Action::Stop);
        h.settle();
        assert!(h.state.lock().unwrap().install_cancelled);
        assert_eq!(h.m().busy, None);
        assert!(h.log_has("was cancelled"));
    }
}
