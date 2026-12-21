use std::fs;
use std::path::{Path, PathBuf};

use launcher_core::brand::Brand;
use launcher_core::detect::{self, SIGN_IN_CLOCK_SLACK_SECS, SIGN_IN_MAX_AGE_SECS};
use launcher_core::error::Error;
use launcher_core::steam;
use launcher_core::types::SignInVerdict;
use serde_json::{json, Value};

const BRAND_EXAMPLE: &str = include_str!("../../../brand.example.json");
const BUILD_INFO_MULTI: &str = include_str!("fixtures/detect/build-info-multi.txt");
const BUILD_INFO_INACTIVE: &str = include_str!("fixtures/detect/build-info-inactive.txt");
const BUILD_INFO_NO_VERSION: &str = include_str!("fixtures/detect/build-info-no-version.txt");
const LIBS_NEW: &str = include_str!("fixtures/detect/libraryfolders-new.vdf");
const LIBS_LEGACY: &str = include_str!("fixtures/detect/libraryfolders-legacy.vdf");
const ACF_D2R: &str = include_str!("fixtures/detect/appmanifest-d2r.acf");
const ACF_OTHER: &str = include_str!("fixtures/detect/appmanifest-other.acf");
const REG_STRING: &str = include_str!("fixtures/detect/user-reg-string.reg");
const REG_WINE_FORMS: &str = include_str!("fixtures/detect/user-reg-wine-forms.reg");
const REG_DWORD: &str = include_str!("fixtures/detect/user-reg-dword.reg");
const REG_HEX_UTF16: &str = include_str!("fixtures/detect/user-reg-hex-utf16.reg");
const REG_HEX_ASCII: &str = include_str!("fixtures/detect/user-reg-hex-ascii.reg");
const REG_MISSING: &str = include_str!("fixtures/detect/user-reg-missing.reg");

const TS: i64 = 1_700_000_000;
const DAY: i64 = 86_400;

fn brand_with_protected(paths: &[&str]) -> Brand {
    let mut v: Value = serde_json::from_str(BRAND_EXAMPLE).unwrap();
    v["protectedPaths"] = json!(paths);
    Brand::from_str(&v.to_string()).unwrap()
}

fn example_brand() -> Brand {
    brand_with_protected(&[])
}

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"x").unwrap();
}

fn fake_d2r(dir: &Path) {
    touch(&dir.join("D2R.exe"));
    fs::create_dir_all(dir.join("Data")).unwrap();
    fs::write(dir.join(".build.info"), BUILD_INFO_MULTI).unwrap();
}

fn refused(result: Result<impl std::fmt::Debug, Error>) -> String {
    match result {
        Err(Error::Refused(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// ---------------------------------------------------------------- folder validation

#[test]
fn accepts_a_d2r_tree_and_reads_its_build_info() {
    let dir = tempfile::tempdir().unwrap();
    fake_d2r(dir.path());
    let info = detect::validate_d2r_dir(dir.path()).unwrap().expect("build info");
    assert_eq!(info.version, "1.6.95032");
    assert_eq!(info.build, "95032");
    assert_eq!(info.branch, "us");
}

#[test]
fn accepts_a_tree_with_unreadable_build_info_content() {
    let dir = tempfile::tempdir().unwrap();
    fake_d2r(dir.path());
    fs::write(dir.path().join(".build.info"), "garbage\n").unwrap();
    assert_eq!(detect::validate_d2r_dir(dir.path()).unwrap(), None);
}

#[test]
fn accepts_a_d2r_tree_without_build_info() {
    let dir = tempfile::tempdir().unwrap();
    fake_d2r(dir.path());
    fs::remove_file(dir.path().join(".build.info")).unwrap();
    assert_eq!(detect::validate_d2r_dir(dir.path()).unwrap(), None);
    let found = detect::detect_from_roots(&[(dir.path(), "default")], &example_brand());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].build_info, None);
}

#[test]
fn file_names_match_case_insensitively() {
    let dir = tempfile::tempdir().unwrap();
    touch(&dir.path().join("d2r.EXE"));
    fs::create_dir_all(dir.path().join("data")).unwrap();
    fs::write(dir.path().join(".BUILD.INFO"), BUILD_INFO_MULTI).unwrap();
    let info = detect::validate_d2r_dir(dir.path()).unwrap().expect("build info");
    assert_eq!(info.build, "95032");
}

#[test]
fn each_missing_piece_is_named_in_the_refusal() {
    for (skip, needle) in [("D2R.exe", "D2R.exe"), ("Data", "Data/")] {
        let dir = tempfile::tempdir().unwrap();
        fake_d2r(dir.path());
        let target = dir.path().join(skip);
        if target.is_dir() {
            fs::remove_dir_all(&target).unwrap();
        } else {
            fs::remove_file(&target).unwrap();
        }
        let msg = refused(detect::validate_d2r_dir(dir.path()));
        assert!(msg.contains(needle), "'{msg}' lacks '{needle}'");
        assert!(!msg.contains(".build.info"), "'{msg}' must not demand .build.info");
    }
}

#[test]
fn data_must_be_a_folder_and_exe_a_file() {
    let dir = tempfile::tempdir().unwrap();
    fake_d2r(dir.path());
    fs::remove_dir_all(dir.path().join("Data")).unwrap();
    fs::write(dir.path().join("Data"), b"file").unwrap();
    assert!(matches!(detect::validate_d2r_dir(dir.path()), Err(Error::Refused(_))));
}

#[test]
fn a_missing_or_file_path_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(detect::validate_d2r_dir(&dir.path().join("nope")), Err(Error::Refused(_))));
    touch(&dir.path().join("file"));
    assert!(matches!(detect::validate_d2r_dir(&dir.path().join("file")), Err(Error::Refused(_))));
}

