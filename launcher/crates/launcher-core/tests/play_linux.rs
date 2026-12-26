#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use launcher_core::auth::{AuthValueSource, LinuxAuthSummary};
use launcher_core::brand::Brand;
use launcher_core::error::Error;
use launcher_core::launch::SCRUB_ENV;
use launcher_core::platform::Platform;
use launcher_core::play_linux::{
    cmdline_matches_install, detect_installs_in, is_native_linux_install, is_native_linux_server,
    is_wine_install, native_auth_warnings, plan_play_in, plan_verify_data_in,
    resolve_auth_prefix_in, resolve_linux_auth_in, sign_in_info_in, summarize_linux_auth_in,
    LinuxPlatform, DEFAULT_DLL_OVERRIDES,
};
use launcher_core::prefixes::{self, discover_prefixes_in};
use launcher_core::types::{
    LaunchCommand, LaunchConfig, PlayRequest, Runner, RunnerChoice, RunnerKind, SignInVerdict,
    VerifyDataRequest,
};
use launcher_core::wine::{preflight_warnings, to_windows_path, HostEnv};

const BRAND_EXAMPLE: &str = include_str!("../../../brand.example.json");
const LIBRARY_FOLDERS: &str = include_str!("fixtures/linux/libraryfolders.vdf");
const USER_REG: &str = include_str!("fixtures/linux/user-reg-signed-in.reg");

fn brand() -> Brand {
    Brand::from_str(BRAND_EXAMPLE).unwrap()
}

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"x").unwrap();
}

fn make_executable(path: &Path) {
    touch(path);
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A prefix with `drive_c`, `dosdevices/c:` and `dosdevices/z:` (to `/`).
fn make_prefix(prefix: &Path) {
    fs::create_dir_all(prefix.join("drive_c")).unwrap();
    fs::create_dir_all(prefix.join("dosdevices")).unwrap();
    symlink("../drive_c", prefix.join("dosdevices/c:")).unwrap();
    symlink("/", prefix.join("dosdevices/z:")).unwrap();
}

fn make_d2r(dir: &Path) {
    touch(&dir.join("D2R.exe"));
    touch(&dir.join(".build.info"));
    fs::create_dir_all(dir.join("Data")).unwrap();
}

fn windows(unix: &Path) -> String {
    format!("Z:{}", unix.to_str().unwrap().replace('/', "\\"))
}

fn host(home: &Path) -> HostEnv {
    HostEnv { home: Some(home.to_path_buf()), path_dirs: vec![home.join("bin")], vars: BTreeMap::new() }
}

fn wine_runner(path: &Path) -> Runner {
    Runner { kind: RunnerKind::Wine, path: path.to_path_buf(), name: "wine".to_string(), proton_path: None }
}

fn env_value<'a>(cmd: &'a LaunchCommand, key: &str) -> Option<&'a str> {
    cmd.env_set.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn names(runners: &[Runner]) -> Vec<String> {
    runners.iter().map(|r| format!("{}:{}", r.kind, r.name)).collect()
}

// ------------------------------------------------------------------ to_windows_path

#[test]
fn drive_c_paths_become_c_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let d2r = prefix.join("drive_c/Program Files (x86)/Diablo II Resurrected");
    fs::create_dir_all(&d2r).unwrap();
    assert_eq!(to_windows_path(&prefix, &d2r).unwrap(), r"C:\Program Files (x86)\Diablo II Resurrected");
    assert_eq!(to_windows_path(&prefix, &d2r.join("Data/missing.bin")).unwrap(), r"C:\Program Files (x86)\Diablo II Resurrected\Data\missing.bin");
    assert_eq!(to_windows_path(&prefix, &prefix.join("drive_c")).unwrap(), r"C:\");
    assert_eq!(to_windows_path(&prefix, &prefix.join("drive_c/a/../b")).unwrap(), r"C:\b");
}

#[test]
fn drive_c_matches_through_a_symlinked_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    make_prefix(&real);
    symlink(&real, tmp.path().join("alias")).unwrap();
    touch(&real.join("drive_c/game/a.exe"));
    assert_eq!(to_windows_path(&tmp.path().join("alias"), &real.join("drive_c/game/a.exe")).unwrap(), r"C:\game\a.exe");
    assert_eq!(to_windows_path(&real, &tmp.path().join("alias/drive_c/game/a.exe")).unwrap(), r"C:\game\a.exe");
}

#[test]
fn other_paths_use_the_z_drive() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    assert_eq!(to_windows_path(&prefix, Path::new("/opt/example/app/client/d2r-client.exe")).unwrap(), r"Z:\opt\example\app\client\d2r-client.exe");
    assert_eq!(to_windows_path(&prefix, Path::new("/")).unwrap(), r"Z:\");
}

#[test]
fn the_longest_dosdevices_mapping_wins() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let games = tmp.path().join("games");
    fs::create_dir_all(games.join("d2r")).unwrap();
    symlink(&games, prefix.join("dosdevices/d:")).unwrap();
    symlink("../../games/d2r", prefix.join("dosdevices/e:")).unwrap();
    let exe = games.join("d2r/client/d2r-client.exe");
    assert_eq!(to_windows_path(&prefix, &exe).unwrap(), r"E:\client\d2r-client.exe");
    assert_eq!(to_windows_path(&prefix, &games.join("other/x.txt")).unwrap(), r"D:\other\x.txt");
    assert_eq!(to_windows_path(&prefix, &tmp.path().join("elsewhere")).unwrap(), windows(&tmp.path().join("elsewhere")));
}

#[test]
fn unmapped_and_relative_paths_are_clear_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    fs::create_dir_all(prefix.join("drive_c")).unwrap();
    let err = to_windows_path(&prefix, Path::new("/opt/example/app")).unwrap_err();
    assert!(matches!(err, Error::Launch(ref m) if m.contains("/opt/example/app") && m.contains("not reachable")), "{err}");
    assert!(matches!(to_windows_path(&prefix, Path::new("relative/dir")), Err(Error::Launch(_))));
    assert!(matches!(to_windows_path(Path::new("pfx"), Path::new("/opt/example/app")), Err(Error::Launch(_))));
}

// ------------------------------------------------------------------ wrap_command

#[test]
fn wrap_umu_run() {
    let tmp = tempfile::tempdir().unwrap();
    let env = host(tmp.path());
    let runner = Runner {
        kind: RunnerKind::UmuRun,
        path: PathBuf::from("/opt/example/bin/umu-run"),
        name: "umu-run".to_string(),
        proton_path: Some(PathBuf::from("/opt/example/proton/GE-Proton10-3")),
    };
    let args = vec!["--d2r".to_string(), "realm".to_string()];
    let cmd = env
        .wrap_command(Path::new("/opt/example/pfx"), &runner, Path::new("/opt/example/app/client/x.exe"), &args, Path::new("/opt/example/app/client"), &[], &[])
        .unwrap();
    assert_eq!(cmd.program, PathBuf::from("/opt/example/bin/umu-run"));
    assert_eq!(cmd.args, ["/opt/example/app/client/x.exe", "--d2r", "realm"]);
    assert_eq!(cmd.cwd, PathBuf::from("/opt/example/app/client"));
    assert_eq!(env_value(&cmd, "WINEPREFIX"), Some("/opt/example/pfx"));
    assert_eq!(env_value(&cmd, "GAMEID"), Some("umu-default"));
    assert_eq!(env_value(&cmd, "PROTONPATH"), Some("/opt/example/proton/GE-Proton10-3"));
}

#[test]
fn wrap_umu_run_keeps_a_user_gameid() {
    let tmp = tempfile::tempdir().unwrap();
    let runner = Runner { kind: RunnerKind::UmuRun, path: PathBuf::from("/opt/example/bin/umu-run"), name: "umu-run".to_string(), proton_path: None };
    let wrap = |env: &HostEnv, extra: &[(String, String)]| {
        env.wrap_command(Path::new("/opt/example/pfx"), &runner, Path::new("/opt/example/x.exe"), &[], Path::new("/opt/example"), extra, &[]).unwrap()
    };
    let mut env = host(tmp.path());
    assert_eq!(env_value(&wrap(&env, &[]), "PROTONPATH"), None);
    env.vars.insert("GAMEID".to_string(), "umu-1234".to_string());
    assert_eq!(env_value(&wrap(&env, &[]), "GAMEID"), None);
    let extra = [("GAMEID".to_string(), "umu-77".to_string())];
    let cmd = wrap(&host(tmp.path()), &extra);
    assert_eq!(cmd.env_set.iter().filter(|(k, _)| k == "GAMEID").count(), 1);
    assert_eq!(env_value(&cmd, "GAMEID"), Some("umu-77"));
}

