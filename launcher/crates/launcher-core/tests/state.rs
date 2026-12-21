use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use launcher_core::brand::Brand;
use launcher_core::datadir::{self, DataLock, LOG_ROTATE_BYTES};
use launcher_core::error::Error;
use launcher_core::state;
use launcher_core::types::{HostNodeSettings, InstallMarker, LauncherState, RunnerChoice, TransportVia};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const BRAND: &str = include_str!("../../../brand.example.json");

fn brand() -> Brand {
    Brand::from_str(BRAND).unwrap()
}

fn sha(host: &str) -> String {
    hex::encode(Sha256::digest(host.as_bytes()))
}

fn brand_with_moves(moves: &[(&str, &str)]) -> Brand {
    let mut v: Value = serde_json::from_str(BRAND).unwrap();
    v["siteMoves"] = moves.iter().map(|(from, to)| json!({"hostSha256": sha(from), "to": to})).collect();
    Brand::from_str(&v.to_string()).unwrap()
}

// ---------------------------------------------------------------- state

#[test]
fn missing_state_is_the_default() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(state::load_state(tmp.path()).unwrap(), LauncherState::default());
    assert_eq!(state::load_state(&tmp.path().join("nope")).unwrap(), LauncherState::default());
}

#[test]
fn state_round_trips_and_keeps_unknown_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let text = json!({
        "settings": {
            "site": "https://example.invalid/x/",
            "channel": "test",
            "runner": "wine=/usr/bin/wine",
            "closeAfterPlay": true,
            "via": "7z",
            "futureSetting": {"deep": [1, 2]}
        },
        "installed": {"version": "0.2.0", "markerId": "m1", "launch": {"rules": "d2r", "sharedStash": true}, "files": []},
        "siteMovesApplied": ["abc"],
        "futureTopLevel": 7
    });
    fs::write(datadir::state_file(tmp.path()), text.to_string()).unwrap();

    let loaded = state::load_state(tmp.path()).unwrap();
    assert_eq!(loaded.settings.channel.as_deref(), Some("test"));
    assert_eq!(loaded.settings.via, TransportVia::SevenZ);
    assert_eq!(loaded.settings.runner, Some("wine=/usr/bin/wine".parse::<RunnerChoice>().unwrap()));
    assert!(!loaded.settings.auto_update_launcher);
    assert_eq!(loaded.installed.as_ref().unwrap().version, "0.2.0");

    state::save_state(tmp.path(), &loaded).unwrap();
    let written: Value = serde_json::from_str(&fs::read_to_string(datadir::state_file(tmp.path())).unwrap()).unwrap();
    assert_eq!(written["futureTopLevel"], 7);
    assert_eq!(written["settings"]["futureSetting"], json!({"deep": [1, 2]}));
    assert_eq!(written["settings"]["runner"], "wine=/usr/bin/wine");
    assert_eq!(written["settings"]["autoUpdateLauncher"], false);
    assert_eq!(written["siteMovesApplied"], json!(["abc"]));
    assert_eq!(state::load_state(tmp.path()).unwrap(), loaded);
}

#[test]
fn auto_update_launcher_defaults_false_and_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    let mut st = LauncherState::default();
    assert!(!st.settings.auto_update_launcher);

    st.settings.auto_update_launcher = true;
    state::save_state(tmp.path(), &st).unwrap();
    let raw: Value = serde_json::from_str(&fs::read_to_string(datadir::state_file(tmp.path())).unwrap()).unwrap();
    assert_eq!(raw["settings"]["autoUpdateLauncher"], true);
    let loaded = state::load_state(tmp.path()).unwrap();
    assert!(loaded.settings.auto_update_launcher);
    assert!(format!("{:?}", loaded.settings).contains("auto_update_launcher: true"));
}

#[test]
fn save_state_is_atomic_and_leaves_no_temp_file() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("fresh/data");
    let mut st = LauncherState::default();
    st.settings.channel = Some("stable".into());
    state::save_state(&data, &st).unwrap();
    st.settings.channel = Some("test".into());
    state::save_state(&data, &st).unwrap();
    let files: Vec<_> = fs::read_dir(&data).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(files, ["launcher.json"]);
    assert_eq!(state::load_state(&data).unwrap().settings.channel.as_deref(), Some("test"));
}

#[test]
fn corrupt_state_is_an_error_and_is_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(datadir::state_file(tmp.path()), "{ not json").unwrap();
    assert!(matches!(state::load_state(tmp.path()), Err(Error::Json(_))));
    assert_eq!(fs::read_to_string(datadir::state_file(tmp.path())).unwrap(), "{ not json");
}

