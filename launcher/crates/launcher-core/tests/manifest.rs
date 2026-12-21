use std::cmp::Ordering;

use launcher_core::brand::Brand;
use launcher_core::channel::{
    channel_path, compare_versions, group_objects, installable_from_channel, is_valid_version, manifest_from_channel,
    object_path, parse_channel, resolve_url, site_root,
};
use launcher_core::error::Error;
use launcher_core::manifest::{
    check_manifest, parse_manifest, validate_manifest, validate_relative_path, validate_site_path,
};
use launcher_core::platform::platform_key;
use launcher_core::types::{ManifestFile, ReleaseManifest};
use launcher_core::verify::sha256_hex;
use serde_json::{json, Value};

const BRAND: &str = include_str!("../../../brand.example.json");
const MANIFEST: &str = include_str!("fixtures/manifest/release-manifest.json");
const MANIFEST_V2: &str = include_str!("fixtures/manifest/release-manifest-v2.json");
const CHANNEL: &str = include_str!("fixtures/manifest/channel.json");
const DLL_SHA: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn brand() -> Brand {
    Brand::from_str(BRAND).unwrap()
}

fn brand_with(edit: impl FnOnce(&mut Value)) -> Brand {
    let mut v: Value = serde_json::from_str(BRAND).unwrap();
    edit(&mut v);
    Brand::from_str(&v.to_string()).unwrap()
}

fn base() -> Value {
    serde_json::from_str(MANIFEST).unwrap()
}

fn parse_value(v: &Value, brand: &Brand) -> Result<ReleaseManifest, Error> {
    parse_manifest(v.to_string().as_bytes(), brand)
}

fn parse_with(edit: impl FnOnce(&mut Value)) -> Result<ReleaseManifest, Error> {
    let mut v = base();
    edit(&mut v);
    parse_value(&v, &brand())
}

fn with_extra_file(path: &str, sha: &str) -> Result<ReleaseManifest, Error> {
    with_extra_file_for(&brand(), path, sha)
}

fn with_extra_file_for(brand: &Brand, path: &str, sha: &str) -> Result<ReleaseManifest, Error> {
    let mut v = base();
    let mut files: Vec<Value> = v["files"].as_array().unwrap().clone();
    files.push(json!({"path": path, "size": 1, "sha256": sha}));
    v["fileCount"] = json!(files.len());
    v["totalSize"] = json!(63);
    v["files"] = Value::Array(files);
    parse_value(&v, brand)
}

const SHA_A: &str = "abababababababababababababababababababababababababababababababab";

fn is_unsafe_path(r: &Result<ReleaseManifest, Error>) -> bool {
    matches!(r, Err(Error::UnsafePath(_)))
}

fn is_forbidden(r: &Result<ReleaseManifest, Error>) -> bool {
    matches!(r, Err(Error::ForbiddenContent(_)))
}

// ---------------------------------------------------------------- accepted manifests

#[test]
fn the_fixture_manifest_is_valid() {
    let m = parse_manifest(MANIFEST.as_bytes(), &brand()).unwrap();
    assert_eq!(m.version, "0.3.0");
    assert_eq!(m.files.len(), 5);
    assert!(m.launch.shared_stash);
    assert_eq!(m.empty_dirs, ["client/mods/example-mod/data/empty"]);
    validate_manifest(&m, &brand()).unwrap();
}

#[test]
fn optional_blocks_may_be_missing() {
    let m = parse_with(|v| {
        for key in ["archive", "launcher", "launcherMin", "emptyDirs", "d2r"] {
            v.as_object_mut().unwrap().remove(key);
        }
        v["launch"].as_object_mut().unwrap().remove("sharedStash");
    })
    .unwrap();
    assert!(m.archive.is_none() && m.launcher.is_empty() && m.d2r.is_none() && !m.launch.shared_stash);
}

#[test]
fn the_d2r_block_is_information_only() {
    for d2r in [json!({"build": 1, "version": "0.0"}), json!({}), json!({"build": 99999999})] {
        assert!(parse_with(|v| v["d2r"] = d2r).is_ok());
    }
}

#[test]
fn unknown_top_level_fields_are_ignored() {
    assert!(parse_with(|v| v["futureField"] = json!({"x": 1})).is_ok());
}

#[test]
fn objects_base_needs_no_trailing_slash() {
    assert!(parse_with(|v| v["objectsBase"] = json!("objects")).is_ok());
    assert!(parse_with(|v| v["objectsBase"] = json!("shared/objects/")).is_ok());
}

// ---------------------------------------------------------------- schema and product

