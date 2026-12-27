use std::path::{Path, PathBuf};

use launcher_core::brand::{Brand, BrandAssets};
use launcher_core::error::Error;
use launcher_core::events::{Cancel, Event, FnSink, NullSink, Sink};
use launcher_core::launch::{self, ClientPaths, LaunchOptions};
use launcher_core::types::*;
use serde_json::{json, Value};

const BRAND_EXAMPLE: &str = include_str!("../../../brand.example.json");
const MANIFEST: &str = include_str!("fixtures/seam/release-manifest.json");
const CHANNEL: &str = include_str!("fixtures/seam/channel.json");
const STATE: &str = include_str!("fixtures/seam/state.json");
const BRAND_MINIMAL: &str = include_str!("fixtures/seam/brand-minimal.json");

fn example_brand() -> Brand {
    Brand::from_str(BRAND_EXAMPLE).expect("example brand")
}

fn brand_with(edit: impl FnOnce(&mut Value)) -> Result<Brand, Error> {
    let mut v: Value = serde_json::from_str(BRAND_EXAMPLE).unwrap();
    edit(&mut v);
    Brand::from_str(&v.to_string())
}

fn assert_brand_err(result: Result<Brand, Error>, needle: &str) {
    match result {
        Err(Error::Brand(m)) => assert!(m.contains(needle), "message '{m}' lacks '{needle}'"),
        other => panic!("expected a brand error containing '{needle}', got {other:?}"),
    }
}

// ---------------------------------------------------------------- brand

#[test]
fn embedded_brand_is_the_example_brand_by_default() {
    let embedded = Brand::embedded().unwrap();
    assert_eq!(embedded, example_brand());
    assert_eq!(embedded.product_id, "example-mod");
    assert_eq!(embedded.channels, ["stable", "test"]);
    assert_eq!(embedded.site_moves.len(), 1);
    assert_eq!(embedded.allowed_dlls[0].path, "client/dxcompiler.dll");
    assert!(embedded.footer_credit.is_empty());
    assert_eq!(embedded.assets, BrandAssets::default());
}

#[test]
fn minimal_brand_gets_defaults() {
    let b = Brand::from_str(BRAND_MINIMAL).unwrap();
    assert!(b.backup_sites.is_empty() && b.site_moves.is_empty() && b.player_data.is_empty());
    assert!(b.allowed_dlls.is_empty() && b.protected_paths.is_empty() && b.required_mods.is_empty());
    assert_eq!(b.links, Default::default());
    assert!(b.footer_credit.is_empty());
    assert_eq!(b.assets, BrandAssets::default());
}

#[test]
fn a_report_upload_address_is_optional_and_must_be_our_own_https_service() {
    let old = brand_with(|_| {}).unwrap();
    assert!(old.links.report_upload.is_empty() && !serde_json::to_string(&old).unwrap().contains("reportUpload"));
    let set = |link: &str| brand_with(|v| v["links"]["reportUpload"] = json!(link));
    for link in ["https://dl.example.invalid/reports/", "http://127.0.0.1:8080/reports/"] {
        assert_eq!(set(link).unwrap().links.report_upload, link);
    }
    for link in [
        "http://dl.example.invalid/reports/",
        "http://localhost/reports/",
        "https://dl.example.invalid/reports",
        "https://user:pw@dl.example.invalid/",
        "https://dl.example.invalid/?a=/",
        "https://chat.example.invalid/api/webhooks/1/x/",
        "ftp://dl.example.invalid/",
        "reports/",
    ] {
        assert_brand_err(set(link), "reportUpload");
    }
}

#[test]
fn a_report_channel_is_optional_and_must_be_an_open_page() {
    let old = example_brand();
    assert!(old.links.report_channel.is_empty());
    assert_eq!(old.report_name_base(), "example-mod-report");
    let set = |link: &str| brand_with(|v| v["links"]["reportChannel"] = json!(link));
    assert_eq!(set("https://chat.example.invalid/abc").unwrap().links.report_channel, "https://chat.example.invalid/abc");
    for link in ["http://chat.example.invalid/abc", "chat", "https://me:secret@chat.example.invalid/", "file:///x"] {
        assert_brand_err(set(link), "reportChannel");
    }
    assert_brand_err(set("https://chat.example.invalid/api/webhooks/1/abc"), "webhook");
    assert_eq!(brand_with(|v| v["reportBase"] = json!("EX-report")).unwrap().report_name_base(), "EX-report");
    assert_brand_err(brand_with(|v| v["reportBase"] = json!("a/b")), "reportBase");
}