#[test]
fn state_backward_compat_without_auth_fields_and_round_trip_with_them() {
    let tmp = tempfile::tempdir().unwrap();
    let legacy = json!({
        "settings": {
            "channel": "stable",
            "closeAfterPlay": false,
            "via": "auto"
        }
    });
    fs::write(datadir::state_file(tmp.path()), legacy.to_string()).unwrap();

    let mut loaded = state::load_state(tmp.path()).unwrap();
    assert_eq!(loaded.settings.cookie_path, None);
    assert_eq!(loaded.settings.machine_guid, None);
    assert_eq!(loaded.settings.volume_serial, None);

    loaded.settings.cookie_path = Some(PathBuf::from("/opt/example/pfx/cookie.bin"));
    loaded.settings.machine_guid = Some("a1B2c3D4-e5F6-7890-aBcD-Ef0123456789".into());
    loaded.settings.volume_serial = Some("DEADBEEF".into());
    state::save_state(tmp.path(), &loaded).unwrap();

    let raw: Value = serde_json::from_str(&fs::read_to_string(datadir::state_file(tmp.path())).unwrap()).unwrap();
    assert_eq!(raw["settings"]["cookiePath"], "/opt/example/pfx/cookie.bin");
    assert_eq!(raw["settings"]["machineGuid"], "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789");
    assert_eq!(raw["settings"]["volumeSerial"], "DEADBEEF");
    assert_eq!(state::load_state(tmp.path()).unwrap(), loaded);
}

#[test]
fn host_node_settings_backward_compat_omits_default_and_round_trips_custom() {
    let tmp = tempfile::tempdir().unwrap();
    let legacy = json!({
        "settings": {
            "channel": "stable",
            "closeAfterPlay": false,
            "via": "auto"
        }
    });
    fs::write(datadir::state_file(tmp.path()), legacy.to_string()).unwrap();

    let mut loaded = state::load_state(tmp.path()).unwrap();
    assert!(loaded.settings.host_node.is_default());
    assert_eq!(
        loaded.settings.host_node,
        HostNodeSettings {
            region: String::new(),
            label: String::new(),
            max_seats: 32,
            game_slots: 8,
            listen_port: 4000,
            auto_start: false,
            bundle_path: None,
            extra: Default::default(),
        }
    );

    state::save_state(tmp.path(), &loaded).unwrap();
    let default_raw: Value = serde_json::from_str(&fs::read_to_string(datadir::state_file(tmp.path())).unwrap()).unwrap();
    assert!(default_raw["settings"].get("hostNode").is_none());

    loaded.settings.host_node.region = "us-east".into();
    loaded.settings.host_node.label = "Home Node".into();
    loaded.settings.host_node.max_seats = 16;
    loaded.settings.host_node.game_slots = 4;
    loaded.settings.host_node.listen_port = 4123;
    loaded.settings.host_node.auto_start = true;
    loaded.settings.host_node.bundle_path = Some(PathBuf::from("/tmp/node.bundle"));
    loaded.settings.host_node.extra.insert("futureHostFlag".into(), json!(true));
    assert!(!loaded.settings.host_node.is_default());

    state::save_state(tmp.path(), &loaded).unwrap();
    let custom_raw: Value = serde_json::from_str(&fs::read_to_string(datadir::state_file(tmp.path())).unwrap()).unwrap();
    assert_eq!(custom_raw["settings"]["hostNode"]["region"], "us-east");
    assert_eq!(custom_raw["settings"]["hostNode"]["label"], "Home Node");
    assert_eq!(custom_raw["settings"]["hostNode"]["maxSeats"], 16);
    assert_eq!(custom_raw["settings"]["hostNode"]["gameSlots"], 4);
    assert_eq!(custom_raw["settings"]["hostNode"]["listenPort"], 4123);
    assert_eq!(custom_raw["settings"]["hostNode"]["autoStart"], true);
    assert_eq!(custom_raw["settings"]["hostNode"]["bundlePath"], "/tmp/node.bundle");
    assert_eq!(custom_raw["settings"]["hostNode"]["futureHostFlag"], true);
    assert_eq!(state::load_state(tmp.path()).unwrap(), loaded);

    let partial = json!({
        "settings": {
            "hostNode": {
                "region": "eu-west"
            }
        }
    });
    fs::write(datadir::state_file(tmp.path()), partial.to_string()).unwrap();
    let partial_loaded = state::load_state(tmp.path()).unwrap();
    assert_eq!(partial_loaded.settings.host_node.region, "eu-west");
    assert_eq!(partial_loaded.settings.host_node.max_seats, 32);
    assert_eq!(partial_loaded.settings.host_node.game_slots, 8);
    assert_eq!(partial_loaded.settings.host_node.listen_port, 4000);
    assert!(!partial_loaded.settings.host_node.auto_start);
    assert_eq!(partial_loaded.settings.host_node.bundle_path, None);
}