#[test]
fn wrap_proton_sets_the_compat_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let steam = tmp.path().join("steam");
    let root = steam.join("steamapps/common/Proton 9.0");
    make_executable(&root.join("proton"));
    fs::create_dir_all(steam.join("config")).unwrap();
    let runner = Runner { kind: RunnerKind::Proton, path: root.clone(), name: "Proton 9.0".to_string(), proton_path: None };
    let prefix = tmp.path().join("compat/1234/pfx");
    let cmd = host(&tmp.path().join("nohome"))
        .wrap_command(&prefix, &runner, Path::new("/opt/example/x.exe"), &["a".to_string()], Path::new("/opt/example"), &[], &[])
        .unwrap();
    assert_eq!(cmd.program, PathBuf::from("python3"));
    assert_eq!(cmd.args, [root.join("proton").to_str().unwrap(), "run", "/opt/example/x.exe", "a"]);
    assert_eq!(env_value(&cmd, "WINEPREFIX"), Some(prefix.to_str().unwrap()));
    assert_eq!(env_value(&cmd, "STEAM_COMPAT_DATA_PATH"), Some(tmp.path().join("compat/1234").to_str().unwrap()));
    assert_eq!(env_value(&cmd, "STEAM_COMPAT_CLIENT_INSTALL_PATH"), Some(steam.to_str().unwrap()));
}

#[test]
fn wrap_proton_uses_the_default_steam_root_for_a_runner_outside_steam() {
    let tmp = tempfile::tempdir().unwrap();
    let steam = tmp.path().join(".local/share/Steam");
    fs::create_dir_all(&steam).unwrap();
    let runner = Runner { kind: RunnerKind::Proton, path: PathBuf::from("/opt/example/proton-custom"), name: "proton-custom".to_string(), proton_path: None };
    let cmd = host(tmp.path())
        .wrap_command(&tmp.path().join("c/pfx"), &runner, Path::new("/opt/example/x.exe"), &[], Path::new("/opt/example"), &[], &[])
        .unwrap();
    assert_eq!(cmd.args[0], "/opt/example/proton-custom/proton");
    assert_eq!(env_value(&cmd, "STEAM_COMPAT_CLIENT_INSTALL_PATH"), Some(steam.to_str().unwrap()));
}

#[test]
fn wrap_proton_rejects_a_prefix_without_pfx() {
    let tmp = tempfile::tempdir().unwrap();
    let runner = Runner { kind: RunnerKind::Proton, path: PathBuf::from("/opt/example/proton"), name: "proton".to_string(), proton_path: None };
    for prefix in ["/opt/example/prefix", "/opt/example/pfx-old", "/pfx"] {
        let err = host(tmp.path())
            .wrap_command(Path::new(prefix), &runner, Path::new("/opt/example/x.exe"), &[], Path::new("/opt/example"), &[], &[])
            .unwrap_err();
        assert!(matches!(err, Error::Launch(ref m) if m.contains("pfx")), "{prefix}: {err}");
    }
}

#[test]
fn wrap_wine_merges_extra_and_removed_env() {
    let tmp = tempfile::tempdir().unwrap();
    let runner = wine_runner(Path::new("/opt/example/bin/wine"));
    let extra = [("D2R_GAME".to_string(), r"Z:\opt\example\d2r".to_string()), ("WINEPREFIX".to_string(), "/opt/example/other".to_string())];
    let remove = ["D2R_NO_MODS".to_string(), "D2R_GAME".to_string(), "D2R_NO_MODS".to_string()];
    let cmd = host(tmp.path())
        .wrap_command(Path::new("/opt/example/pfx"), &runner, Path::new("/opt/example/x.exe"), &["--flag".to_string()], Path::new("/opt/example"), &extra, &remove)
        .unwrap();
    assert_eq!(cmd.program, PathBuf::from("/opt/example/bin/wine"));
    assert_eq!(cmd.args, ["/opt/example/x.exe", "--flag"]);
    assert_eq!(env_value(&cmd, "WINEPREFIX"), Some("/opt/example/other"));
    assert_eq!(env_value(&cmd, "D2R_GAME"), Some(r"Z:\opt\example\d2r"));
    assert_eq!(cmd.env_remove, ["D2R_NO_MODS"]);
    assert_eq!(cmd.env_set.len(), 2);
}

// ------------------------------------------------------------------ runners

fn runner_fixture(home: &Path) -> HostEnv {
    let steam = home.join(".local/share/Steam");
    fs::create_dir_all(steam.join("config")).unwrap();
    for name in ["Proton 8.0-5", "Proton 9.0 (Beta)", "Proton - Experimental", "Proton Hotfix"] {
        make_executable(&steam.join("steamapps/common").join(name).join("proton"));
    }
    fs::create_dir_all(steam.join("steamapps/common/Proton EasyAntiCheat Runtime")).unwrap();
    fs::create_dir_all(steam.join("steamapps/common/Other Game")).unwrap();
    touch(&steam.join("steamapps/common/Other Game/proton"));
    make_executable(&steam.join("compatibilitytools.d/GE-Proton10-3/proton"));
    make_executable(&steam.join("compatibilitytools.d/GE-Proton9-20/proton"));
    fs::create_dir_all(steam.join("compatibilitytools.d/not-a-tool")).unwrap();
    make_executable(&home.join("bin/umu-run"));
    make_executable(&home.join("bin/wine"));
    host(home)
}

#[test]
fn runners_are_discovered_in_selection_order() {
    let tmp = tempfile::tempdir().unwrap();
    let env = runner_fixture(tmp.path());
    let found = env.discover_runners();
    assert_eq!(
        names(&found),
        [
            "umu-run:umu-run",
            "proton:Proton - Experimental",
            "proton:GE-Proton10-3",
            "proton:GE-Proton9-20",
            "proton:Proton 9.0 (Beta)",
            "proton:Proton 8.0-5",
            "proton:Proton Hotfix",
            "wine:wine"
        ]
    );
    assert_eq!(found[0].path, tmp.path().join("bin/umu-run"));
    assert_eq!(found[1].path, tmp.path().join(".local/share/Steam/steamapps/common/Proton - Experimental"));
}

#[test]
fn runners_in_other_steam_libraries_are_found_and_files_without_exec_bit_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let steam = home.join(".local/share/Steam");
    let library = tmp.path().join("library");
    make_executable(&library.join("steamapps/common/Proton 9.0/proton"));
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    let vdf = LIBRARY_FOLDERS.replace("@ROOT@", steam.to_str().unwrap()).replace("@LIB@", library.to_str().unwrap());
    fs::write(steam.join("steamapps/libraryfolders.vdf"), vdf).unwrap();
    touch(&home.join("bin/umu-run"));
    let env = host(&home);
    assert_eq!(names(&env.discover_runners()), ["proton:Proton 9.0"]);
}

#[test]
fn select_runner_follows_the_choice() {
    let tmp = tempfile::tempdir().unwrap();
    let env = runner_fixture(tmp.path());
    let kind = |c: &RunnerChoice| env.select_runner(c).unwrap().kind;
    assert_eq!(kind(&RunnerChoice::Auto), RunnerKind::UmuRun);
    assert_eq!(kind(&RunnerChoice::Kind(RunnerKind::Wine)), RunnerKind::Wine);
    let proton = env.select_runner(&RunnerChoice::Kind(RunnerKind::Proton)).unwrap();
    assert_eq!(proton.name, "Proton - Experimental");
    let wine = tmp.path().join("bin/wine");
    let explicit = env.select_runner(&RunnerChoice::Explicit { kind: RunnerKind::Wine, path: wine.clone() }).unwrap();
    assert_eq!((explicit.kind, explicit.path), (RunnerKind::Wine, wine));
}

#[test]
fn explicit_proton_takes_the_folder_or_its_script() {
    let tmp = tempfile::tempdir().unwrap();
    let env = host(tmp.path());
    let root = tmp.path().join("tools/proton-custom");
    make_executable(&root.join("proton"));
    for path in [root.clone(), root.join("proton")] {
        let r = env.select_runner(&RunnerChoice::Explicit { kind: RunnerKind::Proton, path }).unwrap();
        assert_eq!((r.kind, r.path, r.name.as_str()), (RunnerKind::Proton, root.clone(), "proton-custom"));
    }
}

#[test]
fn explicit_umu_run_reads_protonpath_from_the_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let mut env = host(tmp.path());
    make_executable(&tmp.path().join("bin/umu-run"));
    env.vars.insert("PROTONPATH".to_string(), "GE-Proton".to_string());
    let r = env.select_runner(&RunnerChoice::Explicit { kind: RunnerKind::UmuRun, path: PathBuf::from("umu-run") }).unwrap();
    assert_eq!(r.path, tmp.path().join("bin/umu-run"));
    assert_eq!(r.proton_path, Some(PathBuf::from("GE-Proton")));
}