#[test]
fn brand_precedence_cli_then_env_then_exe_dir_then_embedded() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, product: &str| -> PathBuf {
        let mut v: Value = serde_json::from_str(BRAND_EXAMPLE).unwrap();
        v["productId"] = json!(product);
        let path = dir.path().join(name);
        std::fs::write(&path, v.to_string()).unwrap();
        path
    };
    let cli = write("cli.json", "from-cli");
    let env = write("env.json", "from-env");
    let exe_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        exe_dir.path().join("brand.json"),
        serde_json::to_string(&{
            let mut v: Value = serde_json::from_str(BRAND_EXAMPLE).unwrap();
            v["productId"] = json!("from-exe-dir");
            v
        })
        .unwrap(),
    )
    .unwrap();

    let id = |cli: Option<&Path>, env: Option<&Path>, exe: Option<&Path>| {
        Brand::load_with(cli, env, exe).unwrap().product_id
    };
    assert_eq!(id(Some(&cli), Some(&env), Some(exe_dir.path())), "from-cli");
    assert_eq!(id(None, Some(&env), Some(exe_dir.path())), "from-env");
    assert_eq!(id(None, None, Some(exe_dir.path())), "from-exe-dir");
    assert_eq!(id(None, None, Some(dir.path())), "example-mod", "no brand.json beside the exe: embedded");
    assert_eq!(id(None, None, None), "example-mod");
}

#[test]
fn explicit_brand_file_that_is_missing_is_an_error_not_a_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.json");
    assert!(matches!(Brand::load_with(Some(&missing), None, None), Err(Error::Brand(_))));
    assert!(matches!(Brand::load_with(None, Some(&missing), None), Err(Error::Brand(_))));
    std::fs::write(dir.path().join("brand.json"), "{ not json").unwrap();
    assert!(matches!(Brand::load_with(None, None, Some(dir.path())), Err(Error::Brand(_))));
}

#[test]
fn brand_validation_rejects_bad_values() {
    assert_brand_err(brand_with(|v| v["schemaVersion"] = json!(2)), "schemaVersion");
    for bad in ["ab", "Example", "has_underscore", "with space", "x/y"] {
        assert_brand_err(brand_with(|v| v["productId"] = json!(bad)), "productId");
    }
    assert_brand_err(brand_with(|v| v["productId"] = json!("a".repeat(65))), "productId");
    assert!(brand_with(|v| v["productId"] = json!("a".repeat(64))).is_ok());
    for bad in ["", "..", "a/b", "a\\b", "bad:name", "trailing.", "trailing ", "nul", "COM1"] {
        assert_brand_err(brand_with(|v| v["dataFolder"] = json!(bad)), "dataFolder");
        assert_brand_err(brand_with(|v| v["installFolder"] = json!(bad)), "installFolder");
    }
    assert_brand_err(
        brand_with(|v| {
            v["dataFolder"] = json!("same");
            v["installFolder"] = json!("Same");
        }),
        "must differ",
    );
    for bad in ["ftp://example.invalid/", "example.invalid", "/tmp/example", "https://exa mple.invalid/"] {
        assert_brand_err(brand_with(|v| v["site"] = json!(bad)), "site");
    }
    for ok in ["http://example.invalid/", "https://example.invalid/", "file:///tmp/example/site/"] {
        assert!(brand_with(|v| v["site"] = json!(ok)).is_ok(), "{ok}");
    }
    assert_brand_err(brand_with(|v| v["backupSites"] = json!(["gopher://x"])), "backupSites");
    assert_brand_err(brand_with(|v| v["defaultChannel"] = json!("nightly")), "defaultChannel");
    assert_brand_err(brand_with(|v| v["channels"] = json!([])), "channels");
    assert_brand_err(brand_with(|v| v["channels"] = json!(["a/b", "stable"])), "channels");
    assert_brand_err(brand_with(|v| v["requiredMods"] = json!(["../x"])), "requiredMods");
    assert_brand_err(brand_with(|v| v["playerData"] = json!(["saves"])), "playerData");
    assert_brand_err(brand_with(|v| v["playerData"] = json!(["client/../x"])), "playerData");
    assert!(brand_with(|v| v["playerData"] = json!(["client/extra-saves"])).is_ok());
    assert_brand_err(brand_with(|v| v["siteMoves"][0]["hostSha256"] = json!("abc")), "hostSha256");
    assert_brand_err(brand_with(|v| v["siteMoves"][0]["to"] = json!("https://x/")), "siteMoves");
    assert_brand_err(brand_with(|v| v["protectedPaths"] = json!([""])), "protectedPaths");
    assert_brand_err(brand_with(|v| v["unknownKey"] = json!(1)), "unknownKey");
}

