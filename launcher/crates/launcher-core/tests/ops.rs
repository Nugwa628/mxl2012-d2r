//! End-to-end tests of the ops facade against a `file://` site, a fake D2R folder and fake runners; no game, no d2-server.

#![cfg(unix)]

#[path = "../../launcher-cli/tests/support/site.rs"]
mod site;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use launcher_core::auth::{AuthValueSource, LinuxAuthSummary};
use launcher_core::datadir;
use launcher_core::error::Error;
use launcher_core::events::{Cancel, Event, NullSink, Sink};
use launcher_core::ops::{self, verify_data_command, Launcher};
use launcher_core::types::*;
use serde_json::json;
use site::*;

#[derive(Default)]
struct Recorder(Mutex<Vec<Event>>);

impl Sink for Recorder {
    fn emit(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

impl Recorder {
    fn lines(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                Event::Log(t) | Event::Warning(t) | Event::Stage(t) => Some(t.clone()),
                Event::Progress { .. } => None,
            })
            .collect()
    }

    fn has(&self, needle: &str) -> bool {
        self.lines().iter().any(|l| l.contains(needle))
    }
}

/// A child forked by a parallel test briefly shares a just-released lock file, so `LockBusy` is retried.
fn try_open(options: Options, env: &dyn Fn(&str) -> Option<String>) -> Result<Launcher, Error> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match Launcher::open_with_env(options.clone(), env) {
            Err(Error::LockBusy) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            other => return other,
        }
    }
}

struct Env {
    s: Scratch,
    site: Site,
    d2r: PathBuf,
    prefix: PathBuf,
}

impl Env {
    fn new(tag: &str) -> Env {
        let s = Scratch::new(tag);
        let site = Site::new(s.path("site"));
        let (prefix, d2r) = fake_d2r(&s.root);
        Env { s, site, d2r, prefix }
    }

    fn inst(&self) -> PathBuf {
        self.s.path("inst")
    }

    fn data(&self) -> PathBuf {
        self.s.path("data")
    }

    fn options(&self) -> Options {
        Options {
            brand: Some(brand_file(&self.s.root)),
            data_dir: Some(self.data()),
            install_dir: Some(self.inst()),
            game_dir: Some(self.d2r.clone()),
            site: Some(self.site.url()),
            channel: Some(CHANNEL.to_string()),
            prefix: Some(self.prefix.clone()),
            runner: Some(RunnerChoice::Explicit { kind: RunnerKind::Wine, path: PathBuf::from("/bin/true") }),
            cookie_path: None,
            machine_guid: None,
            volume_serial: None,
        }
    }

    fn open(&self) -> Launcher {
        self.open_with(self.options())
    }

    fn open_with(&self, options: Options) -> Launcher {
        try_open(options, &|_| None).unwrap()
    }

    fn client_file(&self, rel: &str) -> PathBuf {
        self.inst().join(rel)
    }
}

fn request(mode: InstallMode, via: TransportVia) -> InstallRequest {
    InstallRequest { mode, via, replace: false }
}

fn install(l: &mut Launcher, mode: InstallMode, via: TransportVia) -> Result<InstallReport, Error> {
    l.install(request(mode, via), &NullSink, &Cancel::new())
}

fn plain_play(dry_run: bool) -> PlayRequest {
    PlayRequest {
        install_dir: PathBuf::new(),
        d2r_dir: PathBuf::new(),
        data_dir: PathBuf::new(),
        launch: LaunchConfig::default(),
        prefix: None,
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run,
    }
}

fn assert_release_on_disk(env: &Env, release: &Release) {
    for (path, bytes) in &release.files {
        assert_eq!(&fs::read(env.client_file(path)).unwrap(), bytes, "{path}");
    }
}

fn write_script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn launcher_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Launcher>();
}

#[test]
fn precedence_is_options_then_env_then_state_then_brand() {
    let env = Env::new("precedence");
    let brand = launcher_core::brand::Brand::from_str(BRAND_JSON).unwrap();
    let bare = Options { brand: env.options().brand, data_dir: Some(env.data()), ..Options::default() };
    let none = |_: &str| None;

    let mut launcher = env.open_with(bare.clone());
    assert_eq!(launcher.site(), brand.site);
    assert_eq!(launcher.channel(), brand.default_channel);

    launcher
        .set_settings(Settings { site: Some("https://state.invalid/".into()), channel: Some("state".into()), ..Settings::default() })
        .unwrap();
    drop(launcher);
    let launcher = try_open(bare.clone(), &none).unwrap();
    assert_eq!((launcher.site().as_str(), launcher.channel().as_str()), ("https://state.invalid/", "state"));
    drop(launcher);

    let from_env = |key: &str| match key {
        "LAUNCHER_SITE" => Some("https://env.invalid/".to_string()),
        "LAUNCHER_CHANNEL" => Some("envch".to_string()),
        "LAUNCHER_INSTALL_DIR" => Some("/env/install".to_string()),
        _ => None,
    };
    let launcher = try_open(bare.clone(), &from_env).unwrap();
    assert_eq!((launcher.site().as_str(), launcher.channel().as_str()), ("https://env.invalid/", "envch"));
    assert_eq!(launcher.install_dir(), PathBuf::from("/env/install"));
    drop(launcher);

    let options = Options { site: Some("https://cli.invalid/".into()), channel: Some("cli".into()), ..bare };
    let launcher = try_open(options, &from_env).unwrap();
    assert_eq!((launcher.site().as_str(), launcher.channel().as_str()), ("https://cli.invalid/", "cli"));
}

#[test]
fn invalid_channel_and_runner_are_usage_errors() {
    let env = Env::new("badopts");
    let options = Options { channel: Some("../x".into()), ..env.options() };
    assert!(matches!(try_open(options, &|_| None), Err(Error::InvalidArgs(_))));
    let runner_env = |key: &str| (key == "LAUNCHER_RUNNER").then(|| "nonsense".to_string());
    let options = Options { runner: None, ..env.options() };
    assert!(matches!(try_open(options, &runner_env), Err(Error::InvalidArgs(_))));
}

#[test]
fn a_second_launcher_on_the_same_data_folder_is_refused() {
    let env = Env::new("lock");
    let first = env.open();
    assert!(matches!(Launcher::open_with_env(env.options(), &|_| None), Err(Error::LockBusy)));
    drop(first);
    env.open();
}

#[test]
fn status_reports_install_state_and_the_channel() {
    let env = Env::new("status");
    let launcher = env.open();
    let status = launcher.status(false).unwrap();
    assert_eq!(status.installed_version, None);
    assert!(!status.foreign_install);
    assert_eq!(status.d2r.as_ref().unwrap().path, env.d2r);
    assert!(status.available.is_none() && status.offline_reason.is_none());
    assert_eq!(ops::play_blocked(&status).as_deref(), Some("not installed yet"));

    let offline = launcher.status(true).unwrap();
    assert!(offline.available.is_none());
    assert!(offline.offline_reason.is_some(), "an empty site is reported, not raised");

    env.site.publish(CHANNEL, &Release::new("0.0.1").incomplete());
    let online = launcher.status(true).unwrap();
    let available = online.available.unwrap();
    assert_eq!((available.version.as_str(), available.complete), ("0.0.1", false));
    assert_eq!(available.d2r.unwrap().build, Some(95032));
    assert!(online.launcher_update.is_none());
}

#[test]
fn status_offers_a_newer_launcher_and_survives_a_newer_schema() {
    let env = Env::new("launcher-entry");
    let launcher = env.open();
    env.site.publish(CHANNEL, &Release::new("0.0.1").launcher("9.9.9"));
    let status = launcher.status(true).unwrap();
    assert_eq!(status.launcher_update.unwrap().version, "9.9.9");

    env.site.publish(CHANNEL, &Release::new("0.0.1").launcher(env!("CARGO_PKG_VERSION")));
    assert!(launcher.status(true).unwrap().launcher_update.is_none(), "the same version is not an update");

    let entry = json!({ "version": "9.0.0", "path": "launcher/9.0.0/x", "size": 10, "sha256": "c".repeat(64) });
    let manifest = json!({
        "schemaVersion": 4, "product": PRODUCT,
        "launcher": { launcher_core::platform::platform_key(): entry }
    });
    let bytes = serde_json::to_vec(&manifest).unwrap();
    write_file(&env.site.dir.join("releases/9.0.0/release-manifest.json"), &bytes);
    let channel = ChannelFile {
        schema_version: SCHEMA_VERSION,
        product: PRODUCT.to_string(),
        version: "9.0.0".to_string(),
        manifest: "releases/9.0.0/release-manifest.json".to_string(),
        manifest_sha256: launcher_core::verify::sha256_bytes(&bytes),
        published_at: "2026-12-17T00:00:00Z".to_string(),
        launcher: BTreeMap::new(),
    };
    write_file(&env.site.dir.join(format!("channels/{CHANNEL}.json")), &serde_json::to_vec(&channel).unwrap());
    let status = launcher.status(true).unwrap();
    assert!(status.available.is_none());
    assert!(status.offline_reason.unwrap().contains("schema version 4"));
    assert_eq!(status.launcher_update.unwrap().version, "9.0.0");
}