#[test]
fn classic_diablo_ii_folders_are_refused_by_name() {
    for exe in ["Diablo II.exe", "Game.exe"] {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join(exe));
        touch(&dir.path().join("d2data.mpq"));
        let msg = refused(detect::validate_d2r_dir(dir.path()));
        assert!(msg.contains("classic Diablo II"), "{msg}");
    }
}

#[test]
fn a_d2r_folder_with_classic_leftovers_is_still_accepted() {
    let dir = tempfile::tempdir().unwrap();
    fake_d2r(dir.path());
    touch(&dir.path().join("Game.exe"));
    touch(&dir.path().join("d2data.mpq"));
    assert!(detect::validate_d2r_dir(dir.path()).is_ok());
}

#[test]
fn is_protected_matches_any_component_run_case_insensitively() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("Official Launcher").join("Saves").join("Diablo II Resurrected");
    fake_d2r(&game);
    assert!(detect::is_protected(&game, &brand_with_protected(&["official launcher"])));
    assert!(detect::is_protected(&game, &brand_with_protected(&["diablo ii resurrected"])));
    assert!(detect::is_protected(&game, &brand_with_protected(&[&dir.path().join("OFFICIAL LAUNCHER").to_string_lossy()])));
    assert!(detect::is_protected(&game, &brand_with_protected(&["Official Launcher\\Saves"])));
    assert!(!detect::is_protected(&game, &example_brand()));
}

#[test]
fn multi_component_and_rooted_entries_refuse_the_folder_and_everything_below() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("Official Launcher").join("Saves").join("Diablo II Resurrected");
    fake_d2r(&game);
    let rooted = dir.path().join("OFFICIAL LAUNCHER").to_string_lossy().into_owned();
    for entry in ["Official Launcher\\Saves", "official launcher/saves", rooted.as_str()] {
        let brand = brand_with_protected(&[entry]);
        let msg = refused(detect::validate_d2r_dir_for_brand(&game, &brand));
        assert!(msg.contains("protected"), "{entry}: {msg}");
        assert!(detect::detect_from_roots(&[(&game, "default")], &brand).is_empty(), "{entry}");
    }
    assert!(detect::validate_d2r_dir_for_brand(&game, &example_brand()).is_ok());
}

#[test]
fn a_bare_entry_refuses_only_a_folder_of_that_name() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("Diablo II");
    fake_d2r(&blocked);
    let brand = brand_with_protected(&["diablo ii"]);
    let msg = refused(detect::validate_d2r_dir_for_brand(&blocked, &brand));
    assert!(msg.contains("protected"), "{msg}");
    assert!(detect::detect_from_roots(&[(&blocked, "default")], &brand).is_empty());
}

#[test]
fn a_bare_entry_as_parent_does_not_refuse_a_d2r_folder_inside_it() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("Diablo II").join("Diablo II Resurrected");
    fake_d2r(&game);
    let brand = brand_with_protected(&["Diablo II"]);
    assert!(detect::is_protected(&game, &brand), "is_protected stays strict");
    assert!(!detect::is_protected_d2r_dir(&game, &brand));
    assert!(detect::validate_d2r_dir_for_brand(&game, &brand).is_ok());
    let found = detect::detect_from_roots(&[(&game, "default")], &brand);
    assert_eq!(found.len(), 1);
}

