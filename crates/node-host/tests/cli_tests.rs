use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;

use clap::Parser;
use launcher_core::types::HostNodeSettings;
use node_host::cli::{should_attach_console, CliArgs};
use node_supervisor::{DiscoveryOverrides, NodeConfig, DEFAULT_GAME_SLOTS, DEFAULT_LISTEN_PORT, DEFAULT_MAX_SEATS};

#[test]
fn parses_defaults_without_flags() {
    let cli = CliArgs::try_parse_from(["node-host"]).unwrap();
    assert!(!cli.headless);
    assert_eq!(cli.bundle, None);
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
}
