//! The online realm handoff on the Windows, native Linux and Wine planners; the offline commands stay as they were.

use std::path::PathBuf;

use launcher_core::brand::BrandRealm;
use launcher_core::launch::SCRUB_ENV;
use launcher_core::platform::Platform;
use launcher_core::play_win::WinPlatform;
use launcher_core::types::{LaunchConfig, PlayRequest};
use serde_json::{json, Value};

const PIN: &str = "3333333333333333333333333333333333333333333333333333333333333333";

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

fn realm(edit: impl FnOnce(&mut Value)) -> BrandRealm {
    let mut value = json!({
        "name": "Example Realm",
        "host": "realm.example.invalid",
        "port": 6112,
        "quicOnly": true,
        "caCert": "client/realm/realm-ca.pem",
        "spkiPins": [PIN],
    });
    edit(&mut value);
    serde_json::from_value(value).unwrap()
}

fn expected_scrub() -> Vec<String> {
    let mut names: Vec<String> = SCRUB_ENV.iter().map(ToString::to_string).collect();
    names.extend(strings(&[
        "D2R_REALM_TRANSPORT",
        "D2R_REALM_CA_CERT",
        "D2R_REALM_PASSWORD",
        "D2R_REALM_GAME_PASSWORD",
        "D2R_REALM_SPKI_PINS",
        "D2R_REALM_PRESET",
    ]));
    names
}

// ---------------------------------------------------------------- Windows

const INSTALL: &str = r"C:\Games\Diablo II Resurrected";
const DATA: &str = r"C:\Users\User\AppData\Local\Launcher";
const WIN_CA_COPY: &str = r"C:\Users\User\AppData\Local\Launcher\realm\realm-ca-0123456789abcdef.pem";
const CA_BYTES: &[u8] = b"example root";
const WIN_PRESET: &str = r"C:\Users\User\AppData\Local\Launcher\realm\realm.json";

fn win_request(install: &str, shared_stash: bool, realm: Option<BrandRealm>) -> PlayRequest {
    let realm_ca = realm.as_ref().and_then(|r| r.ca_cert.as_ref()).map(|_| PathBuf::from(WIN_CA_COPY));
    PlayRequest {
        install_dir: PathBuf::from(install),
        d2r_dir: PathBuf::from(INSTALL),
        data_dir: PathBuf::from(DATA),
        launch: LaunchConfig { shared_stash, ..LaunchConfig::default() },
        prefix: None,
        runner: None,
        cookie_path: None,
        machine_guid: None,
        volume_serial: None,
        realm,
        realm_ca,
        realm_preset: None,
        dry_run: false,
    }
}

#[test]
fn windows_online_quic_golden() {
    let cmd = WinPlatform.plan_play(&win_request(INSTALL, true, Some(realm(|_| {})))).unwrap();
    assert_eq!(cmd.program, PathBuf::from(r"C:\Games\Diablo II Resurrected\client\d2r-client.exe"));
    assert_eq!(cmd.cwd, PathBuf::from(r"C:\Games\Diablo II Resurrected\client"));
    assert_eq!(
        cmd.args,
        strings(&[
            "--rust-gateway",
            "--d2r",
            "--shared-stash",
            "--quic-only",
            "--realm-ca-cert",
            WIN_CA_COPY,
            "--realm-spki-pin",
            PIN,
            "--mods-dir",
            r"C:\Games\Diablo II Resurrected\client\mods",
            "realm",
            "--server",
            "realm.example.invalid:6112",
        ])
    );
    assert_eq!(cmd.env_set, vec![("D2R_GAME".to_string(), INSTALL.to_string())]);
    assert_eq!(cmd.env_remove, expected_scrub());
}