#[test]
fn channel_launcher_takes_precedence_over_manifest_launcher_in_status_and_self_update() {
    let env = Env::new("channel-launcher");
    let mut launcher = env.open();
    assert_eq!(launcher.status(false).unwrap().launcher_version, "1.1.6");

    // Channel launcher overrides manifest launcher when both are present.
    let release = Release::new("beta-1.0.0")
        .launcher("9.1.0")
        .channel_launcher("9.2.0", "launcher/from-channel/bin");
    env.site.publish(CHANNEL, &release);
    let status = launcher.status(true).unwrap();
    assert_eq!(status.available.unwrap().version, "beta-1.0.0");
    let update = status.launcher_update.unwrap();
    assert_eq!(update.version, "9.2.0");
    assert_eq!(update.path, "launcher/from-channel/bin");

    // self_update also resolves the channel launcher first.
    match launcher.self_update(&NullSink, &Cancel::new()) {
        Err(Error::Http { status: 404, url, .. }) => assert!(url.ends_with("launcher/from-channel/bin"), "{url}"),
        other => panic!("expected 404 for channel launcher path, got {other:?}"),
    }

    // Channel launcher at current version suppresses update even if manifest lists a newer one.
    let release = Release::new("beta-1.0.0")
        .launcher("9.9.9")
        .channel_launcher(env!("CARGO_PKG_VERSION"), "launcher/current/bin");
    env.site.publish(CHANNEL, &release);
    assert!(launcher.status(true).unwrap().launcher_update.is_none());
    let report = launcher.self_update(&NullSink, &Cancel::new()).unwrap();
    assert!(!report.updated);
    assert_eq!(report.latest.as_deref(), Some(env!("CARGO_PKG_VERSION")));

    // Channel schema mismatch still surfaces its launcher entry in status.
    let future_channel = json!({
        "schemaVersion": 4,
        "product": PRODUCT,
        "version": "beta-2.0.0",
        "manifest": "releases/beta-2.0.0/release-manifest.json",
        "manifestSha256": "a".repeat(64),
        "publishedAt": "2026-12-17T00:00:00Z",
        "launcher": {
            launcher_core::platform::platform_key(): {
                "version": "9.5.0",
                "path": "launcher/9.5.0/Example-Mod-Launcher",
                "size": 100,
                "sha256": "e".repeat(64)
            }
        }
    });
    write_file(&env.site.dir.join(format!("channels/{CHANNEL}.json")), &serde_json::to_vec(&future_channel).unwrap());
    let status = launcher.status(true).unwrap();
    assert!(status.available.is_none());
    assert!(status.offline_reason.unwrap().contains("schema version 4"));
    assert_eq!(status.launcher_update.unwrap().version, "9.5.0");
}

#[test]
fn full_lifecycle_over_objects() {
    let env = Env::new("lifecycle");
    let v1 = Release::new("0.0.1");
    env.site.publish(CHANNEL, &v1);
    let mut launcher = env.open();

    let report = install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    assert_eq!((report.to_version.as_str(), report.from_version.clone(), report.via_used), ("0.0.1", None, TransportVia::Objects));
    assert!(report.bytes_fetched > 0 && !report.up_to_date);
    assert_release_on_disk(&env, &v1);
    assert!(!env.inst().join(".download").exists(), "the work folder is removed on success");
    let status = launcher.status(false).unwrap();
    assert_eq!(status.installed_version.as_deref(), Some("0.0.1"));
    assert!(ops::play_blocked(&status).is_none());
    assert!(fs::read_to_string(datadir::log_file(&env.data())).unwrap().contains("0.0.1"));

    // player data and a foreign file
    write_file(&env.client_file("client/d2r-saves/A.d2s"), b"character");
    write_file(&env.client_file("client/mods/mods-state.json"), b"{}");
    write_file(&env.client_file("client/user-notes.txt"), b"mine");

    // up to date: nothing is rewritten
    let marker_before = fs::read(env.inst().join(datadir::MARKER_FILE)).unwrap();
    let state_before = fs::read(datadir::state_file(&env.data())).unwrap();
    let saves_before = launcher.save_copies().unwrap().len();
    let report = install(&mut launcher, InstallMode::Update, TransportVia::Auto).unwrap();
    assert!(report.up_to_date && report.bytes_fetched == 0 && report.backup.is_none());
    assert_eq!(fs::read(env.inst().join(datadir::MARKER_FILE)).unwrap(), marker_before);
    assert_eq!(fs::read(datadir::state_file(&env.data())).unwrap(), state_before);
    assert_eq!(launcher.save_copies().unwrap().len(), saves_before);

    // 0.0.2: one changed, one added, one removed file
    let v2 = Release::new("0.0.2")
        .with("client/d2-server.exe", payload("server v2", 5500))
        .with("client/mods/example-mod/data/b.txt", payload("b", 800))
        .without("client/mods/example-mod/data/a.txt");
    env.site.publish(CHANNEL, &v2);
    let report = install(&mut launcher, InstallMode::Update, TransportVia::Auto).unwrap();
    assert_eq!((report.from_version.as_deref(), report.to_version.as_str()), (Some("0.0.1"), "0.0.2"));
    assert_eq!((report.applied.removed, report.applied.foreign.clone()), (1, vec!["client/user-notes.txt".to_string()]));
    assert_release_on_disk(&env, &v2);
    assert!(!env.client_file("client/mods/example-mod/data/a.txt").exists());
    assert_eq!(fs::read(env.client_file("client/d2r-saves/A.d2s")).unwrap(), b"character");
    assert_eq!(fs::read(env.client_file("client/mods/mods-state.json")).unwrap(), b"{}");
    assert_eq!(fs::read(env.client_file("client/user-notes.txt")).unwrap(), b"mine");
    let copy = report.backup.expect("a save copy is made before the update");
    assert!(copy.name.ends_with("0.0.1 to 0.0.2"), "{}", copy.name);
    assert_eq!(fs::read(copy.path.join("d2r-saves/A.d2s")).unwrap(), b"character");
    assert_eq!(launcher.status(false).unwrap().installed_version.as_deref(), Some("0.0.2"));

    // the record survives a restart of the launcher
    drop(launcher);
    let mut launcher = env.open();
    assert!(install(&mut launcher, InstallMode::Update, TransportVia::Auto).unwrap().up_to_date);

    // uninstall keeps player data and unknown files
    launcher.uninstall(&NullSink).unwrap();
    assert!(!env.inst().join(datadir::MARKER_FILE).exists() && !env.inst().join(".download").exists());
    assert!(!env.client_file("client/d2r-client.exe").exists());
    assert_eq!(fs::read(env.client_file("client/d2r-saves/A.d2s")).unwrap(), b"character");
    assert_eq!(fs::read(env.client_file("client/mods/mods-state.json")).unwrap(), b"{}");
    assert_eq!(fs::read(env.client_file("client/user-notes.txt")).unwrap(), b"mine");
    assert!(!env.client_file("client/mods/example-mod").exists(), "emptied folders go");
    assert_eq!(launcher.status(false).unwrap().installed_version, None);
    assert!(matches!(launcher.uninstall(&NullSink), Err(Error::Refused(_))));

    // cleanup keeps the save copies
    let report = launcher.cleanup().unwrap();
    assert!(!report.kept.is_empty() && datadir::save_copies_dir(&env.data()).is_dir());
    assert!(!datadir::state_file(&env.data()).exists());
    assert!(!launcher.save_copies().unwrap().is_empty());
}

#[test]
fn repair_restores_a_corrupted_file_and_keeps_player_data() {
    let env = Env::new("repair");
    let release = Release::new("0.0.1");
    env.site.publish(CHANNEL, &release);
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/d2r-saves/A.d2s"), b"character");

    let healthy = install(&mut launcher, InstallMode::Repair, TransportVia::Objects).unwrap();
    assert!(healthy.up_to_date, "nothing to repair");

    let victim = env.client_file("client/mods/example-mod/data/a.txt");
    let original = fs::read(&victim).unwrap();
    let mut damaged = original.clone();
    damaged[10] ^= 0xff;
    fs::write(&victim, &damaged).unwrap();
    let report = install(&mut launcher, InstallMode::Repair, TransportVia::Objects).unwrap();
    assert_eq!((report.mode, report.applied.written), (InstallMode::Repair, 1));
    assert_eq!(fs::read(&victim).unwrap(), original);
    assert_eq!(fs::read(env.client_file("client/d2r-saves/A.d2s")).unwrap(), b"character");

    fs::remove_file(&victim).unwrap();
    install(&mut launcher, InstallMode::Repair, TransportVia::Objects).unwrap();
    assert_eq!(fs::read(&victim).unwrap(), original);
}

#[test]
fn update_and_repair_need_an_install() {
    let env = Env::new("needs-install");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    for mode in [InstallMode::Update, InstallMode::Repair] {
        assert!(matches!(install(&mut launcher, mode, TransportVia::Auto), Err(Error::Refused(_))), "{mode:?}");
    }
    assert!(!env.inst().exists(), "a refusal creates nothing");
}

#[test]
fn seven_z_transport_installs_from_a_real_archive() {
    if !sevenzip_available() {
        eprintln!("skipped: no 7z binary");
        return;
    }
    let env = Env::new("sevenz");
    let release = Release::new("0.0.1").archive(ArchiveKind::Real7z);
    env.site.publish(CHANNEL, &release);
    let mut launcher = env.open();
    let report = install(&mut launcher, InstallMode::Install, TransportVia::SevenZ).unwrap();
    assert_eq!(report.via_used, TransportVia::SevenZ);
    assert_release_on_disk(&env, &release);
    assert!(datadir::download_dir(&env.data()).join("example-mod-0.0.1.7z").is_file());

    // auto prefers the archive when it is smaller than the objects to fetch
    let env = Env::new("sevenz-auto");
    env.site.publish(CHANNEL, &release);
    let mut launcher = env.open();
    let report = install(&mut launcher, InstallMode::Install, TransportVia::Auto).unwrap();
    assert_eq!(report.via_used, TransportVia::SevenZ);
    assert_release_on_disk(&env, &release);
    launcher.clean_cache().unwrap();
    assert!(!datadir::download_dir(&env.data()).exists());
}

#[test]
fn auto_falls_back_to_objects_when_the_archive_is_unusable_but_forced_7z_fails() {
    let env = Env::new("fallback");
    let release = Release::new("0.0.1").archive(ArchiveKind::Garbage);
    env.site.publish(CHANNEL, &release);
    let mut launcher = env.open();
    let recorder = Recorder::default();
    let report = launcher.install(request(InstallMode::Install, TransportVia::Auto), &recorder, &Cancel::new()).unwrap();
    assert_eq!(report.via_used, TransportVia::Objects);
    assert!(recorder.has("falling back to single files"), "{:?}", recorder.lines());
    assert_release_on_disk(&env, &release);

    let env = Env::new("forced-7z");
    env.site.publish(CHANNEL, &release);
    let mut launcher = env.open();
    let error = install(&mut launcher, InstallMode::Install, TransportVia::SevenZ).unwrap_err();
    assert!(!matches!(error, Error::Cancelled), "{error}");
    assert!(!env.client_file("client/d2r-client.exe").exists() && !env.inst().join(datadir::MARKER_FILE).exists());
    assert_eq!(launcher.status(false).unwrap().installed_version, None);

    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let error = install(&mut launcher, InstallMode::Install, TransportVia::SevenZ).unwrap_err();
    assert!(matches!(error, Error::Unsupported(_)), "a release without an archive: {error}");
}

