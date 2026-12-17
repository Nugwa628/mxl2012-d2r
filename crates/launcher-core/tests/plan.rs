use std::fs;
use std::path::Path;
use std::sync::Mutex;

use filetime::{set_file_mtime, FileTime};
use launcher_core::brand::Brand;
use launcher_core::error::Error;
use launcher_core::events::{Cancel, Event, FnSink, NullSink};
use launcher_core::plan::{make_plan, plan_install};
use launcher_core::types::*;
use launcher_core::verify::{
    check_file, hash_file, matches_fast_path, mtime_secs, sha256_bytes, sha256_file, sha256_hex, verify_install,
    FileState,
};
use serde_json::{json, Value};

const BRAND: &str = include_str!("../../../brand.example.json");
const MANIFEST: &str = include_str!("fixtures/manifest/release-manifest.json");
const MTIME: i64 = 1_767_225_600;

fn brand() -> Brand {
    Brand::from_str(BRAND).unwrap()
}

fn manifest_of(files: &[(&str, &[u8])], empty_dirs: &[&str]) -> ReleaseManifest {
    let mut v: Value = serde_json::from_str(MANIFEST).unwrap();
    v["files"] = files.iter().map(|(p, c)| json!({"path": p, "size": c.len(), "sha256": sha256_bytes(c)})).collect();
    v["fileCount"] = json!(files.len());
    v["totalSize"] = json!(files.iter().map(|f| f.1.len()).sum::<usize>());
    v["emptyDirs"] = json!(empty_dirs);
    serde_json::from_value(v).unwrap()
}

fn write(dir: &Path, rel: &str, content: &[u8]) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, content).unwrap();
    set_file_mtime(&path, FileTime::from_unix_time(MTIME, 0)).unwrap();
}

fn write_all(dir: &Path, files: &[(&str, &[u8])]) {
    for (path, content) in files {
        write(dir, path, content);
    }
}

/// What a finished install of `files` leaves in the state file.
fn record_of(dir: &Path, files: &[(&str, &[u8])]) -> InstalledRecord {
    InstalledRecord {
        version: "0.2.0".into(),
        marker_id: "marker-1".into(),
        launch: LaunchConfig::default(),
        files: files
            .iter()
            .map(|(p, c)| InstalledFileRecord {
                path: (*p).into(),
                size: c.len() as u64,
                mtime: fs::metadata(dir.join(p)).map_or(MTIME, |m| mtime_secs(&m)),
                sha256: sha256_bytes(c),
            })
            .collect(),
    }
}

fn paths(files: &[ManifestFile]) -> Vec<&str> {
    files.iter().map(|f| f.path.as_str()).collect()
}

const A: &[u8] = b"alpha-content";
const B: &[u8] = b"beta";
const C: &[u8] = b"gamma gamma";

fn release() -> Vec<(&'static str, &'static [u8])> {
    vec![("client/a.bin", A), ("client/mods/example-mod/b.txt", B), ("client/mods/example-mod/c.txt", C)]
}

// ---------------------------------------------------------------- plans

#[test]
fn a_fresh_install_fetches_everything() {
    let dir = tempfile::tempdir().unwrap();
    let m = manifest_of(&release(), &["client/mods/example-mod/data/empty"]);
    let plan = plan_install(&m, None, dir.path(), InstallMode::Install, &brand()).unwrap();
    assert_eq!(paths(&plan.fetch), ["client/a.bin", "client/mods/example-mod/b.txt", "client/mods/example-mod/c.txt"]);
    assert!(plan.keep.is_empty() && plan.remove.is_empty() && plan.foreign.is_empty());
    assert_eq!(plan.bytes_to_fetch, (A.len() + B.len() + C.len()) as u64);
    assert_eq!(plan.total_bytes, plan.bytes_to_fetch);
    assert_eq!(plan.empty_dirs, ["client/mods/example-mod/data/empty"]);
}

#[test]
fn an_up_to_date_install_keeps_everything() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let m = manifest_of(&release(), &[]);
    let record = record_of(dir.path(), &release());
    for mode in [InstallMode::Install, InstallMode::Update, InstallMode::Repair] {
        let plan = plan_install(&m, Some(&record), dir.path(), mode, &brand()).unwrap();
        assert!(plan.fetch.is_empty(), "{mode:?}");
        assert_eq!(plan.keep.len(), 3);
        assert_eq!(plan.bytes_to_fetch, 0);
        assert_eq!(plan.total_bytes, (A.len() + B.len() + C.len()) as u64);
    }
}