#[test]
fn brand_validation_checks_allowed_dlls() {
    let ok = "a".repeat(64);
    assert!(brand_with(|v| v["allowedDlls"] = json!([{"path": "client/runtime/x.dll", "sha256": ok}])).is_ok());
    for path in ["dxcompiler.dll", "other/x.dll", "client/../x.dll", "client/", "/client/x.dll", "client\\x.dll"] {
        assert_brand_err(brand_with(|v| v["allowedDlls"] = json!([{"path": path, "sha256": ok}])), "allowedDlls");
    }
    for sha in ["", "ABCDEF", &"A".repeat(64), &"g".repeat(64), &"a".repeat(63), &"a".repeat(65)] {
        assert_brand_err(
            brand_with(|v| v["allowedDlls"] = json!([{"path": "client/x.dll", "sha256": sha}])),
            "allowedDlls",
        );
    }
}

#[test]
fn brand_assets_defaults_parses_valid_paths_and_rejects_unsafe_values() {
    let omitted = brand_with(|v| {
        v.as_object_mut().unwrap().remove("assets");
    })
    .unwrap();
    assert_eq!(omitted.assets, BrandAssets::default());

    let parsed = brand_with(|v| {
        v["assets"] = json!({
            "backgroundPng": "res/background.png",
            "panelPng": "res/ui/panel.png",
            "titleFont": "fonts/title.ttf",
            "bodyFont": "body.otf",
            "iconIco": "res/app.ico"
        });
    })
    .unwrap();
    assert_eq!(
        parsed.assets,
        BrandAssets {
            background_png: Some("res/background.png".into()),
            panel_png: Some("res/ui/panel.png".into()),
            title_font: Some("fonts/title.ttf".into()),
            body_font: Some("body.otf".into()),
            icon_ico: Some("res/app.ico".into()),
        }
    );

    let bad_paths = [
        "",
        "../x.png",
        "res/../x.png",
        "./x.png",
        "res/./x.png",
        "/x.png",
        "a\\b.png",
        "res//bg.png",
        "res/bg.png/",
        "res/nul.png",
    ];
    for key in ["backgroundPng", "panelPng", "titleFont", "bodyFont", "iconIco"] {
        for bad in bad_paths {
            assert_brand_err(
                brand_with(|v| v["assets"] = json!({ key: bad })),
                &format!("assets.{key}"),
            );
        }
    }

    assert_brand_err(
        brand_with(|v| v["assets"] = json!({ "unknownSlot": "res/x.png" })),
        "unknownSlot",
    );
}

#[test]
fn brand_footer_credit_defaults_and_validates() {
    let omitted = brand_with(|v| {
        v.as_object_mut().unwrap().remove("footerCredit");
    })
    .unwrap();
    assert!(omitted.footer_credit.is_empty());

    let parsed = brand_with(|v| {
        v["footerCredit"] = json!("Original mod by Test Author.");
    })
    .unwrap();
    assert_eq!(parsed.footer_credit, "Original mod by Test Author.");

    for bad in ["line1\nline2", "bad\x07bell"] {
        assert_brand_err(
            brand_with(|v| v["footerCredit"] = json!(bad)),
            "footerCredit",
        );
    }
}

// ---------------------------------------------------------------- launch