/// Serves a site folder over HTTP on localhost, records the requested paths and runs `on_missing` before each 404.
struct HttpSite {
    addr: std::net::SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HttpSite {
    fn start(dir: PathBuf, on_missing: impl Fn() + Send + 'static) -> HttpSite {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (paths, stopped) = (seen.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let Some(path) = lines.next().and_then(|l| l.split(' ').nth(1).map(str::to_string)) else { continue };
                lines.by_ref().take_while(|l| !l.is_empty()).for_each(drop);
                paths.lock().unwrap().push(path.clone());
                let (status, body) = match fs::read(dir.join(path.trim_start_matches('/'))) {
                    Ok(bytes) => ("200 OK", bytes),
                    Err(_) => {
                        on_missing();
                        ("404 Not Found", Vec::new())
                    }
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
            }
        });
        HttpSite { addr, seen, stop, thread: Some(thread) }
    }

    fn requests(&self, needle: &str) -> usize {
        self.seen.lock().unwrap().iter().filter(|p| p.contains(needle)).count()
    }
}

impl Drop for HttpSite {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 0.0.1 installed, then a 0.0.2 with one small new file and a larger 7z published, so Auto starts with objects.
fn small_update(tag: &str) -> (Env, Release, Vec<u8>) {
    let env = Env::new(tag);
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    install(&mut env.open(), InstallMode::Install, TransportVia::Objects).unwrap();
    let changed = b"tiny".to_vec();
    let v2 = Release::new("0.0.2").with("client/mods/example-mod/data/b.txt", changed.clone()).archive(ArchiveKind::Real7z);
    let manifest = env.site.publish(CHANNEL, &v2);
    assert!(manifest.archive.unwrap().size > changed.len() as u64);
    (env, v2, changed)
}

fn open_http(env: &Env, http: &HttpSite) -> Launcher {
    env.open_with(Options { site: Some(format!("http://{}/", http.addr)), ..env.options() })
}

#[test]
fn auto_falls_back_to_the_archive_when_an_object_is_missing_for_update_and_repair() {
    if !sevenzip_available() {
        eprintln!("skipped: no 7z binary");
        return;
    }
    let (env, v2, changed) = small_update("object-404");
    env.site.drop_object(&changed);
    let http = HttpSite::start(env.site.dir.clone(), || {});
    let mut launcher = open_http(&env, &http);

    let error = install(&mut launcher, InstallMode::Update, TransportVia::Objects).unwrap_err();
    assert!(matches!(error, Error::Http { status: 404, .. }), "a forced transport never falls back: {error}");
    assert_eq!(http.requests(".7z"), 0);

    let recorder = Recorder::default();
    let report = launcher.install(request(InstallMode::Update, TransportVia::Auto), &recorder, &Cancel::new()).unwrap();
    assert_eq!((report.via_used, report.to_version.as_str()), (TransportVia::SevenZ, "0.0.2"));
    assert!(recorder.has("falling back to 7z archive"), "{:?}", recorder.lines());
    assert_release_on_disk(&env, &v2);
    assert_eq!(http.requests(".7z"), 1);

    let victim = env.client_file("client/mods/example-mod/data/b.txt");
    fs::remove_file(&victim).unwrap();
    let report = install(&mut launcher, InstallMode::Repair, TransportVia::Auto).unwrap();
    assert_eq!((report.via_used, report.applied.written), (TransportVia::SevenZ, 1));
    assert_eq!(fs::read(&victim).unwrap(), changed);
}

#[test]
fn auto_uses_objects_over_http_when_the_archive_is_broken_or_missing() {
    for (tag, delete) in [("http-garbage", false), ("http-no-7z", true)] {
        let env = Env::new(tag);
        let release = Release::new("0.0.1").archive(ArchiveKind::Garbage);
        let archive = env.site.publish(CHANNEL, &release).archive.unwrap();
        if delete {
            fs::remove_file(env.site.dir.join(&archive.path)).unwrap();
        }
        let http = HttpSite::start(env.site.dir.clone(), || {});
        let report = install(&mut open_http(&env, &http), InstallMode::Install, TransportVia::Auto).unwrap();
        assert_eq!(report.via_used, TransportVia::Objects, "{tag}");
        assert_eq!(http.requests(".7z"), 1, "{tag}");
        assert_release_on_disk(&env, &release);
    }
}

#[test]
fn auto_reports_a_clear_error_when_objects_and_archive_are_missing_and_tries_each_once() {
    let (env, _, changed) = small_update("both-404");
    env.site.drop_object(&changed);
    fs::remove_file(env.site.dir.join("releases/0.0.2/example-mod-0.0.2.7z")).unwrap();
    let http = HttpSite::start(env.site.dir.clone(), || {});
    let mut launcher = open_http(&env, &http);
    let error = install(&mut launcher, InstallMode::Update, TransportVia::Auto).unwrap_err();
    assert!(matches!(error, Error::DownloadFailed(_)), "{error}");
    let text = error.to_string();
    for part in ["try again in a few minutes", "install was not changed", "single files: HTTP 404", "7z archive: HTTP 404"] {
        assert!(text.contains(part), "{part:?} is missing in {text}");
    }
    assert_eq!((http.requests("/objects/"), http.requests(".7z")), (1, 1));
    assert_eq!(launcher.status(false).unwrap().installed_version.as_deref(), Some("0.0.1"));
    assert_release_on_disk(&env, &Release::new("0.0.1"));
    assert!(!env.inst().join(".download/stage").exists());
}

#[test]
fn cancelling_around_the_fallback_stops_the_update() {
    let (env, _, changed) = small_update("cancel-fallback");
    env.site.drop_object(&changed);

    let cancel = Cancel::new();
    let on_missing = cancel.clone();
    let http = HttpSite::start(env.site.dir.clone(), move || on_missing.cancel());
    let mut launcher = open_http(&env, &http);
    let error = launcher.install(request(InstallMode::Update, TransportVia::Auto), &NullSink, &cancel).unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error}");
    assert_eq!(http.requests(".7z"), 0, "a cancelled download must not start the archive");
    drop(launcher);
    drop(http);

    struct CancelOnFallback(Cancel);
    impl Sink for CancelOnFallback {
        fn emit(&self, event: Event) {
            if matches!(&event, Event::Log(t) if t.contains("falling back")) {
                self.0.cancel();
            }
        }
    }
    let cancel = Cancel::new();
    let sink = CancelOnFallback(cancel.clone());
    let error = env.open().install(request(InstallMode::Update, TransportVia::Auto), &sink, &cancel).unwrap_err();
    assert!(matches!(error, Error::Cancelled), "{error}");
    assert_release_on_disk(&env, &Release::new("0.0.1"));
    assert!(!env.inst().join(".download/stage").exists());
}

#[test]
fn an_interrupted_download_resumes_from_its_part_file() {
    let env = Env::new("resume");
    let release = Release::new("0.0.1");
    env.site.publish(CHANNEL, &release);
    let (path, bytes) = release.files[0].clone();
    let sha = launcher_core::verify::sha256_bytes(&bytes);
    let part = env.inst().join(".download/objects").join(&sha[..2]).join(format!("{sha}.part"));
    write_file(&part, &bytes[..bytes.len() / 2]);
    let mut launcher = env.open();
    // the work folder holds only launcher files, so the folder still counts as empty
    assert!(!launcher.status(false).unwrap().foreign_install);
    let report = install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    assert_eq!(fs::read(env.client_file(&path)).unwrap(), bytes);
    assert_release_on_disk(&env, &release);
    let total: u64 = release.files.iter().map(|(_, b)| b.len() as u64).sum();
    assert!(report.bytes_fetched < total, "{} of {total} bytes: the part was kept", report.bytes_fetched);
}

#[test]
fn a_failed_download_changes_nothing_and_the_next_run_completes() {
    let env = Env::new("failed-download");
    let release = Release::new("0.0.1");
    env.site.publish(CHANNEL, &release);
    let missing = release.files[3].1.clone();
    env.site.drop_object(&missing);
    let mut launcher = env.open();
    assert!(install(&mut launcher, InstallMode::Install, TransportVia::Objects).is_err());
    assert!(!env.client_file("client/d2r-client.exe").exists());
    assert!(!env.inst().join(datadir::MARKER_FILE).exists());
    assert!(!env.inst().join(".download/stage").exists());
    assert!(!launcher.status(false).unwrap().foreign_install, "a failed first install leaves no foreign folder");

    env.site.publish(CHANNEL, &release);
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    assert_release_on_disk(&env, &release);
}

#[test]
fn cancelling_stops_before_anything_is_written() {
    let env = Env::new("cancel");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    let cancel = Cancel::new();
    cancel.cancel();
    let error = launcher.install(request(InstallMode::Install, TransportVia::Objects), &NullSink, &cancel).unwrap_err();
    assert!(matches!(error, Error::Cancelled));
    assert_eq!(error.exit_code(), 130);
    assert!(!env.client_file("client/d2r-client.exe").exists());
    assert!(!env.inst().join(datadir::MARKER_FILE).exists());
}

#[test]
fn a_folder_without_our_marker_is_refused_unless_replaced() {
    let env = Env::new("foreign");
    let release = Release::new("0.0.1");
    env.site.publish(CHANNEL, &release);
    write_file(&env.client_file("client/user.txt"), b"theirs");
    let mut launcher = env.open();
    let status = launcher.status(false).unwrap();
    assert!(status.foreign_install);
    assert!(ops::play_blocked(&status).unwrap().contains("another product"));
    let error = install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap_err();
    assert!(matches!(error, Error::Refused(_)) && error.exit_code() == 3, "{error}");
    assert!(!env.client_file("client/d2r-client.exe").exists());
    assert!(matches!(launcher.uninstall(&NullSink), Err(Error::Refused(_))));

    let report = launcher
        .install(InstallRequest { mode: InstallMode::Install, via: TransportVia::Objects, replace: true }, &NullSink, &Cancel::new())
        .unwrap();
    assert_eq!(report.applied.foreign, vec!["client/user.txt".to_string()]);
    assert_eq!(fs::read(env.client_file("client/user.txt")).unwrap(), b"theirs", "unknown files are never deleted");
    assert_release_on_disk(&env, &release);
    assert!(!launcher.status(false).unwrap().foreign_install);
}