#[test]
fn bad_or_missing_runners_are_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let env = host(tmp.path());
    assert!(matches!(env.select_runner(&RunnerChoice::Auto), Err(Error::Launch(ref m)) if m.contains("no Windows runner")));
    assert!(matches!(env.select_runner(&RunnerChoice::Kind(RunnerKind::Wine)), Err(Error::Launch(_))));
    touch(&tmp.path().join("plain-file"));
    for (kind, path) in [
        (RunnerKind::Wine, tmp.path().join("plain-file")),
        (RunnerKind::Wine, tmp.path().join("missing")),
        (RunnerKind::Proton, tmp.path().to_path_buf()),
        (RunnerKind::UmuRun, PathBuf::from("umu-run")),
    ] {
        let err = env.select_runner(&RunnerChoice::Explicit { kind, path }).unwrap_err();
        assert!(matches!(err, Error::InvalidArgs(_)), "{err}");
    }
}

// ------------------------------------------------------------------ preflight

#[test]
fn preflight_warns_but_never_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let missing = preflight_warnings(&prefix, None);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].code, "runner-missing");

    let wine = wine_runner(Path::new("/opt/example/bin/wine"));
    let warned = preflight_warnings(&prefix, Some(&wine));
    assert_eq!(warned.len(), 1);
    assert_eq!(warned[0].code, "d3d12core-missing");
    assert!(warned[0].message.contains("Proton/umu-run") && warned[0].message.contains("vkd3d-proton"));

    touch(&prefix.join("drive_c/windows/system32/d3d12core.dll"));
    assert!(preflight_warnings(&prefix, Some(&wine)).is_empty());

    let bare = tmp.path().join("bare");
    let proton = Runner { kind: RunnerKind::Proton, path: PathBuf::from("/opt/example/proton"), name: "proton".to_string(), proton_path: None };
    let umu = Runner { kind: RunnerKind::UmuRun, path: PathBuf::from("/opt/example/umu-run"), name: "umu-run".to_string(), proton_path: None };
    assert!(preflight_warnings(&bare, Some(&proton)).is_empty());
    assert!(preflight_warnings(&bare, Some(&umu)).is_empty());
}

// ------------------------------------------------------------------ plan_play / plan_verify_data

struct Setup {
    _tmp: tempfile::TempDir,
    prefix: PathBuf,
    install: PathBuf,
    d2r: PathBuf,
    runner: Runner,
    env: HostEnv,
}

fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let d2r = prefix.join("drive_c/Program Files (x86)/Diablo II Resurrected");
    make_d2r(&d2r);
    let install = tmp.path().join("data/install");
    fs::create_dir_all(install.join("client")).unwrap();
    let runner = wine_runner(&tmp.path().join("bin/wine"));
    let env = host(tmp.path());
    Setup { prefix, install, d2r, runner, env, _tmp: tmp }
}

fn play_request(s: &Setup) -> PlayRequest {
    PlayRequest {
        install_dir: s.install.clone(),
        d2r_dir: s.d2r.clone(),
        data_dir: s.install.join("data"),
        launch: LaunchConfig::default(),
        prefix: Some(s.prefix.clone()),
        runner: Some(s.runner.clone()),
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: false,
    }
}

#[test]
fn plan_play_golden() {
    let s = setup();
    let cmd = plan_play_in(&s.env, &play_request(&s)).unwrap();
    let client = s.install.join("client");
    let win_client = windows(&client);
    assert_eq!(cmd.program, s.runner.path);
    assert_eq!(cmd.cwd, client);
    let expected: Vec<String> = [
        client.join("d2r-client.exe").to_str().unwrap(),
        "--d2r",
        "--mods-dir",
        &format!(r"{win_client}\mods"),
        "realm",
        "--server-exe",
        &format!(r"{win_client}\d2-server.exe"),
        "--server-data",
        "d2r",
        "--server-data-dir",
        r"C:\Program Files (x86)\Diablo II Resurrected",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    assert_eq!(cmd.args, expected);
    assert_eq!(env_value(&cmd, "WINEPREFIX"), Some(s.prefix.to_str().unwrap()));
    assert_eq!(env_value(&cmd, "D2R_GAME"), Some(r"C:\Program Files (x86)\Diablo II Resurrected"));
    assert_eq!(env_value(&cmd, "D2R_STABLE_PATH"), Some("0"));
    assert_eq!(env_value(&cmd, "WINEDLLOVERRIDES"), Some(DEFAULT_DLL_OVERRIDES));
    assert_eq!(DEFAULT_DLL_OVERRIDES, "d3d12=n;d3d12core=n;dxgi=n");
    assert_eq!(cmd.env_remove, SCRUB_ENV);
    assert!(cmd.env_remove.iter().any(|k| k == "D2R_GAME_FILES"));
    assert!(!cmd.env_remove.iter().any(|k| k == "D2R_GAME"));
}

#[test]
fn plan_play_adds_shared_stash_and_keeps_user_dll_overrides() {
    let s = setup();
    let mut req = play_request(&s);
    req.launch.shared_stash = true;
    let mut env = s.env.clone();
    env.vars.insert("WINEDLLOVERRIDES".to_string(), "dxgi=b".to_string());
    let cmd = plan_play_in(&env, &req).unwrap();
    assert_eq!(cmd.args[1..3], ["--d2r", "--shared-stash"]);
    assert_eq!(env_value(&cmd, "WINEDLLOVERRIDES"), None);
    assert!(!cmd.env_remove.iter().any(|k| k == "WINEDLLOVERRIDES"));
}

#[test]
fn plan_play_infers_the_prefix_and_selects_a_runner() {
    let s = setup();
    make_executable(&s.env.path_dirs[0].join("wine"));
    let mut req = play_request(&s);
    req.prefix = None;
    req.runner = None;
    let cmd = plan_play_in(&s.env, &req).unwrap();
    assert_eq!(cmd.program, s.env.path_dirs[0].join("wine"));
    assert_eq!(env_value(&cmd, "WINEPREFIX"), Some(s.prefix.to_str().unwrap()));
}

#[test]
fn plan_play_errors_are_clear() {
    let s = setup();
    let mut no_prefix = play_request(&s);
    no_prefix.prefix = None;
    no_prefix.d2r_dir = PathBuf::from("/opt/example/d2r");
    assert!(matches!(plan_play_in(&s.env, &no_prefix), Err(Error::Launch(ref m)) if m.contains("no Wine prefix")));

    let mut no_runner = play_request(&s);
    no_runner.runner = None;
    assert!(matches!(plan_play_in(&s.env, &no_runner), Err(Error::Launch(ref m)) if m.contains("no Windows runner")));

    let mut unmapped = play_request(&s);
    fs::remove_file(s.prefix.join("dosdevices/z:")).unwrap();
    unmapped.install_dir = PathBuf::from("/opt/example/app");
    assert!(matches!(plan_play_in(&s.env, &unmapped), Err(Error::Launch(ref m)) if m.contains("not reachable")));

    let mut relative = play_request(&s);
    relative.install_dir = PathBuf::from("relative");
    assert!(plan_play_in(&s.env, &relative).is_err());
}

#[test]
fn plan_play_through_proton_needs_a_pfx_prefix() {
    let s = setup();
    let proton = Runner { kind: RunnerKind::Proton, path: PathBuf::from("/opt/example/proton"), name: "proton".to_string(), proton_path: None };
    let plain = s.prefix.parent().unwrap().join("plain");
    make_prefix(&plain);
    let mut req = play_request(&s);
    req.runner = Some(proton);
    req.prefix = Some(plain.clone());
    req.d2r_dir = plain.join("drive_c/Program Files/Diablo II Resurrected");
    assert!(matches!(plan_play_in(&s.env, &req), Err(Error::Launch(ref m)) if m.contains("pfx")));
    let compat = s.prefix.parent().unwrap().join("compat");
    make_prefix(&compat.join("pfx"));
    req.prefix = Some(compat.join("pfx"));
    req.d2r_dir = compat.join("pfx/drive_c/Program Files/Diablo II Resurrected");
    let cmd = plan_play_in(&s.env, &req).unwrap();
    assert_eq!(cmd.program, PathBuf::from("python3"));
    assert_eq!(env_value(&cmd, "STEAM_COMPAT_DATA_PATH"), Some(compat.to_str().unwrap()));
    assert_eq!(env_value(&cmd, "D2R_GAME"), Some(r"C:\Program Files\Diablo II Resurrected"));
}

#[test]
fn plan_verify_data_golden() {
    let s = setup();
    let req = VerifyDataRequest {
        install_dir: s.install.clone(),
        d2r_dir: s.d2r.clone(),
        launch: LaunchConfig { shared_stash: true, ..LaunchConfig::default() },
        prefix: Some(s.prefix.clone()),
        runner: Some(s.runner.clone()),
    };
    let cmd = plan_verify_data_in(&s.env, &req).unwrap();
    let client = s.install.join("client");
    assert_eq!(cmd.program, s.runner.path);
    assert_eq!(cmd.cwd, client);
    let expected: Vec<String> = [
        client.join("d2-server.exe").to_str().unwrap(),
        "--mods-dir",
        &format!(r"{}\mods", windows(&client)),
        "serve-control",
        "--data-dir",
        r"C:\Program Files (x86)\Diablo II Resurrected",
        "--data",
        "d2r",
        "--d2r",
        "--shared-stash",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    assert_eq!(cmd.args, expected);
    assert_eq!(env_value(&cmd, "WINEPREFIX"), Some(s.prefix.to_str().unwrap()));
    assert_eq!(env_value(&cmd, "D2R_GAME"), Some(r"C:\Program Files (x86)\Diablo II Resurrected"));
    assert_eq!(env_value(&cmd, "D2R_STABLE_PATH"), Some("0"));
    assert_eq!(cmd.env_remove, SCRUB_ENV);
    assert!(!cmd.env_remove.iter().any(|k| k == "D2R_GAME"));
}

#[test]
fn plan_verify_data_without_a_prefix_is_an_error() {
    let s = setup();
    let req = VerifyDataRequest {
        install_dir: s.install.clone(),
        d2r_dir: PathBuf::from("/opt/example/d2r"),
        launch: LaunchConfig::default(),
        prefix: None,
        runner: Some(s.runner.clone()),
    };
    assert!(matches!(plan_verify_data_in(&s.env, &req), Err(Error::Launch(_))));
}

// ------------------------------------------------------------------ prefix discovery

fn source_of<'a>(found: &'a [launcher_core::types::WinePrefix], path: &Path) -> Option<&'a str> {
    found.iter().find(|p| p.path == path).map(|p| p.source.as_str())
}

