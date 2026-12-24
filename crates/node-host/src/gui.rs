use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{
    Align, Color32, CornerRadius, DragValue, Frame, Grid, Id, LayerId, Layout, Margin, Panel,
    RichText, ScrollArea, Stroke, TextEdit, Ui, UiBuilder,
};
use launcher_core::brand::Brand;
use launcher_gui::assets::{self, EmbeddedBrandAssets};
use launcher_gui::theme::{self, Tone};
use launcher_gui::UiApp;
use node_supervisor::identity::ensure_node_identity_with_scrub;
use node_supervisor::supervisor::format_lease_countdown;
use node_supervisor::{
    discover, load_community_meta, probe_reachability, sync_staged_server, DiscoveredPaths,
    DiscoveryOverrides, EnrollmentCredentials, EnrollmentMode, LinkBundle, LinkState, LogStream,
    NodeConfig, NodeIdentity, NodeState, NodeStatus, NodeSupervisor, ReachabilityReport,
    ReachabilityStatus, StartParams, Zeroizing, MAX_GAME_SLOTS, MAX_SEATS, MIN_GAME_SLOTS,
    MIN_SEATS, STAGED_SERVER_FILENAME,
};

use crate::cli::{parse_realm_host, CliArgs, EnrollmentOverrides};

static NEXT_CTX_TOKEN: AtomicU64 = AtomicU64::new(1);

enum BgEvent {
    Reachability(ReachabilityReport),
    Identity(std::result::Result<NodeIdentity, String>),
}

#[derive(Clone, Copy)]
enum PickTarget {
    D2rDir,
    InstallDir,
    ModsDir,
    BundleFile,
}

struct PendingPick {
    target: PickTarget,
    title: &'static str,
}

pub struct NodeHostApp {
    brand: Brand,
    brand_assets: EmbeddedBrandAssets,
    data_dir_override: Option<PathBuf>,
    enrollment_overrides: EnrollmentOverrides,
    discovered: DiscoveredPaths,
    d2r_dir_edit: String,
    install_dir_edit: String,
    mods_dir_edit: String,
    enrollment_mode: EnrollmentMode,
    account_edit: String,
    password_edit: Zeroizing<String>,
    region_edit: String,
    label_edit: String,
    bundle_edit: String,
    max_seats: u16,
    game_slots: u16,
    listen_port: u16,
    identity_fp: Option<String>,
    identity_error: Option<String>,
    identity_checking: bool,
    reachability: ReachabilityReport,
    reachability_checking: bool,
    bundle_preview: Option<std::result::Result<(String, u32, String), String>>,
    ui_error: Option<String>,
    supervisor: NodeSupervisor,
    bg_tx: Sender<BgEvent>,
    bg_rx: Receiver<BgEvent>,
    repaint_ctx: Arc<Mutex<Option<egui::Context>>>,
    pending_pick: Option<PendingPick>,
    closing: bool,
    wants_close: bool,
    ctx_token: u64,
    active_ctx_id: Option<u64>,
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn opt_path_string(path: Option<&Path>) -> String {
    path.map_or_else(String::new, |p| p.display().to_string())
}

fn non_empty_path(text: &str) -> Option<PathBuf> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

fn preview_bundle(path_text: &str) -> Option<std::result::Result<(String, u32, String), String>> {
    let path = non_empty_path(path_text)?;
    match LinkBundle::load_file(&path) {
        Ok(b) => Some(Ok((b.node_id.clone(), b.gsid, b.node_cert_fingerprint_hex()))),
        Err(err) => Some(Err(err.to_string())),
    }
}

fn request_ui_repaint(slot: &Arc<Mutex<Option<egui::Context>>>) {
    if let Some(ctx) = slot.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.request_repaint();
    }
}

/// Room beside a path field for its label, Browse button, status badge and gaps.
const PATH_ROW_RESERVED: f32 = 340.0;

fn card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(theme::CARD)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).color(theme::GOLD).strong());
            ui.add_space(4.0);
            add(ui)
        })
        .inner
}

fn state_tone(state: &NodeState) -> Tone {
    match state {
        NodeState::Stopped => Tone::Muted,
        NodeState::Starting => Tone::Info,
        NodeState::Running => Tone::Ok,
        NodeState::Draining => Tone::Warn,
        NodeState::Error(_) => Tone::Error,
    }
}

fn link_tone(state: &LinkState) -> Tone {
    match state {
        LinkState::Disconnected => Tone::Muted,
        LinkState::Connecting | LinkState::Listening => Tone::Info,
        LinkState::Linked => Tone::Ok,
        LinkState::Draining => Tone::Warn,
        LinkState::Refused(_) => Tone::Error,
    }
}

fn reachability_tone(status: ReachabilityStatus) -> Tone {
    match status {
        ReachabilityStatus::Checking => Tone::Info,
        ReachabilityStatus::Ipv6DirectReady | ReachabilityStatus::Ipv4NatPunchReady => Tone::Ok,
        ReachabilityStatus::NoGlobalIpv6Udp4000 => Tone::Warn,
    }
}

fn stream_color(stream: LogStream) -> Color32 {
    match stream {
        LogStream::System => theme::GOLD,
        LogStream::Stdout => theme::TEXT,
        LogStream::Stderr => theme::ERR,
    }
}

