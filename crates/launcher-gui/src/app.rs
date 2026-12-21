//! Launcher application state: the worker, the model and the action handling behind the screens.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Frame, Id, LayerId, Margin, Panel, UiBuilder};
use launcher_core::brand::Brand;
use launcher_core::datadir;
use launcher_core::error::Result;
use launcher_core::events::Event;
use launcher_core::types::{
    InstallMode, InstallRequest, Options, PrefixSetupRequest, RunnerChoice, Settings,
};

use crate::assets::{self, BrandTextures, EmbeddedBrandAssets};
use crate::screens::{self, Action, Dialog, Model, Progress, Tab};
use crate::theme::{self, Tone};
use crate::worker::{self, Backend, Command, Done, Msg, Op, Outcome, RealBackend, Worker};
use crate::UiApp;

/// How often `game_running` is polled while idle (port of `GameStateChanged`).
pub const GAME_POLL_INTERVAL: Duration = Duration::from_secs(3);

type FolderPicker = Box<dyn FnMut(&str) -> Option<PathBuf>>;
type FilePicker = Box<dyn FnMut(&str) -> Option<PathBuf>>;

enum PickTarget {
    GameDir,
    InstallDir,
    CookiePath,
}

struct PendingPick {
    target: PickTarget,
    title: &'static str,
}

static NEXT_CTX_TOKEN: AtomicU64 = AtomicU64::new(1);