#[test]
fn prefixes_are_discovered_on_a_fake_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let steam = home.join(".local/share/Steam");
    let library = tmp.path().join("library");
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    let vdf = LIBRARY_FOLDERS.replace("@ROOT@", steam.to_str().unwrap()).replace("@LIB@", library.to_str().unwrap());
    fs::write(steam.join("steamapps/libraryfolders.vdf"), vdf).unwrap();

    let steam_pfx = steam.join("steamapps/compatdata/1234/pfx");
    fs::create_dir_all(steam_pfx.join("drive_c")).unwrap();
    make_d2r(&steam_pfx.join("drive_c/Program Files (x86)/Diablo II Resurrected"));
    let library_pfx = library.join("steamapps/compatdata/5678/pfx");
    fs::create_dir_all(library_pfx.join("drive_c")).unwrap();
    fs::create_dir_all(steam.join("steamapps/compatdata/999/pfx")).unwrap();
    fs::create_dir_all(home.join(".steam")).unwrap();
    symlink(&steam, home.join(".steam/steam")).unwrap();

    let lutris = home.join("Games/d2r-lutris");
    fs::create_dir_all(lutris.join("drive_c")).unwrap();
    let lutris_compat = home.join("Games/tool/compatdata/pfx");
    fs::create_dir_all(lutris_compat.join("drive_c")).unwrap();
    let lutris_pfx = home.join("Games/other/pfx");
    fs::create_dir_all(lutris_pfx.join("drive_c")).unwrap();
    fs::create_dir_all(home.join("Games/empty")).unwrap();
    let heroic_pfx = home.join("Games/Heroic/Prefixes/one/pfx");
    fs::create_dir_all(heroic_pfx.join("drive_c")).unwrap();
    let heroic_dir = home.join("Games/Heroic/Prefixes/two");
    fs::create_dir_all(heroic_dir.join("drive_c")).unwrap();
    let bottle = home.join(".local/share/bottles/bottles/Diablo");
    fs::create_dir_all(bottle.join("drive_c")).unwrap();
    let flatpak_bottle = home.join(".var/app/com.usebottles.bottles/data/bottles/bottles/Other");
    fs::create_dir_all(flatpak_bottle.join("drive_c")).unwrap();
    let data_dir = tmp.path().join("launcher-data");
    fs::create_dir_all(data_dir.join("pfx")).unwrap();

    let mut env = host(&home);
    env.vars.insert("WINEPREFIX".to_string(), steam_pfx.to_str().unwrap().to_string());
    let found = discover_prefixes_in(&env, Some(&data_dir));

    assert_eq!(source_of(&found, &steam_pfx), Some("env"));
    assert_eq!(found.iter().filter(|p| p.path.canonicalize().ok() == steam_pfx.canonicalize().ok()).count(), 1);
    assert!(found.iter().find(|p| p.path == steam_pfx).unwrap().has_d2r);
    assert_eq!(source_of(&found, &library_pfx), Some("steam"));
    assert!(!found.iter().find(|p| p.path == library_pfx).unwrap().has_d2r);
    assert_eq!(source_of(&found, &steam.join("steamapps/compatdata/999/pfx")), None);
    for (path, source) in [
        (&lutris, "lutris"),
        (&lutris_compat, "lutris"),
        (&lutris_pfx, "lutris"),
        (&heroic_pfx, "heroic"),
        (&heroic_dir, "heroic"),
        (&bottle, "bottles"),
        (&flatpak_bottle, "bottles"),
        (&data_dir.join("pfx"), "launcher"),
    ] {
        assert_eq!(source_of(&found, path), Some(source), "{}", path.display());
    }
    assert_eq!(source_of(&found, &home.join("Games/empty")), None);
    assert_eq!(source_of(&found, &home.join("Games/Heroic")), None);
    assert_eq!(found.len(), 10, "{found:#?}");
    let steam_roots = prefixes::steam_roots(&home);
    assert_eq!(steam_roots, std::slice::from_ref(&steam));
    assert_eq!(prefixes::steam_libraries(&steam), [steam.clone(), library]);
}

#[test]
fn an_empty_environment_discovers_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(discover_prefixes_in(&host(tmp.path()), None).is_empty());
    assert!(discover_prefixes_in(&HostEnv::default(), None).is_empty());
}

#[test]
fn d2r_installs_are_detected_from_steam_and_prefixes() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let steam_d2r = home.join(".local/share/Steam/steamapps/common/Diablo II Resurrected");
    make_d2r(&steam_d2r);
    let pfx = home.join("Games/d2r/pfx");
    make_prefix(&pfx);
    let prefix_d2r = pfx.join("drive_c/Program Files/Diablo II Resurrected");
    make_d2r(&prefix_d2r);
    fs::create_dir_all(pfx.join("drive_c/Program Files (x86)/Diablo II Resurrected")).unwrap();
    let found = detect_installs_in(&host(&home), None, &brand());
    let summary: Vec<(PathBuf, &str)> = found.iter().map(|i| (i.path.clone(), i.source.as_str())).collect();
    assert_eq!(summary, [(steam_d2r, "steam"), (prefix_d2r.clone(), "prefix")]);
    assert_eq!(prefixes::d2r_dirs_in_prefix(&pfx)[1], prefix_d2r);
}

#[test]
fn infer_prefix_takes_the_parent_of_the_nearest_drive_c() {
    let p = |s: &str| prefixes::infer_prefix(Path::new(s));
    assert_eq!(p("/opt/example/pfx/drive_c/Program Files (x86)/Diablo II Resurrected"), Some(PathBuf::from("/opt/example/pfx")));
    assert_eq!(p("/opt/example/pfx/drive_c"), Some(PathBuf::from("/opt/example/pfx")));
    assert_eq!(p("/opt/a/drive_c/Program Files/drive_c/x"), Some(PathBuf::from("/opt/a/drive_c/Program Files")));
    assert_eq!(p("/opt/example/pfx/drive_c/a/../b"), Some(PathBuf::from("/opt/example/pfx")));
    assert_eq!(p("/opt/example/pfx/drive_cx/a"), None);
    assert_eq!(p("/opt/example/d2r"), None);

    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("pfx/drive_c/d2r");
    fs::create_dir_all(&real).unwrap();
    symlink(&real, tmp.path().join("link")).unwrap();
    assert_eq!(prefixes::infer_prefix(&tmp.path().join("link")).unwrap().canonicalize().unwrap(), tmp.path().join("pfx").canonicalize().unwrap());
}

// ------------------------------------------------------------------ game_running

fn cmdline(args: &[&str]) -> Vec<u8> {
    args.iter().flat_map(|a| a.bytes().chain([0])).collect()
}

