use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::Parser;
use launcher_core::types::HostNodeSettings;
use node_host::cli::{
    parse_sha256_hex, should_attach_console, CliArgs, DEFAULT_PASSWORD_ENV,
};
use node_supervisor::{
    DiscoveryOverrides, EnrollmentMode, NodeConfig, DEFAULT_GAME_SLOTS, DEFAULT_LISTEN_PORT,
    DEFAULT_MAX_SEATS,
};

#[test]
fn parses_defaults_without_flags() {
    let cli = CliArgs::try_parse_from(["node-host"]).unwrap();
    assert!(!cli.headless);
    assert_eq!(cli.bundle, None);
    assert_eq!(cli.account, None);
    assert_eq!(cli.password_env, DEFAULT_PASSWORD_ENV);
    assert!(!cli.password_stdin);
    assert_eq!(cli.realm_host, None);
    assert_eq!(cli.realm_port, None);
    assert_eq!(cli.realm_ca, None);
    assert!(cli.realm_spki_pin.is_empty());
    assert_eq!(cli.cookie_path, None);
    assert_eq!(cli.region, None);
    assert_eq!(cli.label, None);
    assert_eq!(cli.port, None);
    assert_eq!(cli.max_seats, None);
    assert_eq!(cli.game_slots, None);
    assert_eq!(cli.d2r_dir, None);
    assert_eq!(cli.mods_dir, None);
    assert_eq!(cli.install_dir, None);
    assert_eq!(cli.data_dir, None);
    assert_eq!(cli.brand, None);
    assert!(cli.validate().is_ok());
}

#[test]
fn parses_community_auto_enroll_flags_and_defaults() {
    let cli_custom = CliArgs::try_parse_from([
        "node-host",
        "--headless",
        "--account",
        "myuser",
        "--password-env",
        "CUSTOM_PW_VAR",
    ])
    .unwrap();
    assert!(cli_custom.headless);
    assert_eq!(cli_custom.account.as_deref(), Some("myuser"));
    assert_eq!(cli_custom.password_env, "CUSTOM_PW_VAR");
    assert!(!cli_custom.password_stdin);
    assert_eq!(
        cli_custom.resolve_enrollment_mode(Some(Path::new("/saved/node.bundle"))),
        EnrollmentMode::CommunityAutoEnroll
    );
    assert!(cli_custom.validate().is_ok());

    let cli_default_env =
        CliArgs::try_parse_from(["node-host", "--headless", "--account", "myuser"]).unwrap();
    assert_eq!(cli_default_env.account.as_deref(), Some("myuser"));
    assert_eq!(cli_default_env.password_env, DEFAULT_PASSWORD_ENV);
    assert!(!cli_default_env.password_stdin);
    assert!(cli_default_env.validate().is_ok());

    let cli_stdin = CliArgs::try_parse_from([
        "node-host",
        "--headless",
        "--account",
        "myuser",
        "--password-stdin",
        "--realm-host",
        "realm.example.test",
        "--realm-port",
        "6112",
        "--realm-ca",
        "/etc/realm/ca.pem",
        "--cookie-path",
        "/var/lib/d2r/cookie.bin",
    ])
    .unwrap();
    assert!(cli_stdin.password_stdin);
    assert_eq!(cli_stdin.realm_host.as_deref(), Some("realm.example.test"));
    assert_eq!(cli_stdin.realm_port, Some(6112));
    assert_eq!(cli_stdin.realm_ca, Some(PathBuf::from("/etc/realm/ca.pem")));
    assert_eq!(
        cli_stdin.cookie_path,
        Some(PathBuf::from("/var/lib/d2r/cookie.bin"))
    );
    assert!(cli_stdin.validate().is_ok());
}

