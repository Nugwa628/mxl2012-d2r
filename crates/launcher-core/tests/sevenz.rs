use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use launcher_core::error::Error;
use launcher_core::events::{Cancel, Event, FnSink, NullSink};
use launcher_core::confine::Dir;
use launcher_core::sevenz::extract_selected;
use launcher_core::types::ManifestFile;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sevenz")
        .join(name)
}

fn expected_files() -> Vec<ManifestFile> {
    #[derive(serde::Deserialize)]
    struct Info {
        size: u64,
        sha256: String,
    }
    let text = fs::read_to_string(fixture("files.json")).unwrap();
    let map: BTreeMap<String, Info> = serde_json::from_str(&text).unwrap();
    map.into_iter()
        .map(|(path, i)| ManifestFile {
            path,
            size: i.size,
            sha256: i.sha256,
            executable: false,
        })
        .collect()
}

fn extract(archive: &Path, wanted: &[ManifestFile]) -> (tempfile::TempDir, Result<u64, Error>) {
    let dir = tempfile::tempdir().unwrap();
    let result = extract_selected(archive, &Dir::open_root(dir.path()).unwrap(), wanted, &NullSink, &Cancel::new());
    (dir, result)
}

fn assert_tree_matches(root: &Path, files: &[ManifestFile]) {
    for f in files {
        let data = fs::read(root.join(&f.path)).unwrap_or_else(|e| panic!("{}: {e}", f.path));
        assert_eq!(data.len() as u64, f.size, "{}", f.path);
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn sha_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(data))
}