impl NodeHostApp {
    pub fn new(brand: Brand, cli: &CliArgs) -> std::result::Result<Self, String> {
        let discovered = discover(&brand, &cli.discovery_overrides())
            .map_err(|e| format!("failed to discover launcher paths: {e}"))?;

        let mut cfg = NodeConfig::from(&discovered.saved_host_settings);
        cli.apply_to_config(&mut cfg);
        let listen_port = if cfg.listen_port == 0 {
            node_supervisor::DEFAULT_LISTEN_PORT
        } else {
            cfg.listen_port
        };

        let d2r_dir_edit = opt_path_string(
            cfg.d2r_dir_override
                .as_deref()
                .or(discovered.d2r_dir.as_deref()),
        );
        let install_dir_edit = opt_path_string(
            cfg.install_dir_override
                .as_deref()
                .or(discovered.install_dir.as_deref()),
        );
        let mods_dir_edit = opt_path_string(
            cfg.mods_dir_override
                .as_deref()
                .or(discovered.mods_dir.as_deref()),
        );
        let bundle_edit = opt_path_string(cfg.bundle_path.as_deref());
        let bundle_preview = preview_bundle(&bundle_edit);
        let enrollment_mode =
            cli.resolve_enrollment_mode(discovered.saved_host_settings.bundle_path.as_deref());
        let account_edit = cli
            .account
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                load_community_meta(&discovered.node_dir).and_then(|meta| meta.account)
            })
            .unwrap_or_default();

        let brand_assets = assets::active_embedded_assets(&brand.product_id);
        let repaint_ctx: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
        let cb_ctx = Arc::clone(&repaint_ctx);
        let supervisor = NodeSupervisor::with_on_change(Arc::new(move || {
            request_ui_repaint(&cb_ctx);
        }));
        let (bg_tx, bg_rx) = mpsc::channel();

        let reachability = ReachabilityReport {
            status: ReachabilityStatus::Checking,
            global_ipv6_addrs: Vec::new(),
            listen_port,
            detail: "Checking network reachability...".to_owned(),
        };

        let mut app = Self {
            brand,
            brand_assets,
            data_dir_override: cli.data_dir.clone(),
            enrollment_overrides: cli.enrollment_overrides(),
            discovered,
            d2r_dir_edit,
            install_dir_edit,
            mods_dir_edit,
            enrollment_mode,
            account_edit,
            password_edit: Zeroizing::new(String::new()),
            region_edit: cfg.region,
            label_edit: cfg.label,
            bundle_edit,
            max_seats: cfg.max_seats.clamp(MIN_SEATS, MAX_SEATS),
            game_slots: cfg.game_slots.clamp(MIN_GAME_SLOTS, MAX_GAME_SLOTS),
            listen_port,
            identity_fp: None,
            identity_error: None,
            identity_checking: false,
            reachability,
            reachability_checking: false,
            bundle_preview,
            ui_error: None,
            supervisor,
            bg_tx,
            bg_rx,
            repaint_ctx,
            pending_pick: None,
            closing: false,
            wants_close: false,
            ctx_token: NEXT_CTX_TOKEN.fetch_add(1, Ordering::Relaxed),
            active_ctx_id: None,
        };

        app.spawn_reachability_check();
        if app.has_server_for_identity() {
            app.spawn_identity_refresh();
        }
        Ok(app)
    }

    fn has_server_for_identity(&self) -> bool {
        self.discovered.source_server_exe.is_some()
            || self
                .discovered
                .node_dir
                .join(STAGED_SERVER_FILENAME)
                .is_file()
    }

    fn current_overrides(&self) -> DiscoveryOverrides {
        DiscoveryOverrides {
            data_dir: self.data_dir_override.clone(),
            install_dir: non_empty_path(&self.install_dir_edit),
            d2r_dir: non_empty_path(&self.d2r_dir_edit),
            mods_dir: non_empty_path(&self.mods_dir_edit),
        }
    }

    fn current_config(&self) -> NodeConfig {
        NodeConfig {
            region: self.region_edit.trim().to_owned(),
            label: self.label_edit.trim().to_owned(),
            max_seats: self.max_seats.clamp(MIN_SEATS, MAX_SEATS),
            game_slots: self.game_slots.clamp(MIN_GAME_SLOTS, MAX_GAME_SLOTS),
            listen_port: self.listen_port.max(1),
            auto_start: false,
            bundle_path: non_empty_path(&self.bundle_edit),
            headless: false,
            d2r_dir_override: non_empty_path(&self.d2r_dir_edit),
            mods_dir_override: non_empty_path(&self.mods_dir_edit),
            install_dir_override: non_empty_path(&self.install_dir_edit),
            data_dir_override: self.data_dir_override.clone(),
        }
    }

    fn redetect_paths(&mut self, clear_edits: bool) {
        let overrides = if clear_edits {
            DiscoveryOverrides {
                data_dir: self.data_dir_override.clone(),
                ..DiscoveryOverrides::default()
            }
        } else {
            self.current_overrides()
        };
        match discover(&self.brand, &overrides) {
            Ok(found) => {
                if clear_edits || self.d2r_dir_edit.trim().is_empty() {
                    self.d2r_dir_edit = opt_path_string(found.d2r_dir.as_deref());
                }
                if clear_edits || self.install_dir_edit.trim().is_empty() {
                    self.install_dir_edit = opt_path_string(found.install_dir.as_deref());
                }
                if clear_edits || self.mods_dir_edit.trim().is_empty() {
                    self.mods_dir_edit = opt_path_string(found.mods_dir.as_deref());
                }
                self.discovered = found;
                self.ui_error = None;
                if self.identity_fp.is_none() && self.has_server_for_identity() {
                    self.spawn_identity_refresh();
                }
            }
            Err(err) => {
                self.ui_error = Some(format!("Discovery failed: {err}"));
            }
        }
    }

    fn spawn_reachability_check(&mut self) {
        if self.reachability_checking {
            return;
        }
        self.reachability_checking = true;
        let port = self.listen_port.max(1);
        self.reachability = ReachabilityReport {
            status: ReachabilityStatus::Checking,
            global_ipv6_addrs: Vec::new(),
            listen_port: port,
            detail: "Checking network reachability...".to_owned(),
        };
        let tx = self.bg_tx.clone();
        let repaint = Arc::clone(&self.repaint_ctx);
        thread::spawn(move || {
            let report = probe_reachability(port);
            let _ = tx.send(BgEvent::Reachability(report));
            request_ui_repaint(&repaint);
        });
    }

    fn spawn_identity_refresh(&mut self) {
        if self.identity_checking || self.supervisor.is_active() {
            return;
        }
        let source_exe = self.discovered.source_server_exe.clone();
        let node_dir = self.discovered.node_dir.clone();
        let identity_dir = self.discovered.identity_dir.clone();
        let staged_path = node_dir.join(STAGED_SERVER_FILENAME);
        if source_exe.is_none() && !staged_path.is_file() {
            self.identity_error =
                Some("d2-server binary not found yet; select the mod install folder.".to_owned());
            return;
        }

        self.identity_checking = true;
        self.identity_error = None;
        let scrub_env_vars = self.enrollment_overrides.scrub_env_vars();
        let tx = self.bg_tx.clone();
        let repaint = Arc::clone(&self.repaint_ctx);
        thread::spawn(move || {
            let result = (|| -> std::result::Result<NodeIdentity, String> {
                let exe = if let Some(src) = source_exe {
                    sync_staged_server(&src, &node_dir)
                        .map_err(|e| e.to_string())?
                        .exe_path
                } else {
                    staged_path
                };
                ensure_node_identity_with_scrub(&exe, &identity_dir, &scrub_env_vars)
                    .map_err(|e| e.to_string())
            })();
            let _ = tx.send(BgEvent::Identity(result));
            request_ui_repaint(&repaint);
        });
    }

    fn drain_bg_events(&mut self) {
        while let Ok(event) = self.bg_rx.try_recv() {
            match event {
                BgEvent::Reachability(report) => {
                    self.reachability_checking = false;
                    self.reachability = report.clone();
                    if !self.supervisor.is_active() {
                        self.supervisor.set_reachability(report);
                    }
                }
                BgEvent::Identity(Ok(id)) => {
                    self.identity_checking = false;
                    self.identity_fp = Some(id.fingerprint);
                    self.identity_error = None;
                }
                BgEvent::Identity(Err(err)) => {
                    self.identity_checking = false;
                    self.identity_error = Some(err);
                }
            }
        }
    }

    fn build_start_params(&self, discovered: DiscoveredPaths) -> std::result::Result<StartParams, String> {
        let mut config = self.current_config();
        let credentials = match self.enrollment_mode {
            EnrollmentMode::CommunityAutoEnroll => {
                let account = self.account_edit.trim();
                if account.is_empty() || self.password_edit.is_empty() {
                    return Err(
                        "Account sign-in required — enter your realm account and password"
                            .to_owned(),
                    );
                }
                config.bundle_path = None;
                Some(EnrollmentCredentials {
                    account: account.to_owned(),
                    password: self.password_edit.clone(),
                })
            }
            EnrollmentMode::BundleFile => None,
        };
        let mut params = StartParams::new(config, discovered);
        params.enrollment_mode = self.enrollment_mode;
        params.credentials = credentials;
        self.enrollment_overrides.apply_to_start_params(&mut params)?;
        Ok(params)
    }

    fn start_hosting(&mut self) {
        if self.identity_checking {
            self.ui_error = Some(
                "Node identity check is still in progress; wait for it to finish before starting."
                    .to_owned(),
            );
            return;
        }
        self.ui_error = None;
        let overrides = self.current_overrides();
        let discovered = match discover(&self.brand, &overrides) {
            Ok(d) => d,
            Err(err) => {
                self.ui_error = Some(format!("Discovery failed: {err}"));
                return;
            }
        };
        self.discovered = discovered.clone();
        let params = match self.build_start_params(discovered) {
            Ok(params) => params,
            Err(err) => {
                self.ui_error = Some(err);
                return;
            }
        };
        if let Err(err) = self.supervisor.start(params) {
            self.ui_error = Some(err.to_string());
        }
    }

    fn queue_pick(&mut self, target: PickTarget, title: &'static str) {
        if self.pending_pick.is_none() {
            self.pending_pick = Some(PendingPick { target, title });
        }
    }

    fn draw_header(&self, ui: &mut Ui, status: &NodeStatus) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} — Game Server Host", self.brand.display_name))
                    .font(theme::display_font_for(ui.ctx(), 20.0))
                    .color(theme::GOLD),
            );
            let realm_display = self
                .enrollment_overrides
                .realm_host
                .as_deref()
                .or(self.discovered.realm_host.as_deref());
            if let Some(realm) = realm_display {
                let label = match parse_realm_host(realm) {
                    Ok((host, embedded_port)) => {
                        match self.enrollment_overrides.realm_port.or(embedded_port) {
                            Some(port) if host.contains(':') => format!("[{host}]:{port}"),
                            Some(port) => format!("{host}:{port}"),
                            None => host,
                        }
                    }
                    Err(_) => match self.enrollment_overrides.realm_port {
                        Some(port) => format!("{realm}:{port}"),
                        None => realm.to_owned(),
                    },
                };
                ui.label(RichText::new(label).color(theme::DIM_GOLD).small());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                theme::badge(ui, status.state.label(), state_tone(&status.state));
                if let Some(pid) = status.pid {
                    ui.label(
                        RichText::new(format!("PID {pid}"))
                            .color(theme::MUTED)
                            .monospace()
                            .small(),
                    );
                }
            });
        });
    }

    fn draw_paths_card(&mut self, ui: &mut Ui, active: bool) {
        card(ui, "Game & Mod Paths", |ui| {
            // A grid gives cells before the last column only 40 px, so the text fields need an explicit width.
            let field_width = (ui.available_width() - PATH_ROW_RESERVED).clamp(160.0, 420.0);
            Grid::new("node_paths_grid")
                .num_columns(3)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("D2R Data Folder");
                    ui.add_enabled_ui(!active, |ui| {
                        ui.set_width(field_width);
                        let resp = ui.add(
                            TextEdit::singleline(&mut self.d2r_dir_edit)
                                .hint_text("Auto-detected Diablo II: Resurrected folder")
                                .desired_width(field_width),
                        );
                        if resp.lost_focus() {
                            self.redetect_paths(false);
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!active, egui::Button::new("Browse...")).clicked() {
                            self.queue_pick(
                                PickTarget::D2rDir,
                                "Choose Diablo II: Resurrected folder",
                            );
                        }
                        if let Some(build) = self.discovered.d2r_build.as_deref() {
                            theme::badge(ui, &format!("build {build}"), Tone::Ok);
                        } else if self.d2r_dir_edit.trim().is_empty() {
                            theme::badge(ui, "not found", Tone::Warn);
                        }
                    });
                    ui.end_row();

                    ui.label("Mod Install Folder");
                    ui.add_enabled_ui(!active, |ui| {
                        ui.set_width(field_width);
                        let resp = ui.add(
                            TextEdit::singleline(&mut self.install_dir_edit)
                                .hint_text("Auto-detected mod install folder")
                                .desired_width(field_width),
                        );
                        if resp.lost_focus() {
                            self.redetect_paths(false);
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!active, egui::Button::new("Browse...")).clicked() {
                            self.queue_pick(
                                PickTarget::InstallDir,
                                "Choose mod install folder",
                            );
                        }
                        if let Some(ver) = self.discovered.install_version.as_deref() {
                            theme::badge(ui, &format!("v{ver}"), Tone::Ok);
                        } else if self.discovered.source_server_exe.is_some() {
                            theme::badge(ui, "server ready", Tone::Ok);
                        } else {
                            theme::badge(ui, "no server", Tone::Warn);
                        }
                    });
                    ui.end_row();

                    ui.label("Mods Folder");
                    ui.add_enabled_ui(!active, |ui| {
                        ui.set_width(field_width);
                        let resp = ui.add(
                            TextEdit::singleline(&mut self.mods_dir_edit)
                                .hint_text("Auto-detected client/mods folder")
                                .desired_width(field_width),
                        );
                        if resp.lost_focus() {
                            self.redetect_paths(false);
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!active, egui::Button::new("Browse...")).clicked() {
                            self.queue_pick(PickTarget::ModsDir, "Choose mods folder");
                        }
                        if ui.add_enabled(!active, egui::Button::new("Re-detect")).clicked() {
                            self.redetect_paths(true);
                        }
                    });
                    ui.end_row();
                });
        });
    }

    fn draw_identity_enrollment_card(&mut self, ui: &mut Ui, status: &NodeStatus, active: bool) {
        let display_fp = status
            .identity_fp
            .as_deref()
            .or(self.identity_fp.as_deref())
            .map(str::to_owned);

        card(ui, "Node Identity & Enrollment", |ui| {
            Grid::new("node_identity_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Identity Fingerprint");
                    ui.horizontal(|ui| {
                        if self.identity_checking {
                            theme::status_line(ui, "Loading identity...", Tone::Info);
                        } else if let Some(fp) = &display_fp {
                            ui.label(RichText::new(fp).monospace().small().color(theme::PARCHMENT));
                            if ui.small_button("Copy").clicked() {
                                ui.ctx().copy_text(fp.clone());
                            }
                        } else if let Some(err) = &self.identity_error {
                            theme::status_line(ui, err, Tone::Warn);
                        } else {
                            theme::status_line(
                                ui,
                                "Will be generated from d2-server on start.",
                                Tone::Muted,
                            );
                        }
                        if ui
                            .add_enabled(
                                !active && !self.supervisor.is_active() && !self.identity_checking,
                                egui::Button::new("Refresh Identity"),
                            )
                            .clicked()
                        {
                            self.spawn_identity_refresh();
                        }
                    });
                    ui.end_row();

                    ui.label("Enrollment Mode");
                    ui.add_enabled_ui(!active, |ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut self.enrollment_mode,
                                EnrollmentMode::CommunityAutoEnroll,
                                "Community Auto-Enroll (Account)",
                            );
                            ui.selectable_value(
                                &mut self.enrollment_mode,
                                EnrollmentMode::BundleFile,
                                "Operator Bundle File",
                            );
                        });
                    });
                    ui.end_row();

                    ui.label("Region & Label");
                    ui.add_enabled_ui(!active, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.region_edit)
                                    .hint_text("Region (e.g. us-west)")
                                    .desired_width(180.0),
                            );
                            ui.add(
                                TextEdit::singleline(&mut self.label_edit)
                                    .hint_text("Label (e.g. My Home Server)")
                                    .desired_width(220.0),
                            );
                        });
                    });
                    ui.end_row();

                    match self.enrollment_mode {
                        EnrollmentMode::CommunityAutoEnroll => {
                            ui.label("Realm Account");
                            ui.add_enabled_ui(!active, |ui| {
                                ui.add(
                                    TextEdit::singleline(&mut self.account_edit)
                                        .hint_text("Realm account name")
                                        .desired_width(240.0),
                                );
                            });
                            ui.end_row();

                            ui.label("Realm Password");
                            ui.horizontal(|ui| {
                                ui.add_enabled_ui(!active, |ui| {
                                    ui.add(
                                        TextEdit::singleline(&mut *self.password_edit)
                                            .password(true)
                                            .hint_text("Account password")
                                            .desired_width(240.0),
                                    );
                                });
                                ui.label(
                                    RichText::new("In-memory only — never saved to disk")
                                        .color(theme::MUTED)
                                        .small(),
                                );
                            });
                            ui.end_row();
                        }
                        EnrollmentMode::BundleFile => {
                            ui.label("Link Bundle");
                            ui.horizontal(|ui| {
                                ui.add_enabled_ui(!active, |ui| {
                                    let resp = ui.add(
                                        TextEdit::singleline(&mut self.bundle_edit)
                                            .hint_text("Path to node .bundle file")
                                            .desired_width(360.0),
                                    );
                                    if resp.changed() {
                                        self.bundle_preview = preview_bundle(&self.bundle_edit);
                                    }
                                    if ui.button("Browse...").clicked() {
                                        self.queue_pick(
                                            PickTarget::BundleFile,
                                            "Choose node link bundle file",
                                        );
                                    }
                                    if !self.bundle_edit.is_empty() && ui.button("Clear").clicked()
                                    {
                                        self.bundle_edit.clear();
                                        self.bundle_preview = None;
                                    }
                                });
                            });
                            ui.end_row();
                        }
                    }

                    ui.label("Enrollment Status");
                    ui.horizontal_wrapped(|ui| {
                        if let (Some(node_id), Some(gsid)) = (&status.node_id, status.gsid) {
                            theme::badge(ui, "Enrolled", Tone::Ok);
                            ui.label(
                                RichText::new(format!("node_id={node_id}  gsid={gsid}"))
                                    .monospace()
                                    .small(),
                            );
                            if let Some(acct) = status.enrolled_account.as_deref() {
                                ui.label(
                                    RichText::new(format!("account={acct}"))
                                        .color(theme::MUTED)
                                        .small(),
                                );
                            }
                            if let Some(exp) = status.lease_expires_at_unix {
                                let countdown = format_lease_countdown(exp, unix_now_secs());
                                let lease_tone =
                                    if countdown == "Expired" || countdown == "< 1m" {
                                        Tone::Warn
                                    } else {
                                        Tone::Info
                                    };
                                let lease_label = if status.lease_renewals > 0 {
                                    format!("Lease: {countdown} (renewed #{})", status.lease_renewals)
                                } else {
                                    format!("Lease: {countdown}")
                                };
                                theme::badge(ui, &lease_label, lease_tone);
                            } else if status.never_expires() {
                                theme::badge(ui, "No expiry", Tone::Info);
                            }
                        } else if self.enrollment_mode == EnrollmentMode::CommunityAutoEnroll {
                            if self.account_edit.trim().is_empty() || self.password_edit.is_empty() {
                                theme::badge(ui, "Sign-In Needed", Tone::Muted);
                                ui.label(
                                    RichText::new(
                                        "Enter your realm account and password to auto-enroll on start.",
                                    )
                                    .color(theme::MUTED)
                                    .small(),
                                );
                            } else {
                                theme::badge(ui, "Ready to Enroll", Tone::Info);
                                ui.label(
                                    RichText::new("Will enroll over QUIC when hosting starts.")
                                        .color(theme::MUTED)
                                        .small(),
                                );
                            }
                        } else {
                            match &self.bundle_preview {
                                Some(Ok((node_id, gsid, fp))) => {
                                    let fp_matches = display_fp
                                        .as_deref()
                                        .is_none_or(|local| local == fp.as_str());
                                    if fp_matches {
                                        theme::badge(ui, "Bundle Ready", Tone::Ok);
                                        ui.label(
                                            RichText::new(format!("node_id={node_id}  gsid={gsid}"))
                                                .monospace()
                                                .small(),
                                        );
                                    } else {
                                        theme::badge(ui, "Fingerprint Mismatch", Tone::Error);
                                        ui.label(
                                            RichText::new(
                                                "Bundle targets a different node identity.",
                                            )
                                            .color(theme::ERR)
                                            .small(),
                                        );
                                    }
                                }
                                Some(Err(err)) => {
                                    theme::badge(ui, "Bundle Invalid", Tone::Error);
                                    ui.label(RichText::new(err).color(theme::ERR).small());
                                }
                                None => {
                                    theme::badge(ui, "Not Enrolled", Tone::Muted);
                                    ui.label(
                                        RichText::new("Select a link bundle file to enroll.")
                                            .color(theme::MUTED)
                                            .small(),
                                    );
                                }
                            }
                        }
                    });
                    ui.end_row();
                });
        });
    }

    fn draw_network_capacity_card(&mut self, ui: &mut Ui, status: &NodeStatus, active: bool) {
        let (report_status, report_detail) = if active {
            (status.reachability.status, status.reachability.detail.clone())
        } else {
            (self.reachability.status, self.reachability.detail.clone())
        };

        card(ui, "Network & Capacity", |ui| {
            ui.horizontal(|ui| {
                ui.label("Reachability");
                theme::badge(ui, report_status.label(), reachability_tone(report_status));
                ui.label(RichText::new(&report_detail).color(theme::MUTED).small());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !self.reachability_checking && !active,
                            egui::Button::new("Re-check"),
                        )
                        .clicked()
                    {
                        self.spawn_reachability_check();
                    }
                });
            });
            ui.add_space(6.0);
            ui.add_enabled_ui(!active, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Max Games");
                    ui.add(
                        DragValue::new(&mut self.game_slots)
                            .range(MIN_GAME_SLOTS..=MAX_GAME_SLOTS)
                            .speed(0.2),
                    );
                    ui.add_space(14.0);
                    ui.label("Max Seats");
                    ui.add(
                        DragValue::new(&mut self.max_seats)
                            .range(MIN_SEATS..=MAX_SEATS)
                            .speed(0.2),
                    );
                    ui.add_space(14.0);
                    ui.label("UDP Listen Port");
                    ui.add(
                        DragValue::new(&mut self.listen_port)
                            .range(1..=65535u16)
                            .speed(1.0),
                    );
                    let (eff_slots, seats_per_game) = self.current_config().effective_slots_and_seats();
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!(
                            "({eff_slots} slots x {seats_per_game} seats/game)"
                        ))
                        .color(theme::MUTED)
                        .small(),
                    );
                });
            });
        });
    }

    fn draw_live_status_and_log(&self, ui: &mut Ui, status: &NodeStatus) {
        Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Active Games:").color(theme::MUTED).small());
                    ui.label(RichText::new(status.active_games.to_string()).strong());
                    ui.add_space(14.0);
                    ui.label(RichText::new("Players:").color(theme::MUTED).small());
                    ui.label(RichText::new(status.active_players.to_string()).strong());
                    ui.add_space(14.0);
                    ui.label(RichText::new("Link State:").color(theme::MUTED).small());
                    theme::badge(
                        ui,
                        &status.link_state.label(),
                        link_tone(&status.link_state),
                    );
                    ui.add_space(14.0);
                    ui.label(RichText::new("Last Save Flush:").color(theme::MUTED).small());
                    ui.label(
                        RichText::new(status.last_save_flush.as_deref().unwrap_or("None"))
                            .small()
                            .color(theme::PARCHMENT),
                    );
                });
                if let Some(err) = self.ui_error.as_deref().or(status.last_error.as_deref()) {
                    ui.add_space(4.0);
                    theme::status_line(ui, err, Tone::Error);
                }
            });

        ui.add_space(6.0);

        Frame::new()
            .fill(theme::BG)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let height = ui.available_height().max(110.0);
                ScrollArea::vertical()
                    .id_salt("node_host_log_scroll")
                    .max_height(height)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if status.logs.is_empty() {
                            ui.label(
                                RichText::new(
                                    "Server output will appear here once hosting starts.",
                                )
                                .color(theme::MUTED)
                                .monospace()
                                .small(),
                            );
                        } else {
                            for entry in &status.logs {
                                let prefix = match entry.stream {
                                    LogStream::System => "[node]",
                                    LogStream::Stdout => "[out]",
                                    LogStream::Stderr => "[err]",
                                };
                                ui.label(
                                    RichText::new(format!("{prefix} {}", entry.line))
                                        .color(stream_color(entry.stream))
                                        .monospace()
                                        .small(),
                                );
                            }
                        }
                    });
            });
    }

    fn draw_footer(&mut self, ui: &mut Ui, status: &NodeStatus) {
        let active = status.state.is_active();
        let draining = matches!(status.state, NodeState::Draining);
        ui.horizontal(|ui| {
            if self.closing {
                theme::status_line(
                    ui,
                    "Draining active games before closing window...",
                    Tone::Warn,
                );
            } else if active {
                theme::status_line(
                    ui,
                    "Settings are locked while the game server node is active.",
                    Tone::Muted,
                );
            } else if self.identity_checking {
                theme::status_line(
                    ui,
                    "Checking node identity before hosting can start...",
                    Tone::Info,
                );
            } else {
                theme::status_line(
                    ui,
                    "Ready to host player game instances.",
                    Tone::Muted,
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if active {
                    let label = if draining { "Draining..." } else { "Drain & Stop" };
                    if ui
                        .add_enabled(!draining, theme::danger_button(label))
                        .clicked()
                    {
                        self.supervisor.request_drain_and_stop();
                    }
                } else {
                    let can_start = !self.closing && !self.identity_checking;
                    let label = if self.identity_checking {
                        "Checking Identity..."
                    } else {
                        "Start Hosting"
                    };
                    let mut resp = ui.add_enabled(can_start, theme::primary_button(label));
                    if self.identity_checking {
                        resp = resp.on_disabled_hover_text(
                            "Wait for the node identity check to finish before starting.",
                        );
                    }
                    if resp.clicked() {
                        self.start_hosting();
                    }
                }
            });
        });
    }
}

