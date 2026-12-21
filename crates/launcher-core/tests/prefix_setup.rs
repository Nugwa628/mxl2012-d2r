#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::sync::Mutex;

use launcher_core::brand::Brand;
use launcher_core::detect;
use launcher_core::error::Error;
use launcher_core::events::{Event, FnSink, NullSink};
use launcher_core::prefix_setup::{
    bootstrap_prefix_in, default_prefix_dir, desktop_entry_text, link_or_copy_existing_d2r, plan_battle_net_installer_in,
    plan_wineboot_in, prefix_d2r_dir, run_battle_net_installer, write_desktop_entry_in,
};
use launcher_core::types::{PrefixSetupRequest, Runner, RunnerKind};
use launcher_core::wine::HostEnv;

const BRAND_EXAMPLE: &str = include_str!("../../../brand.example.json");

fn brand() -> Brand {
    Brand::from_str(BRAND_EXAMPLE).unwrap()
}

fn host() -> HostEnv {
    HostEnv { home: None, path_dirs: Vec::new(), vars: BTreeMap::new() }
}

fn runner(kind: RunnerKind, path: &Path) -> Runner {
    Runner { kind, path: path.to_path_buf(), name: kind.as_str().to_string(), proton_path: None }
}

fn write_script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn make_d2r(dir: &Path) {
    fs::create_dir_all(dir.join("Data/global")).unwrap();
    fs::write(dir.join("D2R.exe"), b"exe").unwrap();
    fs::write(dir.join(".build.info"), b"Branch!STRING:0|Active!DEC:1|Build Key!HEX:16\n").unwrap();
    fs::write(dir.join("Data/global/a.bin"), b"data").unwrap();
}

fn request(prefix: &Path) -> PrefixSetupRequest {
    PrefixSetupRequest { prefix: Some(prefix.to_path_buf()), runner: None, existing_d2r: None, copy_data: false }
}

#[test]
fn default_prefix_is_pfx_in_the_data_folder() {
    assert_eq!(default_prefix_dir(Path::new("/data/launcher")), Path::new("/data/launcher/pfx"));
}

#[test]
fn layout_only_bootstrap_makes_folders_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    let report = bootstrap_prefix_in(&host(), true, &brand(), tmp.path(), &request(&prefix), &NullSink).unwrap();
    assert!(report.layout_only);
    assert_eq!(report.prefix, prefix);
    assert_eq!(report.d2r_dir, None);
    assert!(prefix.join("drive_c/Program Files (x86)").is_dir());
    assert!(prefix.join("drive_c/windows/system32").is_dir());
    assert_eq!(fs::read_link(prefix.join("dosdevices/c:")).unwrap(), Path::new("../drive_c"));
    assert_eq!(fs::read_link(prefix.join("dosdevices/z:")).unwrap(), Path::new("/"));
    assert!(prefix.join("dosdevices/c:").join("windows").is_dir());
}

#[test]
fn layout_only_bootstrap_defaults_to_pfx_and_is_repeatable() {
    let tmp = tempfile::tempdir().unwrap();
    let req = PrefixSetupRequest { prefix: None, ..request(Path::new("unused")) };
    let first = bootstrap_prefix_in(&host(), true, &brand(), tmp.path(), &req, &NullSink).unwrap();
    let second = bootstrap_prefix_in(&host(), true, &brand(), tmp.path(), &req, &NullSink).unwrap();
    assert_eq!(first.prefix, tmp.path().join("pfx"));
    assert_eq!(first, second);
}

#[test]
fn bootstrap_runs_wineboot_through_the_runner() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    let record = tmp.path().join("record.txt");
    let fake = tmp.path().join("fake-wine");
    write_script(&fake, &format!("printf '%s\\n' \"$WINEPREFIX\" \"$PWD\" \"$@\" > '{}'\necho booted", record.display()));
    let mut req = request(&prefix);
    req.runner = Some(runner(RunnerKind::Wine, &fake));
    let log = Mutex::new(Vec::new());
    let sink = FnSink(|e: Event| log.lock().unwrap().push(e));
    let report = bootstrap_prefix_in(&host(), false, &brand(), tmp.path(), &req, &sink).unwrap();
    assert!(!report.layout_only);
    let lines: Vec<String> = fs::read_to_string(&record).unwrap().lines().map(str::to_string).collect();
    let real_prefix = prefix.canonicalize().unwrap();
    assert_eq!(lines[0], prefix.to_str().unwrap());
    assert_eq!(Path::new(&lines[1]).canonicalize().unwrap(), real_prefix);
    assert_eq!(&lines[2..], ["wineboot", "-u"]);
    assert!(prefix.join("drive_c/Program Files (x86)").is_dir());
    assert!(log.lock().unwrap().contains(&Event::Log("booted".to_string())));
}