#[test]
fn another_products_marker_blocks_install_uninstall_and_play() {
    let env = Env::new("other-marker");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    write_file(
        &env.inst().join(datadir::MARKER_FILE),
        br#"{"madeBy":"other-product","id":"abc","version":"1.0.0"}"#,
    );
    let mut launcher = env.open();
    assert!(launcher.status(false).unwrap().foreign_install);
    assert!(matches!(install(&mut launcher, InstallMode::Install, TransportVia::Objects), Err(Error::Refused(_))));
    assert!(matches!(launcher.uninstall(&NullSink), Err(Error::Refused(_))));
    assert!(matches!(launcher.play(plain_play(true), &NullSink), Err(Error::Refused(_))));
    assert!(env.inst().join(datadir::MARKER_FILE).is_file());
}

#[test]
fn a_test_package_installs_only_from_a_non_stable_channel() {
    let env = Env::new("incomplete");
    let release = Release::new("0.0.1").incomplete();
    env.site.publish("stable", &release);
    let stable = Options { channel: Some("stable".into()), ..env.options() };
    let mut launcher = env.open_with(stable);
    let error = install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap_err();
    assert!(matches!(error, Error::Refused(m) if m.contains("test package")));
    assert!(!env.inst().exists());
    drop(launcher);

    env.site.publish(CHANNEL, &release);
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
}

#[test]
fn a_manifest_of_another_product_is_refused() {
    let env = Env::new("product");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let other = fs::read_to_string(brand_file(&env.s.root)).unwrap().replace("example-mod\"", "other-mod\"");
    fs::write(env.s.path("other-brand.json"), other).unwrap();
    let options = Options { brand: Some(env.s.path("other-brand.json")), ..env.options() };
    let mut launcher = env.open_with(options);
    let error = install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap_err();
    assert!(matches!(error, Error::ProductMismatch { .. }) && error.exit_code() == 3, "{error}");
}

#[test]
fn a_running_game_blocks_install_uninstall_restore_and_play() {
    let env = Env::new("running");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/d2r-saves/A.d2s"), b"x");
    let copy = launcher.backup_saves(BackupReason::Play { version: "0.0.1".into() }).unwrap().unwrap();

    let mut game: Child = Command::new("/bin/sh")
        .args(["-c", "sleep 30; true", "d2r-client.exe"])
        .arg(env.inst().join("client"))
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let blocked = |r: Result<(), Error>| matches!(r, Err(Error::Refused(m)) if m.contains("running"));
    assert!(launcher.status(false).unwrap().game_running);
    assert!(blocked(install(&mut launcher, InstallMode::Update, TransportVia::Auto).map(|_| ())));
    assert!(blocked(launcher.uninstall(&NullSink)));
    assert!(blocked(launcher.restore_save_copy(&copy.name)));
    let error = launcher.play(plain_play(true), &NullSink).unwrap_err();
    assert!(matches!(error, Error::Refused(m) if m.contains("already running")));
    game.kill().unwrap();
    game.wait().unwrap();
    assert!(!launcher.status(false).unwrap().game_running);
    launcher.restore_save_copy(&copy.name).unwrap();
}

#[test]
fn play_dry_run_plans_the_wine_command_without_side_effects() {
    let env = Env::new("dry-run");
    env.site.publish(CHANNEL, &Release::new("0.0.1").shared_stash());
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"x");
    write_file(&env.client_file("client/d2r-saves/A.d2s"), b"x");

    let report = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(report.pid.is_none() && report.log_path.is_none());
    let command = report.command;
    assert_eq!(command.program, PathBuf::from("/bin/true"));
    assert_eq!(command.cwd, env.inst().join("client"));
    let args = command.args.join(" ");
    assert!(args.contains("--d2r --shared-stash"), "the installed launch block is used: {args}");
    assert!(args.contains("Z:") && args.contains("--server-data-dir"), "{args}");
    assert!(command.env_set.iter().any(|(k, v)| k == "WINEPREFIX" && Path::new(v) == env.prefix));
    assert!(command.env_set.iter().any(|(k, _)| k == "D2R_GAME"));
    assert!(command.env_remove.iter().any(|k| k == "D2R_NO_MODS"));
    assert!(launcher.save_copies().unwrap().iter().all(|c| c.kind != BackupKind::Play), "a dry run makes no backup");
    assert!(!datadir::logs_dir(&env.data()).exists());
}

#[test]
fn play_starts_the_runner_backs_up_saves_and_logs() {
    let env = Env::new("play");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"x");
    write_file(&env.client_file("client/d2r-saves/A.d2s"), b"x");
    let report = launcher.play(launcher.play_request(false).unwrap(), &NullSink).unwrap();
    assert!(report.pid.is_some());
    assert!(report.log_path.as_ref().unwrap().is_file());
    let copies = launcher.save_copies().unwrap();
    assert!(copies.iter().any(|c| c.kind == BackupKind::Play && c.detail.contains("0.0.1")), "{copies:?}");
    assert!(fs::read_to_string(datadir::log_file(&env.data())).unwrap().contains("play 0.0.1"));
}

#[test]
fn play_is_refused_without_install_or_a_valid_d2r_folder() {
    let env = Env::new("play-refused");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    let error = launcher.play(plain_play(true), &NullSink).unwrap_err();
    assert!(matches!(&error, Error::Refused(m) if m.contains("not installed")) && error.exit_code() == 3);
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    drop(launcher);

    let wrong = env.s.path("not-d2r");
    fs::create_dir_all(&wrong).unwrap();
    let options = Options { game_dir: Some(wrong), ..env.options() };
    let mut launcher = env.open_with(options);
    assert!(launcher.status(false).unwrap().d2r.is_none(), "an invalid explicit folder is not replaced by detection");
    let error = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap_err();
    assert!(matches!(error, Error::Refused(m) if m.contains("not a Diablo II")));
}

#[test]
fn save_copies_can_be_restored() {
    let env = Env::new("restore");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let save = env.client_file("client/d2r-saves/A.d2s");
    write_file(&save, b"version one");
    let copy = launcher.backup_saves(BackupReason::Update { from: "0.0.1".into(), to: "manual".into() }).unwrap().unwrap();
    fs::write(&save, b"version two").unwrap();
    launcher.restore_save_copy(&copy.name).unwrap();
    assert_eq!(fs::read(&save).unwrap(), b"version one");
    let copies = launcher.save_copies().unwrap();
    assert!(copies.iter().any(|c| c.kind == BackupKind::Restore), "the current saves are copied before a restore: {copies:?}");
    assert!(matches!(launcher.restore_save_copy("../etc"), Err(Error::UnsafePath(_))));
    assert!(matches!(launcher.restore_save_copy("20200101-000000 nothing"), Err(Error::Refused(_))));
}

#[test]
fn cleanup_is_refused_while_installed_and_clean_cache_only_removes_download_files() {
    let env = Env::new("cleanup");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    assert!(matches!(launcher.cleanup(), Err(Error::Refused(_))));
    write_file(&datadir::download_dir(&env.data()).join("x.7z"), b"old");
    write_file(&env.inst().join(".download/objects/aa/bb.part"), b"part");
    launcher.clean_cache().unwrap();
    assert!(!datadir::download_dir(&env.data()).exists() && !env.inst().join(".download").exists());
    assert!(env.client_file("client/d2r-client.exe").is_file());
}

#[test]
fn settings_persist_and_are_validated() {
    let env = Env::new("settings");
    let mut launcher = env.open();
    let mut settings = launcher.settings();
    settings.channel = Some("beta".into());
    settings.close_after_play = true;
    settings.via = TransportVia::SevenZ;
    settings.extra.insert("futureKey".into(), json!(7));
    launcher.set_settings(settings.clone()).unwrap();
    drop(launcher);
    let launcher = env.open();
    assert_eq!(launcher.settings(), settings);
    let text = fs::read_to_string(datadir::state_file(&env.data())).unwrap();
    assert!(text.contains("futureKey"));

    let mut launcher = launcher;
    let bad = Settings { channel: Some("../x".into()), ..launcher.settings() };
    assert!(matches!(launcher.set_settings(bad), Err(Error::InvalidArgs(_))));
    let bad = Settings { site: Some("ftp://x.invalid/".into()), ..launcher.settings() };
    assert!(launcher.set_settings(bad).is_err());
    assert_eq!(launcher.settings(), settings, "a rejected change leaves the settings alone");
}

#[test]
fn set_settings_refuses_a_new_invalid_game_dir_and_keeps_the_saved_one() {
    let env = Env::new("settings-game-dir");
    let mut launcher = env.open_with(Options { game_dir: None, ..env.options() });
    launcher.set_settings(Settings { game_dir: Some(env.d2r.clone()), ..launcher.settings() }).unwrap();

    let wrong = env.s.path("not-d2r");
    fs::create_dir_all(&wrong).unwrap();
    let error = launcher.set_settings(Settings { game_dir: Some(wrong), ..launcher.settings() }).unwrap_err();
    assert!(matches!(&error, Error::Refused(m) if m.contains("not a Diablo II")), "{error:?}");
    assert_eq!(launcher.settings().game_dir, Some(env.d2r.clone()), "a rejected folder leaves the saved one alone");
    launcher.set_settings(Settings { game_dir: None, ..launcher.settings() }).unwrap();
    assert_eq!(launcher.settings().game_dir, None, "clearing the folder is never blocked");
}

#[test]
fn a_saved_game_dir_that_went_stale_does_not_block_unrelated_settings() {
    let env = Env::new("settings-stale-game-dir");
    let mut launcher = env.open_with(Options { game_dir: None, ..env.options() });
    launcher.set_settings(Settings { game_dir: Some(env.d2r.clone()), ..launcher.settings() }).unwrap();
    assert!(launcher.status(false).unwrap().d2r.is_some());

    fs::remove_dir_all(&env.d2r).unwrap();
    launcher.set_settings(Settings { close_after_play: true, ..launcher.settings() }).unwrap();
    assert!(launcher.settings().close_after_play && launcher.settings().game_dir.is_some());

    let status = launcher.status(false).unwrap();
    assert!(status.d2r.is_none(), "a stale saved folder is not replaced by detection");
    assert!(status.d2r_error.as_deref().is_some_and(|m| m.contains("is not a folder")), "{status:?}");
}