impl UiApp for NodeHostApp {
    fn title(&self) -> String {
        format!("{} — Game Server Host", self.brand.display_name)
    }

    fn initial_size(&self) -> (u32, u32) {
        (860, 680)
    }

    fn window_icon(&self) -> Option<(Vec<u8>, u32, u32)> {
        self.brand_assets.icon_ico.and_then(assets::decode_ico_rgba)
    }

    fn is_busy(&self) -> bool {
        self.supervisor.is_active()
            || self.closing
            || self.reachability_checking
            || self.identity_checking
    }

    fn wants_close(&self) -> bool {
        self.wants_close || (self.closing && !self.supervisor.is_active())
    }

    fn on_close_requested(&mut self) -> bool {
        if !self.supervisor.is_active() {
            self.wants_close = true;
            return true;
        }
        self.closing = true;
        self.supervisor.request_drain_and_stop();
        false
    }

    fn run_pending_pick(&mut self, parent: Option<&winit::window::Window>) -> bool {
        let Some(req) = self.pending_pick.take() else {
            return false;
        };
        let mut dialog = rfd::FileDialog::new().set_title(req.title);
        if let Some(parent) = parent {
            dialog = dialog.set_parent(parent);
        }
        match req.target {
            PickTarget::D2rDir => {
                if let Some(path) = dialog.pick_folder() {
                    self.d2r_dir_edit = path.display().to_string();
                    self.redetect_paths(false);
                }
            }
            PickTarget::InstallDir => {
                if let Some(path) = dialog.pick_folder() {
                    self.install_dir_edit = path.display().to_string();
                    self.redetect_paths(false);
                }
            }
            PickTarget::ModsDir => {
                if let Some(path) = dialog.pick_folder() {
                    self.mods_dir_edit = path.display().to_string();
                    self.redetect_paths(false);
                }
            }
            PickTarget::BundleFile => {
                if let Some(path) = dialog.pick_file() {
                    self.bundle_edit = path.display().to_string();
                    self.bundle_preview = preview_bundle(&self.bundle_edit);
                }
            }
        }
        true
    }

