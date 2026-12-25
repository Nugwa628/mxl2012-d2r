use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use launcher_core::brand::Brand;
use launcher_core::error::{Error, Result};
use launcher_core::events::{Cancel, Sink};
use launcher_core::report::CrashReport;
use launcher_core::types::{
    AvailableRelease, BackupReason, CleanupReport, D2rBuildInfo, D2rInstall, Detection,
    InstallReport, InstallRequest, LaunchConfig, PlayReport, PrefixReport, PrefixSetupRequest,
    SaveCopy, SelfUpdateReport, Settings, SignInInfo, SignInVerdict, Status, VerifyReport,
};
use launcher_gui::app::LauncherApp;
use launcher_gui::screens::Tab;
use launcher_gui::worker::Backend;

struct WindowsPreviewBackend {
    data_dir: PathBuf,
    status: Status,
    detection: Detection,
    settings: Settings,
}

impl WindowsPreviewBackend {
    fn new(
        brand: &Brand,
        version: String,
        d2r_ver: String,
        d2r_build: String,
        channel: String,
    ) -> Self {
        let data_dir = PathBuf::from(format!(
            r"C:\Users\User\AppData\Local\{}",
            brand.data_folder
        ));
        let install_dir = PathBuf::from(format!(r"C:\Games\{}", brand.install_folder));
        let d2r = D2rInstall {
            path: PathBuf::from(r"C:\Program Files (x86)\Diablo II Resurrected"),
            source: "registry".into(),
            build_info: Some(D2rBuildInfo {
                version: d2r_ver,
                build: d2r_build,
                branch: "us".into(),
                raw: String::new(),
            }),
        };
        let status = Status {
            launcher_version: env!("CARGO_PKG_VERSION").into(),
            product_id: brand.product_id.clone(),
            display_name: brand.display_name.clone(),
            site: brand.site.clone(),
            channel: channel.clone(),
            install_dir,
            installed_version: Some(version.clone()),
            foreign_install: false,
            available: Some(AvailableRelease {
                version: version.clone(),
                name: version,
                complete: true,
                d2r: None,
                launch: LaunchConfig::default(),
                total_size: 0,
            }),
            offline_reason: None,
            launcher_update: None,
            d2r: Some(d2r.clone()),
            sign_in: Some(SignInInfo {
                verdict: SignInVerdict::Valid,
                account_ts: Some(1_700_000_000),
                age_days: Some(0),
                message: "Signed in to Battle.net today.".into(),
            }),
            game_running: false,
            d2r_error: None,
        };
        let detection = Detection {
            installs: vec![d2r],
            prefixes: Vec::new(),
            runners: Vec::new(),
            warnings: Vec::new(),
            linux_auth: None,
        };
        let settings = Settings {
            channel: Some(channel),
            ..Settings::default()
        };
        Self {
            data_dir,
            status,
            detection,
            settings,
        }
    }
}

impl Backend for WindowsPreviewBackend {
    fn status(&self, _net: bool) -> Result<Status> {
        Ok(self.status.clone())
    }

    fn detect(&self) -> Detection {
        self.detection.clone()
    }

    fn install(
        &mut self,
        _req: InstallRequest,
        _sink: &dyn Sink,
        _cancel: &Cancel,
    ) -> Result<InstallReport> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn play(&mut self, _dry_run: bool, _sink: &dyn Sink) -> Result<PlayReport> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn verify_data(&self, _sink: &dyn Sink, _cancel: &Cancel) -> Result<VerifyReport> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn uninstall(&mut self, _sink: &dyn Sink) -> Result<()> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn cleanup(&mut self) -> Result<CleanupReport> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn clean_cache(&mut self) -> Result<()> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn self_update(&mut self, _sink: &dyn Sink, _cancel: &Cancel) -> Result<SelfUpdateReport> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn save_copies(&self) -> Result<Vec<SaveCopy>> {
        Ok(Vec::new())
    }

    fn backup_saves(&self, _reason: BackupReason) -> Result<Option<SaveCopy>> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn restore_save_copy(&self, _name: &str) -> Result<()> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn setup_prefix(&mut self, _req: PrefixSetupRequest, _sink: &dyn Sink) -> Result<PrefixReport> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn settings(&self) -> Settings {
        self.settings.clone()
    }

    fn set_settings(&mut self, settings: Settings) -> Result<()> {
        self.settings = settings;
        Ok(())
    }

    fn open_url(&self, _url: &str) -> Result<()> {
        Ok(())
    }