#[test]
fn status_reports_why_an_explicit_game_dir_was_rejected() {
    let env = Env::new("status-d2r-error");
    let launcher = env.open();
    let status = launcher.status(false).unwrap();
    assert!(status.d2r.is_some() && status.d2r_error.is_none(), "{status:?}");
    drop(launcher);

    let unset = env.open_with(Options { game_dir: None, ..env.options() });
    assert!(unset.status(false).unwrap().d2r_error.is_none());
    drop(unset);

    let wrong = env.s.path("not-d2r");
    fs::create_dir_all(&wrong).unwrap();
    let launcher = env.open_with(Options { game_dir: Some(wrong), ..env.options() });
    let status = launcher.status(false).unwrap();
    assert!(status.d2r.is_none());
    assert!(status.d2r_error.as_deref().is_some_and(|m| m.contains("not a Diablo II")), "{status:?}");
}

#[test]
fn self_update_reports_when_no_launcher_is_published() {
    let env = Env::new("self-update");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    let report = launcher.self_update(&NullSink, &Cancel::new()).unwrap();
    assert!(!report.updated && report.latest.is_none(), "{report:?}");
}

#[test]
fn detect_lists_the_explicit_d2r_folder_first() {
    let env = Env::new("detect");
    let detection = env.open().detect();
    assert_eq!(detection.installs[0].path, env.d2r);
    assert_eq!(detection.installs[0].source, "option");
    assert!(detection.installs[0].build_info.is_some());
}

// ---------------------------------------------------------------- verify_data protocol

fn shell(script: &str) -> LaunchCommand {
    LaunchCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
        cwd: std::env::temp_dir(),
        ..LaunchCommand::default()
    }
}

const CONVERSATION: &str = r#"
echo "umu-run: Proton ready"
echo "pressure-vessel noise" >&2
echo '{"event":"ready","data_build":95032,"load_ms":42}'
read line
case "$line" in *shutdown*) echo '{"event":"bye"}'; exit 0;; esac
exit 3
"#;

#[test]
fn verify_protocol_skips_wrapper_lines_and_answers_ready_with_shutdown() {
    let recorder = Recorder::default();
    let report = verify_data_command(&shell(CONVERSATION), Duration::from_secs(20), &recorder, &Cancel::new()).unwrap();
    assert_eq!((report.data_build, report.load_ms), (Some(95032), 42));
    assert_eq!(report.wrapper_lines, vec!["umu-run: Proton ready".to_string()]);
    assert!(recorder.has("umu-run: Proton ready") && recorder.has("pressure-vessel noise"));
}

#[test]
fn verify_protocol_reports_an_error_event() {
    let script = r#"echo 'wrapper'; echo '{"event":"error","message":"cannot read the CASC data"}'; sleep 30"#;
    let started = Instant::now();
    let error = verify_data_command(&shell(script), Duration::from_secs(20), &NullSink, &Cancel::new()).unwrap_err();
    assert!(matches!(&error, Error::Launch(m) if m.contains("cannot read the CASC data")), "{error}");
    assert!(started.elapsed() < Duration::from_secs(10), "the child is stopped, not waited for");
}

#[test]
fn verify_protocol_fails_without_ready_bye_or_a_clean_exit() {
    let run = |script: &str| verify_data_command(&shell(script), Duration::from_secs(20), &NullSink, &Cancel::new());
    let error = run("echo only wrapper; exit 1").unwrap_err();
    assert!(matches!(&error, Error::Launch(m) if m.contains("before it reported ready")), "{error}");
    let error = run(r#"echo '{"event":"ready","data_build":1,"load_ms":2}'; read l; exit 0"#).unwrap_err();
    assert!(matches!(&error, Error::Launch(m) if m.contains("bye: false")), "{error}");
    let error = run(r#"echo '{"event":"ready","data_build":1,"load_ms":2}'; read l; echo '{"event":"bye"}'; exit 4"#).unwrap_err();
    assert!(matches!(&error, Error::Launch(m) if m.contains("exit")), "{error}");
    assert!(matches!(
        verify_data_command(&LaunchCommand { program: "/nonexistent/runner".into(), ..shell("") }, Duration::from_secs(5), &NullSink, &Cancel::new()),
        Err(Error::Launch(_))
    ));
}

#[test]
fn verify_protocol_times_out_and_cancels_without_hanging() {
    let started = Instant::now();
    let error = verify_data_command(&shell("sleep 30"), Duration::from_millis(400), &NullSink, &Cancel::new()).unwrap_err();
    assert!(matches!(&error, Error::Launch(m) if m.contains("did not answer")), "{error}");
    assert!(started.elapsed() < Duration::from_secs(10));

    let cancel = Cancel::new();
    let flag = cancel.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.cancel();
    });
    let started = Instant::now();
    let error = verify_data_command(&shell("sleep 30"), Duration::from_secs(60), &NullSink, &cancel).unwrap_err();
    canceller.join().unwrap();
    assert!(matches!(error, Error::Cancelled) && error.exit_code() == 130);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn verify_protocol_applies_the_command_environment() {
    let mut command = shell(
        r#"echo "foo=$FOO home=${HOME-unset}"; echo '{"event":"ready","data_build":"95032","load_ms":1}'; read l; echo '{"event":"bye"}'"#,
    );
    command.env_set = vec![("FOO".into(), "bar".into())];
    command.env_remove = vec!["HOME".into()];
    let report = verify_data_command(&command, Duration::from_secs(20), &NullSink, &Cancel::new()).unwrap();
    assert_eq!(report.wrapper_lines, vec!["foo=bar home=unset".to_string()]);
    assert_eq!(report.data_build, Some(95032), "a numeric string counts");
}

#[test]
fn verify_data_plans_the_server_through_the_runner_and_reads_its_answer() {
    let env = Env::new("verify-data");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let runner = env.s.path("fake-wine");
    write_script(&runner, &format!("printf 'args: %s\\n' \"$*\"\n{CONVERSATION}"));
    let options = Options {
        runner: Some(RunnerChoice::Explicit { kind: RunnerKind::Wine, path: runner }),
        ..env.options()
    };
    let mut launcher = env.open_with(options);
    let blocked = launcher.verify_data(&NullSink, &Cancel::new()).unwrap_err();
    assert!(matches!(blocked, Error::Refused(m) if m.contains("not installed")));

    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let report = launcher.verify_data(&NullSink, &Cancel::new()).unwrap();
    assert_eq!((report.data_build, report.load_ms), (Some(95032), 42));
    let args = report.wrapper_lines.iter().find(|l| l.starts_with("args:")).expect("the runner saw the server command");
    assert!(args.contains("d2-server.exe") && args.contains("serve-control") && args.contains("--data d2r"), "{args}");
}

#[test]
fn verify_data_with_a_runner_that_does_not_speak_the_protocol_fails_cleanly() {
    let env = Env::new("verify-data-true");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let error = launcher.verify_data(&NullSink, &Cancel::new()).unwrap_err();
    assert!(matches!(error, Error::Launch(_)), "{error}");
}

/// An external folder with a canary a careless cleanup or download would delete or change.
fn external_canary(env: &Env, name: &str, link_rel: &str) -> (PathBuf, PathBuf) {
    let external = env.s.path(name);
    let canary = external.join("stage/keep.txt");
    write_file(&canary, b"outside");
    write_file(&external.join("objects/keep.txt"), b"outside");
    let link = env.inst().join(link_rel);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&external, &link).unwrap();
    (external, canary)
}

fn external_listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = walkdir::WalkDir::new(dir)
        .into_iter()
        .map(|e| e.unwrap().path().strip_prefix(dir).unwrap().display().to_string())
        .collect();
    names.sort();
    names
}

fn assert_install_refused_untouched(env: &Env, external: &Path, canary: &Path) {
    let before = external_listing(external);
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    let error = install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap_err();
    assert!(matches!(error, Error::Refused(_)), "{error:?}");
    assert_eq!(fs::read(canary).unwrap(), b"outside");
    assert_eq!(external_listing(external), before, "nothing outside the install was created or removed");
    assert!(!env.inst().join(datadir::MARKER_FILE).exists());
}

#[test]
fn a_symlinked_work_folder_is_refused_and_the_target_stays_untouched() {
    let env = Env::new("link-download");
    let (external, canary) = external_canary(&env, "outside-download", ".download");
    assert_install_refused_untouched(&env, &external, &canary);
}

#[test]
fn a_symlinked_stage_folder_is_refused_and_the_target_stays_untouched() {
    let env = Env::new("link-stage");
    let (external, canary) = external_canary(&env, "outside-stage", ".download/stage");
    assert_install_refused_untouched(&env, &external, &canary);
}

#[test]
fn a_symlinked_objects_folder_is_refused_and_nothing_is_downloaded_into_the_target() {
    let env = Env::new("link-objects");
    let (external, canary) = external_canary(&env, "outside-objects", ".download/objects");
    assert_install_refused_untouched(&env, &external, &canary);
}

#[test]
fn a_symlinked_object_shard_folder_is_refused() {
    let env = Env::new("link-shard");
    let release = Release::new("0.0.1");
    let sha = launcher_core::verify::sha256_bytes(&release.files[0].1);
    let (external, canary) = external_canary(&env, "outside-shard", &format!(".download/objects/{}", &sha[..2]));
    assert_install_refused_untouched(&env, &external, &canary);
}

#[test]
fn clean_cache_unlinks_nothing_through_a_symlinked_work_folder() {
    let env = Env::new("link-clean");
    let (external, canary) = external_canary(&env, "outside-clean", ".download");
    let mut launcher = env.open();
    assert!(launcher.clean_cache().is_err());
    assert_eq!(fs::read(&canary).unwrap(), b"outside");
    assert!(external.exists());
}