#[test]
fn windows_online_tcp_has_no_trust_flags_and_normalizes_a_forward_slash_install() {
    let tcp = realm(|v| {
        let map = v.as_object_mut().unwrap();
        for key in ["quicOnly", "caCert", "spkiPins", "port"] {
            map.remove(key);
        }
    });
    let cmd = WinPlatform.plan_play(&win_request("C:/Games/Diablo II Resurrected/", false, Some(tcp))).unwrap();
    assert_eq!(
        cmd.args,
        strings(&[
            "--rust-gateway",
            "--d2r",
            "--mods-dir",
            r"C:\Games\Diablo II Resurrected\client\mods",
            "realm",
            "--server",
            "realm.example.invalid",
        ])
    );
}

#[test]
fn windows_online_ca_is_the_launcher_private_copy_not_the_install_file() {
    let nested = realm(|v| v["caCert"] = "certs/sub/realm.crt".into());
    let cmd = WinPlatform.plan_play(&win_request(INSTALL, false, Some(nested))).unwrap();
    let at = cmd.args.iter().position(|a| a == "--realm-ca-cert").unwrap();
    assert_eq!(cmd.args[at + 1], WIN_CA_COPY);
    assert!(cmd.args.iter().all(|a| !a.contains("certs")), "{:?}", cmd.args);
}

#[test]
fn windows_online_without_a_staged_ca_copy_is_refused() {
    let mut req = win_request(INSTALL, false, Some(realm(|_| {})));
    req.realm_ca = None;
    assert!(matches!(WinPlatform.plan_play(&req), Err(launcher_core::error::Error::Launch(m)) if m.contains("realm CA copy")));
}

#[test]
fn windows_without_a_realm_is_the_unchanged_offline_command() {
    let cmd = WinPlatform.plan_play(&win_request(INSTALL, true, None)).unwrap();
    assert_eq!(
        cmd.args,
        strings(&[
            "--d2r",
            "--shared-stash",
            "--mods-dir",
            r"C:\Games\Diablo II Resurrected\client\mods",
            "realm",
            "--server-exe",
            r"C:\Games\Diablo II Resurrected\client\d2-server.exe",
            "--server-data",
            "d2r",
            "--server-data-dir",
            r"C:\Games\Diablo II Resurrected",
        ])
    );
    assert_eq!(cmd.env_remove, SCRUB_ENV.iter().map(ToString::to_string).collect::<Vec<_>>());
}

/// An offline request that hands the brand's realm to the client as its preset.
fn win_preset_request(realm: BrandRealm) -> PlayRequest {
    let mut req = win_request(INSTALL, true, Some(realm.clone()));
    req.realm = None;
    req.realm_preset = Some(realm);
    req
}

#[test]
fn windows_offline_with_a_realm_preset_adds_one_flag_before_mods_dir_and_a_windows_form_file() {
    let req = win_preset_request(realm(|_| {}));
    let cmd = WinPlatform.plan_play(&req).unwrap();
    assert_eq!(
        cmd.args,
        strings(&[
            "--d2r",
            "--shared-stash",
            "--realm-preset",
            WIN_PRESET,
            "--mods-dir",
            r"C:\Games\Diablo II Resurrected\client\mods",
            "realm",
            "--server-exe",
            r"C:\Games\Diablo II Resurrected\client\d2-server.exe",
            "--server-data",
            "d2r",
            "--server-data-dir",
            r"C:\Games\Diablo II Resurrected",
        ])
    );
    assert_eq!(cmd.env_remove, expected_scrub(), "a branded offline start scrubs the realm variables too");
    let plan = WinPlatform.plan_realm_preset(&req).unwrap().unwrap();
    assert_eq!(plan.arg, WIN_PRESET);
    assert_eq!(plan.file, PathBuf::from(DATA).join("realm").join("realm.json"));
    let written: BrandRealm = serde_json::from_slice(&plan.json).unwrap();
    assert_eq!(written, BrandRealm { ca_cert: Some(WIN_CA_COPY.to_string()), ..realm(|_| {}) });
}