#[test]
fn protection_matches_whole_components_only() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("Official Launcher Extras");
    fake_d2r(&game);
    assert!(!detect::is_protected(&game, &brand_with_protected(&["official launcher"])));
    assert!(!detect::is_protected_d2r_dir(&game, &brand_with_protected(&["official launcher"])));
}

#[test]
fn an_env_prefixed_entry_matches_literally_and_after_expansion() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("ProtectedApp").join("Diablo II Resurrected");
    fake_d2r(&game);
    std::env::set_var("LAUNCHER_TEST_PROTECTED_BASE", dir.path());
    let brand = brand_with_protected(&["%LAUNCHER_TEST_PROTECTED_BASE%\\ProtectedApp"]);
    assert!(detect::is_protected(&game, &brand));
    assert!(detect::is_protected_d2r_dir(&game, &brand));
    assert!(detect::detect_from_roots(&[(&game, "default")], &brand).is_empty());

    std::env::set_var("LAUNCHER_TEST_PROTECTED_TRAILING", format!("{}/", dir.path().display()));
    let trailing = brand_with_protected(&["%LAUNCHER_TEST_PROTECTED_TRAILING%\\ProtectedApp"]);
    assert!(detect::is_protected(&game, &trailing));
    assert!(detect::is_protected_d2r_dir(&game, &trailing));

    let literal = brand_with_protected(&["%LOCALAPPDATA%\\ProtectedApp"]);
    let literal_game = dir.path().join("%LOCALAPPDATA%").join("ProtectedApp").join("Diablo II Resurrected");
    fake_d2r(&literal_game);
    assert!(detect::is_protected_d2r_dir(&literal_game, &literal));
}

#[cfg(unix)]
#[test]
fn a_symlink_into_a_protected_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("Protected Folder").join("sub").join("game");
    fake_d2r(&real);
    let link = dir.path().join("innocent");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let bare = brand_with_protected(&["protected folder"]);
    assert!(detect::is_protected(&link, &bare));
    let nested = brand_with_protected(&["Protected Folder\\sub"]);
    assert!(detect::is_protected(&link, &nested));
    assert!(detect::is_protected_d2r_dir(&link, &nested), "path-run entries refuse symlinks under them");
    assert!(detect::detect_from_roots(&[(&link, "default")], &nested).is_empty());
}

#[cfg(unix)]
#[test]
fn a_symlink_to_a_folder_with_a_protected_leaf_name_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("Diablo II");
    fake_d2r(&real);
    let link = dir.path().join("innocent");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let brand = brand_with_protected(&["Diablo II"]);
    assert!(detect::is_protected_d2r_dir(&link, &brand));
    assert!(detect::detect_from_roots(&[(&link, "default")], &brand).is_empty());
}

// ---------------------------------------------------------------- detect_from_roots

#[test]
fn detect_from_roots_keeps_valid_roots_in_order_with_their_source() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b, bad) = (dir.path().join("a"), dir.path().join("b"), dir.path().join("bad"));
    fake_d2r(&a);
    fake_d2r(&b);
    fs::create_dir_all(&bad).unwrap();
    let found = detect::detect_from_roots(&[(&b, "steam"), (&bad, "settings"), (&a, "default")], &example_brand());
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].path.as_path(), found[0].source.as_str()), (b.as_path(), "steam"));
    assert_eq!((found[1].path.as_path(), found[1].source.as_str()), (a.as_path(), "default"));
    assert_eq!(found[0].build_info.as_ref().unwrap().build, "95032");
}

#[test]
fn detect_from_roots_drops_duplicates_through_dot_segments_and_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    fake_d2r(&game);
    let dotted = dir.path().join("other").join("..").join("game");
    fs::create_dir_all(dir.path().join("other")).unwrap();
    let mut roots: Vec<(PathBuf, &str)> =
        vec![(game.clone(), "default"), (dotted, "settings"), (game.clone(), "steam")];
    #[cfg(unix)]
    {
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&game, &link).unwrap();
        roots.push((link, "prefix"));
    }
    let found = detect::detect_from_roots(&roots, &example_brand());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, game);
    assert_eq!(found[0].source, "default");
}

