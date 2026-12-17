use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use launcher_core::brand::Brand;
use launcher_core::datadir::{format_stamp, is_stamp};
use launcher_core::error::Error;
use launcher_core::saves;
use launcher_core::types::{BackupKind, BackupReason};

const BRAND: &str = include_str!("../../../brand.example.json");

fn brand() -> Brand {
    Brand::from_str(BRAND).unwrap()
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
}

fn update(from: &str, to: &str) -> BackupReason {
    BackupReason::Update { from: from.into(), to: to.into() }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

struct Env {
    _tmp: tempfile::TempDir,
    install: std::path::PathBuf,
    data: std::path::PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    let data = tmp.path().join("data");
    write(&install.join("client/d2r-saves/Hero.d2s"), "hero");
    write(&install.join("client/d2r-saves/Hero.ctl"), "sidecar");
    write(&install.join("client/d2r-saves/sub/Shared.d2i"), "stash");
    write(&install.join("client/1.14d-saves/Old.d2s"), "old");
    Env { _tmp: tmp, install, data }
}

fn names(data: &Path) -> Vec<String> {
    saves::list(data).unwrap().into_iter().map(|c| c.name).collect()
}

#[test]
fn stamp_formatting_is_utc_and_validated() {
    assert_eq!(format_stamp(UNIX_EPOCH), "19700101-000000");
    assert_eq!(format_stamp(UNIX_EPOCH + Duration::from_secs(1_700_000_000)), "20231114-221320");
    assert_eq!(format_stamp(UNIX_EPOCH + Duration::from_secs(951_782_400)), "20000229-000000");
    assert!(is_stamp("20231114-221320"));
    for bad in ["20231314-221320", "20231114-251320", "20231114-226120", "2023111-4221320", "20231114_221320", "x"] {
        assert!(!is_stamp(bad), "{bad}");
    }
}

#[test]
fn update_backup_copies_every_regular_file_and_names_the_folder() {
    let e = env();
    let copy = saves::backup(&e.install, &e.data, &brand(), &update("none", "0.1.0"), at(0)).unwrap().unwrap();
    assert_eq!(copy.name, format!("{} none to 0.1.0", format_stamp(at(0))));
    assert_eq!(copy.kind, BackupKind::Update);
    assert_eq!(copy.detail, "none to 0.1.0");
    assert_eq!(copy.timestamp, format_stamp(at(0)));
    assert_eq!(copy.file_count, 4);
    assert_eq!(copy.total_bytes, ("hero".len() + "sidecar".len() + "stash".len() + "old".len()) as u64);
    assert_eq!(fs::read_to_string(copy.path.join("d2r-saves/sub/Shared.d2i")).unwrap(), "stash");
    assert_eq!(fs::read_to_string(copy.path.join("d2r-saves/Hero.ctl")).unwrap(), "sidecar");
    assert_eq!(fs::read_to_string(copy.path.join("1.14d-saves/Old.d2s")).unwrap(), "old");
}

#[test]
fn copies_keep_the_modification_time() {
    let e = env();
    let src = e.install.join("client/d2r-saves/Hero.d2s");
    let mtime = filetime::FileTime::from_unix_time(1_600_000_000, 0);
    filetime::set_file_mtime(&src, mtime).unwrap();
    let copy = saves::backup(&e.install, &e.data, &brand(), &update("a", "b"), at(0)).unwrap().unwrap();
    let copied = filetime::FileTime::from_last_modification_time(&fs::metadata(copy.path.join("d2r-saves/Hero.d2s")).unwrap());
    assert_eq!(copied, mtime);
}

#[test]
fn versions_are_sanitized_in_folder_names() {
    let e = env();
    let copy = saves::backup(&e.install, &e.data, &brand(), &update("1.0+beta x", "2.0/é"), at(0)).unwrap().unwrap();
    assert_eq!(copy.name, format!("{} 1.0_beta_x to 2.0__", format_stamp(at(0))));
    let empty = saves::backup(&e.install, &e.data, &brand(), &update("", "..\\x"), at(1)).unwrap().unwrap();
    assert!(empty.name.ends_with(" _ to .._x"), "{}", empty.name);
    assert!(empty.path.starts_with(e.data.join("save-copies")));
}

#[test]
fn play_and_restore_reasons_name_their_folders() {
    let e = env();
    let play = saves::backup(&e.install, &e.data, &brand(), &BackupReason::Play { version: "0.1 beta".into() }, at(0)).unwrap().unwrap();
    assert_eq!(play.name, format!("{} play 0.1_beta", format_stamp(at(0))));
    assert_eq!((play.kind, play.detail.as_str()), (BackupKind::Play, "0.1_beta"));
    let restore = saves::backup(&e.install, &e.data, &brand(), &BackupReason::Restore, at(1)).unwrap().unwrap();
    assert_eq!(restore.name, format!("{} restore", format_stamp(at(1))));
    assert_eq!((restore.kind, restore.detail.as_str()), (BackupKind::Restore, ""));
}

#[test]
fn same_second_clash_appends_a_counter() {
    let e = env();
    let reason = update("1.0", "1.1");
    let first = saves::backup(&e.install, &e.data, &brand(), &reason, at(0)).unwrap().unwrap();
    let second = saves::backup(&e.install, &e.data, &brand(), &reason, at(0)).unwrap().unwrap();
    let third = saves::backup(&e.install, &e.data, &brand(), &reason, at(0)).unwrap().unwrap();
    assert!(!first.name.ends_with(')'));
    assert_eq!(second.name, format!("{} (2)", first.name));
    assert_eq!(third.name, format!("{} (3)", first.name));
    assert_eq!(second.detail, "1.0 to 1.1");
    assert_eq!(names(&e.data), [third.name, second.name, first.name]);
}

#[test]
fn nothing_to_copy_gives_none_and_makes_no_folder() {
    let e = env();
    let empty = tempfile::tempdir().unwrap();
    assert!(saves::backup(empty.path(), &e.data, &brand(), &update("none", "1"), at(0)).unwrap().is_none());
    fs::create_dir_all(empty.path().join("client/d2r-saves/empty-sub")).unwrap();
    fs::create_dir_all(empty.path().join("client/1.14d-saves")).unwrap();
    assert!(saves::backup(empty.path(), &e.data, &brand(), &BackupReason::Restore, at(0)).unwrap().is_none());
    assert!(!e.data.join("save-copies").exists());
    assert!(saves::list(&e.data).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn links_are_neither_followed_nor_copied() {
    use std::os::unix::fs::symlink;
    let e = env();
    let outside = tempfile::tempdir().unwrap();
    write(&outside.path().join("secret.txt"), "secret");
    write(&outside.path().join("dir/inner.txt"), "inner");
    symlink(outside.path().join("secret.txt"), e.install.join("client/d2r-saves/link.d2s")).unwrap();
    symlink(outside.path().join("dir"), e.install.join("client/d2r-saves/linkdir")).unwrap();
    let copy = saves::backup(&e.install, &e.data, &brand(), &update("1", "2"), at(0)).unwrap().unwrap();
    assert_eq!(copy.file_count, 4);
    assert!(!copy.path.join("d2r-saves/link.d2s").exists());
    assert!(!copy.path.join("d2r-saves/linkdir").exists());

    let linked = tempfile::tempdir().unwrap();
    fs::create_dir_all(linked.path().join("client")).unwrap();
    symlink(outside.path().join("dir"), linked.path().join("client/d2r-saves")).unwrap();
    assert!(saves::backup(linked.path(), &e.data, &brand(), &update("1", "2"), at(5)).unwrap().is_none());
}

#[test]
fn retention_keeps_newest_ten_per_kind_and_never_touches_foreign_folders() {
    let e = env();
    let root = e.data.join("save-copies");
    let foreign = ["notes", "2026 old", "20261317-000000 bad month to x", "20200101-000000 something else", "20200101-000000 to"];
    for name in foreign {
        write(&root.join(name).join("keep.txt"), "x");
    }
    write(&root.join("loose-file.txt"), "x");
    saves::backup(&e.install, &e.data, &brand(), &BackupReason::Restore, at(500)).unwrap();
    for i in 0..13 {
        saves::backup(&e.install, &e.data, &brand(), &update("1", &format!("{i}")), at(i)).unwrap();
        saves::backup(&e.install, &e.data, &brand(), &BackupReason::Play { version: "1".into() }, at(100 + i)).unwrap();
    }
    let copies = saves::list(&e.data).unwrap();
    let count = |kind| copies.iter().filter(|c| c.kind == kind).count();
    assert_eq!((count(BackupKind::Update), count(BackupKind::Play), count(BackupKind::Restore)), (10, 10, 1));
    // The newest ten survive, the three oldest of each kind are gone.
    assert!(copies.iter().any(|c| c.detail == "1 to 12"));
    assert!(!copies.iter().any(|c| c.detail == "1 to 2"));
    assert!(copies.iter().any(|c| c.kind == BackupKind::Play && c.timestamp == format_stamp(at(112))));
    assert!(!copies.iter().any(|c| c.kind == BackupKind::Play && c.timestamp == format_stamp(at(102))));
    for name in foreign {
        assert!(root.join(name).join("keep.txt").is_file(), "{name} was touched");
    }
    assert!(root.join("loose-file.txt").is_file());
}

#[test]
fn list_is_newest_first_and_ignores_foreign_entries() {
    let e = env();
    saves::backup(&e.install, &e.data, &brand(), &update("none", "1.0"), at(10)).unwrap();
    saves::backup(&e.install, &e.data, &brand(), &BackupReason::Play { version: "1.0".into() }, at(30)).unwrap();
    saves::backup(&e.install, &e.data, &brand(), &BackupReason::Restore, at(20)).unwrap();
    fs::create_dir_all(e.data.join("save-copies/manual backup")).unwrap();
    let kinds: Vec<_> = saves::list(&e.data).unwrap().iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [BackupKind::Play, BackupKind::Restore, BackupKind::Update]);
}

#[test]
fn restore_backs_up_current_saves_first_then_copies_back() {
    let e = env();
    let original = saves::backup(&e.install, &e.data, &brand(), &update("none", "1.0"), at(0)).unwrap().unwrap();
    write(&e.install.join("client/d2r-saves/Hero.d2s"), "changed");
    write(&e.install.join("client/d2r-saves/Extra.d2s"), "extra");
    fs::remove_file(e.install.join("client/1.14d-saves/Old.d2s")).unwrap();

    saves::restore(&e.install, &e.data, &brand(), &original.name, at(60)).unwrap();

    let saves_dir = e.install.join("client");
    assert_eq!(fs::read_to_string(saves_dir.join("d2r-saves/Hero.d2s")).unwrap(), "hero");
    assert_eq!(fs::read_to_string(saves_dir.join("1.14d-saves/Old.d2s")).unwrap(), "old");
    assert_eq!(fs::read_to_string(saves_dir.join("d2r-saves/Extra.d2s")).unwrap(), "extra", "restore never deletes");
    assert!(!fs::read_dir(saves_dir.join("d2r-saves")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));

    let copies = saves::list(&e.data).unwrap();
    let pre = copies.iter().find(|c| c.kind == BackupKind::Restore).expect("pre-restore backup");
    assert_eq!(pre.name, format!("{} restore {}", format_stamp(at(60)), original.name.replace(' ', "_")));
    assert_eq!(fs::read_to_string(pre.path.join("d2r-saves/Hero.d2s")).unwrap(), "changed");
    assert_eq!(fs::read_to_string(pre.path.join("d2r-saves/Extra.d2s")).unwrap(), "extra");
    assert_eq!(copies.len(), 2);
}

#[test]
fn restore_rejects_traversal_and_unknown_names() {
    let e = env();
    let good = saves::backup(&e.install, &e.data, &brand(), &update("none", "1.0"), at(0)).unwrap().unwrap();
    fs::create_dir_all(e.data.join("manual")).unwrap();
    fs::create_dir_all(e.data.join("save-copies/manual backup")).unwrap();
    let abs = e.data.join("save-copies").join(&good.name).display().to_string();
    for bad in ["", ".", "..", "../data", "../save-copies", "a/b", "a\\b", &format!("{}/..", good.name), abs.as_str()] {
        assert!(matches!(saves::restore(&e.install, &e.data, &brand(), bad, at(9)), Err(Error::UnsafePath(_))), "{bad:?}");
    }
    for missing in ["20261217-120000 none to 9.9", "manual backup", "manual"] {
        assert!(matches!(saves::restore(&e.install, &e.data, &brand(), missing, at(9)), Err(Error::Refused(_))), "{missing}");
    }
    assert_eq!(names(&e.data), [good.name], "a refused restore makes no backup");
}

#[cfg(unix)]
#[test]
fn restore_refuses_a_linked_destination() {
    use std::os::unix::fs::symlink;
    let e = env();
    let good = saves::backup(&e.install, &e.data, &brand(), &update("none", "1.0"), at(0)).unwrap().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::remove_dir_all(e.install.join("client/d2r-saves")).unwrap();
    symlink(outside.path(), e.install.join("client/d2r-saves")).unwrap();
    assert!(matches!(saves::restore(&e.install, &e.data, &brand(), &good.name, at(9)), Err(Error::Refused(_))));
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}