#[test]
fn windows_offline_tcp_preset_has_no_ca_and_an_online_request_carries_no_preset() {
    let tcp = realm(|v| {
        let map = v.as_object_mut().unwrap();
        for key in ["quicOnly", "caCert", "spkiPins"] {
            map.remove(key);
        }
    });
    let req = win_preset_request(tcp.clone());
    let plan = WinPlatform.plan_realm_preset(&req).unwrap().unwrap();
    assert_eq!(serde_json::from_slice::<BrandRealm>(&plan.json).unwrap(), tcp);
    let json: Value = serde_json::from_slice(&plan.json).unwrap();
    assert!(json.get("caCert").is_none() && json.get("spkiPins").is_none(), "{json}");

    let mut online = win_request(INSTALL, true, Some(realm(|_| {})));
    online.realm_preset = Some(realm(|_| {}));
    assert!(WinPlatform.plan_realm_preset(&online).unwrap().is_none());
    let cmd = WinPlatform.plan_play(&online).unwrap();
    assert!(!cmd.args.iter().any(|a| a == "--realm-preset"), "{:?}", cmd.args);
    assert_eq!(cmd.env_remove, expected_scrub());
}

#[test]
fn windows_offline_without_a_preset_has_no_preset_file() {
    let req = win_request(INSTALL, true, None);
    assert!(WinPlatform.plan_realm_preset(&req).unwrap().is_none());
}

#[test]
fn the_preset_flag_and_variables_are_reserved_and_scrubbed() {
    use launcher_core::launch::{validate, ClientPaths, REALM_SCRUB_ENV};
    let paths = |mods_dir: &str| ClientPaths {
        client_exe: "/c/d2r-client".into(),
        server_exe: "/c/d2-server".into(),
        mods_dir: mods_dir.into(),
        d2r_dir: "/d2r".into(),
    };
    assert!(validate(&paths("/c/mods")).is_ok());
    assert!(matches!(validate(&paths("--realm-preset")), Err(launcher_core::error::Error::Launch(m)) if m.contains("command-line flag")));
    for name in ["D2R_REALM_SPKI_PINS", "D2R_REALM_PRESET"] {
        assert!(REALM_SCRUB_ENV.contains(&name), "{name}");
    }
    assert_eq!(REALM_SCRUB_ENV.len(), 6);
}

// ---------------------------------------------------------------- Linux

#[cfg(unix)]
mod linux {
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::{Path, PathBuf};

    use launcher_core::error::Error;
    use launcher_core::launch::{realm_ca_copy_path, SCRUB_ENV};
    use launcher_core::play_linux::plan_play_in;
    use launcher_core::types::{LaunchConfig, PlayRequest, Runner, RunnerKind};
    use launcher_core::wine::HostEnv;