#[test]
fn node_dir_helper_and_cleanup_recognise_node_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    assert_eq!(datadir::NODE_DIR, "node");
    assert_eq!(datadir::node_dir(&data), data.join("node"));

    fs::create_dir_all(datadir::node_dir(&data)).unwrap();
    fs::write(datadir::node_dir(&data).join("d2-server"), "bin").unwrap();
    let report = datadir::cleanup(&data, &tmp.path().join("install"), &brand()).unwrap();
    assert!(report.kept.is_empty());
    assert!(report.removed.contains(&datadir::node_dir(&data)));
    assert!(!data.exists());
}

// ---------------------------------------------------------------- site moves

#[test]
fn site_move_rewrites_the_host_once() {
    let brand = brand_with_moves(&[("old.example.invalid", "new.example.invalid")]);
    let mut st = LauncherState::default();
    st.settings.site = Some("https://OLD.example.invalid:8443/mod/".into());
    assert!(state::apply_site_moves(&mut st, &brand).unwrap());
    assert_eq!(st.settings.site.as_deref(), Some("https://new.example.invalid:8443/mod/"));
    assert_eq!(st.site_moves_applied, [sha("old.example.invalid")]);

    // A user who sets the retired host again afterwards is left alone.
    st.settings.site = Some("https://old.example.invalid/mod/".into());
    assert!(!state::apply_site_moves(&mut st, &brand).unwrap());
    assert_eq!(st.settings.site.as_deref(), Some("https://old.example.invalid/mod/"));
    assert_eq!(st.site_moves_applied.len(), 1);
}

#[test]
fn site_moves_chain_and_ignore_other_hosts() {
    let brand = brand_with_moves(&[("b.example.invalid", "c.example.invalid"), ("a.example.invalid", "b.example.invalid")]);
    let mut st = LauncherState::default();
    st.settings.site = Some("https://a.example.invalid/".into());
    assert!(state::apply_site_moves(&mut st, &brand).unwrap());
    assert_eq!(st.settings.site.as_deref(), Some("https://c.example.invalid/"));
    assert_eq!(st.site_moves_applied.len(), 2);

    let mut other = LauncherState::default();
    other.settings.site = Some("https://unrelated.example.invalid/".into());
    assert!(!state::apply_site_moves(&mut other, &brand).unwrap());
    assert!(other.site_moves_applied.is_empty());

    let mut none = LauncherState::default();
    assert!(!state::apply_site_moves(&mut none, &brand).unwrap());
    none.settings.site = Some("file:///srv/site/".into());
    assert!(!state::apply_site_moves(&mut none, &brand).unwrap());
}

// ---------------------------------------------------------------- marker

#[test]
fn marker_round_trips_and_validates() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    assert_eq!(state::read_marker(&install).unwrap(), None);
    let marker = InstallMarker { made_by: "example-mod".into(), id: "id-1".into(), version: "0.3.0".into() };
    state::write_marker(&install, &marker).unwrap();
    assert_eq!(state::marker_path(&install), install.join(".launcher-install.json"));
    assert_eq!(state::read_marker(&install).unwrap(), Some(marker.clone()));
    let raw: Value = serde_json::from_str(&fs::read_to_string(state::marker_path(&install)).unwrap()).unwrap();
    assert_eq!(raw, json!({"madeBy": "example-mod", "id": "id-1", "version": "0.3.0"}));

    state::validate_marker(&marker, &brand()).unwrap();
    let foreign = InstallMarker { made_by: "other-mod".into(), ..marker.clone() };
    assert!(matches!(state::validate_marker(&foreign, &brand()), Err(Error::ProductMismatch { .. })));
    let blank = InstallMarker { id: " ".into(), ..marker };
    assert!(matches!(state::validate_marker(&blank, &brand()), Err(Error::Manifest(_))));

    fs::write(state::marker_path(&install), "garbage").unwrap();
    assert!(matches!(state::read_marker(&install), Err(Error::Json(_))));
}