#[test]
fn bootstrap_reports_a_failing_runner() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = tmp.path().join("fake-wine");
    write_script(&fake, "echo 'no display' >&2\nexit 3");
    let mut req = request(&tmp.path().join("pfx"));
    req.runner = Some(runner(RunnerKind::Wine, &fake));
    let err = bootstrap_prefix_in(&host(), false, &brand(), tmp.path(), &req, &NullSink).unwrap_err();
    match err {
        Error::Launch(msg) => assert!(msg.contains("wineboot failed") && msg.contains("no display"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn wineboot_plan_wraps_each_runner() {
    let prefix = Path::new("/p/pfx");
    let wine = plan_wineboot_in(&host(), prefix, &runner(RunnerKind::Wine, Path::new("/usr/bin/wine"))).unwrap();
    assert_eq!(wine.program, Path::new("/usr/bin/wine"));
    assert_eq!(wine.args, ["wineboot", "-u"]);
    assert_eq!(wine.cwd, prefix);
    assert!(wine.env_set.contains(&("WINEPREFIX".to_string(), "/p/pfx".to_string())));
    assert!(wine.env_set.contains(&("WINEDLLOVERRIDES".to_string(), "mscoree,mshtml=".to_string())));

    let mut env = host();
    env.vars.insert("WINEDLLOVERRIDES".to_string(), "d3d12=n".to_string());
    let kept = plan_wineboot_in(&env, prefix, &runner(RunnerKind::Wine, Path::new("/usr/bin/wine"))).unwrap();
    assert!(!kept.env_set.iter().any(|(k, _)| k == "WINEDLLOVERRIDES"));
}

#[test]
fn bootstrap_with_existing_d2r_links_it() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("library/D2R");
    make_d2r(&src);
    let prefix = tmp.path().join("pfx");
    let mut req = request(&prefix);
    req.existing_d2r = Some(src.clone());
    let report = bootstrap_prefix_in(&host(), true, &brand(), tmp.path(), &req, &NullSink).unwrap();
    assert_eq!(report.d2r_dir, Some(prefix_d2r_dir(&prefix)));
    assert!(detect::validate_d2r_dir(&prefix_d2r_dir(&prefix)).is_ok());
}

#[test]
fn bootstrap_refuses_a_bad_source_before_running_anything() {
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("ran");
    let fake = tmp.path().join("fake-wine");
    write_script(&fake, &format!("touch '{}'", marker.display()));
    let src = tmp.path().join("not-d2r");
    fs::create_dir_all(&src).unwrap();
    let mut req = request(&tmp.path().join("pfx"));
    req.runner = Some(runner(RunnerKind::Wine, &fake));
    req.existing_d2r = Some(src);
    assert!(matches!(bootstrap_prefix_in(&host(), false, &brand(), tmp.path(), &req, &NullSink), Err(Error::Refused(_))));
    assert!(!marker.exists());
    assert!(!tmp.path().join("pfx").exists());
}

#[test]
fn link_mode_symlinks_data_and_copies_top_files() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("library/D2R");
    make_d2r(&src);
    fs::write(src.join("Launcher.exe"), b"l").unwrap();
    fs::create_dir_all(src.join("Logs")).unwrap();
    fs::write(src.join("Logs/x.log"), b"x").unwrap();
    symlink("D2R.exe", src.join("alias.exe")).unwrap();
    let prefix = tmp.path().join("pfx");

    let target = link_or_copy_existing_d2r(&src, &prefix, false, &brand()).unwrap();

    assert_eq!(target, prefix_d2r_dir(&prefix));
    let data = target.join("Data");
    assert!(fs::symlink_metadata(&data).unwrap().file_type().is_symlink());
    assert_eq!(data.canonicalize().unwrap(), src.join("Data").canonicalize().unwrap());
    assert_eq!(fs::read(target.join("D2R.exe")).unwrap(), b"exe");
    assert!(!fs::symlink_metadata(target.join("D2R.exe")).unwrap().file_type().is_symlink());
    assert!(target.join(".build.info").is_file());
    assert!(target.join("Launcher.exe").is_file());
    assert!(!target.join("Logs").exists());
    assert!(!target.join("alias.exe").exists());
    assert!(detect::validate_d2r_dir(&target).is_ok());
    assert_eq!(fs::read(src.join("D2R.exe")).unwrap(), b"exe");
    assert!(!fs::symlink_metadata(src.join("Data")).unwrap().file_type().is_symlink());
}

#[test]
fn link_mode_is_repeatable_and_never_writes_through_links() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("D2R");
    make_d2r(&src);
    let prefix = tmp.path().join("pfx");
    let target = link_or_copy_existing_d2r(&src, &prefix, false, &brand()).unwrap();
    fs::remove_file(target.join("D2R.exe")).unwrap();
    symlink(src.join("D2R.exe"), target.join("D2R.exe")).unwrap();
    link_or_copy_existing_d2r(&src, &prefix, false, &brand()).unwrap();
    assert_eq!(fs::read(src.join("D2R.exe")).unwrap(), b"exe");
    assert!(!fs::symlink_metadata(target.join("D2R.exe")).unwrap().file_type().is_symlink());
}