#[test]
fn auth_settings_normalize_clear_empty_and_reject_malformed_without_echoing() {
    let env = Env::new("auth-settings");
    let mut launcher = env.open();
    let mut s = launcher.settings();
    s.cookie_path = Some(PathBuf::from("  /opt/example/cookie.bin  "));
    s.machine_guid = Some("  {a1B2c3D4-e5F6-7890-aBcD-Ef0123456789} ".into());
    s.volume_serial = Some(" 0x1a2b-3c4d ".into());
    launcher.set_settings(s).unwrap();

    let saved = launcher.settings();
    assert_eq!(saved.cookie_path, Some(PathBuf::from("/opt/example/cookie.bin")));
    assert_eq!(saved.machine_guid.as_deref(), Some("a1B2c3D4-e5F6-7890-aBcD-Ef0123456789"));
    assert_eq!(saved.volume_serial.as_deref(), Some("1A2B3C4D"));

    let bad_guid_input = "INVALID-GUID-SAMPLE-99999999";
    let err = launcher
        .set_settings(Settings { machine_guid: Some(bad_guid_input.into()), ..saved.clone() })
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgs(_)));
    assert!(!err.to_string().contains(bad_guid_input));

    let bad_serial_input = "INVALID-SERIAL-SAMPLE";
    let err = launcher
        .set_settings(Settings { volume_serial: Some(bad_serial_input.into()), ..saved.clone() })
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgs(_)));
    assert!(!err.to_string().contains(bad_serial_input));

    let err = launcher
        .set_settings(Settings { cookie_path: Some(PathBuf::from("--evil-flag")), ..saved.clone() })
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgs(_)));
    assert!(!err.to_string().contains("--evil-flag"));
    assert_eq!(launcher.settings(), saved);

    let cleared = Settings {
        cookie_path: Some(PathBuf::from("   ")),
        machine_guid: Some("   ".into()),
        volume_serial: Some("".into()),
        ..saved
    };
    launcher.set_settings(cleared).unwrap();
    let after = launcher.settings();
    assert_eq!(after.cookie_path, None);
    assert_eq!(after.machine_guid, None);
    assert_eq!(after.volume_serial, None);
}

#[test]
fn auth_precedence_cli_then_env_then_settings_then_prefix_and_native_play() {
    let env = Env::new("auth-precedence");
    let cookie_in_pfx = env
        .prefix
        .join("drive_c/users/player/AppData/Local/Blizzard Entertainment/ClientSdk/cookie.bin");
    write_file(&cookie_in_pfx, b"pfx-cookie");
    write_file(
        &env.prefix.join("system.reg"),
        b"WINE REGISTRY Version 2\n[Software\\\\Microsoft\\\\Cryptography]\n\"MachineGuid\"=\"11111111-1111-1111-1111-111111111111\"\n",
    );

    let release = Release::new("0.0.1")
        .with("client/d2r-client", b"#!/bin/sh\nexit 0\n".to_vec())
        .with("client/d2-server", b"#!/bin/sh\nexit 0\n".to_vec());
    env.site.publish(CHANNEL, &release);

    let mut base_opts = env.options();
    base_opts.runner = None;
    let mut launcher = env.open_with(base_opts.clone());
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"root");

    // Prefix provides cookie & guid; the volume serial file is invalid (not replaced) and warns cleanly.
    write_file(&env.prefix.join("drive_c/.windows-serial"), b"not a serial\n");
    let detection = launcher.detect();
    assert_eq!(
        detection.linux_auth,
        Some(LinuxAuthSummary {
            cookie_path: AuthValueSource::Prefix,
            machine_guid: AuthValueSource::Prefix,
            volume_serial: AuthValueSource::Missing,
        })
    );
    assert_eq!(detection.warnings.len(), 1);
    assert_eq!(detection.warnings[0].code, "volume-serial-missing");

    let report = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert_eq!(report.command.program, env.client_file("client/d2r-client"));
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(report.warnings[0].code, "volume-serial-missing");
    assert!(!report.command.args.iter().any(|a| a == "--volume-serial"));

    // Save settings for all three, then verify per-field CLI > env > saved precedence.
    let saved_cookie = env.s.path("saved-cookie.bin");
    write_file(&saved_cookie, b"cookie");
    let mut settings = launcher.settings();
    settings.cookie_path = Some(saved_cookie.clone());
    settings.machine_guid = Some("22222222-2222-2222-2222-222222222222".into());
    settings.volume_serial = Some("22223333".into());
    launcher.set_settings(settings).unwrap();
    drop(launcher);

    let env_cookie = env.s.path("env-cookie.bin");
    let cli_cookie = env.s.path("cli-cookie.bin");
    write_file(&env_cookie, b"cookie");
    write_file(&cli_cookie, b"cookie");
    let env_vars = |key: &str| match key {
        ops::COOKIE_PATH_ENV => Some(env_cookie.to_string_lossy().into_owned()),
        ops::MACHINE_GUID_ENV => Some("33333333-3333-3333-3333-333333333333".to_string()),
        _ => None,
    };
    let cli_opts = Options { cookie_path: Some(cli_cookie.clone()), ..base_opts.clone() };
    let mut launcher = try_open(cli_opts, &env_vars).unwrap();
    assert_eq!(launcher.effective_cookie_path(), Some(cli_cookie.clone()));
    assert_eq!(launcher.effective_machine_guid().as_deref(), Some("33333333-3333-3333-3333-333333333333"));
    assert_eq!(launcher.effective_volume_serial().as_deref(), Some("22223333"));
    assert_eq!(
        launcher.linux_auth_summary(),
        LinuxAuthSummary {
            cookie_path: AuthValueSource::Override,
            machine_guid: AuthValueSource::Override,
            volume_serial: AuthValueSource::Saved,
        }
    );

    let report = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(
        report.command.args[..7],
        [
            "--d2r",
            "--cookie-path",
            cli_cookie.to_str().unwrap(),
            "--machine-guid",
            "33333333-3333-3333-3333-333333333333",
            "--volume-serial",
            "22223333",
        ]
    );
    drop(launcher);

    // Invalid CLI or env auth values fail on open without echoing raw input.
    let bad_opts = Options { machine_guid: Some("SECRET-INVALID-CLI-GUID".into()), ..base_opts.clone() };
    let err = try_open(bad_opts, &|_| None).err().expect("malformed CLI machine GUID must fail");
    assert!(matches!(err, Error::InvalidArgs(_)));
    assert!(!err.to_string().contains("SECRET-INVALID-CLI-GUID"));

    let bad_env = |key: &str| (key == ops::VOLUME_SERIAL_ENV).then(|| "SECRET-INVALID-ENV-SER".to_string());
    let err = try_open(base_opts, &bad_env).err().expect("malformed env volume serial must fail");
    assert!(matches!(err, Error::InvalidArgs(_)));
    assert!(!err.to_string().contains("SECRET-INVALID-ENV-SER"));
}

#[test]
fn status_sign_in_uses_selected_prefix_cookie_and_auth_overrides() {
    let env = Env::new("status-sign-in");
    let standalone_d2r = env.s.path("standalone-d2r");
    write_file(&standalone_d2r.join("D2R.exe"), b"exe");
    write_file(&standalone_d2r.join(".build.info"), b"Branch!STRING:0|Active!DEC:1|Version!STRING:0\nus|1|1.6.95032\n");
    fs::create_dir_all(standalone_d2r.join("Data")).unwrap();

    let selected_prefix = env.s.path("selected-prefix");
    let pfx_cookie = selected_prefix
        .join("drive_c/users/player/AppData/Local/Blizzard Entertainment/ClientSdk/cookie.bin");
    write_file(&pfx_cookie, b"pfx-cookie");
    write_file(
        &selected_prefix.join("system.reg"),
        b"WINE REGISTRY Version 2\n[Software\\\\Microsoft\\\\Cryptography]\n\"MachineGuid\"=\"11111111-1111-1111-1111-111111111111\"\n",
    );
    write_file(&selected_prefix.join("drive_c/.windows-serial"), b"12345678\n");

    let base_opts = Options {
        game_dir: Some(standalone_d2r),
        prefix: Some(selected_prefix),
        ..env.options()
    };
    let mut launcher = env.open_with(base_opts.clone());
    let status = launcher.status(false).unwrap();
    let sign_in = status.sign_in.expect("sign_in populated for selected prefix");
    assert_eq!(sign_in.verdict, SignInVerdict::Valid);
    assert_eq!(sign_in.account_ts, None);
    assert_eq!(sign_in.message, "Ready");

    let missing_cookie = env.s.path("missing-saved-cookie.bin");
    let mut settings = launcher.settings();
    settings.cookie_path = Some(missing_cookie);
    launcher.set_settings(settings).unwrap();
    let missing_status = launcher.status(false).unwrap().sign_in.unwrap();
    assert_eq!(missing_status.verdict, SignInVerdict::Missing);
    assert_eq!(missing_status.message, "Configured Battle.net cookie file was not found.");

    let existing_saved_cookie = env.s.path("existing-saved-cookie.bin");
    write_file(&existing_saved_cookie, b"saved-cookie");
    let mut settings = launcher.settings();
    settings.cookie_path = Some(existing_saved_cookie);
    launcher.set_settings(settings).unwrap();
    let saved_status = launcher.status(false).unwrap().sign_in.unwrap();
    assert_eq!(saved_status.verdict, SignInVerdict::Valid);
    assert_eq!(saved_status.message, "Ready");
    drop(launcher);

    let missing_cli_cookie = env.s.path("missing-cli-cookie.bin");
    let cli_missing_opts = Options { cookie_path: Some(missing_cli_cookie), ..base_opts.clone() };
    let launcher = env.open_with(cli_missing_opts);
    let cli_missing = launcher.status(false).unwrap().sign_in.unwrap();
    assert_eq!(cli_missing.verdict, SignInVerdict::Missing);
    assert_eq!(cli_missing.message, "Configured Battle.net cookie file was not found.");
    drop(launcher);

    let existing_cli_cookie = env.s.path("existing-cli-cookie.bin");
    write_file(&existing_cli_cookie, b"cli-cookie");
    let cli_ok_opts = Options { cookie_path: Some(existing_cli_cookie), ..base_opts };
    let launcher = env.open_with(cli_ok_opts);
    let cli_ok = launcher.status(false).unwrap().sign_in.unwrap();
    assert_eq!(cli_ok.verdict, SignInVerdict::Valid);
    assert_eq!(cli_ok.message, "Ready");
}

