//! Confined work-folder and atomic-write behaviour against pre-planted symlinks (Unix only: links need no privileges).
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;

use launcher_core::apply;
use launcher_core::confine::{self, Dir};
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
    let folder = Dir::open_root(dir.path()).unwrap();
    symlink(&outside, dir.path().join("object.part")).unwrap();
    assert!(matches!(folder.open_part("object.part", true), Err(Error::Refused(_))));
    assert!(matches!(folder.open_part("object.part", false), Err(Error::Refused(_))));
    assert!(matches!(folder.file_len("object.part"), Err(Error::Refused(_))));
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
}

#[test]
fn part_files_append_truncate_and_refuse_folders() {
    let dir = tempfile::tempdir().unwrap();
    let folder = Dir::open_root(dir.path()).unwrap();
    folder.open_part("a.part", true).unwrap().write_all(b"one").unwrap();
    folder.open_part("a.part", true).unwrap().write_all(b"two").unwrap();
    assert_eq!(fs::read(dir.path().join("a.part")).unwrap(), b"onetwo");
    assert_eq!(folder.file_len("a.part").unwrap(), Some(6));
    folder.open_part("a.part", false).unwrap().write_all(b"x").unwrap();
    assert_eq!(fs::read(dir.path().join("a.part")).unwrap(), b"x");
    assert_eq!(folder.file_len("missing.part").unwrap(), None);
    fs::create_dir(dir.path().join("d.part")).unwrap();
    assert!(folder.open_part("d.part", true).is_err());
    assert!(folder.open_part("../x.part", true).is_err());
}

#[test]
fn nested_trees_with_links_at_every_depth_are_removed_without_touching_targets() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(outside.join("inner")).unwrap();
    fs::write(outside.join("inner/keep.txt"), b"x").unwrap();
    let root = dir.path().join("root");
    let deep = root.join(".download/stage/a/b/c");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("file"), b"y").unwrap();
    for (i, level) in [root.join(".download/stage"), root.join(".download/stage/a"), root.join(".download/stage/a/b"), deep.clone()].iter().enumerate() {
        symlink(&outside, level.join(format!("dirlink{i}"))).unwrap();
        symlink(outside.join("inner/keep.txt"), level.join(format!("filelink{i}"))).unwrap();
        symlink(dir.path().join("dangling"), level.join(format!("dangling{i}"))).unwrap();
    }
    confine::remove_tree(&root, ".download/stage").unwrap();
    assert!(!root.join(".download/stage").exists());
    assert!(root.join(".download").is_dir());
    assert_eq!(fs::read(outside.join("inner/keep.txt")).unwrap(), b"x");
}

#[test]
fn remove_tree_refuses_a_link_at_the_target_itself() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), b"x").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join(".download")).unwrap();
    symlink(&outside, root.join(".download/stage")).unwrap();
    assert!(matches!(confine::remove_tree(&root, ".download/stage"), Err(Error::Refused(_))));
    assert!(root.join(".download/stage").is_symlink());
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"x");
    assert!(matches!(confine::remove_tree(&root, ""), Err(Error::UnsafePath(_))));
}

#[test]
fn a_swap_for_a_link_after_the_walk_cannot_redirect_removal() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), b"x").unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("work/stage")).unwrap();
    fs::write(root.join("work/stage/file"), b"y").unwrap();

    let held = Dir::open_root(&root).unwrap().descend("work", false).unwrap().unwrap();
    let moved = dir.path().join("moved-work");
    fs::rename(root.join("work"), &moved).unwrap();
    symlink(&outside, root.join("work")).unwrap();

    held.remove_tree("stage").unwrap();
    assert!(!moved.join("stage").exists());
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"x");
    assert!(root.join("work").is_symlink());

    let held_writer = held.ensure("again").unwrap();
    held_writer.write_atomic("f.json", b"{}").unwrap();
    assert_eq!(fs::read(moved.join("again/f.json")).unwrap(), b"{}");
    assert!(fs::read_dir(&outside).unwrap().all(|e| e.unwrap().file_name() == "keep.txt"));
}

#[test]
fn a_folder_swapped_for_a_link_is_refused_by_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("a")).unwrap();
    let handle = Dir::open_root(&root).unwrap();
    fs::remove_dir(root.join("a")).unwrap();
    symlink(&outside, root.join("a")).unwrap();
    assert!(matches!(handle.descend("a/b", true), Err(Error::Refused(_))));
    assert!(matches!(handle.ensure("a"), Err(Error::Refused(_))));
    assert!(matches!(handle.open_part("a", true), Err(Error::Refused(_))));
    assert!(fs::read_dir(&outside).unwrap().next().is_none());
}

#[test]
fn ensure_dir_write_atomic_and_open_part_refuse_linked_ancestors() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir_all(outside.join("deep")).unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("mid")).unwrap();
    symlink(&outside, root.join("mid/link")).unwrap();

    assert!(matches!(confine::ensure_dir(&root, "mid/link/deep/new"), Err(Error::Refused(_))));
    assert!(matches!(confine::write_atomic(&root, "mid/link/deep/f.json", b"{}"), Err(Error::Refused(_))));
    let folder = Dir::open_root(&root).unwrap();
    assert!(matches!(folder.descend("mid/link/deep", false), Err(Error::Refused(_))));
    assert!(fs::read_dir(outside.join("deep")).unwrap().next().is_none());
    assert!(!outside.join("deep/new").exists());

    fs::write(root.join("file"), b"x").unwrap();
    assert!(matches!(confine::ensure_dir(&root, "file/sub"), Err(Error::Refused(_))));
}

#[test]
fn ensure_dir_returns_a_usable_path_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = confine::ensure_dir(dir.path(), "a/b/c").unwrap();
    assert!(path.is_dir() && path.ends_with("a/b/c"));
    assert_eq!(confine::ensure_dir(dir.path(), "a/b/c").unwrap(), path);
    assert_eq!(confine::ensure_dir(dir.path(), "").unwrap(), dir.path().canonicalize().unwrap());
}