#[test]
fn rejects_plaintext_password_cli_flag() {
    assert!(
        CliArgs::try_parse_from(["node-host", "--headless", "--account", "myuser", "--password", "secret"])
            .is_err(),
        "plaintext --password flag must be rejected by clap"
    );
    assert!(
        CliArgs::try_parse_from(["node-host", "--password=secret"]).is_err(),
        "plaintext --password=<val> flag must be rejected by clap"
    );
}

#[test]
fn bundle_and_account_modes_resolve_and_reject_conflict() {
    let bundle_cli =
        CliArgs::try_parse_from(["node-host", "--bundle", "/path/to/node.bundle"]).unwrap();
    assert_eq!(bundle_cli.bundle, Some(PathBuf::from("/path/to/node.bundle")));
    assert_eq!(
        bundle_cli.resolve_enrollment_mode(None),
        EnrollmentMode::BundleFile
    );
    assert!(bundle_cli.validate().is_ok());

    assert!(
        CliArgs::try_parse_from([
            "node-host",
            "--bundle",
            "/path/to/node.bundle",
            "--account",
            "myuser",
        ])
        .is_err(),
        "--bundle and --account must not be accepted together"
    );

    let conflict_struct = CliArgs {
        bundle: Some(PathBuf::from("/path/to/node.bundle")),
        account: Some("myuser".to_owned()),
        ..CliArgs::default()
    };
    assert!(conflict_struct.validate().is_err());

    let empty = CliArgs::default();
    assert_eq!(
        empty.resolve_enrollment_mode(None),
        EnrollmentMode::CommunityAutoEnroll
    );
    assert_eq!(
        empty.resolve_enrollment_mode(Some(Path::new("/saved/node.bundle"))),
        EnrollmentMode::BundleFile
    );
}

#[test]
fn validates_realm_spki_pin_realm_port_and_password_env() {
    let valid_pin_a = "0123456789abcdef".repeat(4);
    let valid_pin_b = "ABCDEF0123456789".repeat(4);
    let cli = CliArgs::try_parse_from([
        "node-host",
        "--account",
        "myuser",
        "--realm-spki-pin",
        &valid_pin_a,
        "--realm-spki-pin",
        &valid_pin_b,
    ])
    .unwrap();
    assert_eq!(cli.realm_spki_pin.len(), 2);
    assert!(cli.validate().is_ok());
    assert_eq!(parse_sha256_hex(&valid_pin_a).unwrap()[0], 0x01);
    assert_eq!(parse_sha256_hex(&valid_pin_b).unwrap()[0], 0xab);

    for bad_pin in [
        "short",
        &"zz".repeat(32),
        &"ab".repeat(31),
        &"ab".repeat(33),
    ] {
        let bad_cli = CliArgs::try_parse_from([
            "node-host",
            "--account",
            "myuser",
            "--realm-spki-pin",
            bad_pin,
        ])
        .unwrap();
        assert!(
            bad_cli.validate().is_err(),
            "expected --realm-spki-pin {bad_pin:?} to be rejected"
        );
    }

    assert!(CliArgs::try_parse_from(["node-host", "--realm-port", "0"]).is_err());
    assert!(CliArgs::try_parse_from(["node-host", "--realm-port", "65536"]).is_err());
    assert!(CliArgs {
        realm_port: Some(0),
        ..CliArgs::default()
    }
    .validate()
    .is_err());
    assert!(CliArgs {
        password_env: String::new(),
        ..CliArgs::default()
    }
    .validate()
    .is_err());
    assert!(CliArgs {
        password_env: "BAD=NAME".to_owned(),
        ..CliArgs::default()
    }
    .validate()
    .is_err());
}