#[test]
fn detect_from_roots_skips_classic_and_protected_roots() {
    let dir = tempfile::tempdir().unwrap();
    let classic = dir.path().join("classic");
    touch(&classic.join("Game.exe"));
    touch(&classic.join("d2data.mpq"));
    let blocked = dir.path().join("Blocked").join("game");
    fake_d2r(&blocked);
    let found = detect::detect_from_roots(
        &[(&classic, "default"), (&blocked, "default")],
        &brand_with_protected(&["blocked/game"]),
    );
    assert!(found.is_empty());
}

// ---------------------------------------------------------------- .build.info

#[test]
fn build_info_selects_the_active_row() {
    let info = detect::parse_build_info(BUILD_INFO_MULTI).unwrap();
    assert_eq!((info.version.as_str(), info.build.as_str(), info.branch.as_str()), ("1.6.95032", "95032", "us"));
    assert_eq!(info.raw, BUILD_INFO_MULTI);
}

#[test]
fn build_info_falls_back_to_the_first_row_when_none_is_active() {
    let info = detect::parse_build_info(BUILD_INFO_INACTIVE).unwrap();
    assert_eq!((info.version.as_str(), info.build.as_str(), info.branch.as_str()), ("3.4.90001", "90001", "us"));
}

#[test]
fn build_info_without_a_version_column_or_rows_is_none() {
    assert_eq!(detect::parse_build_info(BUILD_INFO_NO_VERSION), None);
    assert_eq!(detect::parse_build_info(""), None);
    assert_eq!(detect::parse_build_info("Branch!STRING:0|Version!STRING:0\n"), None);
}

#[test]
fn build_info_without_an_active_column_takes_the_first_row() {
    let info = detect::parse_build_info("Version!STRING:0|Branch!STRING:0\n3.4.95032|eu\n").unwrap();
    assert_eq!((info.version.as_str(), info.build.as_str(), info.branch.as_str()), ("3.4.95032", "95032", "eu"));
}

#[test]
fn read_build_info_reads_the_file_and_never_blocks_on_its_value() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(detect::read_build_info(dir.path()), None);
    fs::write(dir.path().join(".build.info"), "Version!STRING:0|Active!DEC:1\n9.9.1|1\n").unwrap();
    assert_eq!(detect::read_build_info(dir.path()).unwrap().build, "1");
}

// ---------------------------------------------------------------- sign-in info

#[test]
fn sign_in_missing() {
    let info = detect::sign_in_info(None, TS);
    assert_eq!(info.verdict, SignInVerdict::Missing);
    assert_eq!((info.account_ts, info.age_days), (None, None));
    assert!(info.message.contains("Battle.net"));
}

#[test]
fn sign_in_valid_up_to_exactly_thirty_days() {
    let fresh = detect::sign_in_info(Some(TS), TS);
    assert_eq!((fresh.verdict, fresh.age_days), (SignInVerdict::Valid, Some(0)));
    assert!(fresh.message.contains("today"), "{}", fresh.message);
    let edge = detect::sign_in_info(Some(TS), TS + SIGN_IN_MAX_AGE_SECS);
    assert_eq!((edge.verdict, edge.age_days), (SignInVerdict::Valid, Some(30)));
    let one = detect::sign_in_info(Some(TS), TS + DAY);
    assert!(one.message.contains("1 day ago"), "{}", one.message);
}

#[test]
fn sign_in_expired_after_thirty_days() {
    let info = detect::sign_in_info(Some(TS), TS + SIGN_IN_MAX_AGE_SECS + 1);
    assert_eq!((info.verdict, info.age_days, info.account_ts), (SignInVerdict::Expired, Some(30), Some(TS)));
    let old = detect::sign_in_info(Some(TS), TS + 100 * DAY);
    assert_eq!((old.verdict, old.age_days), (SignInVerdict::Expired, Some(100)));
    assert!(old.message.contains("100 days"), "{}", old.message);
}

#[test]
fn sign_in_clock_skew_beyond_one_day_ahead() {
    let ok = detect::sign_in_info(Some(TS + SIGN_IN_CLOCK_SLACK_SECS), TS);
    assert_eq!(ok.verdict, SignInVerdict::Valid);
    assert_eq!(ok.age_days, Some(0));
    let skew = detect::sign_in_info(Some(TS + SIGN_IN_CLOCK_SLACK_SECS + 1), TS);
    assert_eq!((skew.verdict, skew.age_days), (SignInVerdict::ClockSkew, None));
    assert!(skew.message.contains("clock"), "{}", skew.message);
}