#[test]
fn cmdline_matching_accepts_unix_and_z_drive_forms() {
    let install = Path::new("/opt/example/app");
    let unix = cmdline(&["/opt/example/bin/wine", "/opt/example/app/client/d2r-client.exe", "--d2r"]);
    assert!(cmdline_matches_install(&unix, install));
    let proton = cmdline(&["python3", "/opt/example/proton/proton", "run", "/opt/example/app/client/d2-server.exe"]);
    assert!(cmdline_matches_install(&proton, install));
    let z_drive = cmdline(&[r"Z:\opt\example\app\client\d2r-client.exe", "--d2r"]);
    assert!(cmdline_matches_install(&z_drive, install));
    let shouting = cmdline(&[r"z:\OPT\Example\App\Client\D2R-Client.EXE"]);
    assert!(cmdline_matches_install(&shouting, Path::new("/opt/example/app/")));
    let single = b"wine Z:\\opt\\example\\app\\client\\d2-server.exe serve-control";
    assert!(cmdline_matches_install(single, install));
}

#[test]
fn cmdline_matching_rejects_other_installs_and_programs() {
    let install = Path::new("/opt/example/app");
    assert!(!cmdline_matches_install(&cmdline(&["/opt/example/app2/client/d2r-client.exe"]), install));
    assert!(!cmdline_matches_install(&cmdline(&[r"Z:\opt\example\app-old\client\d2r-client.exe"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/opt/other/client/d2r-client.exe"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/opt/example/app/client/other.exe"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/usr/bin/vim", "/opt/example/app/notes.txt"]), install));
    assert!(!cmdline_matches_install(b"", install));
    assert!(!cmdline_matches_install(&cmdline(&["d2r-client.exe"]), Path::new("")));
    assert!(!cmdline_matches_install(&cmdline(&["d2r-client.exe"]), Path::new("/")));
}

#[test]
fn cmdline_matching_handles_native_binaries_with_token_boundaries() {
    let install = Path::new("/opt/example/app");
    assert!(cmdline_matches_install(&cmdline(&["/opt/example/app/client/d2r-client", "--d2r"]), install));
    assert!(cmdline_matches_install(&cmdline(&["/opt/example/app/client/d2-server", "serve-control"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/opt/example/app/d2r-mod-launcher", "play"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/opt/example/app/client/d2r-client-foo", "--d2r"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/opt/example/app/client/my-d2r-client"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/opt/example/app/client/d2r-client.bak"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/opt/example/app/client/d2-server.log"]), install));
    assert!(!cmdline_matches_install(&cmdline(&["/usr/bin/cat", "/opt/d2r-client/app/notes.txt"]), Path::new("/opt/d2r-client/app")));
}

// ------------------------------------------------------------------ native Linux play & auth

fn write_prefix_auth(prefix: &Path, user: &str, guid: Option<&str>, serial: Option<&str>, with_cookie: bool) -> PathBuf {
    let cookie = prefix
        .join("drive_c/users")
        .join(user)
        .join("AppData/Local/Blizzard Entertainment/ClientSdk/cookie.bin");
    if with_cookie {
        fs::create_dir_all(cookie.parent().unwrap()).unwrap();
        fs::write(&cookie, b"synthetic-cookie").unwrap();
    }
    if let Some(g) = guid {
        let reg = format!(
            "WINE REGISTRY Version 2\n[Software\\\\Microsoft\\\\Cryptography] 1700000000\n\"MachineGuid\"=\"{g}\"\n"
        );
        fs::write(prefix.join("system.reg"), reg).unwrap();
    }
    if let Some(s) = serial {
        fs::create_dir_all(prefix.join("drive_c")).unwrap();
        fs::write(prefix.join("drive_c/.windows-serial"), format!("{s}\n")).unwrap();
    }
    cookie
}

#[test]
fn native_linux_plan_play_uses_unix_paths_auth_flags_and_no_wine() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let d2r = tmp.path().join("d2r-standalone");
    make_d2r(&d2r);
    let install = tmp.path().join("install");
    let client_dir = install.join("client");
    make_executable(&client_dir.join("d2r-client"));
    make_executable(&client_dir.join("d2-server"));
    assert!(is_native_linux_install(&install));
    assert!(is_native_linux_server(&install));

    let cookie = write_prefix_auth(
        &prefix,
        "player",
        Some("{a1B2c3D4-e5F6-7890-aBcD-Ef0123456789}"),
        Some("1a2b-3c4d"),
        true,
    );
    let env = host(tmp.path());
    let req = PlayRequest {
        install_dir: install.clone(),
        d2r_dir: d2r.clone(),
        data_dir: tmp.path().join("data"),
        launch: LaunchConfig { shared_stash: true, ..LaunchConfig::default() },
        prefix: Some(prefix),
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let cmd = plan_play_in(&env, &req).unwrap();
    assert_eq!(cmd.program, client_dir.join("d2r-client"));
    assert_eq!(cmd.cwd, client_dir);
    let expected: Vec<String> = [
        "--d2r",
        "--shared-stash",
        "--cookie-path",
        cookie.to_str().unwrap(),
        "--machine-guid",
        "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789",
        "--volume-serial",
        "1A2B3C4D",
        "--mods-dir",
        client_dir.join("mods").to_str().unwrap(),
        "realm",
        "--server-exe",
        client_dir.join("d2-server").to_str().unwrap(),
        "--server-data",
        "d2r",
        "--server-data-dir",
        d2r.to_str().unwrap(),
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(cmd.args, expected);
    assert_eq!(cmd.env_set, vec![("D2R_GAME".to_string(), d2r.to_str().unwrap().to_string())]);
    assert_eq!(cmd.env_remove, SCRUB_ENV);
    assert_eq!(env_value(&cmd, "WINEPREFIX"), None);
    assert_eq!(env_value(&cmd, "WINEDLLOVERRIDES"), None);
    assert_eq!(env_value(&cmd, "D2R_STABLE_PATH"), None);
}

#[test]
fn native_linux_plan_verify_data_runs_server_directly_without_wine() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    let client_dir = install.join("client");
    make_executable(&client_dir.join("d2-server"));
    let d2r = tmp.path().join("d2r");
    make_d2r(&d2r);
    let req = VerifyDataRequest {
        install_dir: install,
        d2r_dir: d2r.clone(),
        launch: LaunchConfig { shared_stash: true, ..LaunchConfig::default() },
        prefix: None,
        runner: None,
    };
    let cmd = plan_verify_data_in(&host(tmp.path()), &req).unwrap();
    assert_eq!(cmd.program, client_dir.join("d2-server"));
    assert_eq!(cmd.cwd, client_dir);
    assert_eq!(
        cmd.args,
        [
            "--mods-dir",
            client_dir.join("mods").to_str().unwrap(),
            "serve-control",
            "--data-dir",
            d2r.to_str().unwrap(),
            "--data",
            "d2r",
            "--d2r",
            "--shared-stash",
        ]
    );
    assert_eq!(cmd.env_set, vec![("D2R_GAME".to_string(), d2r.to_str().unwrap().to_string())]);
    assert_eq!(cmd.env_remove, SCRUB_ENV);
}

#[test]
fn native_linux_invalid_windows_serial_is_not_replaced_and_warns() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let d2r = prefix.join("drive_c/Program Files (x86)/Diablo II Resurrected");
    make_d2r(&d2r);
    let install = tmp.path().join("install");
    make_executable(&install.join("client/d2r-client"));
    write_prefix_auth(&prefix, "player", Some("00112233-4455-6677-8899-aabbccddeeff"), None, true);

    let env = host(tmp.path());
    // No .windows-serial: Wine's default for C:.
    let (auth, summary) =
        resolve_linux_auth_in(&env, None, &d2r, None, None, None, None, None, None, None).unwrap();
    assert_eq!(auth.volume_serial.as_deref(), Some("43000000"));
    assert_eq!(summary.volume_serial, AuthValueSource::Prefix);
    assert!(native_auth_warnings(&summary).is_empty());

    fs::write(prefix.join("drive_c/.windows-serial"), "not a serial\n").unwrap();
    let (auth, summary) =
        resolve_linux_auth_in(&env, None, &d2r, None, None, None, None, None, None, None).unwrap();
    assert!(auth.cookie_path.is_some());
    assert_eq!(auth.machine_guid.as_deref(), Some("00112233-4455-6677-8899-aabbccddeeff"));
    assert_eq!(auth.volume_serial, None);
    assert_eq!(
        summary,
        LinuxAuthSummary {
            cookie_path: AuthValueSource::Prefix,
            machine_guid: AuthValueSource::Prefix,
            volume_serial: AuthValueSource::Missing,
        }
    );

    let warnings = native_auth_warnings(&summary);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "volume-serial-missing");
    assert!(warnings[0].message.contains("volume serial"));
    assert!(!warnings[0].message.contains("--"));

    let req = PlayRequest {
        install_dir: install,
        d2r_dir: d2r,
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
        dry_run: true,
    };
    let cmd = plan_play_in(&env, &req).unwrap();
    assert!(cmd.args.iter().any(|a| a == "--cookie-path"));
    assert!(cmd.args.iter().any(|a| a == "--machine-guid"));
    assert!(!cmd.args.iter().any(|a| a == "--volume-serial"));
}

#[test]
fn resolve_linux_auth_precedence_is_per_field_independent() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let prefix_cookie = write_prefix_auth(
        &prefix,
        "player",
        Some("11111111-1111-1111-1111-111111111111"),
        Some("11112222"),
        true,
    );
    let override_cookie = tmp.path().join("override-cookie.bin");
    let saved_cookie = tmp.path().join("saved-cookie.bin");
    fs::write(&override_cookie, b"cookie").unwrap();
    fs::write(&saved_cookie, b"cookie").unwrap();
    let env = host(tmp.path());

    let (auth, summary) = resolve_linux_auth_in(
        &env,
        None,
        Path::new(""),
        Some(&prefix),
        Some(&override_cookie),
        None,
        None,
        Some(&saved_cookie),
        Some("22222222-2222-2222-2222-222222222222"),
        None,
    )
    .unwrap();
    assert_eq!(auth.cookie_path.as_deref(), override_cookie.to_str());
    assert_eq!(auth.machine_guid.as_deref(), Some("22222222-2222-2222-2222-222222222222"));
    assert_eq!(auth.volume_serial.as_deref(), Some("11112222"));
    assert_eq!(
        summary,
        LinuxAuthSummary {
            cookie_path: AuthValueSource::Override,
            machine_guid: AuthValueSource::Saved,
            volume_serial: AuthValueSource::Prefix,
        }
    );

    let (auth2, summary2) = resolve_linux_auth_in(
        &env,
        None,
        Path::new(""),
        Some(&prefix),
        None,
        None,
        Some("0xabcd-ef01"),
        None,
        None,
        Some("99999999"),
    )
    .unwrap();
    assert_eq!(auth2.cookie_path.as_deref(), prefix_cookie.to_str());
    assert_eq!(auth2.machine_guid.as_deref(), Some("11111111-1111-1111-1111-111111111111"));
    assert_eq!(auth2.volume_serial.as_deref(), Some("ABCDEF01"));
    assert_eq!(
        summary2,
        LinuxAuthSummary {
            cookie_path: AuthValueSource::Prefix,
            machine_guid: AuthValueSource::Prefix,
            volume_serial: AuthValueSource::Override,
        }
    );
}

#[test]
fn resolve_auth_prefix_prefers_explicit_then_inferred_then_has_d2r_then_first() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let first = home.join("Games/a-first");
    fs::create_dir_all(first.join("drive_c")).unwrap();
    let with_d2r = home.join("Games/b-with-d2r");
    fs::create_dir_all(with_d2r.join("drive_c")).unwrap();
    let d2r = with_d2r.join("drive_c/Program Files (x86)/Diablo II Resurrected");
    make_d2r(&d2r);
    let explicit = tmp.path().join("explicit");
    let env = host(&home);

    assert_eq!(resolve_auth_prefix_in(&env, None, &d2r, Some(&explicit)), Some(explicit));
    assert_eq!(resolve_auth_prefix_in(&env, None, &d2r, None), Some(with_d2r.clone()));
    assert_eq!(resolve_auth_prefix_in(&env, None, Path::new("/opt/example/d2r"), None), Some(with_d2r));

    fs::remove_dir_all(&d2r).unwrap();
    assert_eq!(resolve_auth_prefix_in(&env, None, Path::new("/opt/example/d2r"), None), Some(first));
}

#[test]
fn summarize_linux_auth_never_errors_on_invalid_saved_or_override_values() {
    let tmp = tempfile::tempdir().unwrap();
    let env = host(tmp.path());
    let summary = summarize_linux_auth_in(
        &env,
        None,
        Path::new(""),
        None,
        Some(Path::new("--bad-cookie")),
        Some("not-a-guid"),
        None,
        None,
        None,
        Some("not-a-serial"),
    );
    assert_eq!(
        summary,
        LinuxAuthSummary {
            cookie_path: AuthValueSource::Missing,
            machine_guid: AuthValueSource::Missing,
            volume_serial: AuthValueSource::Missing,
        }
    );
    let warnings = native_auth_warnings(&summary);
    let codes: Vec<&str> = warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(codes, ["cookie-path-missing", "machine-guid-missing", "volume-serial-missing"]);
}

#[test]
fn game_running_sees_a_process_of_the_install() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("app");
    fs::create_dir_all(install.join("client")).unwrap();
    assert!(!LinuxPlatform.game_running(&install));
    let fake_exe = install.join("client/d2r-client.exe");
    let mut child = Command::new("/bin/sh")
        .args(["-c", "read line", fake_exe.to_str().unwrap()])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(LinuxPlatform.game_running(&install));
    assert!(!LinuxPlatform.game_running(&tmp.path().join("other")));
    drop(child.stdin.take());
    child.wait().unwrap();
}

// ------------------------------------------------------------------ platform glue

#[test]
fn sign_in_info_reads_the_prefix_user_reg() {
    let s = setup();
    let req = play_request(&s);
    let missing = LinuxPlatform.sign_in_info(&req).unwrap();
    assert_eq!(missing.verdict, SignInVerdict::Missing);
    fs::write(s.prefix.join("user.reg"), USER_REG).unwrap();
    let info = LinuxPlatform.sign_in_info(&req).unwrap();
    assert_eq!((info.verdict, info.account_ts), (SignInVerdict::Expired, Some(1_700_000_000)));
    let mut inferred = req.clone();
    inferred.prefix = None;
    assert_eq!(LinuxPlatform.sign_in_info(&inferred).unwrap().account_ts, Some(1_700_000_000));
    inferred.d2r_dir = PathBuf::from("/opt/example/d2r");
    assert!(sign_in_info_in(&HostEnv::default(), &inferred, 1_800_000_000).is_none());
}

#[test]
fn sign_in_info_in_detects_cookie_and_credentials_from_selected_prefix_without_user_reg() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    let d2r = tmp.path().join("d2r-standalone");
    make_d2r(&d2r);
    write_prefix_auth(
        &prefix,
        "player",
        Some("11111111-2222-3333-4444-555555555555"),
        Some("AABB-CCDD"),
        true,
    );

    let req = PlayRequest {
        install_dir: tmp.path().join("install"),
        d2r_dir: d2r,
        data_dir: tmp.path().join("data"),
        launch: LaunchConfig::default(),
        prefix: Some(prefix),
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let info = sign_in_info_in(&HostEnv::default(), &req, 1_800_000_000).unwrap();
    assert_eq!(info.verdict, SignInVerdict::Valid);
    assert_eq!(info.account_ts, None);
    assert_eq!(info.message, "Ready");
}

#[test]
fn sign_in_info_in_discovers_prefix_from_wineprefix_env_when_d2r_is_standalone() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("env-pfx");
    make_prefix(&prefix);
    let d2r = tmp.path().join("d2r-standalone");
    make_d2r(&d2r);
    write_prefix_auth(
        &prefix,
        "player",
        Some("11111111-2222-3333-4444-555555555555"),
        Some("12345678"),
        true,
    );

    let mut env = HostEnv::default();
    env.vars.insert("WINEPREFIX".to_string(), prefix.to_string_lossy().into_owned());
    let req = PlayRequest {
        install_dir: tmp.path().join("install"),
        d2r_dir: d2r,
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
        dry_run: true,
    };
    let info = sign_in_info_in(&env, &req, 1_800_000_000).unwrap();
    assert_eq!(info.verdict, SignInVerdict::Valid);
    assert_eq!(info.message, "Ready");
}

#[test]
fn sign_in_info_in_handles_explicit_cookie_override_existing_missing_and_invalid() {
    let tmp = tempfile::tempdir().unwrap();
    let cookie = tmp.path().join("override-cookie.bin");
    fs::write(&cookie, b"synthetic").unwrap();
    let guid = "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789";
    let serial = "DEADBEEF";

    let req = PlayRequest {
        install_dir: tmp.path().join("install"),
        d2r_dir: PathBuf::from("/opt/example/d2r"),
        data_dir: PathBuf::new(),
        launch: LaunchConfig::default(),
        prefix: None,
        runner: None,
        cookie_path: Some(cookie),
        machine_guid: Some(guid.into()),
        volume_serial: Some(serial.into()),
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let ok = sign_in_info_in(&HostEnv::default(), &req, 1_800_000_000).unwrap();
    assert_eq!(ok.verdict, SignInVerdict::Valid);
    assert_eq!(ok.message, "Ready");

    let missing_path = tmp.path().join("does-not-exist-cookie.bin");
    let mut missing_req = req.clone();
    missing_req.cookie_path = Some(missing_path.clone());
    let missing = sign_in_info_in(&HostEnv::default(), &missing_req, 1_800_000_000).unwrap();
    assert_eq!(missing.verdict, SignInVerdict::Missing);
    assert_eq!(missing.message, "Configured Battle.net cookie file was not found.");
    assert!(!missing.message.contains("does-not-exist-cookie.bin"));

    let mut invalid_req = req;
    invalid_req.cookie_path = Some(PathBuf::from("--secret-cookie-token"));
    let invalid = sign_in_info_in(&HostEnv::default(), &invalid_req, 1_800_000_000).unwrap();
    assert_eq!(invalid.verdict, SignInVerdict::Missing);
    assert_eq!(invalid.message, "Configured Battle.net cookie file was not found.");
    assert!(!invalid.message.contains("--secret-cookie-token"));
}

#[test]
fn sign_in_info_in_reports_missing_cookie_or_missing_credentials_without_leaking_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let d2r = tmp.path().join("d2r-standalone");
    make_d2r(&d2r);
    let fixture_guid = "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789";
    let fixture_serial = "CAFEBABE";

    let no_cookie_pfx = tmp.path().join("no-cookie-pfx");
    make_prefix(&no_cookie_pfx);
    write_prefix_auth(&no_cookie_pfx, "player", Some(fixture_guid), Some(fixture_serial), false);
    let make_req = |prefix: &Path| PlayRequest {
        install_dir: tmp.path().join("install"),
        d2r_dir: d2r.clone(),
        data_dir: PathBuf::new(),
        launch: LaunchConfig::default(),
        prefix: Some(prefix.to_path_buf()),
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let no_cookie = sign_in_info_in(&HostEnv::default(), &make_req(&no_cookie_pfx), 1_800_000_000).unwrap();
    assert_eq!(no_cookie.verdict, SignInVerdict::Missing);

    let no_guid_pfx = tmp.path().join("no-guid-pfx");
    make_prefix(&no_guid_pfx);
    write_prefix_auth(&no_guid_pfx, "player", None, Some(fixture_serial), true);
    let no_guid = sign_in_info_in(&HostEnv::default(), &make_req(&no_guid_pfx), 1_800_000_000).unwrap();
    assert_eq!(no_guid.verdict, SignInVerdict::Missing);
    assert!(no_guid.message.contains("MachineGuid"), "{}", no_guid.message);
    assert!(!no_guid.message.contains(fixture_serial));

    let no_serial_pfx = tmp.path().join("no-serial-pfx");
    make_prefix(&no_serial_pfx);
    write_prefix_auth(&no_serial_pfx, "player", Some(fixture_guid), None, true);
    let default_serial = sign_in_info_in(&HostEnv::default(), &make_req(&no_serial_pfx), 1_800_000_000).unwrap();
    assert_eq!(default_serial.verdict, SignInVerdict::Valid);
    fs::write(no_serial_pfx.join("drive_c/.windows-serial"), "not a serial\n").unwrap();
    let no_serial = sign_in_info_in(&HostEnv::default(), &make_req(&no_serial_pfx), 1_800_000_000).unwrap();
    assert_eq!(no_serial.verdict, SignInVerdict::Missing);
    assert!(no_serial.message.contains("volume serial"), "{}", no_serial.message);
    assert!(!no_serial.message.contains(fixture_guid));

    let neither_pfx = tmp.path().join("neither-pfx");
    make_prefix(&neither_pfx);
    write_prefix_auth(&neither_pfx, "player", None, None, true);
    fs::write(neither_pfx.join("drive_c/.windows-serial"), "not a serial\n").unwrap();
    let neither = sign_in_info_in(&HostEnv::default(), &make_req(&neither_pfx), 1_800_000_000).unwrap();
    assert_eq!(neither.verdict, SignInVerdict::Missing);
    assert!(neither.message.contains("MachineGuid") && neither.message.contains("volume serial"), "{}", neither.message);
}

#[test]
fn sign_in_info_in_preserves_user_reg_verdicts_when_cookie_is_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("wine-pfx");
    make_prefix(&prefix);
    fs::write(prefix.join("user.reg"), USER_REG).unwrap();
    let req = PlayRequest {
        install_dir: tmp.path().join("install"),
        d2r_dir: tmp.path().join("d2r"),
        data_dir: PathBuf::new(),
        launch: LaunchConfig::default(),
        prefix: Some(prefix),
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let ts = 1_700_000_000;
    let day = 86_400;
    let valid = sign_in_info_in(&HostEnv::default(), &req, ts + 3 * day).unwrap();
    assert_eq!((valid.verdict, valid.account_ts), (SignInVerdict::Valid, Some(ts)));
    let expired = sign_in_info_in(&HostEnv::default(), &req, ts + 45 * day).unwrap();
    assert_eq!((expired.verdict, expired.account_ts), (SignInVerdict::Expired, Some(ts)));
    let skew = sign_in_info_in(&HostEnv::default(), &req, ts - 3 * day).unwrap();
    assert_eq!((skew.verdict, skew.account_ts), (SignInVerdict::ClockSkew, Some(ts)));
}

#[test]
fn sign_in_info_in_native_install_requires_cookie_even_with_fresh_user_reg() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    make_executable(&install.join("client/d2r-client"));
    let prefix = tmp.path().join("native-pfx");
    make_prefix(&prefix);
    fs::write(prefix.join("user.reg"), USER_REG).unwrap();
    write_prefix_auth(
        &prefix,
        "player",
        Some("11111111-2222-3333-4444-555555555555"),
        Some("12345678"),
        false,
    );

    let req = PlayRequest {
        install_dir: install,
        d2r_dir: tmp.path().join("d2r"),
        data_dir: PathBuf::new(),
        launch: LaunchConfig::default(),
        prefix: Some(prefix.clone()),
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let ts = 1_700_000_000;
    let day = 86_400;
    let missing = sign_in_info_in(&HostEnv::default(), &req, ts + 3 * day).unwrap();
    assert_eq!(missing.verdict, SignInVerdict::Missing);
    assert_eq!(missing.account_ts, Some(ts));
    assert_eq!(
        missing.message,
        "No Battle.net cookie.bin found in the selected prefix. Start Diablo II: Resurrected once through Battle.net or set Cookie file in Settings."
    );
    assert!(!missing.message.contains("Wine prefix"), "{}", missing.message);

    write_prefix_auth(&prefix, "player", None, None, true);
    let valid = sign_in_info_in(&HostEnv::default(), &req, ts + 3 * day).unwrap();
    assert_eq!(valid.verdict, SignInVerdict::Valid);
    assert_eq!(valid.message, "Ready");

    let no_prefix_req = PlayRequest { prefix: None, ..req };
    assert!(sign_in_info_in(&HostEnv::default(), &no_prefix_req, ts + 3 * day).is_none());
}

#[test]
fn sign_in_info_in_wine_install_uses_user_reg_and_does_not_require_windows_serial() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    touch(&install.join("client/d2r-client.exe"));
    let prefix = tmp.path().join("wine-pfx");
    make_prefix(&prefix);
    fs::write(prefix.join("user.reg"), USER_REG).unwrap();
    write_prefix_auth(&prefix, "player", Some("11111111-2222-3333-4444-555555555555"), None, true);

    let req = PlayRequest {
        install_dir: install,
        d2r_dir: tmp.path().join("d2r"),
        data_dir: PathBuf::new(),
        launch: LaunchConfig::default(),
        prefix: Some(prefix.clone()),
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let ts = 1_700_000_000;
    let day = 86_400;
    let valid = sign_in_info_in(&HostEnv::default(), &req, ts + 3 * day).unwrap();
    assert_eq!((valid.verdict, valid.account_ts), (SignInVerdict::Valid, Some(ts)));
    let expired = sign_in_info_in(&HostEnv::default(), &req, ts + 45 * day).unwrap();
    assert_eq!((expired.verdict, expired.account_ts), (SignInVerdict::Expired, Some(ts)));

    fs::remove_file(prefix.join("user.reg")).unwrap();
    let cookie_only = sign_in_info_in(&HostEnv::default(), &req, ts + 3 * day).unwrap();
    assert_eq!(cookie_only.verdict, SignInVerdict::Valid);
    assert_eq!(cookie_only.account_ts, None);
    assert_eq!(cookie_only.message, "Ready");

    let cookie_override = tmp.path().join("override-cookie.bin");
    fs::write(&cookie_override, b"synthetic").unwrap();
    let override_req = PlayRequest { cookie_path: Some(cookie_override), ..req.clone() };
    let override_info = sign_in_info_in(&HostEnv::default(), &override_req, ts + 3 * day).unwrap();
    assert_eq!(override_info.verdict, SignInVerdict::Valid);
    assert_eq!(override_info.message, "Ready");

    let no_prefix_req = PlayRequest { prefix: None, ..req };
    assert!(sign_in_info_in(&HostEnv::default(), &no_prefix_req, ts + 3 * day).is_none());
}

#[test]
fn is_wine_install_is_true_only_for_exe_without_native_binary() {
    let tmp = tempfile::tempdir().unwrap();
    let empty = tmp.path().join("empty");
    assert!(!is_wine_install(&empty));
    fs::create_dir_all(empty.join("client")).unwrap();
    assert!(!is_wine_install(&empty));

    let native_only = tmp.path().join("native-only");
    make_executable(&native_only.join("client/d2r-client"));
    assert!(is_native_linux_install(&native_only));
    assert!(!is_wine_install(&native_only));

    let exe_only = tmp.path().join("exe-only");
    touch(&exe_only.join("client/d2r-client.exe"));
    assert!(!is_native_linux_install(&exe_only));
    assert!(is_wine_install(&exe_only));

    let both = tmp.path().join("both");
    make_executable(&both.join("client/d2r-client"));
    touch(&both.join("client/d2r-client.exe"));
    assert!(is_native_linux_install(&both));
    assert!(!is_wine_install(&both));
}

#[test]
fn sign_in_info_in_never_mentions_wine_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let env = HostEnv::default();
    let now = 1_800_000_000;

    let native_install = tmp.path().join("native");
    make_executable(&native_install.join("client/d2r-client"));
    let pre_install = tmp.path().join("pre-install");
    let wine_install = tmp.path().join("wine");
    touch(&wine_install.join("client/d2r-client.exe"));

    let empty_pfx = tmp.path().join("empty-pfx");
    make_prefix(&empty_pfx);
    let full_pfx = tmp.path().join("full-pfx");
    make_prefix(&full_pfx);
    write_prefix_auth(
        &full_pfx,
        "player",
        Some("11111111-2222-3333-4444-555555555555"),
        Some("12345678"),
        true,
    );
    let cookie = tmp.path().join("cookie.bin");
    fs::write(&cookie, b"synthetic").unwrap();

    let base = PlayRequest {
        install_dir: pre_install.clone(),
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
        dry_run: true,
    };

    let cases = [
        PlayRequest { install_dir: native_install.clone(), prefix: Some(empty_pfx.clone()), ..base.clone() },
        PlayRequest {
            install_dir: native_install.clone(),
            machine_guid: Some("11111111-2222-3333-4444-555555555555".into()),
            ..base.clone()
        },
        PlayRequest {
            install_dir: pre_install.clone(),
            volume_serial: Some("12345678".into()),
            ..base.clone()
        },
        PlayRequest { install_dir: native_install.clone(), prefix: Some(full_pfx.clone()), ..base.clone() },
        PlayRequest {
            install_dir: native_install,
            cookie_path: Some(cookie.clone()),
            machine_guid: Some("11111111-2222-3333-4444-555555555555".into()),
            volume_serial: Some("12345678".into()),
            ..base.clone()
        },
        PlayRequest { install_dir: wine_install.clone(), prefix: Some(full_pfx), ..base.clone() },
        PlayRequest {
            install_dir: wine_install,
            prefix: Some(empty_pfx),
            cookie_path: Some(cookie),
            ..base
        },
    ];

    let native_no_pfx = sign_in_info_in(&env, &cases[1], now).unwrap();
    assert_eq!(
        native_no_pfx.message,
        "No Battle.net cookie file found. Configure Cookie file or Battle.net prefix in Settings."
    );
    let pre_no_pfx = sign_in_info_in(&env, &cases[2], now).unwrap();
    assert_eq!(
        pre_no_pfx.message,
        "No Battle.net cookie file found. Configure Cookie file or Battle.net prefix in Settings."
    );

    for req in &cases {
        let info = sign_in_info_in(&env, req, now).expect("case should produce sign-in info");
        assert!(!info.message.contains("Wine prefix"), "{}", info.message);
    }
}

#[test]
fn missing_configured_cookie_path_reports_missing_in_summary_and_sign_in() {
    let tmp = tempfile::tempdir().unwrap();
    let prefix = tmp.path().join("pfx");
    make_prefix(&prefix);
    write_prefix_auth(
        &prefix,
        "player",
        Some("11111111-2222-3333-4444-555555555555"),
        Some("12345678"),
        true,
    );
    let missing_cookie = tmp.path().join("absent-cookie.bin");
    let env = host(tmp.path());

    let override_summary = summarize_linux_auth_in(
        &env,
        None,
        Path::new(""),
        Some(&prefix),
        Some(&missing_cookie),
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(
        override_summary,
        LinuxAuthSummary {
            cookie_path: AuthValueSource::Missing,
            machine_guid: AuthValueSource::Prefix,
            volume_serial: AuthValueSource::Prefix,
        }
    );
    assert_eq!(
        native_auth_warnings(&override_summary).iter().map(|w| w.code.as_str()).collect::<Vec<_>>(),
        ["cookie-path-missing"]
    );

    let saved_summary = summarize_linux_auth_in(
        &env,
        None,
        Path::new(""),
        Some(&prefix),
        None,
        None,
        None,
        Some(&missing_cookie),
        None,
        None,
    );
    assert_eq!(saved_summary.cookie_path, AuthValueSource::Missing);

    let (_, resolved_summary) = resolve_linux_auth_in(
        &env,
        None,
        Path::new(""),
        Some(&prefix),
        Some(&missing_cookie),
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(resolved_summary.cookie_path, AuthValueSource::Missing);

    let req = PlayRequest {
        install_dir: tmp.path().join("install"),
        d2r_dir: PathBuf::new(),
        data_dir: PathBuf::new(),
        launch: LaunchConfig::default(),
        prefix: Some(prefix),
        runner: None,
        cookie_path: Some(missing_cookie),
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: true,
    };
    let sign_in = sign_in_info_in(&env, &req, 1_800_000_000).unwrap();
    assert_eq!(sign_in.verdict, SignInVerdict::Missing);
    assert_eq!(sign_in.message, "Configured Battle.net cookie file was not found.");
    assert!(!sign_in.message.contains("absent-cookie.bin"));
}

#[test]
fn spawn_detaches_with_the_log_env_and_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let fifo = tmp.path().join("done");
    assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let log = tmp.path().join("logs/client.log");
    let script = format!(
        "echo \"var=$SPAWN_TEST_VAR gone=${{CARGO_MANIFEST_DIR-unset}} cwd=$(pwd)\"; echo oops >&2; echo done > '{}'",
        fifo.display()
    );
    let cmd = LaunchCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".to_string(), script],
        cwd: tmp.path().to_path_buf(),
        env_set: vec![("SPAWN_TEST_VAR".to_string(), "set".to_string())],
        env_remove: vec!["CARGO_MANIFEST_DIR".to_string()],
    };
    let process = LinuxPlatform.spawn(&cmd, &log).unwrap();
    assert!(process.pid > 0);
    assert_eq!(fs::read_to_string(&fifo).unwrap().trim(), "done");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while process.exit().is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(process.exit().expect("the exit is recorded").success);
    let text = fs::read_to_string(&log).unwrap();
    let cwd = tmp.path().canonicalize().unwrap();
    assert!(text.contains(&format!("var=set gone=unset cwd={}", cwd.display())), "{text}");
    assert!(text.contains("oops"), "{text}");
}

#[test]
fn spawn_reports_a_missing_program() {
    let tmp = tempfile::tempdir().unwrap();
    let cmd = LaunchCommand { program: tmp.path().join("missing"), cwd: tmp.path().to_path_buf(), ..LaunchCommand::default() };
    assert!(matches!(LinuxPlatform.spawn(&cmd, &tmp.path().join("log.txt")), Err(Error::Launch(_))));
}

#[test]
fn open_url_and_folder_refuse_unsafe_targets() {
    assert!(matches!(LinuxPlatform.open_url("file:///etc/passwd"), Err(Error::InvalidArgs(_))));
    assert!(matches!(LinuxPlatform.open_url("--help"), Err(Error::InvalidArgs(_))));
    let tmp = tempfile::tempdir().unwrap();
    assert!(matches!(LinuxPlatform.open_folder(&tmp.path().join("missing")), Err(Error::Launch(_))));
    touch(&tmp.path().join("file"));
    assert!(matches!(LinuxPlatform.open_folder(&tmp.path().join("file")), Err(Error::Launch(_))));
}