    use super::{expected_scrub, realm, strings, CA_BYTES, PIN};

    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }

    fn make_executable(path: &Path) {
        touch(path);
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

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

    fn host(home: &Path) -> HostEnv {
        HostEnv { home: Some(home.to_path_buf()), path_dirs: vec![home.join("bin")], vars: BTreeMap::new() }
    }

    fn request(install: &Path, d2r: &Path, prefix: &Path, realm: Option<launcher_core::brand::BrandRealm>) -> PlayRequest {
        let data_dir = install.join("data");
        let realm_ca = realm.as_ref().and_then(|r| r.ca_cert.as_ref()).map(|_| realm_ca_copy_path(&data_dir, CA_BYTES));
        PlayRequest {
            install_dir: install.to_path_buf(),
            d2r_dir: d2r.to_path_buf(),
            data_dir,
            launch: LaunchConfig { shared_stash: true, ..LaunchConfig::default() },
            prefix: Some(prefix.to_path_buf()),
            runner: Some(Runner {
                kind: RunnerKind::Wine,
                path: PathBuf::from("/usr/bin/wine"),
                name: "wine".to_string(),
                proton_path: None,
            }),
            cookie_path: Some(install.join("cookie.bin")),
            machine_guid: Some("00112233-4455-6677-8899-aabbccddeeff".to_string()),
            volume_serial: Some("1A2B3C4D".to_string()),
            realm,
            realm_ca,
            realm_preset: None,
            dry_run: true,
        }
    }

    struct Native {
        _tmp: tempfile::TempDir,
        install: PathBuf,
        d2r: PathBuf,
        prefix: PathBuf,
        env: HostEnv,
    }

    fn native() -> Native {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().join("pfx");
        make_prefix(&prefix);
        let d2r = tmp.path().join("d2r-standalone");
        make_d2r(&d2r);
        let install = tmp.path().join("install");
        make_executable(&install.join("client/d2r-client"));
        make_executable(&install.join("client/d2-server"));
        touch(&install.join("cookie.bin"));
        let env = host(tmp.path());
        Native { _tmp: tmp, install, d2r, prefix, env }
    }

    #[test]
    fn native_linux_online_quic_golden() {
        let n = native();
        let req = request(&n.install, &n.d2r, &n.prefix, Some(realm(|_| {})));
        let cmd = plan_play_in(&n.env, &req).unwrap();
        let client = n.install.join("client");
        assert_eq!(cmd.program, client.join("d2r-client"));
        assert_eq!(cmd.cwd, client);
        let expected = strings(&[
            "--rust-gateway",
            "--d2r",
            "--shared-stash",
            "--cookie-path",
            n.install.join("cookie.bin").to_str().unwrap(),
            "--machine-guid",
            "00112233-4455-6677-8899-aabbccddeeff",
            "--volume-serial",
            "1A2B3C4D",
            "--quic-only",
            "--realm-ca-cert",
            realm_ca_copy_path(&n.install.join("data"), CA_BYTES).to_str().unwrap(),
            "--realm-spki-pin",
            PIN,
            "--mods-dir",
            client.join("mods").to_str().unwrap(),
            "realm",
            "--server",
            "realm.example.invalid:6112",
        ]);
        assert_eq!(cmd.args, expected);
        assert_eq!(cmd.env_set, vec![("D2R_GAME".to_string(), n.d2r.to_str().unwrap().to_string())]);
        assert_eq!(cmd.env_remove, expected_scrub());
    }

    #[test]
    fn native_linux_without_a_realm_keeps_the_offline_command() {
        let n = native();
        let cmd = plan_play_in(&n.env, &request(&n.install, &n.d2r, &n.prefix, None)).unwrap();
        let client = n.install.join("client");
        assert_eq!(
            cmd.args,
            strings(&[
                "--d2r",
                "--shared-stash",
                "--cookie-path",
                n.install.join("cookie.bin").to_str().unwrap(),
                "--machine-guid",
                "00112233-4455-6677-8899-aabbccddeeff",
                "--volume-serial",
                "1A2B3C4D",
                "--mods-dir",
                client.join("mods").to_str().unwrap(),
                "realm",
                "--server-exe",
                client.join("d2-server").to_str().unwrap(),
                "--server-data",
                "d2r",
                "--server-data-dir",
                n.d2r.to_str().unwrap(),
            ])
        );
        assert_eq!(cmd.env_remove, SCRUB_ENV);
    }

    #[test]
    fn native_linux_online_without_quic_adds_no_trust_flags() {
        let n = native();
        let tcp = realm(|v| {
            let map = v.as_object_mut().unwrap();
            for key in ["quicOnly", "caCert", "spkiPins"] {
                map.remove(key);
            }
        });
        let cmd = plan_play_in(&n.env, &request(&n.install, &n.d2r, &n.prefix, Some(tcp))).unwrap();
        assert!(cmd.args.iter().all(|a| !a.starts_with("--realm-") && a != "--quic-only"), "{:?}", cmd.args);
        assert_eq!(cmd.args[cmd.args.len() - 2..], ["--server", "realm.example.invalid:6112"]);
    }

    #[test]
    fn native_linux_rejects_an_install_path_that_looks_like_a_flag() {
        let n = native();
        let mut req = request(&n.install, &n.d2r, &n.prefix, Some(realm(|_| {})));
        req.d2r_dir = PathBuf::from("--server");
        assert!(matches!(plan_play_in(&n.env, &req), Err(Error::Launch(_))));
    }

    #[test]
    fn wine_online_quic_golden_maps_the_ca_to_a_windows_path() {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().join("pfx");
        make_prefix(&prefix);
        let d2r = prefix.join("drive_c/Program Files (x86)/Diablo II Resurrected");
        make_d2r(&d2r);
        let install = tmp.path().join("data/install");
        fs::create_dir_all(install.join("client")).unwrap();
        let env = host(tmp.path());
        let windows = |unix: &Path| format!("Z:{}", unix.to_str().unwrap().replace('/', "\\"));
        let client = install.join("client");

        let req = request(&install, &d2r, &prefix, Some(realm(|_| {})));
        let cmd = plan_play_in(&env, &req).unwrap();
        assert_eq!(cmd.program, PathBuf::from("/usr/bin/wine"));
        assert_eq!(
            cmd.args,
            strings(&[
                client.join("d2r-client.exe").to_str().unwrap(),
                "--rust-gateway",
                "--d2r",
                "--shared-stash",
                "--quic-only",
                "--realm-ca-cert",
                &windows(&realm_ca_copy_path(&install.join("data"), CA_BYTES)),
                "--realm-spki-pin",
                PIN,
                "--mods-dir",
                &format!(r"{}\mods", windows(&client)),
                "realm",
                "--server",
                "realm.example.invalid:6112",
            ])
        );
        assert!(cmd.env_set.iter().any(|(k, v)| k == "WINEPREFIX" && v == prefix.to_str().unwrap()));
        assert!(cmd.env_set.iter().any(|(k, v)| k == "D2R_GAME" && v == r"C:\Program Files (x86)\Diablo II Resurrected"));
        assert_eq!(cmd.env_remove, expected_scrub());

        let offline = plan_play_in(&env, &request(&install, &d2r, &prefix, None)).unwrap();
        assert!(offline.args.contains(&"--server-exe".to_string()) && !offline.args.contains(&"--server".to_string()));
        assert_eq!(offline.env_remove, SCRUB_ENV);
    }

    #[test]
    fn wine_online_maps_a_ca_inside_drive_c_to_c() {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().join("pfx");
        make_prefix(&prefix);
        let d2r = prefix.join("drive_c/Program Files (x86)/Diablo II Resurrected");
        make_d2r(&d2r);
        let install = prefix.join("drive_c/Games/Example");
        fs::create_dir_all(install.join("client")).unwrap();
        let env = host(tmp.path());
        let req = request(&install, &d2r, &prefix, Some(realm(|v| v["caCert"] = "client/realm/realm-ca.pem".into())));
        let cmd = plan_play_in(&env, &req).unwrap();
        let at = cmd.args.iter().position(|a| a == "--realm-ca-cert").unwrap();
        let name = launcher_core::launch::realm_ca_copy_name(CA_BYTES);
        assert_eq!(cmd.args[at + 1], format!(r"C:\Games\Example\data\realm\{name}"));
    }

    fn preset_request(mut req: PlayRequest) -> PlayRequest {
        req.realm_preset = req.realm.take();
        req
    }

    #[test]
    fn native_linux_offline_preset_adds_one_flag_with_a_native_staged_path() {
        let n = native();
        let data = n.install.join("data");
        let req = preset_request(request(&n.install, &n.d2r, &n.prefix, Some(realm(|_| {}))));
        let cmd = plan_play_in(&n.env, &req).unwrap();
        let client = n.install.join("client");
        let preset_path = data.join("realm/realm.json");
        assert_eq!(
            cmd.args,
            strings(&[
                "--d2r",
                "--shared-stash",
                "--cookie-path",
                n.install.join("cookie.bin").to_str().unwrap(),
                "--machine-guid",
                "00112233-4455-6677-8899-aabbccddeeff",
                "--volume-serial",
                "1A2B3C4D",
                "--realm-preset",
                preset_path.to_str().unwrap(),
                "--mods-dir",
                client.join("mods").to_str().unwrap(),
                "realm",
                "--server-exe",
                client.join("d2-server").to_str().unwrap(),
                "--server-data",
                "d2r",
                "--server-data-dir",
                n.d2r.to_str().unwrap(),
            ])
        );
        assert_eq!(cmd.env_remove, expected_scrub(), "a branded offline start scrubs the realm variables too");
        let plan = launcher_core::play_linux::plan_realm_preset(&req).unwrap().unwrap();
        assert_eq!(plan.file, preset_path);
        let written: launcher_core::brand::BrandRealm = serde_json::from_slice(&plan.json).unwrap();
        assert_eq!(written.ca_cert.as_deref(), Some(realm_ca_copy_path(&data, CA_BYTES).to_str().unwrap()));
    }

    #[test]
    fn wine_offline_preset_uses_windows_paths_for_the_flag_and_the_ca() {
        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().join("pfx");
        make_prefix(&prefix);
        let d2r = prefix.join("drive_c/Program Files (x86)/Diablo II Resurrected");
        make_d2r(&d2r);
        let install = tmp.path().join("data/install");
        fs::create_dir_all(install.join("client")).unwrap();
        let env = host(tmp.path());
        let windows = |unix: &Path| format!("Z:{}", unix.to_str().unwrap().replace('/', "\\"));
        let data = install.join("data");

        let req = preset_request(request(&install, &d2r, &prefix, Some(realm(|_| {}))));
        let cmd = plan_play_in(&env, &req).unwrap();
        let at = cmd.args.iter().position(|a| a == "--realm-preset").unwrap();
        assert_eq!(cmd.args[at + 1], windows(&data.join("realm/realm.json")));
        assert_eq!(cmd.args[at + 2], "--mods-dir", "{:?}", cmd.args);
        assert_eq!(cmd.env_remove, expected_scrub(), "a branded offline start scrubs the realm variables too");

        let plan = launcher_core::play_linux::plan_realm_preset(&req).unwrap().unwrap();
        assert_eq!(plan.arg, windows(&data.join("realm/realm.json")));
        assert_eq!(plan.file, data.join("realm/realm.json"));
        let written: launcher_core::brand::BrandRealm = serde_json::from_slice(&plan.json).unwrap();
        assert_eq!(written.ca_cert, Some(windows(&realm_ca_copy_path(&data, CA_BYTES))));
    }

    #[test]
    fn linux_online_requests_and_requests_without_a_preset_plan_no_preset() {
        let n = native();
        let mut online = request(&n.install, &n.d2r, &n.prefix, Some(realm(|_| {})));
        online.realm_preset = online.realm.clone();
        assert!(launcher_core::play_linux::plan_realm_preset(&online).unwrap().is_none());
        assert!(!plan_play_in(&n.env, &online).unwrap().args.iter().any(|a| a == "--realm-preset"));
        let none = request(&n.install, &n.d2r, &n.prefix, None);
        assert!(launcher_core::play_linux::plan_realm_preset(&none).unwrap().is_none());
    }

    #[test]
    fn native_and_wine_online_without_a_staged_ca_copy_are_refused() {
        let n = native();
        let mut req = request(&n.install, &n.d2r, &n.prefix, Some(realm(|_| {})));
        req.realm_ca = None;
        assert!(matches!(plan_play_in(&n.env, &req), Err(Error::Launch(m)) if m.contains("realm CA copy")));

        let tmp = tempfile::tempdir().unwrap();
        let prefix = tmp.path().join("pfx");
        make_prefix(&prefix);
        let d2r = prefix.join("drive_c/D2R");
        make_d2r(&d2r);
        let install = tmp.path().join("install");
        fs::create_dir_all(install.join("client")).unwrap();
        let mut req = request(&install, &d2r, &prefix, Some(realm(|_| {})));
        req.realm_ca = None;
        assert!(matches!(plan_play_in(&host(tmp.path()), &req), Err(Error::Launch(m)) if m.contains("realm CA copy")));
    }
}