#[test]
fn seam_wrapper_agrees_with_sign_in_info() {
    for ts in [None, Some(TS), Some(TS - 40 * DAY), Some(TS + 5 * DAY)] {
        assert_eq!(detect::sign_in_from_account_ts(ts, TS), detect::sign_in_info(ts, TS));
    }
}

// ---------------------------------------------------------------- user.reg

#[test]
fn user_reg_string_value() {
    assert_eq!(detect::parse_wine_user_reg_account_ts(REG_STRING), Some(TS));
}

#[test]
fn user_reg_section_and_key_match_case_insensitively_with_typed_strings() {
    assert_eq!(detect::parse_wine_user_reg_account_ts(REG_WINE_FORMS), Some(1_700_000_200));
}

#[test]
fn user_reg_dword_value() {
    assert_eq!(detect::parse_wine_user_reg_account_ts(REG_DWORD), Some(TS));
}

#[test]
fn user_reg_hex_values_ascii_and_utf16_with_continuation() {
    assert_eq!(detect::parse_wine_user_reg_account_ts(REG_HEX_UTF16), Some(TS));
    assert_eq!(detect::parse_wine_user_reg_account_ts(REG_HEX_ASCII), Some(TS));
}

#[test]
fn user_reg_qword_value() {
    let text = "[Software\\\\Blizzard Entertainment\\\\Battle.net\\\\Launch Options\\\\OSI] 1\n\"ACCOUNT_TS\"=hex(b):00,f1,53,65,00,00,00,00\n";
    assert_eq!(detect::parse_wine_user_reg_account_ts(text), Some(TS));
}

#[test]
fn user_reg_without_the_value_or_section_is_none() {
    assert_eq!(detect::parse_wine_user_reg_account_ts(REG_MISSING), None);
    assert_eq!(detect::parse_wine_user_reg_account_ts(""), None);
}

#[test]
fn user_reg_ignores_a_value_in_another_section_and_bad_numbers() {
    let wrong_section = "[Software\\\\Other] 1\n\"ACCOUNT_TS\"=\"1700000000\"\n";
    assert_eq!(detect::parse_wine_user_reg_account_ts(wrong_section), None);
    for bad in ["\"ACCOUNT_TS\"=\"-5\"", "\"ACCOUNT_TS\"=\"12ab\"", "\"ACCOUNT_TS\"=\"\"", "\"ACCOUNT_TS\"=dword:zz"] {
        let text = format!("[Software\\\\Blizzard Entertainment\\\\Battle.net\\\\Launch Options\\\\OSI] 1\n{bad}\n");
        assert_eq!(detect::parse_wine_user_reg_account_ts(&text), None, "{bad}");
    }
}

#[test]
fn user_reg_from_a_file_drives_the_sign_in_verdicts() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(detect::read_wine_user_reg_account_ts(&dir.path().join("user.reg")), None);
    let path = dir.path().join("user.reg");
    fs::write(&path, REG_STRING).unwrap();
    let ts = detect::read_wine_user_reg_account_ts(&path);
    assert_eq!(ts, Some(TS));
    assert_eq!(detect::sign_in_info(ts, TS + 3 * DAY).verdict, SignInVerdict::Valid);
    assert_eq!(detect::sign_in_info(ts, TS + 45 * DAY).verdict, SignInVerdict::Expired);
    assert_eq!(detect::sign_in_info(ts, TS - 3 * DAY).verdict, SignInVerdict::ClockSkew);
    fs::write(&path, REG_MISSING).unwrap();
    assert_eq!(detect::sign_in_info(detect::read_wine_user_reg_account_ts(&path), TS).verdict, SignInVerdict::Missing);
}

// ---------------------------------------------------------------- steam

#[test]
fn library_folders_new_format_reads_path_entries_and_unescapes_backslashes() {
    let libs = steam::parse_library_folders(LIBS_NEW);
    assert_eq!(libs, [PathBuf::from("/opt/example/steam"), PathBuf::from(r"C:\Games\Steam")]);
}

#[test]
fn library_folders_legacy_format_reads_numeric_values() {
    let libs = steam::parse_library_folders(LIBS_LEGACY);
    assert_eq!(libs, [PathBuf::from(r"D:\SteamLibrary"), PathBuf::from("/opt/example/library2")]);
}

#[test]
fn library_folders_handles_comments_duplicates_and_garbage() {
    let text = "\u{feff}// c\n\"libraryfolders\" { \"0\" { \"path\" \"/opt/example/a\" } \"1\" { \"path\" \"/opt/example/a\" } \"2\" { \"label\" \"x\" } }";
    assert_eq!(steam::parse_library_folders(text), [PathBuf::from("/opt/example/a")]);
    assert!(steam::parse_library_folders("").is_empty());
    assert!(steam::parse_library_folders("\"libraryfolders\" {").is_empty());
    assert!(steam::parse_library_folders("}}} \"x\"").is_empty());
}