// ---------------------------------------------------------------- data dir

#[test]
fn data_dir_precedence_and_absolute_paths() {
    let brand = brand();
    let cli = Path::new("/tmp/cli-data");
    let env = Path::new("/tmp/env-data");
    assert_eq!(datadir::resolve_data_dir_with(&brand, Some(cli), Some(env)).unwrap(), cli);
    assert_eq!(datadir::resolve_data_dir_with(&brand, None, Some(env)).unwrap(), env);
    let default = datadir::resolve_data_dir_with(&brand, None, None).unwrap();
    assert_eq!(default, dirs::data_local_dir().unwrap().join("example-mod-launcher"));
    let relative = datadir::resolve_data_dir_with(&brand, Some(Path::new("rel/data")), None).unwrap();
    assert!(relative.is_absolute() && relative.ends_with("rel/data"));
    assert!(matches!(datadir::resolve_data_dir_with(&brand, Some(Path::new("")), None), Err(Error::InvalidArgs(_))));
}

#[test]
fn install_dir_override_then_default() {
    let brand = brand();
    assert_eq!(datadir::resolve_install_dir(&brand, Some(Path::new("/tmp/inst"))).unwrap(), Path::new("/tmp/inst"));
    let default = datadir::resolve_install_dir(&brand, None).unwrap();
    let base = dirs::data_local_dir().unwrap();
    if cfg!(windows) {
        assert_eq!(default, base.join("Programs").join("Example Mod"));
    } else {
        assert_eq!(default, base.join("Example Mod"));
    }
}

#[test]
fn second_lock_is_busy_until_the_first_is_dropped() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let first = state::acquire_lock(&data).unwrap();
    assert!(datadir::lock_file(&data).is_file());
    assert!(matches!(DataLock::acquire(&data), Err(Error::LockBusy)));
    assert!(matches!(state::acquire_lock(&data), Err(Error::LockBusy)));
    drop(first);
    let _again = state::acquire_lock(&data).unwrap();
}

#[test]
fn log_rotates_to_old_at_four_mib() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    datadir::append_log(data, "first").unwrap();
    datadir::append_log(data, "second\r\n").unwrap();
    assert_eq!(fs::read_to_string(datadir::log_file(data)).unwrap(), "first\nsecond\n");
    assert!(!data.join("launcher.log.old").exists());

    let almost = vec![b'x'; LOG_ROTATE_BYTES as usize - 1];
    fs::write(datadir::log_file(data), &almost).unwrap();
    datadir::append_log(data, "still one file").unwrap();
    assert!(!data.join("launcher.log.old").exists());

    fs::write(datadir::log_file(data), vec![b'y'; LOG_ROTATE_BYTES as usize]).unwrap();
    fs::write(data.join("launcher.log.old"), "ancient").unwrap();
    datadir::append_log(data, "after rotation").unwrap();
    assert_eq!(fs::metadata(data.join("launcher.log.old")).unwrap().len(), LOG_ROTATE_BYTES);
    assert_eq!(fs::read_to_string(datadir::log_file(data)).unwrap(), "after rotation\n");
}

#[test]
fn client_logs_are_allocated_uniquely_and_pruned_to_ten() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path();
    let at = |s: u64| UNIX_EPOCH + Duration::from_secs(1_800_000_000 + s);
    let first = datadir::alloc_client_log(data, at(0)).unwrap();
    let clash = datadir::alloc_client_log(data, at(0)).unwrap();
    assert_eq!(first.file_name().unwrap().to_str().unwrap(), format!("client-{}.log", datadir::format_stamp(at(0))));
    assert_eq!(clash.file_name().unwrap().to_str().unwrap(), format!("client-{}-2.log", datadir::format_stamp(at(0))));
    assert!(first.is_file() && clash.is_file());
    assert_eq!(first.parent().unwrap(), datadir::logs_dir(data));

    for s in 1..=12 {
        datadir::alloc_client_log(data, at(s)).unwrap();
    }
    let kept = client_logs(data);
    assert_eq!(kept.len(), 10);
    assert_eq!(kept[0], format!("client-{}.log", datadir::format_stamp(at(3))));
    assert_eq!(kept[9], format!("client-{}.log", datadir::format_stamp(at(12))));
}