#[test]
fn copy_mode_copies_data_as_real_files() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("D2R");
    make_d2r(&src);
    symlink("/", src.join("Data/rootlink")).unwrap();
    let prefix = tmp.path().join("pfx");
    let events = Mutex::new(Vec::new());
    let sink = FnSink(|e: Event| events.lock().unwrap().push(e));

    let target = launcher_core::prefix_setup::link_or_copy_existing_d2r_with(&src, &prefix, true, &brand(), &sink).unwrap();

    let data = target.join("Data");
    assert!(fs::symlink_metadata(&data).unwrap().file_type().is_dir());
    assert_eq!(fs::read(data.join("global/a.bin")).unwrap(), b"data");
    assert!(!data.join("rootlink").exists());
    assert!(detect::validate_d2r_dir(&target).is_ok());
    let events = events.lock().unwrap();
    assert!(events.iter().any(|e| matches!(e, Event::Warning(w) if w.contains("symbolic links"))));
    assert!(events.iter().any(|e| matches!(e, Event::Progress { done, total, .. } if done == total && *total > 0)));
}

#[test]
fn copy_mode_replaces_a_data_link_without_touching_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("D2R");
    make_d2r(&src);
    let prefix = tmp.path().join("pfx");
    link_or_copy_existing_d2r(&src, &prefix, false, &brand()).unwrap();
    let target = link_or_copy_existing_d2r(&src, &prefix, true, &brand()).unwrap();
    assert!(fs::symlink_metadata(target.join("Data")).unwrap().file_type().is_dir());
    assert_eq!(fs::read(src.join("Data/global/a.bin")).unwrap(), b"data");
}

#[test]
fn link_mode_refuses_to_replace_a_real_data_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("D2R");
    make_d2r(&src);
    let prefix = tmp.path().join("pfx");
    link_or_copy_existing_d2r(&src, &prefix, true, &brand()).unwrap();
    assert!(matches!(link_or_copy_existing_d2r(&src, &prefix, false, &brand()), Err(Error::Refused(_))));
    assert!(prefix_d2r_dir(&prefix).join("Data/global/a.bin").is_file());
}

#[test]
fn rejects_invalid_classic_and_protected_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");

    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    assert!(matches!(link_or_copy_existing_d2r(&empty, &prefix, false, &brand()), Err(Error::Refused(_))));

    let classic = tmp.path().join("classic");
    fs::create_dir_all(&classic).unwrap();
    fs::write(classic.join("Game.exe"), b"x").unwrap();
    fs::write(classic.join("d2data.mpq"), b"x").unwrap();
    match link_or_copy_existing_d2r(&classic, &prefix, false, &brand()) {
        Err(Error::Refused(msg)) => assert!(msg.contains("classic"), "{msg}"),
        other => panic!("{other:?}"),
    }

    let protected = tmp.path().join("shared-library/D2R");
    make_d2r(&protected);
    let mut guarded = brand();
    guarded.protected_paths.push("shared-library/D2R".to_string());
    assert!(matches!(link_or_copy_existing_d2r(&protected, &prefix, false, &guarded), Err(Error::Refused(_))));
    assert!(!prefix_d2r_dir(&prefix).exists());
}

#[test]
fn refuses_when_source_and_target_are_the_same_or_nested() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    let target = prefix_d2r_dir(&prefix);
    make_d2r(&target);
    assert!(matches!(link_or_copy_existing_d2r(&target, &prefix, false, &brand()), Err(Error::Refused(_))));

    let alias = tmp.path().join("alias");
    symlink(&target, &alias).unwrap();
    assert!(matches!(link_or_copy_existing_d2r(&alias, &prefix, true, &brand()), Err(Error::Refused(_))));
    assert_eq!(fs::read(target.join("D2R.exe")).unwrap(), b"exe");

    let outer = tmp.path().join("outer");
    make_d2r(&outer);
    let nested_prefix = outer.join("pfx");
    assert!(matches!(link_or_copy_existing_d2r(&outer, &nested_prefix, true, &brand()), Err(Error::Refused(_))));
}