pub struct LauncherApp {
    model: Model,
    worker: Worker,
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
        let mut app = LauncherApp {
            model,
            worker: Worker::spawn(backend),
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

    /// Submit a command; an operation is refused while another one runs.
    fn start(&mut self, cmd: Command) -> bool {
        if let Some(op) = cmd.op() {
            if let Some(running) = self.model.busy {
                self.model.push_log(
                    Tone::Warn,
                    format!(
                        "{} is not possible while {} is in progress.",
                        op.label(),
                        running.label()
                    ),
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
    }

    /// The 3 s game-state timer: only while nothing else is running.
    pub fn tick(&mut self, now: Instant) {
        if now.duration_since(self.model.last_poll) < GAME_POLL_INTERVAL {
            return;
        }
        if self.model.busy.is_some() || self.worker.in_flight() > 0 {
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
        let req = InstallRequest {
            mode,
            via: self.model.settings.via,
            replace: false,
        };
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
                    self.model.cookie_path_edit = path.display().to_string();
                    self.save_settings(|s| s.cookie_path = Some(path));
                }
            }
        }
        true
    }

    /// One user action; blocked actions are ignored exactly like their disabled buttons.
    pub fn apply(&mut self, action: Action) {
        match action {
            Action::SelectTab(tab) => self.model.tab = tab,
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
                self.queue_pick(PickTarget::GameDir, "Choose the Diablo II: Resurrected folder");
            }
            Action::SetInstallDir(path) => {
                self.save_settings(|s| s.install_dir = Some(path));
            }
            Action::BrowseInstallDir => {
                self.queue_pick(PickTarget::InstallDir, "Choose the install folder");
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
            Action::CloseLauncher => self.model.wants_close = true,
            Action::BackupNow => {
                self.start(Command::BackupSaves);
            }
            Action::AskRestore(name) => {
                if self.model.busy.is_none()
                    && !self.model.status.as_ref().is_some_and(|s| s.game_running)
                {
                    self.model.dialog = Some(Dialog::RestoreConfirm(name));
                }
            }
            Action::ConfirmRestore => {
                if let Some(Dialog::RestoreConfirm(name)) = self.model.dialog.take() {
                    self.start(Command::RestoreSave(name));
                }
            }
            Action::OpenSavesFolder => {
                let dir = datadir::save_copies_dir(&self.model.data_dir);
                self.start(Command::OpenFolder(dir));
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
                self.queue_pick(PickTarget::CookiePath, "Choose Battle.net cookie.bin");
            }
            Action::ClearCookiePath => {
                self.model.cookie_path_edit.clear();
                if self.model.settings.cookie_path.is_some() {
                    self.save_settings(|s| s.cookie_path = None);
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
                self.model.machine_guid_edit.clear();
                if self.model.settings.machine_guid.is_some() {
                    self.save_settings(|s| s.machine_guid = None);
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
                self.model.volume_serial_edit.clear();
                if self.model.settings.volume_serial.is_some() {
                    self.save_settings(|s| s.volume_serial = None);
                }
            }
            Action::CleanCache => {
                self.start(Command::CleanCache);
            }
            Action::AskUninstall => {
                if self.model.busy.is_none() {
                    self.model.dialog = Some(Dialog::UninstallStep1);
                }
            }
            Action::ConfirmUninstall => {
                if self.model.dialog == Some(Dialog::UninstallStep1) {
                    self.model.dialog = None;
                    self.start(Command::Uninstall);
                }
            }
            Action::ConfirmCleanup => {
                if self.model.dialog == Some(Dialog::UninstallStep2) {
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
            Msg::GameRunning(running) => {
                if let Some(status) = &mut m.status {
                    if status.game_running != running {
                        status.game_running = running;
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
            Msg::Finished { op, outcome } => self.finished(op, outcome),
            Msg::Idle => {}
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
                m.last_action_error = Some(message);
            }
            Outcome::Done(done) => self.done(*done),
        }
    }

    fn done(&mut self, done: Done) {
        let m = &mut self.model;
        match done {
            Done::Refreshed | Done::SettingsSaved => self.maybe_auto_self_update(),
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
                    Some(pid) => m.push_log(Tone::Ok, format!("The game started (process {pid}).")),
                    None => m.push_log(Tone::Info, "The game command was planned."),
                }
                for warning in &report.warnings {
                    m.push_log(Tone::Warn, format!("Note: {}", warning.message));
                }
                if m.settings.close_after_play {
                    m.wants_close = true;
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
        }
    }

    fn maybe_auto_self_update(&mut self) {
        if !self.model.settings.auto_update_launcher
            || self.model.busy.is_some()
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
            self.worker
                .set_repaint(Arc::new(move || wake_ctx.request_repaint()));
            self.textures = BrandTextures::new();
        }
        self.textures.ensure_loaded(ctx, &self.brand_assets);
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
        screens::show_dialog(ctx, &self.model, &mut out);
        for action in out {
            self.apply(action);
        }

        ctx.request_repaint_after(if self.is_busy() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(1)
        });
    }

    fn is_busy(&self) -> bool {
        self.model.busy.is_some() || self.worker.in_flight() > 0
    }

    fn run_pending_pick(&mut self, parent: Option<&winit::window::Window>) -> bool {
        LauncherApp::run_pending_pick(self, parent)
    }

    fn wants_close(&self) -> bool {
        self.model.wants_close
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
            while self.app.worker.in_flight() > 0 {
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
        assert!(h.log_has("The game started"));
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
        assert!(h.app.wants_close());

        let mut h = Harness::new();
        h.act(Action::SetCloseAfterPlay(true));
        h.state.lock().unwrap().fail = Some("play");
        h.act(Action::Play);
        assert!(!h.app.wants_close());
        assert!(h.log_has("failed"));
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
        for dialog in [
            Dialog::UninstallStep1,
            Dialog::UninstallStep2,
            Dialog::RestoreConfirm("copy".into()),
        ] {
            h.app.model.dialog = Some(dialog);
            frame(&mut h);
        }
        h.app.model.dialog = None;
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
        for label in ["Saves", "Settings"] {
            let bottom_hit = main_texts
                .iter()
                .any(|(text, pos)| text == label && pos.y > 500.0);
            assert!(
                bottom_hit,
                "Main screen must keep {label} in the bottom action row"
            );
        }

        for tab in [Tab::Saves, Tab::Settings] {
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
}
