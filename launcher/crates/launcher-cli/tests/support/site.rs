//! Test fixtures shared by the ops and CLI suites: a scratch folder, a `file://` release site and a fake D2R folder.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use launcher_core::types::*;
use launcher_core::verify::sha256_bytes;

pub const BRAND_JSON: &str = include_str!("../../../../brand.example.json");
pub const PRODUCT: &str = "example-mod";
pub const CHANNEL: &str = "test";

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A unique folder below the system temp dir; removed on drop.
pub struct Scratch {
    pub root: PathBuf,
}

impl Scratch {
    pub fn new(tag: &str) -> Scratch {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("launcher-test-{}-{n}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Scratch { root }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn write_file(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    None,
    /// Made by the system `7z` with the packager's arguments.
    Real7z,
    /// Small and with the right hash, but not a 7z file.
    Garbage,
}

#[derive(Clone)]
pub struct Release {
    pub version: String,
    /// Paths relative to the install folder, `client/...`.
    pub files: Vec<(String, Vec<u8>)>,
    pub complete: bool,
    pub archive: ArchiveKind,
    pub empty_dirs: Vec<String>,
    pub shared_stash: bool,
    pub launcher: Option<LauncherEntry>,
    pub channel_launcher: Option<LauncherEntry>,
}

impl Release {
    pub fn new(version: &str) -> Release {
        Release {
            version: version.to_string(),
            files: vec![
                ("client/d2r-client.exe".to_string(), payload("client", 6000)),
                ("client/d2-server.exe".to_string(), payload("server", 5000)),
                ("client/mods/example-mod/mod.toml".to_string(), b"id = \"example-mod\"\n".to_vec()),
                ("client/mods/example-mod/data/a.txt".to_string(), payload("a", 3000)),
            ],
            complete: true,
            archive: ArchiveKind::None,
            empty_dirs: Vec::new(),
            shared_stash: false,
            launcher: None,
            channel_launcher: None,
        }
    }

    pub fn with(mut self, path: &str, bytes: Vec<u8>) -> Release {
        self.files.retain(|(p, _)| p != path);
        self.files.push((path.to_string(), bytes));
        self
    }

    pub fn without(mut self, path: &str) -> Release {
        self.files.retain(|(p, _)| p != path);
        self
    }

    pub fn archive(mut self, kind: ArchiveKind) -> Release {
        self.archive = kind;
        self
    }

    pub fn incomplete(mut self) -> Release {
        self.complete = false;
        self
    }

    /// A launcher entry for this platform; the file itself is never published.
    pub fn launcher(mut self, version: &str) -> Release {
        self.launcher = Some(LauncherEntry {
            version: version.to_string(),
            path: format!("launcher/{version}/Example-Mod-Launcher"),
            size: 1024,
            sha256: "c".repeat(64),
        });
        self
    }

    pub fn channel_launcher(mut self, version: &str, path: &str) -> Release {
        self.channel_launcher = Some(LauncherEntry {
            version: version.to_string(),
            path: path.to_string(),
            size: 1024,
            sha256: "d".repeat(64),
        });
        self
    }

    pub fn shared_stash(mut self) -> Release {
        self.shared_stash = true;
        self
    }
}

/// Repetitive text: it compresses well, so a real archive is smaller than the objects.
pub fn payload(tag: &str, len: usize) -> Vec<u8> {
    let line = format!("{tag} payload line\n");
    line.repeat(len / line.len() + 1).into_bytes()[..len].to_vec()
}

pub fn sevenzip_available() -> bool {
    Command::new("7z").arg("--help").output().is_ok_and(|o| o.status.success())
}

pub struct Site {
    pub dir: PathBuf,
}

impl Site {
    pub fn new(dir: PathBuf) -> Site {
        fs::create_dir_all(&dir).unwrap();
        Site { dir }
    }

    pub fn url(&self) -> String {
        format!("file://{}", self.dir.display())
    }

    /// Writes the objects, the manifest, the optional archive and the channel file; returns the manifest.
    pub fn publish(&self, channel: &str, release: &Release) -> ReleaseManifest {
        let mut files = Vec::new();
        for (path, bytes) in &release.files {
            let sha = sha256_bytes(bytes);
            write_file(&self.dir.join("objects").join(&sha[..2]).join(&sha), bytes);
            files.push(ManifestFile { path: path.clone(), size: bytes.len() as u64, sha256: sha, executable: false });
        }
        let version = &release.version;
        let archive = self.write_archive(release, version);
        let total_size = files.iter().map(|f| f.size).sum();
        let manifest = ReleaseManifest {
            schema_version: SCHEMA_VERSION,
            product: PRODUCT.to_string(),
            name: "Example Mod".to_string(),
            version: version.clone(),
            complete: release.complete,
            launcher_min: None,
            objects_base: "objects/".to_string(),
            components: Components {
                client: ClientComponent {
                    version: "1.0.0".to_string(),
                    revision: "a".repeat(40),
                    exe: "client/d2r-client.exe".to_string(),
                    platform: "windows-x64".to_string(),
                },
                server: ServerComponent {
                    version: "1.0.0".to_string(),
                    revision: "b".repeat(40),
                    exe: "client/d2-server.exe".to_string(),
                },
                mods: vec![ModComponent {
                    id: PRODUCT.to_string(),
                    version: "0.1.0".to_string(),
                    dir: "client/mods/example-mod".to_string(),
                }],
            },
            launch: LaunchConfig { rules: RULES_D2R.to_string(), shared_stash: release.shared_stash },
            d2r: Some(D2rInfo { build: Some(95032), version: Some("3.4".to_string()) }),
            empty_dirs: release.empty_dirs.clone(),
            archive,
            launcher: release.launcher.iter().map(|e| (launcher_core::platform::platform_key().to_string(), e.clone())).collect::<BTreeMap<_, _>>(),
            file_count: files.len() as u64,
            total_size,
            files,
        };
        let bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        write_file(&self.dir.join(format!("releases/{version}/release-manifest.json")), &bytes);
        let channel_file = ChannelFile {
            schema_version: SCHEMA_VERSION,
            product: PRODUCT.to_string(),
            version: version.clone(),
            manifest: format!("releases/{version}/release-manifest.json"),
            manifest_sha256: sha256_bytes(&bytes),
            published_at: "2026-12-17T00:00:00Z".to_string(),
            launcher: release
                .channel_launcher
                .iter()
                .map(|e| (launcher_core::platform::platform_key().to_string(), e.clone()))
                .collect::<BTreeMap<_, _>>(),
        };
        write_file(&self.dir.join(format!("channels/{channel}.json")), &serde_json::to_vec_pretty(&channel_file).unwrap());
        manifest
    }

    fn write_archive(&self, release: &Release, version: &str) -> Option<ArchiveInfo> {
        let name = format!("example-mod-{version}.7z");
        let rel = format!("releases/{version}/{name}");
        let target = self.dir.join(&rel);
        match release.archive {
            ArchiveKind::None => return None,
            ArchiveKind::Garbage => write_file(&target, b"definitely not 7z\n"),
            ArchiveKind::Real7z => {
                let staging = self.dir.join(format!(".stage-{version}"));
                let _ = fs::remove_dir_all(&staging);
                for (path, bytes) in &release.files {
                    write_file(&staging.join(path), bytes);
                }
                for dir in &release.empty_dirs {
                    fs::create_dir_all(staging.join(dir)).unwrap();
                }
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                let _ = fs::remove_file(&target);
                let status = Command::new("7z")
                    .args(["a", "-t7z", "-m0=lzma2", "-mx=7", "-mf=off", "-mhc=off", "-ms=on", "-mmt=on"])
                    .args(["-mtm=off", "-mtc=off", "-mta=off", "-bd", "-y"])
                    .arg(&target)
                    .arg("client")
                    .current_dir(&staging)
                    .output()
                    .expect("7z runs");
                assert!(status.status.success(), "7z failed: {}", String::from_utf8_lossy(&status.stdout));
                fs::remove_dir_all(&staging).unwrap();
            }
        }
        let bytes = fs::read(&target).unwrap();
        Some(ArchiveInfo { name, path: rel, size: bytes.len() as u64, sha256: sha256_bytes(&bytes) })
    }

    /// Remove the object of a file so a download of it fails.
    pub fn drop_object(&self, bytes: &[u8]) {
        let sha = sha256_bytes(bytes);
        fs::remove_file(self.dir.join("objects").join(&sha[..2]).join(&sha)).unwrap();
    }
}

/// `<root>/pfx` with a valid fake D2R folder, a `z:` drive and an empty `Data/`; returns `(prefix, d2r_dir)`.
#[cfg(unix)]
pub fn fake_d2r(root: &Path) -> (PathBuf, PathBuf) {
    let prefix = root.join("pfx");
    let d2r = prefix.join("drive_c/Program Files (x86)/Diablo II Resurrected");
    fs::create_dir_all(d2r.join("Data")).unwrap();
    fs::write(d2r.join("D2R.exe"), b"fake").unwrap();
    fs::write(d2r.join(".build.info"), "Branch!STRING:0|Active!DEC:1|Version!STRING:0\nus|1|3.4.95032\n").unwrap();
    fs::create_dir_all(prefix.join("dosdevices")).unwrap();
    std::os::unix::fs::symlink("../drive_c", prefix.join("dosdevices/c:")).unwrap();
    std::os::unix::fs::symlink("/", prefix.join("dosdevices/z:")).unwrap();
    (prefix, d2r)
}

pub fn brand_file(root: &Path) -> PathBuf {
    let path = root.join("brand.json");
    fs::write(&path, BRAND_JSON).unwrap();
    path
}

/// Every file below `dir` as `(relative path, bytes)`, sorted; folders are not listed.
pub fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.push((rel, fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}
