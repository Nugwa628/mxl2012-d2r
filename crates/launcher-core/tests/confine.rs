//! Confined work-folder and atomic-write behaviour against pre-planted symlinks (Unix only: links need no privileges).
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use launcher_core::apply;
use launcher_core::confine;
use launcher_core::error::Error;
use launcher_core::state;
use launcher_core::types::{InstallMarker, LauncherState};

fn marker() -> InstallMarker {
    InstallMarker { made_by: "product".to_string(), id: "abc".to_string(), version: "1.0.0".to_string() }
}

fn temp_names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect()
}

#[test]
fn remove_tree_refuses_a_link_anywhere_on_the_way_and_leaves_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(outside.join("stage")).unwrap();
    fs::write(outside.join("stage/keep.txt"), b"x").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    symlink(&outside, root.join(".download")).unwrap();

    assert!(matches!(confine::remove_tree(&root, ".download/stage"), Err(Error::Refused(_))));
    assert!(matches!(confine::ensure_dir(&root, ".download/stage"), Err(Error::Refused(_))));
    assert_eq!(fs::read(outside.join("stage/keep.txt")).unwrap(), b"x");
}

#[test]
fn remove_tree_unlinks_inner_links_without_following_them() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), b"x").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join(".download/stage/deep")).unwrap();
    fs::write(root.join(".download/stage/deep/file"), b"y").unwrap();
    symlink(&outside, root.join(".download/stage/deep/dirlink")).unwrap();
    symlink(outside.join("keep.txt"), root.join(".download/stage/filelink")).unwrap();

    confine::remove_tree(&root, ".download/stage").unwrap();
    assert!(!root.join(".download/stage").exists());
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"x");
    confine::remove_tree(&root, ".download/stage").unwrap();
}

#[test]
fn remove_tree_rejects_escaping_relative_paths() {
    let dir = tempfile::tempdir().unwrap();
    for rel in ["../x", "/abs", "a/../b", "a//b", "a\\b"] {
        assert!(matches!(confine::remove_tree(dir.path(), rel), Err(Error::UnsafePath(_))), "{rel}");
    }
}

#[test]
fn write_atomic_refuses_a_linked_target_and_a_linked_parent() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, b"keep").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    symlink(&outside, root.join("target.json")).unwrap();
    assert!(matches!(confine::write_atomic(&root, "target.json", b"new"), Err(Error::Refused(_))));
    assert_eq!(fs::read(&outside).unwrap(), b"keep");

    let outside_dir = dir.path().join("outside-dir");
    fs::create_dir_all(&outside_dir).unwrap();
    symlink(&outside_dir, root.join("sub")).unwrap();
    assert!(matches!(confine::write_atomic(&root, "sub/file.json", b"new"), Err(Error::Refused(_))));
    assert!(fs::read_dir(&outside_dir).unwrap().next().is_none());
    assert!(temp_names(&root).is_empty());
}

#[test]
fn write_atomic_ignores_planted_predictable_temp_names_and_leaves_no_temp_behind() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, b"keep").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    let pid = std::process::id();
    for name in [
        "launcher.json.tmp".to_string(),
        ".launcher.json.tmp".to_string(),
        format!(".launcher.json.{pid}.tmp"),
    ] {
        symlink(&outside, root.join(name)).unwrap();
    }
    confine::write_atomic(&root, "launcher.json", b"{}").unwrap();
    assert_eq!(fs::read(root.join("launcher.json")).unwrap(), b"{}");
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
    let leftovers: Vec<_> = temp_names(&root).into_iter().filter(|n| !fs::symlink_metadata(root.join(n)).unwrap().file_type().is_symlink()).collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn write_atomic_uses_unpredictable_names_and_cleans_up_when_the_writer_fails() {
    let dir = tempfile::tempdir().unwrap();
    let mut seen = Vec::new();
    for _ in 0..3 {
        confine::write_atomic_with(dir.path(), "f", |file| {
            seen.extend(temp_names(dir.path()));
            std::io::Write::write_all(file, b"x").map_err(Into::into)
        })
        .unwrap();
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert!(seen.iter().all(|n| n.starts_with(".f.") && n.ends_with(".tmp") && n.len() > ".f..tmp".len() + 16));

    let result = confine::write_atomic_with(dir.path(), "g", |_| Err(Error::Cancelled));
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(!dir.path().join("g").exists());
    assert!(temp_names(dir.path()).is_empty());
}

#[test]
fn the_install_marker_never_writes_through_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, b"keep").unwrap();
    let install = dir.path().join("install");
    fs::create_dir_all(&install).unwrap();

    symlink(&outside, install.join(".launcher-install.json.tmp")).unwrap();
    apply::write_marker(&install, &marker()).unwrap();
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
    assert_eq!(apply::read_marker(&install).unwrap().unwrap().id, "abc");

    fs::remove_file(install.join(".launcher-install.json")).unwrap();
    symlink(&outside, install.join(".launcher-install.json")).unwrap();
    assert!(matches!(apply::write_marker(&install, &marker()), Err(Error::Refused(_))));
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
}

#[test]
fn state_and_marker_writes_never_follow_links() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, b"keep").unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();

    symlink(&outside, data.join(format!(".launcher.json.{}.tmp", std::process::id()))).unwrap();
    state::save_state(&data, &LauncherState::default()).unwrap();
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
    assert!(state::load_state(&data).is_ok());

    fs::remove_file(data.join("launcher.json")).unwrap();
    symlink(&outside, data.join("launcher.json")).unwrap();
    assert!(state::save_state(&data, &LauncherState::default()).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"keep");

    let install = dir.path().join("install");
    fs::create_dir_all(&install).unwrap();
    symlink(&outside, install.join(".launcher-install.json")).unwrap();
    assert!(state::write_marker(&install, &marker()).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
}

#[test]
fn part_files_are_never_opened_through_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, b"keep").unwrap();
    let part = dir.path().join("object.part");
    symlink(&outside, &part).unwrap();
    assert!(confine::open_part(&part, true).is_err());
    assert!(confine::open_part(&part, false).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
}