#[test]
fn status_sign_in_populates_without_detected_d2r_folder() {
    let env = Env::new("status-sign-in-no-d2r");
    let not_d2r = env.s.path("not-d2r");
    fs::create_dir_all(&not_d2r).unwrap();

    let selected_prefix = env.s.path("selected-prefix");
    let pfx_cookie = selected_prefix
        .join("drive_c/users/player/AppData/Local/Blizzard Entertainment/ClientSdk/cookie.bin");
    write_file(&pfx_cookie, b"pfx-cookie");
    write_file(
        &selected_prefix.join("system.reg"),
        b"WINE REGISTRY Version 2\n[Software\\\\Microsoft\\\\Cryptography]\n\"MachineGuid\"=\"11111111-1111-1111-1111-111111111111\"\n",
    );
    write_file(&selected_prefix.join("drive_c/.windows-serial"), b"12345678\n");

    let opts = Options {
        game_dir: Some(not_d2r),
        prefix: Some(selected_prefix),
        ..env.options()
    };
    let mut launcher = env.open_with(opts);
    let status = launcher.status(false).unwrap();
    assert!(status.d2r.is_none());
    let sign_in = status.sign_in.expect("sign_in populated even when d2r is None");
    assert_eq!(sign_in.verdict, SignInVerdict::Valid);
    assert_eq!(
        launcher.detect().linux_auth,
        Some(LinuxAuthSummary {
            cookie_path: AuthValueSource::Prefix,
            machine_guid: AuthValueSource::Prefix,
            volume_serial: AuthValueSource::Prefix,
        })
    );

    let missing_cookie = env.s.path("missing-saved-cookie.bin");
    let mut settings = launcher.settings();
    settings.cookie_path = Some(missing_cookie);
    launcher.set_settings(settings).unwrap();
    let status = launcher.status(false).unwrap();
    assert!(status.d2r.is_none());
    assert_eq!(status.sign_in.unwrap().verdict, SignInVerdict::Missing);
    assert_eq!(launcher.detect().linux_auth.unwrap().cookie_path, AuthValueSource::Missing);
}

#[test]
fn detect_uses_native_auth_warnings_pre_install_and_wine_warnings_only_for_exe_install() {
    let env = Env::new("detect-pre-install-native-warnings");
    let launcher = env.open();

    let pre_install = launcher.detect();
    let pre_codes: Vec<&str> = pre_install.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(pre_codes, ["cookie-path-missing", "machine-guid-missing"]);
    assert!(!pre_codes.iter().any(|c| *c == "runner-missing" || *c == "d3d12core-missing"));

    write_file(&env.client_file("client/d2r-client.exe"), b"MZ");
    let wine_only = launcher.detect();
    let wine_codes: Vec<&str> = wine_only.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(wine_codes, ["d3d12core-missing"]);

    write_file(&env.client_file("client/d2r-client"), b"#!/bin/sh\nexit 0\n");
    let native = launcher.detect();
    let native_codes: Vec<&str> = native.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(native_codes, ["cookie-path-missing", "machine-guid-missing"]);
}

fn realm_brand_options(env: &Env, edit: impl FnOnce(&mut serde_json::Value)) -> Options {
    let mut brand: serde_json::Value = serde_json::from_str(BRAND_JSON).unwrap();
    edit(&mut brand);
    let path = env.s.path("realm-brand.json");
    fs::write(&path, brand.to_string()).unwrap();
    Options { brand: Some(path), ..env.options() }
}

fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2).find_map(|pair| (pair[0] == flag).then_some(pair[1].as_str()))
}

#[test]
fn online_play_hands_off_to_the_brand_realm_and_offline_stays_the_default() {
    let env = Env::new("realm-play");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"x");

    assert_eq!(launcher.play_mode(), PlayMode::Offline);
    let offline = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap().command;
    assert!(offline.args.iter().any(|a| a == "--server-exe") && !offline.args.iter().any(|a| a == "--server"));
    for name in launcher_core::launch::REALM_SCRUB_ENV {
        assert!(offline.env_remove.iter().any(|k| k == name), "a branded offline start scrubs {name}");
    }

    let settings = Settings { play_mode: Some(PlayMode::Online), ..launcher.settings() };
    launcher.set_settings(settings).unwrap();
    drop(launcher);
    let mut launcher = env.open();
    assert_eq!(launcher.play_mode(), PlayMode::Online, "the choice survives a restart");
    assert_eq!(launcher.play_request(true).unwrap().realm.unwrap().server(), "realm.example.invalid:6112");

    let ca = env.client_file("client/realm/realm-ca.pem");
    write_file(&ca, b"x");
    let online = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap().command;
    let args = &online.args;
    for flag in ["--rust-gateway", "--d2r", "--quic-only"] {
        assert!(args.iter().any(|a| a == flag), "{flag} missing in {args:?}");
    }
    assert_eq!(arg_after(args, "--server"), Some("realm.example.invalid:6112"));
    let private_copy = launcher_core::launch::realm_ca_copy_path(&env.data(), b"x");
    let wine_copy = format!("Z:{}", private_copy.to_str().unwrap().replace('/', "\\"));
    assert_eq!(arg_after(args, "--realm-ca-cert"), Some(wine_copy.as_str()), "{args:?}");
    assert!(!private_copy.exists(), "a plan stages nothing");
    assert_eq!(arg_after(args, "--realm-spki-pin").map(str::len), Some(64));
    assert!(!args.iter().any(|a| a == "--server-exe" || a == "--server-data-dir"), "{args:?}");
    for key in ["D2R_REALM_TRANSPORT", "D2R_REALM_CA_CERT"] {
        assert!(online.env_remove.iter().any(|k| k == key), "{key}");
    }

    let mut forced_offline = launcher.play_request(true).unwrap();
    forced_offline.realm = launcher.realm_for(PlayMode::Offline).unwrap();
    let command = launcher.play(forced_offline, &NullSink).unwrap().command;
    assert!(command.args.iter().any(|a| a == "--server-exe"));
    assert!(launcher.save_copies().unwrap().iter().all(|c| c.kind != BackupKind::Play), "plans make no backup");
}

#[test]
fn a_linked_realm_ca_is_refused_before_play() {
    let env = Env::new("realm-link");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let real = env.s.path("outside/realm-ca.pem");
    write_file(&real, b"x");
    fs::create_dir_all(env.client_file("client/realm")).unwrap();
    std::os::unix::fs::symlink(&real, env.client_file("client/realm/realm-ca.pem")).unwrap();
    let settings = Settings { play_mode: Some(PlayMode::Online), ..launcher.settings() };
    launcher.set_settings(settings).unwrap();
    let error = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap_err();
    assert!(matches!(&error, Error::Refused(m) if m.contains("link")), "{error:?}");
}

#[test]
fn a_real_online_play_stages_a_private_ca_copy_that_later_install_changes_cannot_redirect() {
    let env = Env::new("realm-stage");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let ca = env.client_file("client/realm/realm-ca.pem");
    write_file(&ca, b"trusted root");
    let settings = Settings { play_mode: Some(PlayMode::Online), ..launcher.settings() };
    launcher.set_settings(settings).unwrap();

    let report = launcher.play(launcher.play_request(false).unwrap(), &NullSink).unwrap();
    assert!(report.pid.is_some());
    let copy = launcher_core::launch::realm_ca_copy_path(&env.data(), b"trusted root");
    assert_eq!(fs::read(&copy).unwrap(), b"trusted root");
    assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600);
    let name = launcher_core::launch::realm_ca_copy_name(b"trusted root");
    assert!(report.command.args.iter().any(|a| a.starts_with("Z:") && a.ends_with(&format!(r"\realm\{name}"))));

    fs::remove_file(&ca).unwrap();
    std::os::unix::fs::symlink(env.s.path("elsewhere"), &ca).unwrap();
    assert_eq!(fs::read(&copy).unwrap(), b"trusted root", "the staged copy does not follow the install file");
    let error = launcher.play(launcher.play_request(false).unwrap(), &NullSink).unwrap_err();
    assert!(matches!(&error, Error::Refused(m) if m.contains("link")), "{error:?}");
    assert_eq!(fs::read(&copy).unwrap(), b"trusted root", "a refused start leaves the copy alone");
}

#[test]
fn print_command_stages_the_ca_so_the_printed_command_works_and_follows_a_rotation() {
    let env = Env::new("realm-print");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let ca = env.client_file("client/realm/realm-ca.pem");
    write_file(&ca, b"root one");
    launcher.set_settings(Settings { play_mode: Some(PlayMode::Online), ..launcher.settings() }).unwrap();
    let realm_dir = env.data().join("realm");
    let ca_arg = |report: &PlayReport| arg_after(&report.command.args, "--realm-ca-cert").unwrap().to_string();
    let unix = |wine_path: &str| PathBuf::from(wine_path.strip_prefix("Z:").unwrap().replace('\\', "/"));

    let plan = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(!realm_dir.exists(), "a plain dry run writes nothing");
    assert!(!unix(&ca_arg(&plan)).exists());

    let first = launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(first.pid.is_none() && first.log_path.is_none());
    assert_eq!(ca_arg(&first), ca_arg(&plan), "the same content gives the same path");
    assert_eq!(fs::read(unix(&ca_arg(&first))).unwrap(), b"root one", "the printed command works on first use");
    assert!(launcher.save_copies().unwrap().iter().all(|c| c.kind != BackupKind::Play), "printing makes no backup");
    assert!(!datadir::logs_dir(&env.data()).exists(), "printing starts nothing");

    write_file(&ca, b"root two");
    let rotated = launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert_ne!(ca_arg(&rotated), ca_arg(&first));
    assert_eq!(fs::read(unix(&ca_arg(&rotated))).unwrap(), b"root two");
    assert_eq!(fs::read(unix(&ca_arg(&first))).unwrap(), b"root one", "the earlier certificate is not clobbered");
    assert_eq!(fs::read_dir(&realm_dir).unwrap().count(), 2);

    let dry = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert_eq!(ca_arg(&dry), ca_arg(&rotated), "a dry run plans the rotated path without writing");

    let offline = Settings { play_mode: Some(PlayMode::Offline), ..launcher.settings() };
    launcher.set_settings(offline).unwrap();
    let before = fs::read_dir(&realm_dir).unwrap().count();
    let preset = realm_dir.join("realm.json");
    assert!(!preset.exists());
    launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert_eq!(fs::read_dir(&realm_dir).unwrap().count(), before + 1, "an offline print adds only the preset");
    assert!(preset.exists());
}