fn paths() -> ClientPaths {
    ClientPaths {
        client_exe: "/opt/example/client/d2r-client.exe".into(),
        server_exe: "C:\\Users\\User\\Example Mod\\client\\d2-server.exe".into(),
        mods_dir: "C:\\Users\\User\\Example Mod\\client\\mods".into(),
        d2r_dir: "C:\\Program Files (x86)\\Diablo II Resurrected".into(),
    }
}

#[test]
fn client_args_are_exact() {
    let p = paths();
    let off = launch::client_args(&p, &LaunchOptions { shared_stash: false });
    assert_eq!(
        off,
        [
            "--d2r",
            "--mods-dir",
            "C:\\Users\\User\\Example Mod\\client\\mods",
            "realm",
            "--server-exe",
            "C:\\Users\\User\\Example Mod\\client\\d2-server.exe",
            "--server-data",
            "d2r",
            "--server-data-dir",
            "C:\\Program Files (x86)\\Diablo II Resurrected",
        ]
    );
    let on = launch::client_args(&p, &LaunchOptions { shared_stash: true });
    assert_eq!(on[..3], ["--d2r", "--shared-stash", "--mods-dir"]);
    assert_eq!(on.len(), off.len() + 1);
    let mut without = on.clone();
    without.remove(1);
    assert_eq!(without, off);
}

#[test]
fn verify_server_args_put_the_global_mods_flag_before_the_mode() {
    let p = paths();
    let off = launch::verify_server_args(&p, &LaunchOptions { shared_stash: false });
    assert_eq!(
        off,
        [
            "--mods-dir",
            "C:\\Users\\User\\Example Mod\\client\\mods",
            "serve-control",
            "--data-dir",
            "C:\\Program Files (x86)\\Diablo II Resurrected",
            "--data",
            "d2r",
            "--d2r",
        ]
    );
    let on = launch::verify_server_args(&p, &LaunchOptions { shared_stash: true });
    assert_eq!(on[..off.len()], off[..]);
    assert_eq!(on.last().unwrap(), "--shared-stash");
}

#[test]
fn scrub_list_replaces_d2r_game_with_game_files() {
    assert!(launch::SCRUB_ENV.contains(&"D2R_GAME_FILES"));
    assert!(!launch::SCRUB_ENV.contains(&"D2R_GAME"));
    for name in ["D2R_NO_MODS", "D2R_MODS_DIR", "D2R_TCPIP_SERVER_EXE", "D2R_TCPIP_SERVER_DATA", "D2R_TCPIP_SERVER_DATA_DIR"] {
        assert!(launch::SCRUB_ENV.contains(&name), "{name}");
    }
    assert_eq!(launch::SCRUB_ENV.len(), 6);
}

#[test]
fn client_env_sets_d2r_game() {
    let p = paths();
    assert_eq!(launch::client_env(&p), vec![("D2R_GAME".to_string(), p.d2r_dir.clone())]);
}

#[test]
fn validate_accepts_normal_paths_and_rejects_bad_values() {
    assert!(launch::validate(&paths()).is_ok());
    let fields: [fn(&mut ClientPaths, String); 4] = [
        |p, v| p.client_exe = v,
        |p, v| p.server_exe = v,
        |p, v| p.mods_dir = v,
        |p, v| p.d2r_dir = v,
    ];
    let bad = [
        "",
        "a\nb",
        "a\rb",
        "a\0b",
        "--d2r",
        "--shared-stash",
        "--mods-dir",
        "--no-mods",
        "--server-exe",
        "--server-data",
        "--server-data-dir",
        "realm",
        "serve-control",
        "--anything",
    ];
    for set in fields {
        for value in bad {
            let mut p = paths();
            set(&mut p, value.to_string());
            assert!(matches!(launch::validate(&p), Err(Error::Launch(_))), "accepted {value:?}");
        }
    }
}