#[test]
fn without_a_record_the_files_are_hashed() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "client/a.bin", A);
    write(dir.path(), "client/mods/example-mod/b.txt", b"BETA"); // same size, other content
    let m = manifest_of(&release(), &[]);
    for mode in [InstallMode::Install, InstallMode::Update] {
        let plan = plan_install(&m, None, dir.path(), mode, &brand()).unwrap();
        assert_eq!(paths(&plan.keep), ["client/a.bin"]);
        assert_eq!(paths(&plan.fetch), ["client/mods/example-mod/b.txt", "client/mods/example-mod/c.txt"]);
    }
}

#[test]
fn an_update_fetches_changed_resized_and_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let old = [("client/a.bin", A), ("client/mods/example-mod/b.txt", B), ("client/mods/example-mod/c.txt", C)];
    write_all(dir.path(), &old);
    let record = record_of(dir.path(), &old);
    let new_a: &[u8] = b"alpha-CONTENT"; // same size as A
    let new_b: &[u8] = b"beta, longer";
    let m = manifest_of(
        &[
            ("client/a.bin", new_a),
            ("client/mods/example-mod/b.txt", new_b),
            ("client/mods/example-mod/c.txt", C),
            ("client/new.txt", B),
        ],
        &[],
    );
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert_eq!(paths(&plan.keep), ["client/mods/example-mod/c.txt"]);
    assert_eq!(paths(&plan.fetch), ["client/a.bin", "client/mods/example-mod/b.txt", "client/new.txt"]);
    assert_eq!(plan.bytes_to_fetch, (new_a.len() + new_b.len() + B.len()) as u64);
}

#[test]
fn update_trusts_size_and_mtime_but_repair_hashes() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let record = record_of(dir.path(), &release());
    // Corrupt a file but keep its size and mtime.
    write(dir.path(), "client/a.bin", b"alpha-c0ntent");
    let m = manifest_of(&release(), &[]);
    let update = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert!(update.fetch.is_empty(), "fast path keeps a file that looks unchanged");
    let repair = plan_install(&m, Some(&record), dir.path(), InstallMode::Repair, &brand()).unwrap();
    assert_eq!(paths(&repair.fetch), ["client/a.bin"]);
    assert_eq!(repair.keep.len(), 2);
}

#[test]
fn a_touched_file_is_rehashed_and_kept_when_identical() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let record = record_of(dir.path(), &release());
    set_file_mtime(dir.path().join("client/a.bin"), FileTime::from_unix_time(MTIME + 500, 0)).unwrap();
    let m = manifest_of(&release(), &[]);
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert!(plan.fetch.is_empty());
    assert_eq!(plan.keep.len(), 3);
}

#[test]
fn a_record_of_other_content_does_not_vouch_for_the_new_release() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let record = record_of(dir.path(), &release());
    let new_a: &[u8] = b"alpha-CONTENT"; // same size and untouched mtime, but another hash than the record's
    let m = manifest_of(&[("client/a.bin", new_a)], &[]);
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert_eq!(paths(&plan.fetch), ["client/a.bin"]);
}

#[test]
fn a_directory_or_symlink_in_place_of_a_file_is_fetched() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("client/a.bin")).unwrap();
    write(dir.path(), "client/real.txt", B);
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path().join("client/real.txt"), dir.path().join("client/link.txt")).unwrap();
    let m = manifest_of(&[("client/a.bin", A), ("client/link.txt", B)], &[]);
    for mode in [InstallMode::Install, InstallMode::Repair] {
        let plan = plan_install(&m, None, dir.path(), mode, &brand()).unwrap();
        #[cfg(unix)]
        assert_eq!(plan.fetch.len(), 2, "{mode:?}");
        #[cfg(not(unix))]
        assert_eq!(plan.fetch.len(), 1, "{mode:?}");
    }
}

#[test]
fn an_update_removes_only_what_the_previous_record_lists() {
    let dir = tempfile::tempdir().unwrap();
    let old = [("client/a.bin", A), ("client/old/z.txt", B), ("client/old/y.txt", C)];
    write_all(dir.path(), &old);
    write(dir.path(), "client/user-added.txt", b"mine");
    let record = record_of(dir.path(), &old);
    let m = manifest_of(&[("client/a.bin", A)], &[]);
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert_eq!(plan.remove, ["client/old/y.txt", "client/old/z.txt"]);
    assert_eq!(plan.foreign, ["client/user-added.txt"]);
    assert_eq!(paths(&plan.keep), ["client/a.bin"]);
}

