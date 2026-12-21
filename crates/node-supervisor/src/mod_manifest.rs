use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use d2_mod::ModManifest;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

const MOD_MANIFEST_DIGEST_DOMAIN: &[u8] = b"d2-mod-manifest/v1\0";

fn load_enabled_server_manifests(mods_dir: &Path) -> Result<Vec<ModManifest>> {
    if !mods_dir.is_dir() {
        return Err(Error::Enrollment(format!(
            "mods directory {} does not exist or is not a directory",
            mods_dir.display()
        )));
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(mods_dir)
        .map_err(|error| {
            Error::Enrollment(format!(
                "cannot read mods directory {}: {error}",
                mods_dir.display()
            ))
        })?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir() && path.join("mod.toml").is_file())
        .collect();
    dirs.sort();

    let mut seen_ids = BTreeSet::new();
    let mut manifests = Vec::new();
    for dir in dirs {
        let manifest_path = dir.join("mod.toml");
        let manifest = ModManifest::load_from_file(&manifest_path).map_err(|error| {
            Error::Enrollment(format!("cannot read {}: {error}", manifest_path.display()))
        })?;
        if manifest.is_client_only() || !manifest.has_server_content() {
            continue;
        }
        if !seen_ids.insert(manifest.id.clone()) {
            return Err(Error::Enrollment(format!(
                "duplicate server mod id {:?} in {}",
                manifest.id,
                mods_dir.display()
            )));
        }
        if !manifest.enabled {
            continue;
        }
        manifests.push(manifest);
    }
    Ok(manifests)
}

fn canonical_mod_manifest_digest(mut entries: Vec<(String, String)>) -> Result<[u8; 32]> {
    let count = u16::try_from(entries.len()).map_err(|_| {
        Error::Enrollment(format!(
            "too many active server mods for manifest digest (max {})",
            u16::MAX
        ))
    })?;
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    hasher.update(MOD_MANIFEST_DIGEST_DOMAIN);
    hasher.update(count.to_le_bytes());
    for (id, min_version) in &entries {
        let id_len = u16::try_from(id.len()).map_err(|_| {
            Error::Enrollment(format!("mod id length exceeds {} bytes", u16::MAX))
        })?;
        let ver_len = u16::try_from(min_version.len()).map_err(|_| {
            Error::Enrollment(format!(
                "mod {:?} min_version length exceeds {} bytes",
                id,
                u16::MAX
            ))
        })?;
        hasher.update(id_len.to_le_bytes());
        hasher.update(id.as_bytes());
        hasher.update(ver_len.to_le_bytes());
        hasher.update(min_version.as_bytes());
    }
    Ok(hasher.finalize().into())
}

pub fn compute_mod_manifest_sha256(mods_dir: &Path) -> Result<[u8; 32]> {
    let entries = load_enabled_server_manifests(mods_dir)?
        .into_iter()
        .map(|manifest| {
            let min_version = manifest.effective_min_version().to_owned();
            (manifest.id, min_version)
        })
        .collect();
    canonical_mod_manifest_digest(entries)
}