#[test]
fn an_old_schema_keeps_the_launcher_entry_for_this_platform() {
    for bytes in [MANIFEST_V2.to_string(), {
        let mut v = base();
        v["schemaVersion"] = json!(4);
        v.to_string()
    }] {
        match parse_manifest(bytes.as_bytes(), &brand()) {
            Err(Error::SchemaVersion { found, expected, launcher: Some(entry) }) => {
                assert!(found == 2 || found == 4);
                assert_eq!(expected, 3);
                let suffix = if cfg!(windows) { "Example-Mod-Launcher.exe" } else { "Example-Mod-Launcher" };
                assert!(entry.path.ends_with(suffix), "{}", entry.path);
                assert_eq!(platform_key(), if cfg!(windows) { "windows-x64" } else { "linux-x64" });
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn an_old_schema_without_a_usable_launcher_entry_has_none() {
    let mut no_launcher: Value = serde_json::from_str(MANIFEST_V2).unwrap();
    no_launcher.as_object_mut().unwrap().remove("launcher");
    let mut bad_sha: Value = serde_json::from_str(MANIFEST_V2).unwrap();
    bad_sha["launcher"][platform_key()]["sha256"] = json!("nope");
    let mut bad_path: Value = serde_json::from_str(MANIFEST_V2).unwrap();
    bad_path["launcher"][platform_key()]["path"] = json!("../../evil");
    let mut garbage: Value = serde_json::from_str(MANIFEST_V2).unwrap();
    garbage["launcher"][platform_key()] = json!("a string");
    for v in [no_launcher, bad_sha, bad_path, garbage] {
        assert!(matches!(
            parse_value(&v, &brand()),
            Err(Error::SchemaVersion { found: 2, expected: 3, launcher: None })
        ));
    }
}

#[test]
fn a_schema_mismatch_of_another_product_is_a_product_mismatch() {
    let mut v: Value = serde_json::from_str(MANIFEST_V2).unwrap();
    v["product"] = json!("other-mod");
    assert!(matches!(parse_value(&v, &brand()), Err(Error::ProductMismatch { .. })));
}

#[test]
fn a_missing_or_garbled_schema_version_is_refused() {
    for v in [json!({}), json!({"schemaVersion": "3"}), json!({"schemaVersion": -1}), json!([1, 2]), json!(null)] {
        assert!(matches!(parse_value(&v, &brand()), Err(Error::Manifest(_))), "{v}");
    }
    assert!(matches!(parse_manifest(b"{ nope", &brand()), Err(Error::Manifest(_))));
}

#[test]
fn another_product_is_refused() {
    match parse_with(|v| v["product"] = json!("other-mod")) {
        Err(Error::ProductMismatch { found, expected }) => {
            assert_eq!((found.as_str(), expected.as_str()), ("other-mod", "example-mod"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_manifest_parsed_elsewhere_is_validated_the_same() {
    let mut m: ReleaseManifest = serde_json::from_str(MANIFEST).unwrap();
    m.schema_version = 2;
    m.launcher.get_mut(platform_key()).unwrap().sha256 = "short".into();
    assert!(matches!(validate_manifest(&m, &brand()), Err(Error::SchemaVersion { found: 2, launcher: None, .. })));
    m.schema_version = 3;
    m.product = "other-mod".into();
    assert!(matches!(validate_manifest(&m, &brand()), Err(Error::ProductMismatch { .. })));
}

// ---------------------------------------------------------------- safe relative paths

#[test]
fn unsafe_paths_are_rejected() {
    let bad = [
        "client/../x",
        "client/./x",
        "client//x",
        "/client/x",
        "client/x/",
        "../client/x",
        "C:/client/x",
        "C:\\client\\x",
        "client\\x",
        "client/a:b",
        "client/a<b",
        "client/a>b",
        "client/a\"b",
        "client/a|b",
        "client/a?b",
        "client/a*b",
        "client/a\u{1}b",
        "client/a\nb",
        "client/trailing.",
        "client/trailing ",
        "client/CON",
        "client/prn.txt",
        "client/Aux",
        "client/NUL.x.y",
        "client/COM1",
        "client/com9.log",
        "client/LPT1",
        "client/lpt9.txt",
        "client/con .txt",
        "client/sub/NUL",
        "d2r-client.exe",
        "clientx/a",
        "client",
        "client/",
        "mods/example-mod/mod.toml",
        "",
    ];
    for path in bad {
        assert!(matches!(validate_relative_path(path), Err(Error::UnsafePath(_))), "accepted {path:?}");
        assert!(is_unsafe_path(&with_extra_file(path, SHA_A)), "manifest accepted {path:?}");
    }
}

#[test]
fn ordinary_names_are_accepted() {
    for ok in [
        "client/console.txt",
        "client/com10",
        "client/lpt0",
        "client/a b/c.txt",
        "client/.hidden",
        "client/unic\u{f6}de.txt",
        "client/a.b.c",
        "client/D2R-Client.EXE",
    ] {
        validate_relative_path(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
}

#[test]
fn site_paths_need_no_client_prefix_but_the_same_safety() {
    for ok in ["objects/ab/abcd", "releases/0.3.0/x.7z", "launcher/0.1.0/x.exe"] {
        validate_site_path(ok).unwrap();
    }
    for bad in ["", "/objects", "../objects", "objects/../x", "objects\\x", "C:/x", "objects/nul", "objects/x."] {
        assert!(matches!(validate_site_path(bad), Err(Error::UnsafePath(_))), "{bad:?}");
    }
}

#[test]
fn objects_base_and_archive_and_launcher_paths_must_be_safe() {
    for bad in ["", "/", "/objects/", "../objects/", "objects/../x/", "a\\b/"] {
        assert!(parse_with(|v| v["objectsBase"] = json!(bad)).is_err(), "objectsBase {bad:?}");
    }
    assert!(is_unsafe_path(&parse_with(|v| v["archive"]["path"] = json!("../x.7z"))));
    assert!(is_unsafe_path(&parse_with(|v| v["archive"]["name"] = json!("a/b.7z"))));
    assert!(is_unsafe_path(&parse_with(|v| v["launcher"]["linux-x64"]["path"] = json!("/abs/x"))));
}

// ---------------------------------------------------------------- hashes, counts, duplicates

#[test]
fn sha256_must_be_64_lower_case_hex() {
    for bad in [
        "ABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABABAB",
        &SHA_A[..63],
        &format!("{SHA_A}a"),
        &format!("g{}", &SHA_A[1..]),
        "",
    ] {
        assert!(matches!(with_extra_file("client/new.txt", bad), Err(Error::Manifest(_))), "{bad:?}");
    }
    assert!(parse_with(|v| v["archive"]["sha256"] = json!("")).is_err());
    assert!(parse_with(|v| v["launcher"]["linux-x64"]["sha256"] = json!("XYZ")).is_err());
}

#[test]
fn counts_must_match_the_file_list() {
    assert!(matches!(parse_with(|v| v["fileCount"] = json!(4)), Err(Error::Manifest(m)) if m.contains("fileCount")));
    assert!(matches!(parse_with(|v| v["totalSize"] = json!(63)), Err(Error::Manifest(m)) if m.contains("totalSize")));
    assert!(parse_with(|v| v["totalSize"] = json!(u64::MAX)).is_err());
}

#[test]
fn size_sums_that_overflow_are_refused() {
    let r = parse_with(|v| {
        v["files"] = json!([
            {"path": "client/a", "size": u64::MAX, "sha256": SHA_A},
            {"path": "client/b", "size": 1, "sha256": SHA_A},
        ]);
        v["fileCount"] = json!(2);
        v["totalSize"] = json!(0);
    });
    assert!(matches!(r, Err(Error::Manifest(m)) if m.contains("overflow")));
}

#[test]
fn duplicate_paths_are_refused_even_in_another_letter_case() {
    assert!(
        matches!(with_extra_file("client/d2r-client.exe", SHA_A), Err(Error::Manifest(m)) if m.contains("duplicate"))
    );
    assert!(
        matches!(with_extra_file("client/D2R-CLIENT.EXE", SHA_A), Err(Error::Manifest(m)) if m.contains("duplicate"))
    );
}

#[test]
fn a_path_cannot_be_both_file_and_folder() {
    assert!(
        matches!(with_extra_file("client/d2r-client.exe/inner.txt", SHA_A), Err(Error::Manifest(m)) if m.contains("folder"))
    );
    assert!(
        matches!(with_extra_file("client/mods/example-mod", SHA_A), Err(Error::Manifest(m)) if m.contains("folder"))
    );
}

// ---------------------------------------------------------------- launch, version, components

#[test]
fn launch_is_a_closed_set() {
    assert!(
        matches!(parse_with(|v| v["launch"]["rules"] = json!("legacy")), Err(Error::Manifest(m)) if m.contains("rules"))
    );
    assert!(matches!(parse_with(|v| v["launch"]["extraArgs"] = json!(["--evil"])), Err(Error::Manifest(_))));
    assert!(matches!(parse_with(|v| v["launch"]["sharedStash"] = json!("yes")), Err(Error::Manifest(_))));
    assert!(parse_with(|v| v["launch"]["sharedStash"] = json!(false)).is_ok());
}

#[test]
fn version_fields_must_be_sane() {
    for bad in ["", "abc", "../1.0", "1.0/x", "1.0."] {
        assert!(parse_with(|v| v["version"] = json!(bad)).is_err(), "version {bad:?}");
    }
    assert!(parse_with(|v| v["launcherMin"] = json!("soon")).is_err());
    assert!(parse_with(|v| v["version"] = json!("0.3.0-beta.1")).is_ok());
    assert!(parse_with(|v| v["name"] = json!("  ")).is_err());
}

#[test]
fn component_paths_must_be_safe() {
    assert!(is_unsafe_path(&parse_with(|v| v["components"]["client"]["exe"] = json!("client/../evil.exe"))));
    assert!(is_unsafe_path(&parse_with(|v| v["components"]["server"]["exe"] = json!("d2-server.exe"))));
    assert!(is_unsafe_path(&parse_with(|v| v["components"]["mods"][0]["dir"] = json!("client\\mods\\x"))));
    assert!(parse_with(|v| v["components"]["mods"][0]["id"] = json!("a/b")).is_err());
    assert!(is_forbidden(&parse_with(|v| v["components"]["client"]["exe"] = json!("client/d2r-saves/x.exe"))));
}

// ---------------------------------------------------------------- forbidden content

#[test]
fn player_data_is_never_shipped() {
    for path in [
        "client/d2r-saves/Hero.d2s",
        "client/D2R-Saves/Hero.d2s",
        "client/1.14d-saves/a.d2s",
        "client/mods/mods-state.json",
        "client/Mods/Mods-State.json",
    ] {
        assert!(is_forbidden(&with_extra_file(path, SHA_A)), "{path}");
    }
    let extra = brand_with(|v| v["playerData"] = json!(["client/extra-saves"]));
    assert!(is_forbidden(&with_extra_file_for(&extra, "client/extra-saves/x.bin", SHA_A)));
    assert!(with_extra_file("client/extra-saves/x.bin", SHA_A).is_ok(), "only the brand's own list counts");
}

#[test]
fn mods_state_json_is_refused_anywhere() {
    for path in ["client/mods-state.json", "client/sub/mods-state.json", "client/mods/example-mod/MODS-STATE.JSON"] {
        assert!(is_forbidden(&with_extra_file(path, SHA_A)), "{path}");
    }
    assert!(with_extra_file("client/mods-state.json.txt", SHA_A).is_ok());
}

#[test]
fn binaries_under_mods_are_refused() {
    for path in [
        "client/mods/example-mod/x.dll",
        "client/mods/example-mod/x.EXE",
        "client/mods/example-mod/lib/x.so",
        "client/MODS/example-mod/x.dylib",
        "client/mods/loose.Dll",
    ] {
        assert!(is_forbidden(&with_extra_file(path, SHA_A)), "{path}");
    }
    assert!(with_extra_file("client/mods/example-mod/x.dll.txt", SHA_A).is_ok());
    assert!(with_extra_file("client/tools/helper.exe", SHA_A).is_ok(), "exes outside mods are fine");
    assert!(with_extra_file("client/libx.so", SHA_A).is_ok());
}

#[test]
fn loader_folders_and_files_are_refused() {
    for path in [
        "client/openloader/x.txt",
        "client/OpenLoader.dll",
        "client/OPENLOADER-2/x.txt",
        "client/d2rloader/config/x.toml",
        "client/D2RLoader/x.txt",
        "client/mods/example-mod/d2rloader",
        "client/sub/openloaderx",
    ] {
        assert!(is_forbidden(&with_extra_file(path, SHA_A)), "{path}");
    }
    assert!(with_extra_file("client/d2rloader.txt", SHA_A).is_ok(), "only a segment equal to d2rloader is refused");
    assert!(with_extra_file("client/myopenloader/x.txt", SHA_A).is_ok());
}

#[test]
fn dlls_need_an_exact_allow_list_entry() {
    assert!(with_extra_file("client/other/x.dll", SHA_A).is_err());
    assert!(is_forbidden(&with_extra_file("client/other/x.dll", SHA_A)));
    assert!(is_forbidden(&with_extra_file("client/X.DLL", SHA_A)));
    let allowed = brand_with(|v| {
        v["allowedDlls"] = json!([
            {"path": "client/dxcompiler.dll", "sha256": DLL_SHA},
            {"path": "client/runtime/helper.dll", "sha256": SHA_A},
            {"path": "client/mods/pack/x.dll", "sha256": SHA_A},
        ]);
    });
    assert!(with_extra_file_for(&allowed, "client/runtime/helper.dll", SHA_A).is_ok());
    assert!(with_extra_file_for(&allowed, "client/Runtime/Helper.DLL", SHA_A).is_ok(), "path match ignores case");
    assert!(is_forbidden(&with_extra_file_for(&allowed, "client/runtime/helper.dll", &"b".repeat(64))));
    assert!(is_forbidden(&with_extra_file_for(&allowed, "client/elsewhere/helper.dll", SHA_A)));
    assert!(is_forbidden(&with_extra_file_for(&allowed, "client/mods/pack/x.dll", SHA_A)), "mods never ship binaries");
}

#[test]
fn the_fixture_dll_passes_only_with_its_listed_sha() {
    assert!(parse_manifest(MANIFEST.as_bytes(), &brand()).is_ok());
    assert!(is_forbidden(&parse_with(|v| v["files"][2]["sha256"] = json!(SHA_A))));
    let no_dlls = brand_with(|v| v["allowedDlls"] = json!([]));
    assert!(is_forbidden(&parse_value(&base(), &no_dlls)));
}

// ---------------------------------------------------------------- empty folders

#[test]
fn empty_dirs_follow_the_path_rules() {
    assert!(
        parse_with(|v| v["emptyDirs"] = json!(["client/mods/example-mod/a", "client/mods/example-mod/a/b"])).is_ok()
    );
    for bad in ["client/../x", "x", "client/a:b", "client/NUL", "client\\x"] {
        assert!(is_unsafe_path(&parse_with(|v| v["emptyDirs"] = json!([bad]))), "{bad}");
    }
    assert!(is_forbidden(&parse_with(|v| v["emptyDirs"] = json!(["client/d2r-saves/new"]))));
    assert!(is_forbidden(&parse_with(|v| v["emptyDirs"] = json!(["client/openloader/plugins"]))));
}

#[test]
fn empty_dirs_cannot_clash_with_files_or_each_other() {
    assert!(matches!(parse_with(|v| v["emptyDirs"] = json!(["client/d2r-client.exe"])), Err(Error::Manifest(_))));
    assert!(matches!(parse_with(|v| v["emptyDirs"] = json!(["client/d2r-client.exe/sub"])), Err(Error::Manifest(_))));
    assert!(
        matches!(parse_with(|v| v["emptyDirs"] = json!(["client/mods/example-mod"])), Err(Error::Manifest(m)) if m.contains("contains files"))
    );
    assert!(
        matches!(parse_with(|v| v["emptyDirs"] = json!(["client/x", "client/X"])), Err(Error::Manifest(m)) if m.contains("duplicate"))
    );
}

// ---------------------------------------------------------------- check-manifest

#[test]
fn check_manifest_reports_a_clean_manifest() {
    let r = check_manifest(MANIFEST.as_bytes(), &brand()).unwrap();
    assert!(r.is_ok(), "{:?}", r.problems);
    assert_eq!((r.product.as_str(), r.version.as_str(), r.complete), ("example-mod", "0.3.0", true));
    assert_eq!((r.file_count, r.total_size), (5, 62));
}

#[test]
fn check_manifest_collects_every_problem() {
    let mut v = base();
    v["fileCount"] = json!(9);
    v["files"][0]["sha256"] = json!("bad");
    v["files"][1]["path"] = json!("client/../x");
    v["files"][3]["path"] = json!("client/d2r-saves/x.d2s");
    v["emptyDirs"] = json!(["nope"]);
    let r = check_manifest(v.to_string().as_bytes(), &brand()).unwrap();
    assert!(!r.is_ok());
    assert!(r.problems.len() >= 5, "{:?}", r.problems);
    let joined = r.problems.join("\n");
    for needle in ["sha256", "client/../x", "player data", "fileCount", "nope"] {
        assert!(joined.contains(needle), "'{needle}' missing from:\n{joined}");
    }
}

#[test]
fn check_manifest_reports_a_schema_mismatch_and_refuses_garbage() {
    let r = check_manifest(MANIFEST_V2.as_bytes(), &brand()).unwrap();
    assert_eq!((r.product.as_str(), r.version.as_str()), ("example-mod", "0.2.0"));
    assert!(r.problems[0].contains("schema version 2"));
    assert!(matches!(check_manifest(b"[]", &brand()), Err(Error::Manifest(_))));
    assert!(matches!(check_manifest(b"not json", &brand()), Err(Error::Manifest(_))));
    let mut v = base();
    v["product"] = json!("other-mod");
    assert!(!check_manifest(v.to_string().as_bytes(), &brand()).unwrap().is_ok());
}

// ---------------------------------------------------------------- channel file

#[test]
fn the_channel_file_parses() {
    let c = parse_channel(CHANNEL.as_bytes(), &brand()).unwrap();
    assert_eq!(c.version, "0.3.0");
    assert_eq!(c.manifest, "releases/0.3.0/release-manifest.json");
    assert!(c.launcher.is_empty());
    assert!(!serde_json::to_string(&c).unwrap().contains("\"launcher\""));
    assert_eq!(channel_path("stable"), "channels/stable.json");
}

#[test]
fn channel_file_supports_optional_launcher_block_and_validates_entries() {
    let mut v: Value = serde_json::from_str(CHANNEL).unwrap();
    v["launcher"] = json!({
        "windows-x64": { "version": "1.0.1", "path": "launcher/1.0.1/Example-Mod-Launcher.exe", "size": 2048, "sha256": SHA_A },
        "linux-x64":   { "version": "1.0.1", "path": "launcher/1.0.1/Example-Mod-Launcher", "size": 1024, "sha256": DLL_SHA }
    });
    let c = parse_channel(v.to_string().as_bytes(), &brand()).unwrap();
    assert_eq!(c.launcher.len(), 2);
    assert_eq!(c.launcher["linux-x64"].version, "1.0.1");

    let mut bad_ver = v.clone();
    bad_ver["launcher"]["linux-x64"]["version"] = json!("beta-foo");
    assert!(matches!(parse_channel(bad_ver.to_string().as_bytes(), &brand()), Err(Error::Manifest(_))));

    let mut bad_path = v.clone();
    bad_path["launcher"]["linux-x64"]["path"] = json!("../evil");
    assert!(matches!(parse_channel(bad_path.to_string().as_bytes(), &brand()), Err(Error::UnsafePath(_))));

    let mut bad_sha = v.clone();
    bad_sha["launcher"]["linux-x64"]["sha256"] = json!("NOTHEX");
    assert!(matches!(parse_channel(bad_sha.to_string().as_bytes(), &brand()), Err(Error::Manifest(_))));

    let mut bad_platform = v.clone();
    bad_platform["launcher"]["../bad"] = json!({ "version": "1.0.1", "path": "launcher/x", "size": 1, "sha256": SHA_A });
    assert!(matches!(parse_channel(bad_platform.to_string().as_bytes(), &brand()), Err(Error::Manifest(_))));
}

#[test]
fn channel_file_schema_mismatch_carries_valid_launcher_and_checks_product() {
    let mut v: Value = serde_json::from_str(CHANNEL).unwrap();
    v["schemaVersion"] = json!(4);
    v["launcher"] = json!({
        platform_key(): { "version": "2.0.0", "path": "launcher/2.0.0/Example-Mod-Launcher", "size": 42, "sha256": SHA_A }
    });
    match parse_channel(v.to_string().as_bytes(), &brand()) {
        Err(Error::SchemaVersion { found: 4, expected: 3, launcher: Some(entry) }) => {
            assert_eq!(entry.version, "2.0.0");
            assert_eq!(entry.path, "launcher/2.0.0/Example-Mod-Launcher");
        }
        other => panic!("{other:?}"),
    }

    let mut bad_entry = v.clone();
    bad_entry["launcher"][platform_key()]["path"] = json!("../escape");
    assert!(matches!(
        parse_channel(bad_entry.to_string().as_bytes(), &brand()),
        Err(Error::SchemaVersion { found: 4, expected: 3, launcher: None })
    ));

    let mut wrong_product = v.clone();
    wrong_product["product"] = json!("other-mod");
    assert!(matches!(
        parse_channel(wrong_product.to_string().as_bytes(), &brand()),
        Err(Error::ProductMismatch { .. })
    ));
}

#[test]
fn prefixed_prerelease_versions_parse_in_channel_and_manifest() {
    let brand = brand();
    let mut mv = base();
    mv["version"] = json!("beta-1.0.0");
    let manifest_bytes = mv.to_string().into_bytes();
    let parsed_manifest = parse_manifest(&manifest_bytes, &brand).unwrap();
    assert_eq!(parsed_manifest.version, "beta-1.0.0");

    let mut cv: Value = serde_json::from_str(CHANNEL).unwrap();
    cv["version"] = json!("beta-1.0.0");
    cv["manifest"] = json!("releases/beta-1.0.0/release-manifest.json");
    cv["manifestSha256"] = json!(sha256_hex(&manifest_bytes));
    let parsed_channel = parse_channel(cv.to_string().as_bytes(), &brand).unwrap();
    assert_eq!(parsed_channel.version, "beta-1.0.0");
    let verified = manifest_from_channel(&parsed_channel, &manifest_bytes, &brand).unwrap();
    assert_eq!(verified.version, "beta-1.0.0");
}

#[test]
fn bad_channel_files_are_refused() {
    let edit = |f: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(CHANNEL).unwrap();
        f(&mut v);
        parse_channel(v.to_string().as_bytes(), &brand())
    };
    assert!(matches!(
        edit(&|v| v["schemaVersion"] = json!(2)),
        Err(Error::SchemaVersion { found: 2, expected: 3, launcher: None })
    ));
    assert!(matches!(edit(&|v| v["product"] = json!("other-mod")), Err(Error::ProductMismatch { .. })));
    assert!(matches!(edit(&|v| v["manifest"] = json!("../x.json")), Err(Error::UnsafePath(_))));
    assert!(matches!(edit(&|v| v["manifest"] = json!("")), Err(Error::UnsafePath(_))));
    assert!(matches!(edit(&|v| v["manifestSha256"] = json!("ABC")), Err(Error::Manifest(_))));
    assert!(matches!(edit(&|v| v["version"] = json!("../1")), Err(Error::Manifest(_))));
    assert!(matches!(
        edit(&|v| {
            v.as_object_mut().unwrap().remove("manifest");
        }),
        Err(Error::Manifest(_))
    ));
    assert!(matches!(parse_channel(b"{", &brand()), Err(Error::Manifest(_))));
    assert!(matches!(parse_channel(b"{}", &brand()), Err(Error::Manifest(_))));
}

#[test]
fn the_manifest_must_match_the_channel_hash_and_version() {
    let brand = brand();
    let mut channel = parse_channel(CHANNEL.as_bytes(), &brand).unwrap();
    channel.manifest_sha256 = sha256_hex(MANIFEST.as_bytes());
    let m = manifest_from_channel(&channel, MANIFEST.as_bytes(), &brand).unwrap();
    assert_eq!(m.version, "0.3.0");
    let tampered = MANIFEST.replace("Example Mod", "Evil Mod");
    assert!(matches!(manifest_from_channel(&channel, tampered.as_bytes(), &brand), Err(Error::HashMismatch { .. })));
    channel.version = "0.4.0".into();
    assert!(
        matches!(manifest_from_channel(&channel, MANIFEST.as_bytes(), &brand), Err(Error::Manifest(m)) if m.contains("0.4.0"))
    );
}

#[test]
fn a_hash_checked_old_schema_manifest_still_offers_the_launcher() {
    let brand = brand();
    let mut channel = parse_channel(CHANNEL.as_bytes(), &brand).unwrap();
    channel.version = "0.2.0".into();
    channel.manifest_sha256 = sha256_hex(MANIFEST_V2.as_bytes());
    assert!(matches!(
        manifest_from_channel(&channel, MANIFEST_V2.as_bytes(), &brand),
        Err(Error::SchemaVersion { found: 2, launcher: Some(_), .. })
    ));
}

#[test]
fn complete_false_installs_only_outside_stable() {
    let mut m: ReleaseManifest = serde_json::from_str(MANIFEST).unwrap();
    assert!(installable_from_channel(&m, "stable") && installable_from_channel(&m, "test"));
    m.complete = false;
    assert!(!installable_from_channel(&m, "stable"));
    assert!(installable_from_channel(&m, "test"));
    assert!(installable_from_channel(&m, "nightly"));
}

// ---------------------------------------------------------------- site urls, objects, versions

#[test]
fn site_roots_end_with_a_slash() {
    assert_eq!(site_root("https://example.invalid/site").unwrap(), "https://example.invalid/site/");
    assert_eq!(site_root("https://example.invalid/site/").unwrap(), "https://example.invalid/site/");
    assert_eq!(site_root("http://example.invalid ").unwrap(), "http://example.invalid/");
    assert_eq!(site_root("file:///opt/site").unwrap(), "file:///opt/site/");
    assert_eq!(site_root("/opt/example site/#1").unwrap(), "file:///opt/example%20site/%231/");
    assert_eq!(site_root("D:\\site\\").unwrap(), "file:///D:/site/");
    assert_eq!(site_root("\\\\server\\share\\mod").unwrap(), "file://server/share/mod/");
    assert!(site_root("").is_err() && site_root("  ").is_err());
}

#[test]
fn urls_resolve_like_the_legacy_launcher() {
    let base = "https://example.invalid/site/";
    assert_eq!(resolve_url(base, "releases/1/x.json"), "https://example.invalid/site/releases/1/x.json");
    assert_eq!(resolve_url(base, "https://other.invalid/y"), "https://other.invalid/y");
    assert_eq!(resolve_url(base, "/root/y"), "https://example.invalid/root/y");
    assert_eq!(
        resolve_url("https://example.invalid/site/channels/a.json?x=1#f", "../x"),
        "https://example.invalid/site/channels/../x"
    );
    assert_eq!(resolve_url("file:///opt/site/", "objects/ab/abcd"), "file:///opt/site/objects/ab/abcd");
    assert_eq!(resolve_url("file:///opt/site/", "file:///elsewhere/x"), "file:///elsewhere/x");
}

#[test]
fn object_paths_use_the_first_two_hex_digits() {
    assert_eq!(object_path("objects/", SHA_A), format!("objects/ab/{SHA_A}"));
    assert_eq!(object_path("objects", SHA_A), format!("objects/ab/{SHA_A}"));
}

#[test]
fn equal_content_is_one_object() {
    let file = |p: &str, size, sha: &str| ManifestFile { path: p.into(), size, sha256: sha.into(), executable: false };
    let files = [file("client/a", 5, SHA_A), file("client/b", 7, DLL_SHA), file("client/c", 5, SHA_A)];
    let groups = group_objects(&files);
    assert_eq!(groups.len(), 2);
    assert_eq!((groups[0].sha256.as_str(), groups[0].size), (SHA_A, 5));
    assert_eq!(groups[0].paths, ["client/a", "client/c"]);
    assert_eq!(groups[1].paths, ["client/b"]);
    assert!(group_objects(&[]).is_empty());
}

#[test]
fn versions_compare_by_semver_and_the_legacy_rule() {
    use Ordering::{Equal, Greater, Less};
    let cases = [
        ("1.2.9", "1.2.10", Less),
        ("1.2.10", "1.2.9", Greater),
        ("0.3.0", "0.3.0", Equal),
        ("1.3.1", "1.3.1-beta", Greater),
        ("1.3.1-beta", "1.3.1", Less),
        ("1.3.1-alpha", "1.3.1-beta", Less),
        ("1.0.0-beta.2", "1.0.0-beta.11", Less),
        ("1.0.0+build5", "1.0.0+build9", Equal),
        ("v1.2.0", "1.2.0", Equal),
        ("2.0.0", "10.0.0", Less),
        ("1.2", "1.2.0", Equal),
        ("1.2", "1.2.1", Less),
        ("1.2.1-rc1", "1.2", Greater),
        ("1.3", "1.3-beta", Greater),
        ("1.3-alpha", "1.3-beta", Less),
        ("2026.12", "2026.9", Greater),
        ("v2", "1.9.9", Greater),
        ("1.0.0-rc.1", "1.0.0", Less),
        ("v1.0.0-rc1", "v1.0.0", Less),
        ("alpha-1.0.0", "beta-1.0.0", Less),
        ("beta-1.0.0", "rc-1.0.0", Less),
        ("rc-1.0.0", "1.0.0", Less),
        ("beta-1.0.0", "beta-1.0.1", Less),
        ("beta-1.0.1", "1.0.0", Less),
        ("BETA-1.0.0", "beta-1.0.0", Equal),
        ("1.0.0", "beta-2.0.0", Less),
        ("beta-2.0.0", "2.0.0", Less),
        ("beta-1.0.0-hotfix1", "beta-1.0.0", Less),
        ("beta-1.0.0-hotfix1", "beta-1.0.1", Less),
    ];
    for (a, b, expected) in cases {
        assert_eq!(compare_versions(a, b), expected, "{a} vs {b}");
        assert_eq!(compare_versions(b, a), expected.reverse(), "{b} vs {a}");
    }
}

#[test]
fn valid_and_invalid_version_strings() {
    for ok in [
        "1",
        "1.2",
        "1.0.0",
        "v1.0.0",
        "V2",
        "1.0.0-rc.1",
        "v1.0.0-rc1",
        "1.0.0+build5",
        "beta-1.0.0",
        "alpha-1.0.0",
        "rc-1.0.0",
        "preview-1.0.0",
        "dev-1.0.0",
        "BETA-1.0.1",
        "beta-1.0.0-hotfix1",
    ] {
        assert!(is_valid_version(ok), "expected valid: {ok:?}");
    }
    for bad in ["", "beta", "beta-", "-1.0.0", "beta-foo", "beta--1.0.0", "1.0/2", "../1.0", "1.0."] {
        assert!(!is_valid_version(bad), "expected invalid: {bad:?}");
    }
}

#[test]
fn schema_mismatch_requires_exact_product_match_for_launcher_update() {
    for missing_or_bad in [
        json!({"schemaVersion": 4, "launcher": {platform_key(): {"version": "2.0.0", "path": "launcher/2.0.0/bin", "size": 10, "sha256": SHA_A}}}),
        json!({"schemaVersion": 4, "product": null, "launcher": {platform_key(): {"version": "2.0.0", "path": "launcher/2.0.0/bin", "size": 10, "sha256": SHA_A}}}),
        json!({"schemaVersion": 4, "product": 123, "launcher": {platform_key(): {"version": "2.0.0", "path": "launcher/2.0.0/bin", "size": 10, "sha256": SHA_A}}}),
    ] {
        assert!(matches!(
            parse_channel(missing_or_bad.to_string().as_bytes(), &brand()),
            Err(Error::SchemaVersion { found: 4, expected: 3, launcher: None })
        ));
        assert!(matches!(
            parse_manifest(missing_or_bad.to_string().as_bytes(), &brand()),
            Err(Error::SchemaVersion { found: 4, expected: 3, launcher: None })
        ));
    }
}

#[test]
fn launcher_entries_require_semver_and_reject_percent_encoded_site_paths() {
    assert!(validate_site_path("launcher/1.0.0/%2e%2e/evil.exe").is_err());
    for bad_ver in ["beta-1.0.0", "1.0", "latest"] {
        let ch = json!({
            "schemaVersion": 3,
            "product": "example-mod",
            "version": "beta-1.0.0",
            "manifest": "releases/beta-1.0.0/release-manifest.json",
            "manifestSha256": SHA_A,
            "publishedAt": "2026-12-21T00:00:00Z",
            "launcher": {
                platform_key(): {
                    "version": bad_ver,
                    "path": format!("launcher/{bad_ver}/bin"),
                    "size": 10,
                    "sha256": SHA_A
                }
            }
        });
        assert!(parse_channel(ch.to_string().as_bytes(), &brand()).is_err(), "expected rejection for {bad_ver}");
    }
}