#[test]
fn without_a_record_nothing_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "client/stray.dll", b"stray");
    write(dir.path(), "client/sub/other.txt", b"x");
    let m = manifest_of(&[("client/a.bin", A)], &[]);
    let plan = plan_install(&m, None, dir.path(), InstallMode::Install, &brand()).unwrap();
    assert!(plan.remove.is_empty());
    assert_eq!(plan.foreign, ["client/stray.dll", "client/sub/other.txt"]);
    assert!(dir.path().join("client/stray.dll").exists(), "planning never touches the disk");
}

#[test]
fn foreign_files_are_reported_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    write(dir.path(), "client/readme-mine.txt", b"x");
    write(dir.path(), "client/mods/other-mod/mod.toml", b"x");
    write(dir.path(), "client/mods/example-mod/extra.cfg", b"x");
    let record = record_of(dir.path(), &release());
    let m = manifest_of(&release(), &[]);
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert_eq!(
        plan.foreign,
        ["client/mods/example-mod/extra.cfg", "client/mods/other-mod/mod.toml", "client/readme-mine.txt"]
    );
    assert!(plan.remove.is_empty());
}

fn player_data_setup(dir: &Path) -> InstalledRecord {
    write_all(dir, &release());
    for p in [
        "client/d2r-saves/Hero.d2s",
        "client/d2r-saves/sub/Stash.d2i",
        "client/1.14d-saves/old.d2s",
        "client/mods/mods-state.json",
        "client/extra-saves/x.bin",
    ] {
        write(dir, p, b"player");
    }
    let mut record = record_of(dir, &release());
    for p in ["client/d2r-saves/Hero.d2s", "client/mods/mods-state.json", "client/extra-saves/x.bin"] {
        record.files.push(InstalledFileRecord {
            path: p.into(),
            size: 6,
            mtime: MTIME,
            sha256: sha256_bytes(b"player"),
        });
    }
    record
}

#[test]
fn player_data_is_never_foreign_and_never_removed() {
    let dir = tempfile::tempdir().unwrap();
    let record = player_data_setup(dir.path());
    let extra = Brand::from_str(&{
        let mut v: Value = serde_json::from_str(BRAND).unwrap();
        v["playerData"] = json!(["client/extra-saves"]);
        v.to_string()
    })
    .unwrap();
    let m = manifest_of(&release(), &[]);
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &extra).unwrap();
    assert!(plan.foreign.is_empty(), "{:?}", plan.foreign);
    assert!(plan.remove.is_empty(), "a tampered record cannot make the planner remove player data: {:?}", plan.remove);
}

#[test]
fn the_brand_list_decides_what_is_extra_player_data() {
    let dir = tempfile::tempdir().unwrap();
    let record = player_data_setup(dir.path());
    let m = manifest_of(&release(), &[]);
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert_eq!(plan.remove, ["client/extra-saves/x.bin"], "only the built-in player data stays protected");
    assert!(plan.foreign.is_empty(), "{:?}", plan.foreign);
}

#[test]
fn a_release_that_ships_player_data_is_refused_by_the_planner() {
    let dir = tempfile::tempdir().unwrap();
    for path in ["client/d2r-saves/Hero.d2s", "client/mods/mods-state.json"] {
        let m = manifest_of(&[(path, A)], &[]);
        assert!(matches!(
            plan_install(&m, None, dir.path(), InstallMode::Install, &brand()),
            Err(Error::ForbiddenContent(_))
        ));
    }
}

#[test]
fn an_unsafe_manifest_path_is_refused_before_touching_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    for path in ["client/../escape.txt", "/etc/passwd", "outside.txt", "client\\x"] {
        let m = manifest_of(&[(path, A)], &[]);
        assert!(
            matches!(plan_install(&m, None, dir.path(), InstallMode::Repair, &brand()), Err(Error::UnsafePath(_))),
            "{path}"
        );
    }
}