#[test]
fn parses_all_cli_flags_and_discovery_overrides() {
    let cli = CliArgs::try_parse_from([
        "node-host",
        "--headless",
        "--bundle",
        "/srv/node.bundle",
        "--region",
        "eu-central",
        "--label=home-rig",
        "--port",
        "4123",
        "--max-seats",
        "48",
        "--game-slots=12",
        "--d2r-dir",
        "/games/d2r",
        "--mods-dir",
        "/opt/example-mod/mods",
        "--install-dir=/opt/example-mod",
        "--data-dir",
        "/var/lib/example-mod",
        "--brand",
        "/etc/example-mod/brand.json",
    ])
    .unwrap();

    assert!(cli.headless);
    assert_eq!(cli.bundle, Some(PathBuf::from("/srv/node.bundle")));
    assert_eq!(cli.region.as_deref(), Some("eu-central"));
    assert_eq!(cli.label.as_deref(), Some("home-rig"));
    assert_eq!(cli.port, Some(4123));
    assert_eq!(cli.max_seats, Some(48));
    assert_eq!(cli.game_slots, Some(12));
    assert_eq!(cli.d2r_dir, Some(PathBuf::from("/games/d2r")));
    assert_eq!(cli.mods_dir, Some(PathBuf::from("/opt/example-mod/mods")));
    assert_eq!(cli.install_dir, Some(PathBuf::from("/opt/example-mod")));
    assert_eq!(cli.data_dir, Some(PathBuf::from("/var/lib/example-mod")));
    assert_eq!(cli.brand, Some(PathBuf::from("/etc/example-mod/brand.json")));
    assert!(cli.validate().is_ok());

    assert_eq!(
        cli.discovery_overrides(),
        DiscoveryOverrides {
            data_dir: Some(PathBuf::from("/var/lib/example-mod")),
            install_dir: Some(PathBuf::from("/opt/example-mod")),
            d2r_dir: Some(PathBuf::from("/games/d2r")),
            mods_dir: Some(PathBuf::from("/opt/example-mod/mods")),
        }
    );
}

#[test]
fn rejects_out_of_range_numeric_flags() {
    for bad in [
        &["node-host", "--port", "0"][..],
        &["node-host", "--port", "65536"],
        &["node-host", "--max-seats", "4"],
        &["node-host", "--max-seats", "7"],
        &["node-host", "--max-seats", "65"],
        &["node-host", "--max-seats", "100"],
        &["node-host", "--game-slots", "0"],
        &["node-host", "--game-slots", "65"],
    ] {
        assert!(
            CliArgs::try_parse_from(bad).is_err(),
            "expected parse failure for {bad:?}"
        );
    }

    for boundary in [
        &["node-host", "--port", "1", "--max-seats", "8", "--game-slots", "1"][..],
        &["node-host", "--port", "65535", "--max-seats", "64", "--game-slots", "64"],
    ] {
        let cli = CliArgs::try_parse_from(boundary).unwrap();
        assert!(cli.validate().is_ok(), "boundary {boundary:?} should be valid");
    }
}

#[test]
fn validate_rejects_out_of_range_and_control_chars_on_direct_struct() {
    assert!(CliArgs { port: Some(0), ..CliArgs::default() }.validate().is_err());
    assert!(CliArgs { max_seats: Some(4), ..CliArgs::default() }.validate().is_err());
    assert!(CliArgs { max_seats: Some(100), ..CliArgs::default() }.validate().is_err());
    assert!(CliArgs { game_slots: Some(0), ..CliArgs::default() }.validate().is_err());
    assert!(CliArgs { game_slots: Some(65), ..CliArgs::default() }.validate().is_err());
    assert!(
        CliArgs { region: Some("us\neast".to_owned()), ..CliArgs::default() }
            .validate()
            .is_err()
    );
    assert!(
        CliArgs { label: Some("bad\x07label".to_owned()), ..CliArgs::default() }
            .validate()
            .is_err()
    );
}

