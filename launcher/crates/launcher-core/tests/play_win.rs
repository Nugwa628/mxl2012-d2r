use std::path::{Path, PathBuf};

use launcher_core::error::Error;
use launcher_core::launch::SCRUB_ENV;
use launcher_core::platform::Platform;
use launcher_core::platform_win::{
    self, candidate_roots, candidate_roots_with_extras, client_dir_of, drive_candidate_dirs, drive_steam_roots,
    image_belongs_to_game, is_game_exe, is_managed_node_image, is_on_fixed_drive, normalize_win_path,
    parse_account_ts_string, parse_bnet_config_install_dirs, path_is_under, uninstall_install_location,
    validate_open_url, GameDirs, Junction, MANAGED_NODE_DIR_SEGMENT,
};
use launcher_core::play_linux::{cmdline_matches_install, is_managed_node_cmdline};
use launcher_core::play_win::WinPlatform;
use launcher_core::types::{LaunchCommand, LaunchConfig, PlayRequest, VerifyDataRequest};

const INSTALL: &str = r"C:\Games\Diablo II Resurrected";
const D2R: &str = r"C:\Games\Diablo II Resurrected";

fn play(install: &str, d2r: &str, shared_stash: bool) -> PlayRequest {
    PlayRequest {
        install_dir: PathBuf::from(install),
        d2r_dir: PathBuf::from(d2r),
        data_dir: PathBuf::from(r"C:\Users\User\AppData\Local\Launcher"),
        launch: LaunchConfig { shared_stash, ..LaunchConfig::default() },
        prefix: None,
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm: None,
        realm_ca: None,
        realm_preset: None,
        dry_run: false,
    }
}