#[test]
fn player_data_paths_are_recognised_case_insensitively() {
    let b = example_brand();
    for yes in [
        "client/d2r-saves",
        "client/d2r-saves/Hero.d2s",
        "client/D2R-Saves/Hero.d2s",
        "client\\1.14d-saves\\a.d2s",
        "client/1.14d-saves/",
        "client/mods/mods-state.json",
        "Client/Mods/Mods-State.json",
    ] {
        assert!(launch::is_player_data_path(yes, &b), "{yes}");
    }
    for no in [
        "client/d2r-saves-old/a.d2s",
        "client/d2r-client.exe",
        "client/mods/example-mod/mod.toml",
        "client/mods/mods-state.json.bak",
        "d2r-saves/a.d2s",
        "client/mods",
    ] {
        assert!(!launch::is_player_data_path(no, &b), "{no}");
    }
    let extra = brand_with(|v| v["playerData"] = json!(["client/extra-saves"])).unwrap();
    assert!(launch::is_player_data_path("client/extra-saves/x.bin", &extra));
    assert!(launch::is_player_data_path("CLIENT/EXTRA-SAVES", &extra));
    assert!(!launch::is_player_data_path("client/extra-saves2/x.bin", &extra));
    assert!(!launch::is_player_data_path("client/extra-saves/x.bin", &b));
}

// ---------------------------------------------------------------- types

fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn manifest_and_channel_round_trip() {
    let m: ReleaseManifest = serde_json::from_str(MANIFEST).unwrap();
    assert_eq!(m.schema_version, SCHEMA_VERSION);
    assert_eq!(m.product, "example-mod");
    assert_eq!(m.components.mods[0].dir, "client/mods/example-mod");
    assert_eq!(m.launch, LaunchConfig { rules: "d2r".into(), shared_stash: true });
    assert_eq!(m.d2r, Some(D2rInfo { build: Some(95032), version: Some("3.4".into()) }));
    assert_eq!(m.launcher["linux-x64"].path, "launcher/0.1.0/Example-Mod-Launcher");
    assert_eq!(m.files.len() as u64, m.file_count);
    assert_eq!(m.files.iter().map(|f| f.size).sum::<u64>(), m.total_size);
    assert_eq!(serde_json::to_value(&m).unwrap(), value(MANIFEST));

    let c: ChannelFile = serde_json::from_str(CHANNEL).unwrap();
    assert_eq!(c.manifest, "releases/0.3.0/release-manifest.json");
    assert_eq!(serde_json::to_value(&c).unwrap(), value(CHANNEL));
}

#[test]
fn optional_manifest_blocks_may_be_absent() {
    let mut v = value(MANIFEST);
    for key in ["launcherMin", "d2r", "emptyDirs", "archive", "launcher"] {
        v.as_object_mut().unwrap().remove(key);
    }
    let m: ReleaseManifest = serde_json::from_value(v).unwrap();
    assert!(m.archive.is_none() && m.d2r.is_none() && m.launcher.is_empty() && m.empty_dirs.is_empty());
    let mut v = value(MANIFEST);
    v["launch"].as_object_mut().unwrap().remove("sharedStash");
    assert!(!serde_json::from_value::<ReleaseManifest>(v).unwrap().launch.shared_stash);
}

#[test]
fn launch_block_is_a_closed_set() {
    let mut v = value(MANIFEST);
    v["launch"]["extraArgs"] = json!(["--evil"]);
    assert!(serde_json::from_value::<ReleaseManifest>(v).is_err());
    assert_eq!(LaunchConfig::default(), LaunchConfig { rules: "d2r".into(), shared_stash: false });
}

#[test]
fn state_round_trip_preserves_unknown_keys() {
    let s: LauncherState = serde_json::from_str(STATE).unwrap();
    assert_eq!(s.settings.channel.as_deref(), Some("test"));
    assert_eq!(s.settings.runner, Some(RunnerChoice::Kind(RunnerKind::UmuRun)));
    assert_eq!(s.settings.via, TransportVia::SevenZ);
    assert!(s.settings.close_after_play);
    assert_eq!(s.settings.extra["futureSetting"], json!({"keep": [1, 2, 3]}));
    assert_eq!(s.extra["futureTopLevel"], json!("kept"));
    assert_eq!(s.installed.as_ref().unwrap().files[0].mtime, 1_767_225_600);
    assert_eq!(serde_json::to_value(&s).unwrap(), value(STATE));
}