#[test]
fn apply_to_config_merges_cli_over_saved_settings() {
    let saved = HostNodeSettings {
        region: "us-west".to_owned(),
        label: "saved-box".to_owned(),
        max_seats: 24,
        game_slots: 4,
        listen_port: 4001,
        auto_start: true,
        bundle_path: Some(PathBuf::from("/saved/node.bundle")),
        extra: BTreeMap::new(),
    };

    let mut preserved = NodeConfig::from(&saved);
    let empty_cli = CliArgs::try_parse_from(["node-host"]).unwrap();
    empty_cli.apply_to_config(&mut preserved);
    assert_eq!(preserved.region, "us-west");
    assert_eq!(preserved.label, "saved-box");
    assert_eq!(preserved.max_seats, 24);
    assert_eq!(preserved.game_slots, 4);
    assert_eq!(preserved.listen_port, 4001);
    assert_eq!(preserved.bundle_path, Some(PathBuf::from("/saved/node.bundle")));
    assert!(!preserved.headless);

    let mut overridden = NodeConfig::from(&saved);
    let override_cli = CliArgs::try_parse_from([
        "node-host",
        "--headless",
        "--region",
        " eu-west ",
        "--port",
        "4500",
        "--max-seats",
        "64",
        "--bundle",
        "/cli/override.bundle",
        "--d2r-dir",
        "/cli/d2r",
        "--mods-dir",
        "/cli/mods",
        "--install-dir",
        "/cli/install",
        "--data-dir",
        "/cli/data",
    ])
    .unwrap();
    override_cli.apply_to_config(&mut overridden);

    assert!(overridden.headless);
    assert_eq!(overridden.region, "eu-west");
    assert_eq!(overridden.label, "saved-box");
    assert_eq!(overridden.max_seats, 64);
    assert_eq!(overridden.game_slots, 4);
    assert_eq!(overridden.listen_port, 4500);
    assert_eq!(overridden.bundle_path, Some(PathBuf::from("/cli/override.bundle")));
    assert_eq!(overridden.d2r_dir_override, Some(PathBuf::from("/cli/d2r")));
    assert_eq!(overridden.mods_dir_override, Some(PathBuf::from("/cli/mods")));
    assert_eq!(overridden.install_dir_override, Some(PathBuf::from("/cli/install")));
    assert_eq!(overridden.data_dir_override, Some(PathBuf::from("/cli/data")));

    let mut from_default = NodeConfig::default();
    empty_cli.apply_to_config(&mut from_default);
    assert_eq!(from_default.max_seats, DEFAULT_MAX_SEATS);
    assert_eq!(from_default.game_slots, DEFAULT_GAME_SLOTS);
    assert_eq!(from_default.listen_port, DEFAULT_LISTEN_PORT);
}

#[test]
fn console_attach_triggers_for_cli_flags_only() {
    let os = |slice: &[&str]| slice.iter().map(OsString::from).collect::<Vec<_>>();
    assert!(!should_attach_console(&os(&["node-host"])));
    assert!(!should_attach_console(&os(&["node-host", "--port", "4000"])));
    assert!(should_attach_console(&os(&["node-host", "--headless"])));
    assert!(should_attach_console(&os(&["node-host", "--help"])));
    assert!(should_attach_console(&os(&["node-host", "-h"])));
    assert!(should_attach_console(&os(&["node-host", "--version"])));
    assert!(should_attach_console(&os(&["node-host", "-V"])));
}