    fn update(&mut self, ctx: &egui::Context) {
        let init_id = Id::new(("node_host_ctx_init", self.ctx_token));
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
            *self.repaint_ctx.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
        }

        self.drain_bg_events();
        let status = self.supervisor.status_snapshot();
        if let Some(fp) = &status.identity_fp {
            self.identity_fp = Some(fp.clone());
        }
        if self.closing && !status.state.is_active() {
            self.wants_close = true;
        }

        let active = status.state.is_active();
        let mut root = egui::Ui::new(
            ctx.clone(),
            Id::new("node_host_root"),
            UiBuilder::new()
                .layer_id(LayerId::background())
                .max_rect(ctx.content_rect()),
        );

        Panel::top("node_host_header")
            .frame(
                Frame::NONE
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(&mut root, |ui| self.draw_header(ui, &status));

        Panel::bottom("node_host_footer")
            .frame(
                Frame::NONE
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(&mut root, |ui| self.draw_footer(ui, &status));

        egui::CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(&mut root, |ui| {
                self.draw_paths_card(ui, active);
                ui.add_space(6.0);
                self.draw_identity_enrollment_card(ui, &status, active);
                ui.add_space(6.0);
                self.draw_network_capacity_card(ui, &status, active);
                ui.add_space(8.0);
                self.draw_live_status_and_log(ui, &status);
            });

        ctx.request_repaint_after(if self.is_busy() {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(1)
        });
    }
}

pub fn run_gui(cli: &CliArgs) -> std::result::Result<(), String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let brand = match Brand::load(cli.brand.as_deref(), exe_dir.as_deref()) {
        Ok(brand) => brand,
        Err(e) => {
            let msg = format!("failed to load brand: {e}");
            show_startup_error("Game Server Host", &msg);
            return Err(msg);
        }
    };
    let app = match NodeHostApp::new(brand.clone(), cli) {
        Ok(app) => app,
        Err(err) => {
            show_startup_error(&format!("{} — Game Server Host", brand.display_name), &err);
            return Err(err);
        }
    };
    launcher_gui::host::run(Box::new(app)).map_err(|e| e.to_string())
}