fn verify(install: &str, d2r: &str, shared_stash: bool) -> VerifyDataRequest {
    VerifyDataRequest {
        install_dir: PathBuf::from(install),
        d2r_dir: PathBuf::from(d2r),
        launch: LaunchConfig { shared_stash, ..LaunchConfig::default() },
        prefix: None,
        runner: None,
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn launch_err(result: Result<LaunchCommand, Error>) -> String {
    match result {
        Err(Error::Launch(message)) => message,
        other => panic!("expected a launch error, got {other:?}"),
    }
}

// ---------------------------------------------------------------- plan_play

#[test]
fn plan_play_golden() {
    let cmd = WinPlatform.plan_play(&play(INSTALL, D2R, false)).unwrap();
    assert_eq!(cmd.program, PathBuf::from(r"C:\Games\Diablo II Resurrected\client\d2r-client.exe"));
    assert_eq!(cmd.cwd, PathBuf::from(r"C:\Games\Diablo II Resurrected\client"));
    assert_eq!(
        cmd.args,
        strings(&[
            "--d2r",
            "--mods-dir",
            r"C:\Games\Diablo II Resurrected\client\mods",
            "realm",
            "--server-exe",
            r"C:\Games\Diablo II Resurrected\client\d2-server.exe",
            "--server-data",
            "d2r",
            "--server-data-dir",
            D2R,
        ])
    );
}

#[test]
fn plan_play_shared_stash_adds_one_flag_after_d2r() {
    let off = WinPlatform.plan_play(&play(INSTALL, D2R, false)).unwrap();
    let on = WinPlatform.plan_play(&play(INSTALL, D2R, true)).unwrap();
    assert_eq!(on.args[..2], strings(&["--d2r", "--shared-stash"])[..]);
    let mut stripped = on.args.clone();
    stripped.remove(1);
    assert_eq!(stripped, off.args);
}

#[test]
fn plan_play_sets_d2r_game_and_scrubs_the_mod_switches() {
    let cmd = WinPlatform.plan_play(&play(INSTALL, r"D:\Blizzard\Diablo II Resurrected", false)).unwrap();
    assert_eq!(cmd.env_set, vec![("D2R_GAME".to_string(), r"D:\Blizzard\Diablo II Resurrected".to_string())]);
    assert!(cmd.env_remove.iter().any(|n| n == "D2R_GAME_FILES"));
    assert!(cmd.env_remove.iter().any(|n| n == "D2R_NO_MODS"));
    assert!(!cmd.env_remove.iter().any(|n| n == "D2R_GAME"));
    assert_eq!(cmd.env_remove, SCRUB_ENV.iter().map(|n| n.to_string()).collect::<Vec<_>>());
}

#[test]
fn plan_play_keeps_spaces_and_unicode_in_single_arguments() {
    let install = r"C:\Games\Dïablo Ünicode 暗黑\D2R";
    let d2r = r"E:\Spiele & Mehr\Diablo II Resurrected";
    let cmd = WinPlatform.plan_play(&play(install, d2r, false)).unwrap();
    assert_eq!(cmd.program, PathBuf::from(format!(r"{install}\client\d2r-client.exe")));
    assert_eq!(cmd.cwd, PathBuf::from(format!(r"{install}\client")));
    assert_eq!(cmd.args[2], format!(r"{install}\client\mods"));
    assert_eq!(cmd.args[5], format!(r"{install}\client\d2-server.exe"));
    assert_eq!(cmd.args[9], d2r);
    assert_eq!(cmd.env_set[0].1, d2r);
}

#[test]
fn plan_play_normalises_separators_and_trailing_slashes() {
    let cmd = WinPlatform.plan_play(&play("C:/Games/Diablo II Resurrected/", "C:/Games/Diablo II Resurrected/", false)).unwrap();
    assert_eq!(cmd.program, PathBuf::from(r"C:\Games\Diablo II Resurrected\client\d2r-client.exe"));
    assert_eq!(cmd.args[9], D2R);
}

#[test]
fn plan_play_rejects_empty_nul_line_break_and_flag_like_paths() {
    assert!(launch_err(WinPlatform.plan_play(&play("", D2R, false))).contains("install dir is empty"));
    assert!(launch_err(WinPlatform.plan_play(&play(INSTALL, "", false))).contains("D2R dir is empty"));
    assert!(launch_err(WinPlatform.plan_play(&play(INSTALL, "C:\\Games\\a\0b", false))).contains("NUL"));
    assert!(launch_err(WinPlatform.plan_play(&play("C:\\Games\\a\nb", D2R, false))).contains("NUL or line break"));
    assert!(launch_err(WinPlatform.plan_play(&play("-Games", D2R, false))).contains("command-line flag"));
    for flag in ["--d2r", "-x", "realm", "serve-control", "--mods-dir"] {
        assert!(launch_err(WinPlatform.plan_play(&play(INSTALL, flag, false))).contains("command-line flag"), "{flag}");
    }
}

#[test]
fn plan_play_ignores_optional_linux_auth_fields() {
    let base = WinPlatform.plan_play(&play(INSTALL, D2R, false)).unwrap();
    let mut with_auth = play(INSTALL, D2R, false);
    with_auth.cookie_path = Some(PathBuf::from(r"C:\Users\User\AppData\Local\Blizzard Entertainment\ClientSdk\cookie.bin"));
    with_auth.machine_guid = Some("00112233-4455-6677-8899-aabbccddeeff".to_string());
    with_auth.volume_serial = Some("1234ABCD".to_string());
    let planned = WinPlatform.plan_play(&with_auth).unwrap();
    assert_eq!(planned, base);
}

#[test]
fn plan_play_never_touches_the_game_folder_or_injects() {
    let cmd = WinPlatform.plan_play(&play(INSTALL, D2R, true)).unwrap();
    let all = format!("{:?} {:?}", cmd.program, cmd.args).to_ascii_lowercase();
    for banned in ["openloader", ".dll", "inject", "d2r.exe"] {
        assert!(!all.contains(banned), "{banned} in {all}");
    }
}

// ---------------------------------------------------------------- plan_verify_data

#[test]
fn plan_verify_data_golden() {
    let cmd = WinPlatform.plan_verify_data(&verify(INSTALL, D2R, false)).unwrap();
    assert_eq!(cmd.program, PathBuf::from(r"C:\Games\Diablo II Resurrected\client\d2-server.exe"));
    assert_eq!(cmd.cwd, PathBuf::from(r"C:\Games\Diablo II Resurrected\client"));
    assert_eq!(
        cmd.args,
        strings(&[
            "--mods-dir",
            r"C:\Games\Diablo II Resurrected\client\mods",
            "serve-control",
            "--data-dir",
            D2R,
            "--data",
            "d2r",
            "--d2r",
        ])
    );
    assert_eq!(cmd.env_set, vec![("D2R_GAME".to_string(), D2R.to_string())]);
    assert_eq!(cmd.env_remove, SCRUB_ENV.iter().map(|n| n.to_string()).collect::<Vec<_>>());
}

#[test]
fn plan_verify_data_shared_stash_is_last() {
    let cmd = WinPlatform.plan_verify_data(&verify(INSTALL, D2R, true)).unwrap();
    assert_eq!(cmd.args.last().map(String::as_str), Some("--shared-stash"));
    assert_eq!(cmd.args.len(), 9);
}

#[test]
fn plan_verify_data_rejects_bad_paths() {
    assert!(launch_err(WinPlatform.plan_verify_data(&verify("", D2R, false))).contains("install dir is empty"));
    assert!(launch_err(WinPlatform.plan_verify_data(&verify(INSTALL, "--data", false))).contains("command-line flag"));
    assert!(launch_err(WinPlatform.plan_verify_data(&verify(INSTALL, "", false))).contains("D2R dir is empty"));
}

// ---------------------------------------------------------------- process path matching

fn dirs(junction_target: Option<&str>) -> GameDirs {
    GameDirs {
        client_dir: client_dir_of(Path::new(INSTALL)),
        junction: Some(Junction {
            app_dir: r"C:\Users\User\AppData\Local\d2r-client\app".to_string(),
            target: junction_target.map(str::to_string),
        }),
    }
}

#[test]
fn normalize_handles_case_separators_dots_and_prefixes() {
    assert_eq!(normalize_win_path(r"C:\Games\D2R\"), r"c:\games\d2r");
    assert_eq!(normalize_win_path("C:/Games//D2R/./client/../client"), r"c:\games\d2r\client");
    assert_eq!(normalize_win_path(r"\\?\C:\Games\D2R"), r"c:\games\d2r");
    assert_eq!(normalize_win_path(r"\\?\UNC\Server\Share\D2R"), r"\\server\share\d2r");
}

#[test]
fn under_matches_whole_components_only() {
    assert!(path_is_under(r"C:\Games\D2R\client\d2r-client.exe", r"c:/games/d2r/client"));
    assert!(path_is_under(r"C:\Games\D2R\client", r"C:\Games\D2R\client\"));
    assert!(!path_is_under(r"C:\Games\D2R\client2\d2r-client.exe", r"C:\Games\D2R\client"));
    assert!(!path_is_under(r"C:\Games\D2R\clientele", r"C:\Games\D2R\client"));
    assert!(!path_is_under(r"C:\Games\D2R\client\..\evil.exe", r"C:\Games\D2R\client"));
    assert!(!path_is_under(r"C:\anything", ""));
}

#[test]
fn only_the_client_and_server_exes_count() {
    assert!(is_game_exe(r"C:\x\D2R-Client.EXE"));
    assert!(is_game_exe("D2-SERVER.exe"));
    assert!(!is_game_exe(r"C:\Games\Diablo II Resurrected\D2R.exe"));
    assert!(!is_game_exe(r"C:\x\d2r-client.exe.bak"));
    assert!(!is_game_exe(r"C:\x\my-d2r-client.exe"));
    assert!(!is_game_exe(""));
}

#[test]
fn client_and_server_under_the_install_client_folder_match() {
    let d = dirs(None);
    assert!(image_belongs_to_game(r"C:\Games\Diablo II Resurrected\client\d2r-client.exe", &d));
    assert!(image_belongs_to_game(r"c:/games/diablo ii resurrected/CLIENT/D2-Server.exe", &d));
    assert!(image_belongs_to_game(r"\\?\C:\Games\Diablo II Resurrected\client\d2r-client.exe", &d));
}

#[test]
fn other_executables_and_other_folders_do_not_match() {
    let d = dirs(None);
    assert!(!image_belongs_to_game(r"C:\Games\Diablo II Resurrected\client\other.exe", &d));
    assert!(!image_belongs_to_game(r"C:\Games\Diablo II Resurrected\D2R.exe", &d));
    assert!(!image_belongs_to_game(r"C:\Games\Other Install\client\d2r-client.exe", &d));
    assert!(!image_belongs_to_game(r"C:\Games\Diablo II Resurrected\client2\d2r-client.exe", &d));
}

#[test]
fn junction_image_matches_only_when_it_resolves_into_this_install() {
    let image = r"C:\Users\User\AppData\Local\d2r-client\app\d2r-client.exe";
    assert!(image_belongs_to_game(image, &dirs(Some(r"C:\Games\Diablo II Resurrected\client"))));
    assert!(image_belongs_to_game(image, &dirs(Some(r"\\?\c:\games\diablo ii resurrected\CLIENT\"))));
    assert!(!image_belongs_to_game(image, &dirs(Some(r"D:\Other Install\client"))));
    assert!(!image_belongs_to_game(image, &dirs(Some(r"C:\Games\Diablo II Resurrected"))));
    assert!(!image_belongs_to_game(image, &dirs(None)));
}

#[test]
fn no_junction_means_only_the_client_folder_counts() {
    let d = GameDirs { client_dir: client_dir_of(Path::new(INSTALL)), junction: None };
    assert!(!image_belongs_to_game(r"C:\Users\User\AppData\Local\d2r-client\app\d2r-client.exe", &d));
    assert!(image_belongs_to_game(r"C:\Games\Diablo II Resurrected\client\d2r-client.exe", &d));
}

#[test]
fn client_dir_of_normalises_separators() {
    assert_eq!(client_dir_of(Path::new("C:/Games/D2R/")), r"C:\Games\D2R\client");
    assert_eq!(client_dir_of(Path::new(r"C:\Games\D2R")), r"C:\Games\D2R\client");
}

#[test]
fn managed_node_image_is_isolated_from_game_running() {
    assert_eq!(MANAGED_NODE_DIR_SEGMENT, "node");
    let d = dirs(None);
    let data_node = r"C:\Users\User\AppData\Local\example-mod-launcher\node\d2-server.exe";
    let env_node = r"%LOCALAPPDATA%\example-mod-launcher\node\d2-server.exe";
    let nested_node = r"C:\Games\Diablo II Resurrected\client\node\d2-server.exe";
    let forward_node = "C:/Games/Diablo II Resurrected/client/NODE/D2-SERVER.EXE";
    for image in [data_node, env_node, nested_node, forward_node] {
        assert!(is_managed_node_image(image), "{image}");
        assert!(!image_belongs_to_game(image, &d), "{image}");
    }
    let client = r"C:\Games\Diablo II Resurrected\client\d2r-client.exe";
    let offline_server = r"C:\Games\Diablo II Resurrected\client\d2-server.exe";
    assert!(!is_managed_node_image(client));
    assert!(!is_managed_node_image(offline_server));
    assert!(!is_managed_node_image(r"C:\Games\Diablo II Resurrected\client\node\..\d2-server.exe"));
    assert!(image_belongs_to_game(client, &d));
    assert!(image_belongs_to_game(offline_server, &d));
}

#[test]
fn linux_cmdline_ignores_managed_node_even_when_pointing_at_install_mods() {
    let install = Path::new("/install");
    let nul = |args: &[&str]| -> Vec<u8> { args.iter().flat_map(|a| a.bytes().chain([0])).collect() };

    let staged_node = nul(&[
        "/home/user/.local/share/example-mod-launcher/node/d2-server",
        "--mods-dir",
        "/install/client/mods",
        "serve-realm",
        "--link-bundle",
        "/tmp/x.bundle",
    ]);
    assert!(is_managed_node_cmdline(&staged_node));
    assert!(!cmdline_matches_install(&staged_node, install));

    let single_line_node = b"/home/user/.local/share/launcher/node/d2-server --mods-dir /install/client/mods serve-realm --link-bundle /tmp/x.bundle";
    assert!(is_managed_node_cmdline(single_line_node));
    assert!(!cmdline_matches_install(single_line_node, install));

    let wine_node = nul(&[
        "/usr/bin/wine",
        r"Z:\home\user\.local\share\launcher\node\d2-server.exe",
        "--mods-dir",
        r"Z:\install\client\mods",
    ]);
    assert!(is_managed_node_cmdline(&wine_node));
    assert!(!cmdline_matches_install(&wine_node, install));

    let install_linked_node = nul(&[
        "/install/client/d2-server",
        "--mods-dir",
        "/install/client/mods",
        "serve-realm",
        "--link-bundle",
        "/tmp/x.bundle",
    ]);
    assert!(is_managed_node_cmdline(&install_linked_node));
    assert!(!cmdline_matches_install(&install_linked_node, install));

    let install_linked_eq = nul(&[
        "/install/client/d2-server",
        "--mods-dir",
        "/install/client/mods",
        "serve-realm",
        "--link-bundle=/tmp/x.bundle",
    ]);
    assert!(is_managed_node_cmdline(&install_linked_eq));
    assert!(!cmdline_matches_install(&install_linked_eq, install));

    let normal_client = nul(&[
        "/install/client/d2r-client",
        "--d2r",
        "--mods-dir",
        "/install/client/mods",
        "realm",
        "--server-exe",
        "/install/client/d2-server",
    ]);
    assert!(!is_managed_node_cmdline(&normal_client));
    assert!(cmdline_matches_install(&normal_client, install));

    let offline_server = nul(&["/install/client/d2-server", "--mods-dir", "/install/client/mods", "serve-control"]);
    assert!(!is_managed_node_cmdline(&offline_server));
    assert!(cmdline_matches_install(&offline_server, install));
}

// ---------------------------------------------------------------- detection candidates and helpers

#[test]
fn uninstall_entries_match_the_display_name_and_trim_the_location() {
    let loc = |name: &str, dir: &str| uninstall_install_location(name, dir);
    assert_eq!(loc("Diablo II Resurrected", r"C:\Games\D2R\"), Some(PathBuf::from(r"C:\Games\D2R")));
    assert_eq!(loc(" diablo ii resurrected ", r#""D:\Blizzard\D2R""#), Some(PathBuf::from(r"D:\Blizzard\D2R")));
    assert_eq!(loc("Diablo II Resurrected", ""), None);
    assert_eq!(loc("Diablo II Resurrected", "  \\ "), None);
    assert_eq!(loc("Diablo II", r"C:\Games\D2"), None);
    assert_eq!(loc("Diablo III", r"C:\Games\D3"), None);
}

#[test]
fn uninstall_entries_accept_the_colon_spelling() {
    let loc = |name: &str, dir: &str| uninstall_install_location(name, dir);
    assert_eq!(loc("Diablo II: Resurrected", r"C:\Games\D2R"), Some(PathBuf::from(r"C:\Games\D2R")));
    assert_eq!(loc("  DIABLO II: RESURRECTED ", r#" "D:\Blizzard\D2R\" "#), Some(PathBuf::from(r"D:\Blizzard\D2R")));
    assert_eq!(loc("Diablo II: Resurrected", "  "), None);
    assert_eq!(loc("Diablo II: Resurrected Beta", r"C:\Games\D2R"), None);
}

fn lossy(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

#[test]
fn bnet_config_default_install_path_gets_the_game_folder_appended() {
    let json = r#"{"Client":{"Install":{"DefaultInstallPath":"D:\\Games\\Battle.net\\","Other":1}},"Games":{"d3":{}}}"#;
    assert_eq!(lossy(&parse_bnet_config_install_dirs(json)), [r"D:\Games\Battle.net\Diablo II Resurrected"]);
}

#[test]
fn bnet_config_reads_the_osi_install_path_and_a_top_level_default() {
    let json = r#"{"DefaultInstallPath":"E:\\Blizzard","Games":{"osi":{"InstallPath":"F:\\Games\\D2R\\"}}}"#;
    assert_eq!(
        lossy(&parse_bnet_config_install_dirs(json)),
        [r"E:\Blizzard\Diablo II Resurrected", r"F:\Games\D2R"]
    );
}

#[test]
fn bnet_config_path_that_already_names_the_game_is_not_doubled_and_duplicates_collapse() {
    let json = r#"{"DefaultInstallPath":"\"D:\\Games\\diablo ii: resurrected\"","Client":{"Install":{"DefaultInstallPath":"D:\\Games\\Diablo II: Resurrected"}},"Games":{"osi":{"InstallPath":"D:\\Games\\Diablo II: Resurrected\\"}}}"#;
    let found = lossy(&parse_bnet_config_install_dirs(json));
    assert_eq!(found, [r"D:\Games\Diablo II: Resurrected"]);
    let same = r#"{"Client":{"Install":{"DefaultInstallPath":"D:\\Games"}},"DefaultInstallPath":"d:/games"}"#;
    assert_eq!(parse_bnet_config_install_dirs(same).len(), 1);
}

#[test]
fn bnet_config_bad_input_gives_nothing() {
    for json in ["", "not json", "{", "{}", r#"{"Client":{}}"#, r#"{"Client":{"Install":{"DefaultInstallPath":""}}}"#,
        r#"{"Client":{"Install":{"DefaultInstallPath":7}},"Games":{"osi":{"InstallPath":"  "}}}"#, "[1,2]"]
    {
        assert!(parse_bnet_config_install_dirs(json).is_empty(), "{json}");
    }
}

#[test]
fn bnet_config_rejects_unsafe_paths_and_preserves_drive_roots() {
    for json in [
        r#"{"Client":{"Install":{"DefaultInstallPath":"relative\\games"}}}"#,
        r#"{"Client":{"Install":{"DefaultInstallPath":"C:Games"}}}"#,
        r#"{"Client":{"Install":{"DefaultInstallPath":"\\Games"}}}"#,
        r#"{"Client":{"Install":{"DefaultInstallPath":"\\\\nas\\share\\Games"}}}"#,
        r#"{"Client":{"Install":{"DefaultInstallPath":"D:\\Games\\..\\Other"}}}"#,
        r#"{"Games":{"osi":{"InstallPath":"\\\\server\\share\\D2R"}}}"#,
        r#"{"Games":{"osi":{"InstallPath":"D:\\Games\\..\\D2R"}}}"#,
        r#"{"Games":{"osi":{"InstallPath":"D:relative"}}}"#,
    ] {
        assert!(parse_bnet_config_install_dirs(json).is_empty(), "{json}");
    }
    let root = r#"{"Client":{"Install":{"DefaultInstallPath":"D:\\"}},"Games":{"osi":{"InstallPath":"E:\\"}}}"#;
    assert_eq!(lossy(&parse_bnet_config_install_dirs(root)), [r"D:\Diablo II Resurrected", r"E:\"]);
}

#[test]
fn fixed_drive_filter_only_allows_listed_local_drive_paths() {
    let drives = ['C', 'd'];
    assert!(is_on_fixed_drive(Path::new(r"C:\Program Files\D2R"), &drives));
    assert!(is_on_fixed_drive(Path::new(r"d:/Games/D2R"), &drives));
    assert!(is_on_fixed_drive(Path::new(r"\\?\D:\Games\D2R"), &drives));
    assert!(!is_on_fixed_drive(Path::new(r"Z:\Network\D2R"), &drives));
    assert!(!is_on_fixed_drive(Path::new(r"\\nas\share\D2R"), &drives));
    assert!(!is_on_fixed_drive(Path::new(r"C:relative"), &drives));
    assert!(!is_on_fixed_drive(Path::new(r"relative\D2R"), &drives));
    assert!(!is_on_fixed_drive(Path::new(r"C:\Games"), &[]));
}

#[test]
fn steam_root_filter_skips_disallowed_libraries_before_probing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("steam_root");
    let lib_ok = dir.path().join("lib_ok");
    let lib_skip = dir.path().join("lib_skip");
    std::fs::create_dir_all(root.join("steamapps")).unwrap();
    for lib in [&lib_ok, &lib_skip] {
        std::fs::create_dir_all(lib.join("steamapps/common/Diablo II Resurrected")).unwrap();
        std::fs::write(
            lib.join("steamapps/appmanifest_2536520.acf"),
            "\"AppState\" { \"name\" \"Diablo II: Resurrected\" \"installdir\" \"Diablo II Resurrected\" }",
        )
        .unwrap();
    }
    let vdf_path = |p: &Path| p.display().to_string().replace('\\', r"\\");
    std::fs::write(
        root.join("steamapps/libraryfolders.vdf"),
        format!(
            "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} }}",
            vdf_path(&lib_ok),
            vdf_path(&lib_skip)
        ),
    )
    .unwrap();
    let found = launcher_core::steam::find_d2r_in_steam_root_filtered(&root, |p| p != lib_skip);
    assert_eq!(found, vec![lib_ok.join("steamapps/common/Diablo II Resurrected")]);
    assert!(launcher_core::steam::find_d2r_in_steam_root_filtered(&root, |_| false).is_empty());
}

#[test]
fn drive_candidates_cover_each_drive_in_order_and_uppercase() {
    let found = lossy(&drive_candidate_dirs(&['d', 'C', 'D', '1']));
    assert_eq!(
        found,
        [
            r"D:\Program Files (x86)\Diablo II Resurrected",
            r"D:\Program Files\Diablo II Resurrected",
            r"D:\Games\Diablo II Resurrected",
            r"D:\Battle.net\Diablo II Resurrected",
            r"D:\Blizzard\Diablo II Resurrected",
            r"D:\Diablo II Resurrected",
            r"C:\Program Files (x86)\Diablo II Resurrected",
            r"C:\Program Files\Diablo II Resurrected",
            r"C:\Games\Diablo II Resurrected",
            r"C:\Battle.net\Diablo II Resurrected",
            r"C:\Blizzard\Diablo II Resurrected",
            r"C:\Diablo II Resurrected",
        ]
    );
    assert!(drive_candidate_dirs(&[]).is_empty());
}

#[test]
fn drive_steam_roots_list_the_common_steam_folders() {
    assert_eq!(
        lossy(&drive_steam_roots(&['e'])),
        [
            r"E:\Program Files (x86)\Steam",
            r"E:\Steam",
            r"E:\SteamLibrary",
            r"E:\Games\Steam",
            r"E:\Games\SteamLibrary",
        ]
    );
    assert!(drive_steam_roots(&[]).is_empty());
}

#[test]
fn extended_candidates_are_registry_bnet_steam_then_defaults_without_duplicates() {
    let roots = candidate_roots_with_extras(
        vec![PathBuf::from(r"D:\R")],
        vec![PathBuf::from(r"E:\B"), PathBuf::from(r"d:\r\")],
        vec![PathBuf::from(r"F:\S"), PathBuf::from("E:/B")],
        &['C', 'D'],
    );
    let flat: Vec<(String, &str)> = roots.iter().map(|(p, s)| (p.to_string_lossy().into_owned(), *s)).collect();
    assert_eq!(flat[0], (r"D:\R".to_string(), "registry"));
    assert_eq!(flat[1], (r"E:\B".to_string(), "battle.net"));
    assert_eq!(flat[2], (r"F:\S".to_string(), "steam"));
    assert_eq!(flat[3], (r"C:\Program Files (x86)\Diablo II Resurrected".to_string(), "default"));
    assert_eq!(flat[4], (r"C:\Program Files\Diablo II Resurrected".to_string(), "default"));
    assert_eq!(flat[5], (r"C:\Games\Diablo II Resurrected".to_string(), "default"));
    let mut keys: Vec<String> = flat.iter().map(|(p, _)| normalize_win_path(p)).collect();
    let total = keys.len();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), total, "{flat:?}");
    assert_eq!(total, 3 + 2 + 4 + 6, "the two built-in defaults are not repeated by the C: drive list");
}

#[test]
fn extended_candidates_without_extras_equal_the_plain_list() {
    let plain = candidate_roots(vec![PathBuf::from(r"D:\R")], vec![PathBuf::from(r"E:\S")]);
    assert_eq!(candidate_roots_with_extras(vec![PathBuf::from(r"D:\R")], vec![], vec![PathBuf::from(r"E:\S")], &[]), plain);
}

#[test]
fn candidates_are_registry_then_steam_then_defaults() {
    let roots = candidate_roots(vec![PathBuf::from(r"D:\R")], vec![PathBuf::from(r"E:\S")]);
    let flat: Vec<(String, &str)> = roots.iter().map(|(p, s)| (p.to_string_lossy().into_owned(), *s)).collect();
    assert_eq!(
        flat,
        vec![
            (r"D:\R".to_string(), "registry"),
            (r"E:\S".to_string(), "steam"),
            (r"C:\Program Files (x86)\Diablo II Resurrected".to_string(), "default"),
            (r"C:\Program Files\Diablo II Resurrected".to_string(), "default"),
        ]
    );
}

#[test]
fn account_ts_strings_parse_to_positive_seconds() {
    assert_eq!(parse_account_ts_string("1700000000"), Some(1_700_000_000));
    assert_eq!(parse_account_ts_string(" \"1700000000\" "), Some(1_700_000_000));
    assert_eq!(parse_account_ts_string("0"), None);
    assert_eq!(parse_account_ts_string("-5"), None);
    assert_eq!(parse_account_ts_string("soon"), None);
    assert_eq!(parse_account_ts_string(""), None);
}

#[test]
fn only_http_links_reach_the_shell() {
    assert!(validate_open_url("https://example.org/page?x=1").is_ok());
    assert!(validate_open_url("HTTP://example.org").is_ok());
    for bad in ["file:///C:/Windows/System32/calc.exe", "calc.exe", "ftp://example.org", "javascript:alert(1)", "https://a b", "https://a\nb", ""] {
        assert!(matches!(validate_open_url(bad), Err(Error::InvalidArgs(_))), "{bad}");
    }
}

#[test]
fn open_folder_refuses_a_missing_folder() {
    let dir = tempfile::tempdir().unwrap();
    let err = platform_win::open_folder(&dir.path().join("missing")).unwrap_err();
    assert!(matches!(err, Error::InvalidArgs(_)), "{err:?}");
}

#[cfg(not(windows))]
#[test]
fn windows_only_calls_are_clean_shims_off_windows() {
    platform_win::attach_parent_console();
    assert_eq!(platform_win::account_ts(), None);
    assert!(!platform_win::game_process_running(Path::new(INSTALL)));
    assert!(matches!(platform_win::open_url("https://example.org"), Err(Error::Unsupported(_))));
    assert!(matches!(platform_win::open_url("calc.exe"), Err(Error::InvalidArgs(_))));
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(platform_win::open_folder(dir.path()), Err(Error::Unsupported(_))));
    let cmd = WinPlatform.plan_play(&play(INSTALL, D2R, false)).unwrap();
    assert!(matches!(WinPlatform.spawn(&cmd, &dir.path().join("x.log")), Err(Error::Unsupported(_))));
    assert!(WinPlatform.sign_in_info(&play(INSTALL, D2R, false)).is_some());
}