pub fn compute_mod_manifest_sha256_hex(mods_dir: &Path) -> Result<String> {
    Ok(hex::encode(compute_mod_manifest_sha256(mods_dir)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_mod(root: &Path, dir_name: &str, toml_body: &str) {
        let dir = root.join(dir_name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mod.toml"), toml_body).unwrap();
    }

    fn expected_digest(entries: &[(&str, &str)]) -> String {
        let mut sorted: Vec<(&str, &str)> = entries.to_vec();
        sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let mut hasher = Sha256::new();
        hasher.update(b"d2-mod-manifest/v1\0");
        hasher.update((sorted.len() as u16).to_le_bytes());
        for (id, ver) in sorted {
            hasher.update((id.len() as u16).to_le_bytes());
            hasher.update(id.as_bytes());
            hasher.update((ver.len() as u16).to_le_bytes());
            hasher.update(ver.as_bytes());
        }
        hex::encode(hasher.finalize())
    }

    #[test]
    fn empty_mods_dir_hashes_zero_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let hex_digest = compute_mod_manifest_sha256_hex(tmp.path()).unwrap();
        assert_eq!(hex_digest.len(), 64);
        assert_eq!(hex_digest, expected_digest(&[]));
    }

    #[test]
    fn missing_or_non_dir_mods_path_returns_enrollment_error() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("does-not-exist");
        assert!(matches!(
            compute_mod_manifest_sha256(&missing),
            Err(Error::Enrollment(_))
        ));

        let file = tmp.path().join("not-a-dir");
        std::fs::write(&file, b"hello").unwrap();
        assert!(matches!(
            compute_mod_manifest_sha256(&file),
            Err(Error::Enrollment(_))
        ));
    }

    #[test]
    fn filters_client_only_disabled_and_non_server_mods_and_applies_min_version_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        write_mod(
            tmp.path(),
            "01-server-minver",
            r#"
id = "beta-core"
name = "Beta Core"
version = "2.4.1"
min_version = "2.0.0"
side = "server"
"#,
        );
        write_mod(
            tmp.path(),
            "02-both-fallback",
            r#"
id = "alpha-rules"
name = "Alpha Rules"
version = "1.3.0"
game_rules = "classic-ext"
"#,
        );
        write_mod(
            tmp.path(),
            "03-client-side",
            r#"
id = "client-side-mod"
name = "Client Side"
version = "1.0.0"
side = "client"
game_rules = "ignored-rules"
"#,
        );
        write_mod(
            tmp.path(),
            "04-client-flag",
            r#"
id = "client-flag-mod"
name = "Client Flag"
version = "1.0.0"
client_only = true
game_rules = "ignored-rules"
"#,
        );
        write_mod(
            tmp.path(),
            "05-visual-only",
            r#"
id = "visual-only"
name = "Visual Only"
version = "1.0.0"
"#,
        );
        write_mod(
            tmp.path(),
            "06-disabled",
            r#"
id = "disabled-server"
name = "Disabled Server"
version = "9.9.9"
side = "server"
enabled = false
"#,
        );
        std::fs::create_dir_all(tmp.path().join("07-no-manifest")).unwrap();
        std::fs::write(tmp.path().join("stray.toml"), b"ignored").unwrap();

        let digest = compute_mod_manifest_sha256_hex(tmp.path()).unwrap();
        assert_eq!(
            digest,
            expected_digest(&[("alpha-rules", "1.3.0"), ("beta-core", "2.0.0")])
        );
    }

    #[test]
    fn duplicate_server_mod_id_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let body = r#"
id = "dup-mod"
name = "Duplicate"
version = "1.0.0"
side = "server"
"#;
        write_mod(tmp.path(), "dir-a", body);
        write_mod(tmp.path(), "dir-b", body);

        let err = compute_mod_manifest_sha256(tmp.path()).unwrap_err();
        assert!(matches!(err, Error::Enrollment(ref msg) if msg.contains("dup-mod")));
    }

    #[test]
    fn sorting_is_deterministic_across_directory_names() {
        let tmp_a = tempfile::tempdir().unwrap();
        let tmp_b = tempfile::tempdir().unwrap();
        let mod_one = r#"
id = "mod-a"
name = "Mod A"
version = "1.0.0"
side = "server"
"#;
        let mod_two = r#"
id = "mod-z"
name = "Mod Z"
version = "3.2.0"
min_version = "3.0.0"
side = "server"
"#;

        write_mod(tmp_a.path(), "00-z", mod_two);
        write_mod(tmp_a.path(), "99-a", mod_one);

        write_mod(tmp_b.path(), "00-a", mod_one);
        write_mod(tmp_b.path(), "99-z", mod_two);

        let hash_a = compute_mod_manifest_sha256_hex(tmp_a.path()).unwrap();
        let hash_b = compute_mod_manifest_sha256_hex(tmp_b.path()).unwrap();
        assert_eq!(hash_a, hash_b);
        assert_eq!(hash_a, expected_digest(&[("mod-a", "1.0.0"), ("mod-z", "3.0.0")]));
    }

    #[test]
    fn configured_fixture_mods_dir_matches_expected_sha256() {
        let Ok(dir) = std::env::var("NODE_SUPERVISOR_MODS_FIXTURE_DIR") else {
            return;
        };
        let path = Path::new(&dir);
        if !path.is_dir() {
            return;
        }
        let actual = compute_mod_manifest_sha256_hex(path).unwrap();
        if let Ok(expected) = std::env::var("NODE_SUPERVISOR_MODS_FIXTURE_SHA256") {
            assert_eq!(actual, expected.trim().to_ascii_lowercase());
        } else {
            assert_eq!(actual.len(), 64);
        }
    }
}