#[test]
fn unsafe_record_paths_are_never_removed_and_are_warned_about() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "client/a.bin", A);
    let mut record = record_of(dir.path(), &[("client/a.bin", A)]);
    for p in ["client/../../outside.txt", "/etc/hosts", "client\\x", "not-under-client.txt"] {
        record.files.push(InstalledFileRecord { path: p.into(), size: 1, mtime: 0, sha256: "a".repeat(64) });
    }
    let m = manifest_of(&[("client/a.bin", A)], &[]);
    let seen = Mutex::new(Vec::new());
    let sink = FnSink(|e: Event| seen.lock().unwrap().push(e));
    let plan = make_plan(&m, Some(&record), dir.path(), &brand(), InstallMode::Update, &sink, &Cancel::new()).unwrap();
    assert!(plan.remove.is_empty(), "{:?}", plan.remove);
    let warnings = seen.lock().unwrap().iter().filter(|e| matches!(e, Event::Warning(_))).count();
    assert_eq!(warnings, 4);
}

#[test]
fn a_renamed_letter_case_is_not_removed() {
    let dir = tempfile::tempdir().unwrap();
    let old = [("client/Readme.TXT", B)];
    write_all(dir.path(), &old);
    let record = record_of(dir.path(), &old);
    let m = manifest_of(&[("client/readme.txt", B)], &[]);
    let plan = plan_install(&m, Some(&record), dir.path(), InstallMode::Update, &brand()).unwrap();
    assert!(plan.remove.is_empty());
}

#[test]
fn the_download_folder_and_files_outside_client_are_not_foreign() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), ".launcher-install.json", b"{}");
    write(dir.path(), ".download/part.bin", b"x");
    write(dir.path(), "client/.download/part2.bin", b"x");
    write(dir.path(), "notes.txt", b"x");
    let m = manifest_of(&[("client/a.bin", A)], &[]);
    let plan = plan_install(&m, None, dir.path(), InstallMode::Install, &brand()).unwrap();
    assert!(plan.foreign.is_empty(), "{:?}", plan.foreign);
}

#[test]
fn empty_dirs_lists_only_the_missing_folders() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("client/mods/example-mod/data/empty")).unwrap();
    let m = manifest_of(
        &[("client/a.bin", A)],
        &["client/mods/example-mod/data/empty", "client/mods/example-mod/data/other"],
    );
    let plan = plan_install(&m, None, dir.path(), InstallMode::Install, &brand()).unwrap();
    assert_eq!(plan.empty_dirs, ["client/mods/example-mod/data/other"]);
}

#[test]
fn equal_content_counts_once_in_the_download_size() {
    let dir = tempfile::tempdir().unwrap();
    let m = manifest_of(&[("client/a.bin", A), ("client/copy-of-a.bin", A), ("client/b", B)], &[]);
    let plan = plan_install(&m, None, dir.path(), InstallMode::Install, &brand()).unwrap();
    assert_eq!(plan.fetch.len(), 3);
    assert_eq!(plan.bytes_to_fetch, (A.len() + B.len()) as u64);
    assert_eq!(plan.total_bytes, (2 * A.len() + B.len()) as u64);
}

#[test]
fn a_cancelled_plan_stops() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let cancel = Cancel::new();
    cancel.cancel();
    let m = manifest_of(&release(), &[]);
    let r = make_plan(&m, None, dir.path(), &brand(), InstallMode::Repair, &NullSink, &cancel);
    assert!(matches!(r, Err(Error::Cancelled)));
}

#[test]
fn repair_reports_progress_over_all_bytes() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let m = manifest_of(&release(), &[]);
    let seen = Mutex::new(Vec::new());
    let sink = FnSink(|e: Event| seen.lock().unwrap().push(e));
    make_plan(&m, None, dir.path(), &brand(), InstallMode::Repair, &sink, &Cancel::new()).unwrap();
    let events = seen.lock().unwrap();
    assert_eq!(events[0], Event::Stage("plan".into()));
    let total = (A.len() + B.len() + C.len()) as u64;
    assert_eq!(
        events.last().unwrap(),
        &Event::Progress { done: total, total, label: "client/mods/example-mod/c.txt".into() }
    );
}

// ---------------------------------------------------------------- hashing and verification