#[test]
fn binary_help_and_invalid_flag_execution() {
    let bin = env!("CARGO_BIN_EXE_node-host");
    let help = Command::new(bin).arg("--help").output().unwrap();
    assert!(
        help.status.success(),
        "expected --help exit 0, stderr: {}",
        String::from_utf8_lossy(&help.stderr)
    );
    let stdout = String::from_utf8_lossy(&help.stdout);
    for expected in [
        "--headless",
        "--bundle",
        "--account",
        "--password-env",
        "--password-stdin",
        "--realm-host",
        "--realm-port",
        "--realm-ca",
        "--realm-spki-pin",
        "--cookie-path",
        "--region",
        "--label",
        "--port",
        "--max-seats",
        "--game-slots",
        "--d2r-dir",
        "--mods-dir",
        "--install-dir",
        "--data-dir",
        "--brand",
    ] {
        assert!(stdout.contains(expected), "--help output missing {expected}:\n{stdout}");
    }

    let bad_port = Command::new(bin).args(["--port", "0"]).output().unwrap();
    assert!(!bad_port.status.success(), "--port 0 must exit non-zero");

    let bad_seats = Command::new(bin).args(["--max-seats", "4"]).output().unwrap();
    assert!(!bad_seats.status.success(), "--max-seats 4 must exit non-zero");

    let bad_password = Command::new(bin)
        .args(["--headless", "--account", "myuser", "--password", "secret"])
        .output()
        .unwrap();
    assert!(
        !bad_password.status.success(),
        "--password must be rejected and exit non-zero"
    );

    let tmp = tempfile::tempdir().unwrap();
    let missing_creds = Command::new(bin)
        .args(["--headless", "--data-dir"])
        .arg(tmp.path().join("data"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!missing_creds.status.success());
    let missing_stderr = String::from_utf8_lossy(&missing_creds.stderr);
    assert!(
        missing_stderr.contains("--account") && missing_stderr.contains("--bundle"),
        "expected guidance for --account / --bundle, got: {missing_stderr}"
    );

    let missing_pw = Command::new(bin)
        .args(["--headless", "--account", "myuser", "--data-dir"])
        .arg(tmp.path().join("data"))
        .env_remove(DEFAULT_PASSWORD_ENV)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!missing_pw.status.success());
    let missing_pw_stderr = String::from_utf8_lossy(&missing_pw.stderr);
    assert!(
        missing_pw_stderr.contains(DEFAULT_PASSWORD_ENV)
            && missing_pw_stderr.contains("--password-stdin"),
        "expected password env/stdin guidance, got: {missing_pw_stderr}"
    );
}

/// The whole way: a server that exits with `code` under the real `node-host --headless`.
#[cfg(unix)]
#[test]
fn headless_passes_the_servers_own_exit_codes_through() {
    use std::os::unix::fs::PermissionsExt;

    use node_supervisor::{LinkBundle, LINK_PROTOCOL_VERSION, STAGED_SERVER_FILENAME};

    let run = |server_code: i32| {
        let tmp = tempfile::tempdir().unwrap();
        let dir = |name: &str| {
            let path = tmp.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        };
        let (data, d2r, install) = (dir("data"), dir("d2r"), dir("install"));
        let mods = dir("install/client/mods");
        let server = install.join("client").join(STAGED_SERVER_FILENAME);
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = node-identity ]; then\n\
                 while [ $# -gt 0 ]; do [ \"$1\" = --quic-identity ] && base=$2; shift; done\n\
                 echo cert > \"$base.crt\"; echo key > \"$base.key\"; echo {}\n\
                 exit 0\n\
             fi\n\
             exit {server_code}\n",
            "22".repeat(32)
        );
        std::fs::write(&server, script).unwrap();
        std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bundle = data.join("node.bundle");
        LinkBundle {
            version: LINK_PROTOCOL_VERSION,
            node_id: "node-alpha".into(),
            gsid: 42,
            hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
            hub_cert_sha256: [0xaa; 32],
            node_cert_sha256: [0x22; 32],
            lease_ttl_ms: 30_000,
            fence_margin_ms: 5_000,
            heartbeat_ms: 2_000,
        }
        .save_file(&bundle)
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_node-host"))
            .arg("--headless")
            .args([Path::new("--bundle"), &bundle])
            .args([Path::new("--data-dir"), &data])
            .args([Path::new("--d2r-dir"), &d2r])
            .args([Path::new("--install-dir"), &install])
            .args([Path::new("--mods-dir"), &mods])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.code(), said)
    };
    for (server, host) in [(75, 75), (76, 76), (78, 78), (3, 1), (0, 0)] {
        let (code, said) = run(server);
        assert_eq!(code, Some(host), "server exit {server}: {said}");
        assert!(host == 0 || said.contains(&format!("code {server}")), "{said}");
    }
}