#[test]
fn app_manifest_name_and_installdir() {
    assert_eq!(
        steam::parse_app_manifest(ACF_D2R),
        Some(("Diablo II: Resurrected".to_string(), "Diablo II Resurrected".to_string()))
    );
    assert_eq!(steam::parse_app_manifest("\"AppState\" { \"name\" \"x\" }"), None);
    assert_eq!(steam::parse_app_manifest("not vdf"), None);
}

#[test]
fn game_name_matching_ignores_case_and_punctuation() {
    for yes in ["Diablo II: Resurrected", "diablo ii resurrected", "Diablo 2 Resurrected", "DIABLO II - RESURRECTED"] {
        assert!(steam::is_d2r_name(yes), "{yes}");
    }
    for no in ["Diablo II", "Diablo III", "Diablo IV", "Resurrected", ""] {
        assert!(!steam::is_d2r_name(no), "{no}");
    }
}

fn steam_library(root: &Path, apps: &[(&str, &str)]) {
    for (file, text) in apps {
        let path = root.join("steamapps").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

#[test]
fn find_d2r_in_library_uses_the_manifest_install_dir() {
    let dir = tempfile::tempdir().unwrap();
    steam_library(dir.path(), &[("appmanifest_1000001.acf", ACF_OTHER), ("appmanifest_1000000.acf", ACF_D2R)]);
    assert_eq!(
        steam::find_d2r_in_library(dir.path()),
        Some(dir.path().join("steamapps").join("common").join("Diablo II Resurrected"))
    );
    let other = tempfile::tempdir().unwrap();
    steam_library(other.path(), &[("appmanifest_1000001.acf", ACF_OTHER)]);
    assert_eq!(steam::find_d2r_in_library(other.path()), None);
    assert_eq!(steam::find_d2r_in_library(&other.path().join("missing")), None);
}

#[test]
fn find_d2r_in_library_rejects_an_install_dir_that_escapes() {
    let dir = tempfile::tempdir().unwrap();
    let evil = ACF_D2R.replace("Diablo II Resurrected", "../../outside");
    steam_library(dir.path(), &[("appmanifest_1.acf", &evil)]);
    assert_eq!(steam::find_d2r_in_library(dir.path()), None);
}

#[test]
fn find_d2r_in_steam_root_walks_every_listed_library_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("steam");
    let extra = dir.path().join("library2");
    steam_library(&extra, &[("appmanifest_1000000.acf", ACF_D2R)]);
    let vdf = format!(
        "\"libraryfolders\"\n{{\n\"0\" {{ \"path\" \"{r}\" }}\n\"1\" {{ \"path\" \"{e}\" }}\n\"2\" {{ \"path\" \"{e}\" }}\n}}\n",
        r = root.to_string_lossy().replace('\\', "\\\\"),
        e = extra.to_string_lossy().replace('\\', "\\\\"),
    );
    steam_library(&root, &[("libraryfolders.vdf", &vdf), ("appmanifest_1000001.acf", ACF_OTHER)]);
    let found = steam::find_d2r_in_steam_root(&root);
    assert_eq!(found, [extra.join("steamapps").join("common").join("Diablo II Resurrected")]);
}

#[test]
fn find_d2r_in_steam_root_without_libraries_is_empty_and_the_root_itself_counts() {
    let dir = tempfile::tempdir().unwrap();
    assert!(steam::find_d2r_in_steam_root(dir.path()).is_empty());
    steam_library(dir.path(), &[("appmanifest_1000000.acf", ACF_D2R)]);
    assert_eq!(steam::find_d2r_in_steam_root(dir.path()).len(), 1);
}

#[test]
fn steam_found_folder_validates_like_any_other_root() {
    let dir = tempfile::tempdir().unwrap();
    steam_library(dir.path(), &[("appmanifest_1000000.acf", ACF_D2R)]);
    let game = steam::find_d2r_in_steam_root(dir.path()).remove(0);
    assert!(
        detect::detect_from_roots(&[(&game, "steam")], &example_brand()).is_empty(),
        "stale manifest: no folder yet"
    );
    fake_d2r(&game);
    let found = detect::detect_from_roots(&[(&game, "steam")], &example_brand());
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].source, "steam");
}