fn number(out: &mut Vec<u8>, v: u64) {
    if v < 0x80 {
        out.push(v as u8);
    } else if v < 0x4000 {
        out.push(0x80 | (v >> 8) as u8);
        out.push(v as u8);
    } else {
        out.push(0xFF);
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Builds a minimal plain-header archive with one folder; `None` data means a directory, empty data an empty file.
fn build_7z(entries: &[(&str, Option<&[u8]>)], coder: &[u8]) -> Vec<u8> {
    let streams: Vec<&[u8]> = entries
        .iter()
        .filter_map(|(_, d)| d.filter(|d| !d.is_empty()))
        .collect();
    let packed: Vec<u8> = streams.concat();
    let mut h = vec![0x01];
    if !streams.is_empty() {
        h.push(0x04);
        h.extend([0x06, 0x00, 0x01, 0x09]);
        number(&mut h, packed.len() as u64);
        h.push(0x00);
        h.extend([0x07, 0x0B, 0x01, 0x00, 0x01]);
        h.extend_from_slice(coder);
        h.push(0x0C);
        number(&mut h, packed.len() as u64);
        h.push(0x00);
        h.extend([0x08, 0x0D]);
        number(&mut h, streams.len() as u64);
        if streams.len() > 1 {
            h.push(0x09);
            for s in &streams[..streams.len() - 1] {
                number(&mut h, s.len() as u64);
            }
        }
        h.extend([0x0A, 0x01]);
        for s in &streams {
            h.extend_from_slice(&crc32(s).to_le_bytes());
        }
        h.extend([0x00, 0x00]);
    }
    h.push(0x05);
    number(&mut h, entries.len() as u64);
    let empty: Vec<bool> = entries
        .iter()
        .map(|(_, d)| d.is_none_or(|d| d.is_empty()))
        .collect();
    if empty.iter().any(|e| *e) {
        let bits = |flags: &[bool]| -> Vec<u8> {
            let mut b = vec![0u8; flags.len().div_ceil(8)];
            for (i, f) in flags.iter().enumerate() {
                if *f {
                    b[i / 8] |= 0x80 >> (i % 8);
                }
            }
            b
        };
        let es = bits(&empty);
        h.push(0x0E);
        number(&mut h, es.len() as u64);
        h.extend(es);
        let files: Vec<bool> = entries
            .iter()
            .filter(|(_, d)| d.is_none_or(|d| d.is_empty()))
            .map(|(_, d)| d.is_some())
            .collect();
        let ef = bits(&files);
        h.push(0x0F);
        number(&mut h, ef.len() as u64);
        h.extend(ef);
    }
    let mut names = vec![0u8];
    for (name, _) in entries {
        for u in name.encode_utf16().chain([0]) {
            names.extend(u.to_le_bytes());
        }
    }
    h.push(0x11);
    number(&mut h, names.len() as u64);
    h.extend(names);
    h.extend([0x00, 0x00]);

    let mut tail = Vec::new();
    tail.extend((packed.len() as u64).to_le_bytes());
    tail.extend((h.len() as u64).to_le_bytes());
    tail.extend(crc32(&h).to_le_bytes());
    let mut out = vec![0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0, 4];
    out.extend(crc32(&tail).to_le_bytes());
    out.extend(tail);
    out.extend(packed);
    out.extend(h);
    out
}

const COPY: &[u8] = &[0x01, 0x00];

fn write_archive(dir: &Path, bytes: &[u8]) -> PathBuf {
    let p = dir.join("a.7z");
    fs::write(&p, bytes).unwrap();
    p
}

fn want(path: &str, data: &[u8]) -> ManifestFile {
    ManifestFile {
        path: path.into(),
        size: data.len() as u64,
        sha256: sha_hex(data),
        executable: false,
    }
}

#[test]
fn good_archive_extracts_everything() {
    let files = expected_files();
    let (dir, result) = extract(&fixture("good.7z"), &files);
    let total: u64 = files.iter().map(|f| f.size).sum();
    assert_eq!(result.unwrap(), total);
    assert_tree_matches(dir.path(), &files);
    assert!(fs::read(dir.path().join("client/empty.txt"))
        .unwrap()
        .is_empty());
    assert!(
        !dir.path().join("client/emptydir").exists(),
        "directories are not written"
    );
}

#[test]
fn good_archive_selective_extraction_skips_unwanted() {
    let all = expected_files();
    let pick: Vec<ManifestFile> = all
        .iter()
        .filter(|f| f.path == "client/mods/beta/notes.txt" || f.path == "client/empty.txt")
        .cloned()
        .collect();
    assert_eq!(pick.len(), 2);
    let (dir, result) = extract(&fixture("good.7z"), &pick);
    assert_eq!(result.unwrap(), pick.iter().map(|f| f.size).sum::<u64>());
    assert_tree_matches(dir.path(), &pick);
    assert!(!dir.path().join("client/readme.txt").exists());
    assert!(!dir.path().join("client/mods/alpha").exists());
}

#[test]
fn good_archive_reports_progress() {
    let files = expected_files();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let events = events.clone();
        FnSink(move |e: Event| events.lock().unwrap().push(e))
    };
    let dir = tempfile::tempdir().unwrap();
    let written = extract_selected(
        &fixture("good.7z"),
        &Dir::open_root(dir.path()).unwrap(),
        &files,
        &sink,
        &Cancel::new(),
    )
    .unwrap();
    let events = events.lock().unwrap();
    assert!(matches!(events.first(), Some(Event::Stage(_))));
    match events.last() {
        Some(Event::Progress { done, total, .. }) => {
            assert_eq!((*done, *total), (written, written))
        }
        other => panic!("last event {other:?}"),
    }
}

#[test]
fn copy_archive_extracts() {
    let files = expected_files();
    let (dir, result) = extract(&fixture("copy.7z"), &files);
    result.unwrap();
    assert_tree_matches(dir.path(), &files);
}

#[test]
fn corrupted_copy_payload_fails_crc() {
    let mut bytes = fs::read(fixture("copy.7z")).unwrap();
    bytes[32 + 10] ^= 0xFF;
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &bytes);
    let (_dir, result) = extract(&archive, &expected_files());
    match result {
        Err(Error::HashMismatch { expected, .. }) => {
            assert!(expected.starts_with("crc32:"), "{expected}")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn corrupted_lzma2_payload_fails() {
    let mut bytes = fs::read(fixture("good.7z")).unwrap();
    bytes[32 + 100] ^= 0xFF;
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &bytes);
    let (_dir, result) = extract(&archive, &expected_files());
    assert!(result.is_err());
}

#[test]
fn corrupted_header_fails_crc() {
    let mut bytes = fs::read(fixture("good.7z")).unwrap();
    let last = bytes.len() - 5;
    bytes[last] ^= 0xFF;
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &bytes);
    let (_dir, result) = extract(&archive, &expected_files());
    match result {
        Err(Error::HashMismatch { path, .. }) => assert_eq!(path, "7z header"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn corrupted_start_header_fails_crc() {
    let mut bytes = fs::read(fixture("good.7z")).unwrap();
    bytes[13] ^= 0x01;
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &bytes);
    let (_dir, result) = extract(&archive, &expected_files());
    match result {
        Err(Error::HashMismatch { path, .. }) => assert_eq!(path, "7z start header"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn truncated_and_foreign_files_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let bytes = fs::read(fixture("good.7z")).unwrap();
    for (name, data) in [
        ("short", &bytes[..20]),
        ("cut", &bytes[..bytes.len() - 40]),
        ("zip", &b"PK\x03\x04 not a 7z archive at all......"[..]),
    ] {
        let archive = tmp.path().join(name);
        fs::write(&archive, data).unwrap();
        let (_dir, result) = extract(&archive, &expected_files());
        assert!(matches!(result, Err(Error::Io(_))), "{name}: {result:?}");
    }
}

#[test]
fn encoded_header_is_unsupported() {
    let (_dir, result) = extract(&fixture("encoded_header.7z"), &expected_files());
    assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
}

#[test]
fn bcj_filter_is_unsupported() {
    let wanted = [ManifestFile {
        path: "client/prog.exe".into(),
        size: 1,
        sha256: "00".repeat(32),
        executable: false,
    }];
    let (_dir, result) = extract(&fixture("bcj.7z"), &wanted);
    match result {
        Err(Error::Unsupported(msg)) => assert!(msg.contains("coders"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn oversized_dictionary_is_unsupported() {
    // LZMA2 coder, props byte 30 = 128 MiB dictionary.
    let bytes = build_7z(&[("client/a.bin", Some(b"abc"))], &[0x21, 0x21, 0x01, 0x1E]);
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &bytes);
    let (_dir, result) = extract(&archive, &[want("client/a.bin", b"abc")]);
    match result {
        Err(Error::Unsupported(msg)) => assert!(msg.contains("64 MiB"), "{msg}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn unknown_method_is_unsupported() {
    // AES coder id 06F10701 with an empty property blob.
    let bytes = build_7z(
        &[("client/a.bin", Some(b"abc"))],
        &[0x04, 0x06, 0xF1, 0x07, 0x01],
    );
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &bytes);
    let (_dir, result) = extract(&archive, &[want("client/a.bin", b"abc")]);
    assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
}

#[test]
fn handcrafted_archive_round_trips() {
    let entries: [(&str, Option<&[u8]>); 4] = [
        ("client", None),
        ("client/a.txt", Some(b"alpha")),
        ("client/sub/b.txt", Some(b"bravo!")),
        ("client/e", Some(b"")),
    ];
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &build_7z(&entries, COPY));
    let wanted = [
        want("client/a.txt", b"alpha"),
        want("client/sub/b.txt", b"bravo!"),
        want("client/e", b""),
    ];
    let (dir, result) = extract(&archive, &wanted);
    assert_eq!(result.unwrap(), 11);
    assert_eq!(
        fs::read(dir.path().join("client/sub/b.txt")).unwrap(),
        b"bravo!"
    );
}

fn assert_unsafe(entries: &[(&str, Option<&[u8]>)]) {
    let tmp = tempfile::tempdir().unwrap();
    let archive = write_archive(tmp.path(), &build_7z(entries, COPY));
    let (dir, result) = extract(&archive, &[]);
    assert!(
        matches!(result, Err(Error::UnsafePath(_))),
        "{entries:?}: {result:?}"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn hostile_entry_paths_are_rejected() {
    for name in [
        "../evil",
        "client/../../evil",
        "/etc/passwd",
        "C:/Windows/x",
        "client\\evil",
        "client/a\u{1}b",
        "client//x",
        "client/./x",
        "client/NUL.txt",
        "client/trailing.",
        "",
    ] {
        assert_unsafe(&[(name, Some(b"x"))]);
    }
}

#[test]
fn duplicate_entries_are_rejected() {
    assert_unsafe(&[("client/a", Some(b"1")), ("client/a", Some(b"2"))]);
    assert_unsafe(&[("client/a", Some(b"1")), ("client/A", Some(b"2"))]);
    assert_unsafe(&[("client/d", None), ("client/d", None)]);
}

#[test]
fn file_directory_clashes_are_rejected() {
    assert_unsafe(&[("client/a", Some(b"1")), ("client/a/b", Some(b"2"))]);
    assert_unsafe(&[("client/a", None), ("client/a", Some(b"2"))]);
    assert_unsafe(&[("client/a/b", Some(b"2")), ("client/a", Some(b""))]);
}

#[test]
fn unsafe_wanted_paths_are_rejected_and_missing_files_fail() {
    let files = expected_files();
    let bad = [ManifestFile {
        path: "client/../x".into(),
        size: 0,
        sha256: sha_hex(b""),
        executable: false,
    }];
    let (_d, result) = extract(&fixture("good.7z"), &bad);
    assert!(matches!(result, Err(Error::UnsafePath(_))), "{result:?}");

    let missing = [want("client/not-there.bin", b"x")];
    let (_d, result) = extract(&fixture("good.7z"), &missing);
    assert!(matches!(result, Err(Error::Io(_))), "{result:?}");

    let dir_entry = [ManifestFile {
        path: "client/mods".into(),
        size: 0,
        sha256: sha_hex(b""),
        executable: false,
    }];
    let (_d, result) = extract(&fixture("good.7z"), &dir_entry);
    assert!(matches!(result, Err(Error::Io(_))), "{result:?}");

    let dup = [files[0].clone(), files[0].clone()];
    let (_d, result) = extract(&fixture("good.7z"), &dup);
    assert!(matches!(result, Err(Error::InvalidArgs(_))), "{result:?}");
}

#[test]
fn size_and_sha_mismatches_are_reported() {
    let mut files = expected_files();
    files[0].size += 1;
    let (_d, result) = extract(&fixture("good.7z"), &files[..1]);
    assert!(
        matches!(result, Err(Error::SizeMismatch { .. })),
        "{result:?}"
    );

    let mut files = expected_files();
    files[1].sha256 = "ab".repeat(32);
    let wanted = files[1..2].to_vec();
    let (dir, result) = extract(&fixture("good.7z"), &wanted);
    match result {
        Err(Error::HashMismatch { path, expected, .. }) => {
            assert_eq!(path, wanted[0].path);
            assert_eq!(expected, "ab".repeat(32));
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !dir.path().join(&wanted[0].path).exists(),
        "failed files are removed"
    );
}

#[test]
fn cancellation_stops_extraction() {
    let files = expected_files();
    let dir = tempfile::tempdir().unwrap();
    let cancel = Cancel::new();
    cancel.cancel();
    let result = extract_selected(&fixture("good.7z"), &Dir::open_root(dir.path()).unwrap(), &files, &NullSink, &cancel);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");

    let cancel = Cancel::new();
    let sink = {
        let cancel = cancel.clone();
        FnSink(move |_: Event| cancel.cancel())
    };
    let result = extract_selected(&fixture("good.7z"), &Dir::open_root(dir.path()).unwrap(), &files, &sink, &cancel);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
}

#[cfg(unix)]
#[test]
fn links_in_the_destination_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), tmp.path().join("client")).unwrap();
    let files = expected_files();
    let result = extract_selected(
        &fixture("good.7z"),
        &Dir::open_root(tmp.path()).unwrap(),
        &files,
        &NullSink,
        &Cancel::new(),
    );
    assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn extraction_stays_in_the_held_destination_when_its_path_is_swapped_for_a_link() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("stage");
    fs::create_dir(&dest).unwrap();
    let held = Dir::open_root(&dest).unwrap();
    let moved = tmp.path().join("moved");
    fs::rename(&dest, &moved).unwrap();
    std::os::unix::fs::symlink(outside.path(), &dest).unwrap();
    let files = expected_files();
    extract_selected(&fixture("good.7z"), &held, &files, &NullSink, &Cancel::new()).unwrap();
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert_tree_matches(&moved, &files);
}

#[cfg(unix)]
#[test]
fn extraction_refuses_a_hard_link_at_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("stage");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(dest.join("client")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let victim = outside.join("victim.txt");
    fs::write(&victim, "untouched").unwrap();
    fs::hard_link(&victim, dest.join("client/readme.txt")).unwrap();
    let files = expected_files();
    let result = extract_selected(
        &fixture("good.7z"),
        &Dir::open_root(&dest).unwrap(),
        &files,
        &NullSink,
        &Cancel::new(),
    );
    assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched");
}