#[test]
fn empty_state_is_the_default() {
    let s: LauncherState = serde_json::from_str("{}").unwrap();
    assert_eq!(s, LauncherState::default());
    assert_eq!(s.settings.via, TransportVia::Auto);
    assert!(!s.settings.auto_update_launcher);
    assert_eq!(
        serde_json::to_value(&s).unwrap(),
        json!({"settings": {"autoUpdateLauncher": false, "closeAfterPlay": false, "via": "auto"}, "siteMovesApplied": []})
    );
}

#[test]
fn runner_choice_text_form() {
    let cases = [
        ("auto", RunnerChoice::Auto),
        ("wine", RunnerChoice::Kind(RunnerKind::Wine)),
        ("proton", RunnerChoice::Kind(RunnerKind::Proton)),
        ("umu-run", RunnerChoice::Kind(RunnerKind::UmuRun)),
        ("wine=/opt/example/bin/wine", RunnerChoice::Explicit { kind: RunnerKind::Wine, path: "/opt/example/bin/wine".into() }),
    ];
    for (text, choice) in cases {
        assert_eq!(text.parse::<RunnerChoice>().unwrap(), choice);
        assert_eq!(choice.to_string(), text);
        assert_eq!(serde_json::to_value(&choice).unwrap(), json!(text));
        assert_eq!(serde_json::from_value::<RunnerChoice>(json!(text)).unwrap(), choice);
    }
    for bad in ["", "dosbox", "wine=", "auto=/x", "=/x"] {
        assert!(matches!(bad.parse::<RunnerChoice>(), Err(Error::InvalidArgs(_))), "{bad:?}");
    }
}

#[test]
fn transport_via_text_form() {
    for (text, via) in [("auto", TransportVia::Auto), ("7z", TransportVia::SevenZ), ("objects", TransportVia::Objects)] {
        assert_eq!(text.parse::<TransportVia>().unwrap(), via);
        assert_eq!(via.to_string(), text);
        assert_eq!(serde_json::to_value(via).unwrap(), json!(text));
    }
    assert!("zip".parse::<TransportVia>().is_err());
}

#[test]
fn plan_marker_and_save_types_round_trip() {
    let plan = InstallPlan {
        fetch: vec![ManifestFile { path: "client/a".into(), size: 1, sha256: "a".repeat(64), executable: false }],
        remove: vec!["client/old".into()],
        bytes_to_fetch: 1,
        total_bytes: 1,
        ..Default::default()
    };
    assert_eq!(serde_json::from_value::<InstallPlan>(serde_json::to_value(&plan).unwrap()).unwrap(), plan);
    let marker = InstallMarker { made_by: "example-mod".into(), id: "id-1".into(), version: "0.3.0".into() };
    assert_eq!(serde_json::to_value(&marker).unwrap(), json!({"madeBy": "example-mod", "id": "id-1", "version": "0.3.0"}));
    let reason = BackupReason::Update { from: "none".into(), to: "0.3.0".into() };
    assert_eq!(reason.kind(), BackupKind::Update);
    assert_eq!(BackupReason::Play { version: "0.3.0".into() }.kind(), BackupKind::Play);
    assert_eq!(BackupReason::Restore.kind(), BackupKind::Restore);
    assert_eq!(serde_json::to_value(BackupKind::Restore).unwrap(), json!("restore"));
}

#[test]
fn manifest_report_and_defaults() {
    let mut r = VerifyManifestReport::default();
    assert!(r.is_ok());
    r.problems.push("bad".into());
    assert!(!r.is_ok());
    let o = Options::default();
    assert!(o.brand.is_none() && o.runner.is_none());
    let req = InstallRequest::default();
    assert_eq!((req.mode, req.via, req.replace), (InstallMode::Install, TransportVia::Auto, false));
}

// ---------------------------------------------------------------- error, events, ops seam

#[test]
fn exit_codes_follow_the_cli_contract() {
    assert_eq!(Error::InvalidArgs("x".into()).exit_code(), 2);
    assert_eq!(Error::Refused("foreign install".into()).exit_code(), 3);
    assert_eq!(Error::ProductMismatch { found: "a".into(), expected: "b".into() }.exit_code(), 3);
    assert_eq!(Error::Cancelled.exit_code(), 130);
    assert_eq!(Error::Unimplemented("x").exit_code(), 1);
    assert_eq!(Error::LockBusy.exit_code(), 1);
    assert_eq!(Error::Http { status: 404, url: "u".into(), message: "m".into() }.exit_code(), 1);
    assert_eq!(Error::Brand("x".into()).exit_code(), 1);
}