    fn open_folder(&self, _dir: &Path) -> Result<()> {
        Ok(())
    }

    fn open_file(&self, _file: &Path) -> Result<()> {
        Ok(())
    }

    fn show_file(&self, _file: &Path) -> Result<()> {
        Ok(())
    }

    fn create_report(&self, _player_text: &str, _about_crash: bool) -> Result<CrashReport> {
        Err(Error::Unsupported("preview backend".into()))
    }

    fn game_running(&self, _install_dir: &Path) -> bool {
        false
    }

    fn game_end(&mut self, _running: bool) -> Option<launcher_core::game_end::GameEnd> {
        None
    }

    fn data_dir(&self) -> PathBuf {
        self.data_dir.clone()
    }
}

fn env_or(name: &str, default: impl FnOnce() -> String) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(default)
}

fn build_windows_preview_app(
    version: String,
    d2r_ver: String,
    d2r_build: String,
    channel: Option<String>,
) -> LauncherApp {
    let brand = Brand::embedded().expect("embedded brand must be valid");
    let channel = channel.unwrap_or_else(|| brand.default_channel.clone());
    let backend = WindowsPreviewBackend::new(&brand, version, d2r_ver, d2r_build, channel);
    let mut app = LauncherApp::with_backend(brand, Box::new(backend));
    app.model_mut().platform_is_windows = true;
    wait_for_refresh(&mut app);
    app
}

fn wait_for_refresh(app: &mut LauncherApp) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        app.drain();
        if app.model().status.is_some() && !app.model().is_busy() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    app.drain();
    assert!(
        app.model().status.is_some() && !app.model().is_busy(),
        "initial refresh did not settle within 5s"
    );
}

fn assert_png_960x640(path: &Path) {
    let file = File::open(path).expect("snapshot PNG should exist");
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder
        .read_info()
        .expect("snapshot PNG header should decode");
    let mut buf = vec![0; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader
        .next_frame(&mut buf)
        .expect("snapshot PNG frame should decode");
    assert_eq!((info.width, info.height), (960, 640));
}

#[test]
fn windows_preview_model_hides_linux_and_is_playable() {
    let app = build_windows_preview_app("1.0.0".into(), "3.4.95032".into(), "95032".into(), None);
    let model = app.model();
    assert!(model.platform_is_windows);
    assert!(!model.show_linux_section());
    assert!(!model.show_legacy_wine_controls());
    assert_eq!(model.play_blocked(), None);
    assert!(model.detection.prefixes.is_empty());
    assert!(model.detection.runners.is_empty());
    assert!(model.detection.linux_auth.is_none());
    assert_eq!(
        model
            .status
            .as_ref()
            .and_then(|s| s.installed_version.as_deref()),
        Some("1.0.0")
    );
    assert!(model.installed_is_current());
}

#[test]
#[ignore]
fn capture_windows_ui_snapshots() {
    let out_dir = PathBuf::from(
        std::env::var("LAUNCHER_WINDOWS_SNAPSHOT_DIR")
            .expect("LAUNCHER_WINDOWS_SNAPSHOT_DIR must be set"),
    );
    std::fs::create_dir_all(&out_dir).expect("create snapshot output directory");

    let brand = Brand::embedded().expect("embedded brand must be valid");
    let version = env_or("LAUNCHER_WINDOWS_SNAPSHOT_VERSION", || "1.0.0".into());
    let d2r_ver = env_or("LAUNCHER_WINDOWS_SNAPSHOT_D2R", || "3.4.95032".into());
    let d2r_build = env_or("LAUNCHER_WINDOWS_SNAPSHOT_D2R_BUILD", || "95032".into());
    let channel = env_or("LAUNCHER_WINDOWS_SNAPSHOT_CHANNEL", || {
        brand.default_channel.clone()
    });

    let mut app = build_windows_preview_app(version, d2r_ver, d2r_build, Some(channel));
    assert!(!app.model().show_linux_section());
    assert!(!app.model().show_legacy_wine_controls());
    assert_eq!(app.model().play_blocked(), None);

    let main_path = out_dir.join("03_windows_main.png");
    app.model_mut().tab = Tab::Main;
    launcher_gui::snapshot::render_snapshot(&mut app, &main_path).unwrap();

    let settings_path = out_dir.join("04_windows_settings.png");
    app.model_mut().tab = Tab::Settings;
    launcher_gui::snapshot::render_snapshot(&mut app, &settings_path).unwrap();

    assert_png_960x640(&main_path);
    assert_png_960x640(&settings_path);
}