#[test]
fn pruning_keeps_the_newest_ten_and_other_files() {
    let tmp = tempfile::tempdir().unwrap();
    let logs = datadir::logs_dir(tmp.path());
    fs::create_dir_all(&logs).unwrap();
    for day in 1..=15 {
        fs::write(logs.join(format!("client-202612{day:02}-101010.log")), "x").unwrap();
    }
    fs::write(logs.join("client-weird.log"), "x").unwrap();
    fs::write(logs.join("other.log"), "x").unwrap();
    fs::write(logs.join("client-20261201-101010.txt"), "x").unwrap();
    datadir::prune_client_logs(tmp.path()).unwrap();
    let kept = client_logs(tmp.path());
    assert_eq!(kept.len(), 10);
    assert_eq!(kept[0], "client-20261206-101010.log");
    assert!(!logs.join("client-weird.log").exists());
    assert!(logs.join("other.log").is_file() && logs.join("client-20261201-101010.txt").is_file());
    datadir::prune_client_logs(&tmp.path().join("missing")).unwrap();
}

fn client_logs(data: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(datadir::logs_dir(data))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("client-") && n.ends_with(".log"))
        .collect();
    names.sort();
    names
}

// ---------------------------------------------------------------- cleanup

fn populated_data(root: &Path) -> PathBuf {
    let data = root.join("data");
    fs::create_dir_all(data.join("download")).unwrap();
    fs::create_dir_all(data.join("logs")).unwrap();
    fs::create_dir_all(data.join("save-copies/20261217-120000 none to 1.0")).unwrap();
    fs::write(data.join("save-copies/20261217-120000 none to 1.0/Hero.d2s"), "hero").unwrap();
    fs::write(data.join("download/a.7z"), "x").unwrap();
    fs::write(data.join("logs/client-20261217-120000.log"), "x").unwrap();
    fs::write(data.join("launcher.json"), "{}").unwrap();
    fs::write(data.join("launcher.log"), "x").unwrap();
    fs::write(data.join("launcher.log.old"), "x").unwrap();
    fs::write(data.join("launcher.lock"), "").unwrap();
    data
}

#[test]
fn cleanup_refuses_while_a_marked_install_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let data = populated_data(tmp.path());
    let install = tmp.path().join("install");
    state::write_marker(&install, &InstallMarker { made_by: "example-mod".into(), id: "i".into(), version: "1".into() }).unwrap();
    assert!(matches!(datadir::cleanup(&data, &install, &brand()), Err(Error::Refused(_))));
    assert!(data.join("launcher.json").is_file() && data.join("download/a.7z").is_file());
}

#[test]
fn cleanup_keeps_only_save_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let data = populated_data(tmp.path());
    let install = tmp.path().join("install");
    fs::create_dir_all(install.join("client")).unwrap();
    let lock = state::acquire_lock(&data).unwrap();

    let report = datadir::cleanup(&data, &install, &brand()).unwrap();
    drop(lock);

    assert_eq!(report.kept, [data.join("save-copies")]);
    assert_eq!(report.removed.len(), 6, "{report:?}");
    assert!(report.removed.contains(&data.join("launcher.json")) && report.removed.contains(&data.join("download")));
    let left: Vec<_> = fs::read_dir(&data).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["save-copies"]);
    assert_eq!(fs::read_to_string(data.join("save-copies/20261217-120000 none to 1.0/Hero.d2s")).unwrap(), "hero");
}

#[test]
fn cleanup_without_save_copies_removes_the_data_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let data = populated_data(tmp.path());
    fs::remove_dir_all(data.join("save-copies")).unwrap();
    let report = datadir::cleanup(&data, &tmp.path().join("install"), &brand()).unwrap();
    assert!(report.kept.is_empty());
    assert!(!data.exists());
    assert!(report.removed.contains(&data));
    let again = datadir::cleanup(&data, &tmp.path().join("install"), &brand()).unwrap();
    assert!(again.removed.is_empty() && again.kept.is_empty());
}

#[test]
fn cleanup_refuses_unrelated_and_overlapping_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let stranger = tmp.path().join("stranger");
    fs::create_dir_all(&stranger).unwrap();
    fs::write(stranger.join("photo.jpg"), "x").unwrap();
    assert!(matches!(datadir::cleanup(&stranger, &tmp.path().join("install"), &brand()), Err(Error::Refused(_))));
    assert!(stranger.join("photo.jpg").is_file());

    let data = populated_data(tmp.path());
    assert!(matches!(datadir::cleanup(&data, &data.join("inside"), &brand()), Err(Error::Refused(_))));
    assert!(matches!(datadir::cleanup(&data, tmp.path(), &brand()), Err(Error::Refused(_))));
    assert!(data.join("launcher.json").is_file());
}