#[test]
fn schema_mismatch_can_carry_the_launcher_entry() {
    let entry = LauncherEntry { version: "0.2.0".into(), path: "launcher/0.2.0/x".into(), size: 1, sha256: "a".repeat(64) };
    let e = Error::SchemaVersion { found: 4, expected: 3, launcher: Some(Box::new(entry.clone())) };
    assert!(e.to_string().contains('4'));
    match e {
        Error::SchemaVersion { launcher: Some(l), .. } => assert_eq!(*l, entry),
        other => panic!("{other:?}"),
    }
}

#[test]
fn cancel_is_shared_between_clones() {
    let c = Cancel::new();
    assert!(!c.is_cancelled());
    assert!(c.check().is_ok());
    let other = c.clone();
    other.cancel();
    assert!(c.is_cancelled());
    assert!(matches!(c.check(), Err(Error::Cancelled)));
    assert!(!Cancel::new().is_cancelled(), "a new token is independent");
}

#[test]
fn sinks_deliver_events() {
    use std::sync::Mutex;
    let seen = Mutex::new(Vec::new());
    let sink = FnSink(|e: Event| seen.lock().unwrap().push(e));
    sink.emit(Event::Stage("plan".into()));
    sink.emit(Event::Progress { done: 1, total: 2, label: "a".into() });
    sink.emit(Event::Log("l".into()));
    sink.emit(Event::Warning("w".into()));
    assert_eq!(seen.lock().unwrap().len(), 4);
    assert_eq!(seen.lock().unwrap()[0], Event::Stage("plan".into()));
    NullSink.emit(Event::Log("dropped".into()));
}

#[test]
fn wired_modules_are_implemented() {
    use launcher_core::{manifest, ops, platform, selfupdate};
    let b = example_brand();
    assert!(matches!(manifest::parse_manifest(b"{}", &b), Err(Error::Manifest(_))));
    let tmp = tempfile::tempdir().unwrap();
    let opts = Options { data_dir: Some(tmp.path().to_path_buf()), ..Options::default() };
    assert!(ops::Launcher::open(opts).is_ok());
    assert!(manifest::installable_from_channel(&serde_json::from_str(MANIFEST).unwrap(), "stable"));
    let play_res = platform::current().plan_play(&PlayRequest {
        install_dir: "/opt/example/inst".into(),
        d2r_dir: "/opt/example/d2r".into(),
        data_dir: "/opt/example/data".into(),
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
    });
    assert!(!matches!(play_res, Err(Error::Unimplemented(_))));
    assert_eq!(platform::platform_key(), if cfg!(windows) { "windows-x64" } else { "linux-x64" });
    selfupdate::cleanup_old(Path::new("/opt/example/none"));
}

#[test]
fn play_blocked_reports_reasons_in_order() {
    let mut s = Status {
        launcher_version: "0.1.0".into(),
        product_id: "example-mod".into(),
        display_name: "Example Mod".into(),
        site: "https://example.invalid/example-mod/".into(),
        channel: "stable".into(),
        install_dir: "/opt/example/inst".into(),
        installed_version: Some("0.3.0".into()),
        foreign_install: false,
        available: None,
        offline_reason: None,
        launcher_update: None,
        d2r: Some(D2rInstall { path: "/opt/example/d2r".into(), source: "settings".into(), build_info: None }),
        d2r_error: None,
        sign_in: None,
        game_running: false,
    };
    assert_eq!(launcher_core::ops::play_blocked(&s), None);
    s.game_running = true;
    assert!(launcher_core::ops::play_blocked(&s).is_some());
    s.d2r = None;
    assert!(launcher_core::ops::play_blocked(&s).unwrap().contains("Diablo"));
    s.installed_version = None;
    assert!(launcher_core::ops::play_blocked(&s).unwrap().contains("installed"));
    s.foreign_install = true;
    assert!(launcher_core::ops::play_blocked(&s).unwrap().contains("another product"));
}