#[test]
fn a_stale_saved_online_choice_does_not_block_other_settings_on_a_brand_without_a_realm() {
    let env = Env::new("realm-stale");
    let with_realm = env.open();
    drop(with_realm);
    let state_path = env.data().join("launcher.json");
    fs::write(&state_path, r#"{"settings":{"playMode":"online","closeAfterPlay":true,"futureKey":7}}"#).unwrap();

    let options = realm_brand_options(&env, |brand| {
        brand.as_object_mut().unwrap().remove("realm");
    });
    let mut launcher = env.open_with(options);
    assert_eq!(launcher.play_mode(), PlayMode::Offline);
    assert_eq!(launcher.settings().play_mode, None, "the stale choice is dropped on load");

    let mut settings = launcher.settings();
    settings.game_dir = Some(env.d2r.clone());
    settings.cookie_path = Some(env.s.path("cookie.bin"));
    write_file(&env.s.path("cookie.bin"), b"c");
    launcher.set_settings(settings).unwrap();
    let saved = fs::read_to_string(&state_path).unwrap();
    assert!(!saved.contains("playMode") && saved.contains("futureKey") && saved.contains("closeAfterPlay"), "{saved}");
    assert_eq!(launcher.settings().game_dir, Some(env.d2r.clone()));

    let explicit = Settings { play_mode: Some(PlayMode::Online), ..launcher.settings() };
    assert!(matches!(launcher.set_settings(explicit), Err(Error::Refused(_))), "an explicit online request is still refused");
    assert_eq!(launcher.settings().play_mode, None);
}

#[test]
fn online_mode_is_unavailable_without_a_brand_realm() {
    let env = Env::new("realm-none");
    let options = realm_brand_options(&env, |brand| {
        brand.as_object_mut().unwrap().remove("realm");
    });
    let mut launcher = env.open_with(options);
    assert_eq!(launcher.play_mode(), PlayMode::Offline);
    assert!(matches!(launcher.realm_for(PlayMode::Online), Err(Error::Refused(_))));
    assert_eq!(launcher.realm_for(PlayMode::Offline).unwrap(), None);
    assert_eq!(launcher.play_request(true).unwrap().realm, None);
    let refused = launcher.set_settings(Settings { play_mode: Some(PlayMode::Online), ..launcher.settings() });
    assert!(matches!(refused, Err(Error::Refused(_))));
    assert_eq!(launcher.settings().play_mode, None, "a refused choice is not kept");
}

#[test]
fn the_brand_default_mode_applies_until_the_player_chooses() {
    let env = Env::new("realm-default");
    let options = realm_brand_options(&env, |brand| brand["realm"]["defaultMode"] = "online".into());
    let mut launcher = env.open_with(options);
    assert_eq!(launcher.play_mode(), PlayMode::Online);
    assert!(launcher.play_request(true).unwrap().realm.is_some());
    launcher.set_settings(Settings { play_mode: Some(PlayMode::Offline), ..launcher.settings() }).unwrap();
    assert_eq!(launcher.play_mode(), PlayMode::Offline);
    assert_eq!(launcher.play_request(true).unwrap().realm, None);
}

fn wine_form(unix: &Path) -> String {
    format!("Z:{}", unix.to_str().unwrap().replace('/', "\\"))
}

fn preset_at(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn preset_json(env: &Env) -> serde_json::Value {
    preset_at(&env.data().join("realm/realm.json"))
}

fn tcp_only_realm(brand: &mut serde_json::Value) {
    let realm = brand["realm"].as_object_mut().unwrap();
    for key in ["quicOnly", "caCert", "spkiPins"] {
        realm.remove(key);
    }
}

#[test]
fn offline_play_with_a_brand_realm_writes_an_owner_only_preset_naming_the_staged_ca() {
    let env = Env::new("preset-play");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"trusted root");
    let preset = env.data().join("realm/realm.json");
    let staged = launcher_core::launch::realm_ca_copy_path(&env.data(), b"trusted root");

    let plan = launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert_eq!(arg_after(&plan.command.args, "--realm-preset"), Some(wine_form(&preset).as_str()), "{:?}", plan.command.args);
    assert!(!env.data().join("realm").exists(), "a dry run writes neither the CA nor the preset");
    assert!(!plan.command.args.iter().any(|a| a == "--server" || a == "--quic-only"), "{:?}", plan.command.args);

    let report = launcher.play(launcher.play_request(false).unwrap(), &NullSink).unwrap();
    assert!(report.pid.is_some());
    assert_eq!(arg_after(&report.command.args, "--realm-preset"), Some(wine_form(&preset).as_str()));
    assert_eq!(fs::metadata(&preset).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read(&staged).unwrap(), b"trusted root");
    let written: launcher_core::brand::BrandRealm = serde_json::from_slice(&fs::read(&preset).unwrap()).unwrap();
    assert_eq!(written.ca_cert, Some(wine_form(&staged)), "the preset names the staged copy in the Wine path form");
    let json = preset_json(&env);
    assert_eq!(json["host"], "realm.example.invalid");
    assert_eq!(json["port"], 6112);
    assert_eq!(json["quicOnly"], true);
    assert_eq!(json["defaultMode"], "offline");
    assert_eq!(json["spkiPins"].as_array().unwrap().len(), 1);
    let temp_files = fs::read_dir(env.data().join("realm")).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
    assert_eq!(temp_files, 0, "no temp files are left behind");
}

#[test]
fn print_command_with_a_brand_realm_stages_the_ca_and_the_preset_like_online() {
    let env = Env::new("preset-print");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"root one");

    let printed = launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(printed.pid.is_none() && printed.log_path.is_none());
    let staged = launcher_core::launch::realm_ca_copy_path(&env.data(), b"root one");
    assert_eq!(fs::read(&staged).unwrap(), b"root one");
    assert_eq!(preset_json(&env)["caCert"], wine_form(&staged));
    assert_eq!(arg_after(&printed.command.args, "--realm-preset"), Some(wine_form(&env.data().join("realm/realm.json")).as_str()));
    assert!(!datadir::logs_dir(&env.data()).exists(), "printing starts nothing");

    write_file(&env.client_file("client/realm/realm-ca.pem"), b"root two");
    launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    let rotated = launcher_core::launch::realm_ca_copy_path(&env.data(), b"root two");
    assert_eq!(preset_json(&env)["caCert"], wine_form(&rotated), "the preset follows a CA rotation");
}

#[test]
fn offline_tcp_only_realm_preset_has_no_ca_and_stages_no_certificate() {
    let env = Env::new("preset-tcp");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open_with(realm_brand_options(&env, tcp_only_realm));
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();

    let printed = launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(arg_after(&printed.command.args, "--realm-preset").is_some());
    let json = preset_json(&env);
    assert!(json.get("caCert").is_none() && json.get("spkiPins").is_none(), "{json}");
    assert_eq!(json["quicOnly"], false);
    assert_eq!(fs::read_dir(env.data().join("realm")).unwrap().count(), 1, "only the preset is written");
    let report = launcher.play(launcher.play_request(false).unwrap(), &NullSink).unwrap();
    assert!(report.pid.is_some() && report.warnings.iter().all(|w| w.code != "realm-preset-skipped"), "{:?}", report.warnings);
    assert_eq!(fs::metadata(env.data().join("realm/realm.json")).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn offline_play_without_a_brand_realm_is_unchanged() {
    let env = Env::new("preset-none");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let options = realm_brand_options(&env, |brand| {
        brand.as_object_mut().unwrap().remove("realm");
    });
    let mut launcher = env.open_with(options);
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let printed = launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(!printed.command.args.iter().any(|a| a == "--realm-preset"), "{:?}", printed.command.args);
    launcher.play(launcher.play_request(false).unwrap(), &NullSink).unwrap();
    assert!(!env.data().join("realm").exists(), "nothing is staged without a realm");
}

#[test]
fn online_play_passes_no_preset_and_writes_none() {
    let env = Env::new("preset-online");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"root");
    launcher.set_settings(Settings { play_mode: Some(PlayMode::Online), ..launcher.settings() }).unwrap();
    let printed = launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap();
    assert!(!printed.command.args.iter().any(|a| a == "--realm-preset"), "{:?}", printed.command.args);
    for name in launcher_core::launch::REALM_SCRUB_ENV {
        assert!(printed.command.env_remove.iter().any(|k| k == name), "{name}");
    }
    assert!(!env.data().join("realm/realm.json").exists());
}

#[test]
fn branded_offline_play_fails_closed_when_the_realm_ca_is_missing_or_linked() {
    let env = Env::new("preset-fail-closed");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    let attempts = |launcher: &mut Launcher| {
        [
            launcher.play(launcher.play_request(true).unwrap(), &NullSink).unwrap_err(),
            launcher.print_command(launcher.play_request(true).unwrap(), &NullSink).unwrap_err(),
            launcher.play(launcher.play_request(false).unwrap(), &NullSink).unwrap_err(),
        ]
    };
    for error in attempts(&mut launcher) {
        assert!(matches!(&error, Error::Refused(m) if m.contains("client/realm/realm-ca.pem")), "{error:?}");
    }

    let real = env.s.path("outside/realm-ca.pem");
    write_file(&real, b"x");
    fs::create_dir_all(env.client_file("client/realm")).unwrap();
    std::os::unix::fs::symlink(&real, env.client_file("client/realm/realm-ca.pem")).unwrap();
    for error in attempts(&mut launcher) {
        assert!(matches!(&error, Error::Refused(m) if m.contains("link")), "{error:?}");
    }
    assert!(!env.data().join("realm").exists(), "a refused start stages nothing");
    assert!(!datadir::logs_dir(&env.data()).exists(), "a refused start spawns nothing");
}

#[test]
fn the_planned_and_the_written_realm_files_share_the_requests_data_dir() {
    let env = Env::new("preset-data-dir");
    env.site.publish(CHANNEL, &Release::new("0.0.1"));
    let mut launcher = env.open();
    install(&mut launcher, InstallMode::Install, TransportVia::Objects).unwrap();
    write_file(&env.client_file("client/realm/realm-ca.pem"), b"trusted root");
    let other = env.s.path("caller-data");
    fs::create_dir_all(&other).unwrap();
    let mut req = launcher.play_request(true).unwrap();
    req.data_dir = other.clone();

    let printed = launcher.print_command(req, &NullSink).unwrap();
    let preset = other.join("realm/realm.json");
    assert_eq!(arg_after(&printed.command.args, "--realm-preset"), Some(wine_form(&preset).as_str()));
    let staged = launcher_core::launch::realm_ca_copy_path(&other, b"trusted root");
    assert_eq!(preset_at(&preset)["caCert"], wine_form(&staged));
    assert_eq!(fs::read(&staged).unwrap(), b"trusted root");
    assert!(!env.data().join("realm").exists(), "nothing lands in the launcher's own data folder");
}