fn show_startup_error(title: &str, message: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(message)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_initializes_renders_frame_and_handles_idle_close() {
        let tmp = tempfile::tempdir().unwrap();
        let brand = Brand::embedded().unwrap();
        let cli = CliArgs {
            data_dir: Some(tmp.path().join("data")),
            region: Some("us-east".to_owned()),
            label: Some("test-node".to_owned()),
            port: Some(4123),
            max_seats: Some(16),
            game_slots: Some(4),
            ..CliArgs::default()
        };
        let mut app = NodeHostApp::new(brand.clone(), &cli).unwrap();
        assert_eq!(app.title(), format!("{} — Game Server Host", brand.display_name));
        assert_eq!(app.initial_size(), (860, 680));
        assert!(!app.wants_close());

        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.update(ui.ctx()));
        output.textures_delta.clear();

        assert!(app.on_close_requested());
        assert!(app.wants_close());
    }

    #[test]
    fn path_fields_are_wide_enough_and_their_row_fits_the_window() {
        let tmp = tempfile::tempdir().unwrap();
        let cli = CliArgs { data_dir: Some(tmp.path().join("data")), ..CliArgs::default() };
        let mut app = NodeHostApp::new(Brand::embedded().unwrap(), &cli).unwrap();
        let path = "C:/Program Files (x86)/Battle.net Games/Diablo II Resurrected";
        app.d2r_dir_edit = path.to_owned();
        app.discovered.d2r_build = Some("95032".to_owned());
        app.discovered.install_version = Some("beta-1.0.11".to_owned());
        let (width, height) = app.initial_size();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, height as f32));
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut texts = Vec::new();
        for _ in 0..3 {
            let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut output = ctx.run_ui(raw, |ui| app.update(ui.ctx()));
            output.textures_delta.clear();
            texts = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect(), s.clip_rect)),
                    _ => None,
                })
                .collect();
        }
        let find = |needle: &str| texts.iter().find(|(t, ..)| t == needle).unwrap_or_else(|| panic!("no {needle:?}"));
        let (_, text, clip) = find(path);
        assert!(clip.right() >= text.right(), "the path is cut off: {text:?} in {clip:?}");
        assert!(text.width() >= 340.0, "the test path is too short to prove anything: {text:?}");
        assert!(find("vbeta-1.0.11").1.right() < screen.right() - 20.0);
    }

    #[test]
    fn close_request_defers_while_node_is_active_and_closes_when_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let brand = Brand::embedded().unwrap();
        let cli = CliArgs {
            data_dir: Some(tmp.path().join("data")),
            ..CliArgs::default()
        };
        let mut app = NodeHostApp::new(brand, &cli).unwrap();
        {
            let handle = app.supervisor.status_handle();
            let mut guard = handle.lock().unwrap();
            guard.state = NodeState::Running;
        }

        assert!(!app.on_close_requested());
        assert!(app.closing);
        assert!(!app.wants_close());
        assert!(app.is_busy());

        {
            let handle = app.supervisor.status_handle();
            let mut guard = handle.lock().unwrap();
            guard.state = NodeState::Stopped;
        }

        assert!(app.wants_close());

        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.update(ui.ctx()));
        output.textures_delta.clear();
        assert!(app.wants_close());
    }

    #[test]
    fn start_hosting_and_identity_refresh_do_not_race() {
        let tmp = tempfile::tempdir().unwrap();
        let brand = Brand::embedded().unwrap();
        let cli = CliArgs {
            data_dir: Some(tmp.path().join("data")),
            ..CliArgs::default()
        };
        let mut app = NodeHostApp::new(brand, &cli).unwrap();
        app.identity_checking = true;

        app.start_hosting();
        assert!(!app.supervisor.is_active());
        assert!(app
            .ui_error
            .as_deref()
            .is_some_and(|msg| msg.contains("identity check")));

        app.identity_checking = false;
        {
            let handle = app.supervisor.status_handle();
            let mut guard = handle.lock().unwrap();
            guard.state = NodeState::Running;
        }
        app.spawn_identity_refresh();
        assert!(!app.identity_checking);
    }

    #[test]
    fn enrollment_mode_defaults_renders_both_modes_and_wires_start_params() {
        let tmp = tempfile::tempdir().unwrap();
        let ca_path = tmp.path().join("realm-ca.pem");
        std::fs::write(&ca_path, b"-----BEGIN CERTIFICATE-----\nTEST\n-----END CERTIFICATE-----\n")
            .unwrap();
        let cookie_path = tmp.path().join("cookie.bin");
        let brand = Brand::embedded().unwrap();
        let pin_hex = "ab".repeat(32);

        let cli = CliArgs {
            data_dir: Some(tmp.path().join("data")),
            account: Some("host-user".to_owned()),
            realm_host: Some("realm.example.test".to_owned()),
            realm_port: Some(6115),
            realm_ca: Some(ca_path),
            realm_spki_pin: vec![pin_hex],
            cookie_path: Some(cookie_path.clone()),
            ..CliArgs::default()
        };
        let mut app = NodeHostApp::new(brand.clone(), &cli).unwrap();
        assert_eq!(app.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);
        assert_eq!(app.account_edit, "host-user");
        assert!(app.password_edit.is_empty());

        assert!(app.build_start_params(app.discovered.clone()).is_err());

        app.password_edit = Zeroizing::new("pw-test".to_owned());
        let params = app.build_start_params(app.discovered.clone()).unwrap();
        assert_eq!(params.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);
        let creds = params.credentials.as_ref().unwrap();
        assert_eq!(creds.account, "host-user");
        assert_eq!(creds.password.as_str(), "pw-test");
        assert_eq!(
            params.realm.as_ref().map(|r| (r.host.as_str(), r.port)),
            Some(("realm.example.test", Some(6115)))
        );
        assert!(params.realm_ca_pem_override.is_some());
        assert_eq!(params.spki_pins_override, vec![[0xab; 32]]);
        assert_eq!(params.cookie_inputs.cookie_path, Some(cookie_path));

        {
            let handle = app.supervisor.status_handle();
            let mut guard = handle.lock().unwrap();
            guard.state = NodeState::Running;
            guard.node_id = Some("node-alpha".to_owned());
            guard.gsid = Some(77);
            guard.enrolled_account = Some("host-user".to_owned());
            guard.lease_expires_at_unix = Some(unix_now_secs() + 3600);
        }
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.update(ui.ctx()));
        output.textures_delta.clear();

        let bundle_cli = CliArgs {
            data_dir: Some(tmp.path().join("data-bundle")),
            bundle: Some(tmp.path().join("node.bundle")),
            ..CliArgs::default()
        };
        let mut bundle_app = NodeHostApp::new(brand, &bundle_cli).unwrap();
        assert_eq!(bundle_app.enrollment_mode, EnrollmentMode::BundleFile);
        let bundle_params = bundle_app.build_start_params(bundle_app.discovered.clone()).unwrap();
        assert_eq!(bundle_params.enrollment_mode, EnrollmentMode::BundleFile);
        assert!(bundle_params.credentials.is_none());
        let mut bundle_out = ctx.run_ui(egui::RawInput::default(), |ui| bundle_app.update(ui.ctx()));
        bundle_out.textures_delta.clear();
    }

    #[test]
    fn build_start_params_wires_custom_password_env_scrubbing() {
        let tmp = tempfile::tempdir().unwrap();
        let brand = Brand::embedded().unwrap();
        let env_var = "CUSTOM_GUI_PW";
        let cli = CliArgs {
            data_dir: Some(tmp.path().join("data")),
            account: Some("host-user".to_owned()),
            password_env: env_var.to_owned(),
            realm_host: Some("[::1]:6115".to_owned()),
            ..CliArgs::default()
        };
        let mut app = NodeHostApp::new(brand, &cli).unwrap();
        app.password_edit = Zeroizing::new("pw-test".to_owned());
        let params = app.build_start_params(app.discovered.clone()).unwrap();
        assert_eq!(params.scrub_env_vars, vec!["CUSTOM_GUI_PW".to_owned()]);
        assert_eq!(
            params.realm.as_ref().map(|r| (r.host.as_str(), r.port)),
            Some(("::1", Some(6115)))
        );
    }
}
