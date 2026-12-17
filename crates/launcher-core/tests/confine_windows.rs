//! Handle-anchored confinement on Windows: pinned folders, nested removal, junctions and `.part` files.
#![cfg(windows)]

use std::fs;
use std::io::Write;
use std::process::Command;

use launcher_core::confine::{self, Dir};
use launcher_core::error::Error;

/// Makes a junction (no privileges needed); false when the host cannot (Wine), so the test skips loudly.
fn junction(link: &std::path::Path, target: &std::path::Path) -> bool {
    let _ = Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output();
    let made = fs::symlink_metadata(link).is_ok();
    if !made {
        eprintln!("SKIPPED: this host cannot create junctions");
    }
    made
}

#[test]
fn nested_trees_are_removed_and_junctions_are_unlinked_without_following() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), b"x").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join(".download/stage/a/b")).unwrap();
    fs::write(root.join(".download/stage/a/b/file"), b"y").unwrap();
    if !junction(&root.join(".download/stage/a/b/link"), &outside) {
        return;
    }
    confine::remove_tree(&root, ".download/stage").unwrap();
    assert!(!root.join(".download/stage").exists());
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"x");
}

#[test]
fn a_junction_on_the_way_or_at_the_target_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(outside.join("stage")).unwrap();
    fs::write(outside.join("stage/keep.txt"), b"x").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    if !junction(&root.join(".download"), &outside) {
        return;
    }
    assert!(matches!(confine::remove_tree(&root, ".download/stage"), Err(Error::Refused(_))));
    assert!(matches!(confine::ensure_dir(&root, ".download/stage"), Err(Error::Refused(_))));
    assert!(matches!(confine::write_atomic(&root, ".download/f.json", b"{}"), Err(Error::Refused(_))));
    assert!(matches!(confine::remove_tree(&root, ".download"), Err(Error::Refused(_))));
    assert_eq!(fs::read(outside.join("stage/keep.txt")).unwrap(), b"x");
}

#[test]
fn a_held_folder_cannot_be_swapped_and_part_files_work() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("work")).unwrap();
    let held = Dir::open_root(&root).unwrap().ensure("work").unwrap();
    assert!(fs::rename(root.join("work"), root.join("moved")).is_err());

    held.open_part("a.part", true).unwrap().write_all(b"one").unwrap();
    held.open_part("a.part", true).unwrap().write_all(b"two").unwrap();
    assert_eq!(held.file_len("a.part").unwrap(), Some(6));
    held.open_part("a.part", false).unwrap().write_all(b"x").unwrap();
    assert_eq!(fs::read(root.join("work/a.part")).unwrap(), b"x");
    held.write_atomic("f.json", b"{}").unwrap();
    assert_eq!(fs::read(root.join("work/f.json")).unwrap(), b"{}");
    held.remove_tree("a.part").unwrap();
    assert_eq!(held.file_len("a.part").unwrap(), None);
}