#[test]
fn sha256_matches_known_vectors() {
    assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(sha256_bytes(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(sha256_hex(b"abc"), sha256_bytes(b"abc"));
}

#[test]
fn files_are_hashed_in_streams() {
    let dir = tempfile::tempdir().unwrap();
    let big: Vec<u8> = (0..(3 * (1 << 20) + 17)).map(|i| (i % 251) as u8).collect();
    write(dir.path(), "big.bin", &big);
    write(dir.path(), "empty.bin", b"");
    assert_eq!(sha256_file(&dir.path().join("big.bin")).unwrap(), sha256_hex(&big));
    assert_eq!(hash_file(&dir.path().join("empty.bin"), &Cancel::new()).unwrap(), sha256_hex(b""));
    assert!(matches!(sha256_file(&dir.path().join("missing")), Err(Error::Io(_))));
}

#[test]
fn hashing_stops_when_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.bin", A);
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(hash_file(&dir.path().join("a.bin"), &cancel), Err(Error::Cancelled)));
}

#[test]
fn the_fast_path_compares_size_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.bin", A);
    let path = dir.path().join("a.bin");
    let record =
        InstalledFileRecord { path: "a.bin".into(), size: A.len() as u64, mtime: MTIME, sha256: sha256_bytes(A) };
    assert!(matches_fast_path(&path, &record));
    assert!(!matches_fast_path(&path, &InstalledFileRecord { size: 1, ..record.clone() }));
    assert!(!matches_fast_path(&path, &InstalledFileRecord { mtime: MTIME + 1, ..record.clone() }));
    assert!(!matches_fast_path(&dir.path().join("missing"), &record));
    assert!(!matches_fast_path(dir.path(), &record), "a folder is never a match");
}

#[test]
fn check_file_tells_missing_resized_and_changed_apart() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.bin", A);
    let path = dir.path().join("a.bin");
    let cancel = Cancel::new();
    let size = A.len() as u64;
    assert_eq!(check_file(&path, size, &sha256_bytes(A), &cancel).unwrap(), FileState::Match);
    assert_eq!(check_file(&dir.path().join("none"), size, &sha256_bytes(A), &cancel).unwrap(), FileState::Missing);
    assert_eq!(check_file(&path, size + 1, &sha256_bytes(A), &cancel).unwrap(), FileState::Resized { actual: size });
    assert_eq!(
        check_file(&path, size, &sha256_bytes(B), &cancel).unwrap(),
        FileState::Changed { actual: sha256_bytes(A) }
    );
    assert_eq!(check_file(dir.path(), size, &sha256_bytes(A), &cancel).unwrap(), FileState::Missing);
}

#[test]
fn verify_install_lists_missing_resized_and_changed_files() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let record = record_of(dir.path(), &release());
    assert!(verify_install(dir.path(), &record, &NullSink, &Cancel::new()).unwrap().is_empty());
    fs::remove_file(dir.path().join("client/a.bin")).unwrap();
    write(dir.path(), "client/mods/example-mod/b.txt", b"longer than before");
    write(dir.path(), "client/mods/example-mod/c.txt", b"gAmma gamma"); // same size as C
    let problems = verify_install(dir.path(), &record, &NullSink, &Cancel::new()).unwrap();
    assert_eq!(problems.len(), 3);
    assert_eq!(problems[0], "missing: client/a.bin");
    assert!(problems[1].starts_with("resized: client/mods/example-mod/b.txt"));
    assert_eq!(problems[2], "changed: client/mods/example-mod/c.txt");
}

#[test]
fn verify_install_refuses_to_follow_unsafe_record_paths() {
    let dir = tempfile::tempdir().unwrap();
    let record = InstalledRecord {
        version: "0.1.0".into(),
        marker_id: "m".into(),
        launch: LaunchConfig::default(),
        files: vec![InstalledFileRecord {
            path: "client/../../etc/hosts".into(),
            size: 1,
            mtime: 0,
            sha256: "a".repeat(64),
        }],
    };
    let problems = verify_install(dir.path(), &record, &NullSink, &Cancel::new()).unwrap();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].starts_with("unsafe path"));
}

#[test]
fn verify_install_reports_progress_and_honours_cancel() {
    let dir = tempfile::tempdir().unwrap();
    write_all(dir.path(), &release());
    let record = record_of(dir.path(), &release());
    let seen = Mutex::new(Vec::new());
    let sink = FnSink(|e: Event| seen.lock().unwrap().push(e));
    verify_install(dir.path(), &record, &sink, &Cancel::new()).unwrap();
    assert_eq!(seen.lock().unwrap().len(), 3);
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(verify_install(dir.path(), &record, &NullSink, &cancel), Err(Error::Cancelled)));
}