#[test]
fn refuses_a_linked_target_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("D2R");
    make_d2r(&src);
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let prefix = tmp.path().join("pfx");
    fs::create_dir_all(prefix.join("drive_c/Program Files (x86)")).unwrap();
    symlink(&elsewhere, prefix_d2r_dir(&prefix)).unwrap();
    assert!(matches!(link_or_copy_existing_d2r(&src, &prefix, false, &brand()), Err(Error::Refused(_))));
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn installer_plan_wraps_wine_and_umu_run() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    fs::create_dir_all(&prefix).unwrap();
    let installer = tmp.path().join("Battle.net-Setup.exe");
    fs::write(&installer, b"x").unwrap();
    let (prefix_s, installer_s) = (prefix.to_str().unwrap().to_string(), installer.to_str().unwrap().to_string());

    let wine = plan_battle_net_installer_in(&host(), &prefix, &installer, &runner(RunnerKind::Wine, Path::new("/usr/bin/wine"))).unwrap();
    assert_eq!(wine.program, Path::new("/usr/bin/wine"));
    assert_eq!(wine.args, std::slice::from_ref(&installer_s));
    assert_eq!(wine.cwd, prefix);
    assert_eq!(wine.env_set, [("WINEPREFIX".to_string(), prefix_s.clone())]);
    assert!(wine.env_remove.is_empty());

    let umu = plan_battle_net_installer_in(&host(), &prefix, &installer, &runner(RunnerKind::UmuRun, Path::new("/usr/bin/umu-run"))).unwrap();
    assert_eq!(umu.program, Path::new("/usr/bin/umu-run"));
    assert_eq!(umu.args, [installer_s]);
    assert_eq!(
        umu.env_set,
        [("WINEPREFIX".to_string(), prefix_s), ("GAMEID".to_string(), "umu-default".to_string())]
    );
}

#[test]
fn installer_plan_validates_its_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let wine = runner(RunnerKind::Wine, Path::new("/usr/bin/wine"));
    let prefix = tmp.path().join("pfx");
    fs::create_dir_all(&prefix).unwrap();
    let missing = tmp.path().join("nope.exe");
    assert!(matches!(plan_battle_net_installer_in(&host(), &prefix, &missing, &wine), Err(Error::InvalidArgs(_))));
    assert!(matches!(plan_battle_net_installer_in(&host(), &prefix, tmp.path(), &wine), Err(Error::InvalidArgs(_))));
    let installer = tmp.path().join("setup.exe");
    fs::write(&installer, b"x").unwrap();
    let no_prefix = tmp.path().join("absent");
    assert!(matches!(plan_battle_net_installer_in(&host(), &no_prefix, &installer, &wine), Err(Error::InvalidArgs(_))));
}

#[test]
fn installer_starts_detached_and_logs() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    fs::create_dir_all(&prefix).unwrap();
    let installer = tmp.path().join("setup.exe");
    fs::write(&installer, b"x").unwrap();
    let fake = tmp.path().join("fake-wine");
    write_script(&fake, "echo \"installer:$WINEPREFIX:$1\"");
    let log = tmp.path().join("logs/installer.log");
    let pid = run_battle_net_installer(&prefix, &installer, &runner(RunnerKind::Wine, &fake), &log).unwrap();
    assert!(pid > 0);
    let want = format!("installer:{}:{}", prefix.display(), installer.display());
    let mut text = String::new();
    for _ in 0..200 {
        text = fs::read_to_string(&log).unwrap_or_default();
        if text.contains(&want) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(text.contains(&want), "{text}");
}

#[test]
fn desktop_entry_has_the_freedesktop_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let apps = tmp.path().join("applications");
    let path = write_desktop_entry_in(&brand(), Path::new("/opt/launcher/launcher-gui"), None, &apps).unwrap();
    assert_eq!(path, apps.join("example-mod-launcher.desktop"));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=Example Mod Launcher\nExec=/opt/launcher/launcher-gui\nTerminal=false\nCategories=Game;\n"
    );
}

#[test]
fn desktop_entry_quotes_exec_and_icon() {
    let text = desktop_entry_text(
        &brand(),
        Path::new("/opt/My Launcher/100%/a$b\"c`d\\e/launcher"),
        Some(Path::new("/opt/My Launcher/icon.svg")),
    )
    .unwrap();
    assert!(
        text.contains("Exec=\"/opt/My Launcher/100%%/a\\\\$b\\\\\"c\\\\`d\\\\\\\\e/launcher\"\n"),
        "{text}"
    );
    assert!(text.ends_with("Icon=/opt/My Launcher/icon.svg\n"), "{text}");

    let mut odd = brand();
    odd.launcher_name = "Back\\slash".to_string();
    assert!(desktop_entry_text(&odd, Path::new("/x/y"), None).unwrap().contains("Name=Back\\\\slash\n"));
}

#[test]
fn desktop_entry_refuses_control_characters() {
    assert!(matches!(
        desktop_entry_text(&brand(), Path::new("/opt/bad\nExec=evil"), None),
        Err(Error::InvalidArgs(_))
    ));
}
