//! The realm CA handoff: confined read from the install, the private staged copy and the scrubbed client environment.

use std::fs;

use launcher_core::brand::BrandRealm;
use launcher_core::error::Error;
use launcher_core::launch::{
    client_scrub_env, read_realm_ca, realm_ca_copy_name, realm_ca_copy_path, stage_realm_ca, REALM_CA_DIR, REALM_CA_KEEP,
    REALM_SCRUB_ENV, SCRUB_ENV,
};
use sha2::{Digest, Sha256};
use serde_json::json;

const REL: &str = "client/realm/realm-ca.pem";

fn realm() -> BrandRealm {
    serde_json::from_value(json!({ "host": "realm.example.invalid" })).unwrap()
}

fn refused(result: Result<Vec<u8>, Error>) -> String {
    match result {
        Err(Error::Refused(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn online_starts_scrub_transport_trust_and_credential_variables() {
    assert_eq!(client_scrub_env(None), SCRUB_ENV);
    let online = client_scrub_env(Some(&realm()));
    assert_eq!(online[..SCRUB_ENV.len()], *SCRUB_ENV);
    assert_eq!(online[SCRUB_ENV.len()..], *REALM_SCRUB_ENV);
    for name in ["D2R_REALM_TRANSPORT", "D2R_REALM_CA_CERT", "D2R_REALM_PASSWORD", "D2R_REALM_GAME_PASSWORD"] {
        assert!(online.iter().any(|k| k == name), "{name}");
        assert!(!SCRUB_ENV.contains(&name), "{name} is scrubbed for online starts only");
    }
}

#[test]
fn the_realm_ca_is_read_from_a_plain_file_below_the_install() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = refused(read_realm_ca(tmp.path(), REL));
    assert!(missing.contains(REL) && missing.contains("Repair"), "{missing}");
    assert!(refused(read_realm_ca(&tmp.path().join("no-install"), REL)).contains("Repair"));

    let ca = tmp.path().join(REL);
    fs::create_dir_all(ca.parent().unwrap()).unwrap();
    assert!(refused(read_realm_ca(tmp.path(), REL)).contains("Repair"), "a missing file below an existing folder");
    fs::create_dir(&ca).unwrap();
    refused(read_realm_ca(tmp.path(), REL));
    fs::remove_dir(&ca).unwrap();

    fs::write(&ca, b"certificate bytes").unwrap();
    assert_eq!(read_realm_ca(tmp.path(), REL).unwrap(), b"certificate bytes");
    fs::write(tmp.path().join("top.crt"), b"top").unwrap();
    assert_eq!(read_realm_ca(tmp.path(), "top.crt").unwrap(), b"top");

    fs::write(&ca, vec![b'x'; (1 << 20) + 1]).unwrap();
    assert!(refused(read_realm_ca(tmp.path(), REL)).contains("larger"));
}

#[cfg(unix)]
#[test]
fn a_linked_realm_ca_or_parent_is_never_followed() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.crt");
    fs::write(&outside, b"x").unwrap();
    let install = tmp.path().join("install");
    fs::create_dir_all(install.join("client/realm")).unwrap();
    symlink(&outside, install.join(REL)).unwrap();
    assert!(refused(read_realm_ca(&install, REL)).contains("link"));

    fs::remove_file(install.join(REL)).unwrap();
    fs::remove_dir(install.join("client/realm")).unwrap();
    let other = tmp.path().join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("realm-ca.pem"), b"x").unwrap();
    symlink(&other, install.join("client/realm")).unwrap();
    assert!(refused(read_realm_ca(&install, REL)).contains("link"), "a linked folder is refused too");
}

fn staged_names(copy: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(copy.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn staged_copies_are_named_after_their_content() {
    let name = realm_ca_copy_name(b"first");
    assert_eq!(name, format!("realm-ca-{}.pem", &hex::encode(Sha256::digest(b"first"))[..16]));
    assert!(name.len() == "realm-ca-".len() + 16 + ".pem".len());
    assert_ne!(name, realm_ca_copy_name(b"second"));
    assert_eq!(name, realm_ca_copy_name(b"first"));
    let data = std::path::Path::new("/data");
    assert_eq!(realm_ca_copy_path(data, b"first"), data.join(REALM_CA_DIR).join(&name));
}

#[test]
fn staging_writes_a_private_copy_and_reusing_a_certificate_reuses_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let copy = stage_realm_ca(&data, b"first").unwrap();
    assert_eq!(copy, realm_ca_copy_path(&data, b"first"));
    assert_eq!(fs::read(&copy).unwrap(), b"first");

    assert_eq!(stage_realm_ca(&data, b"first").unwrap(), copy);
    assert_eq!(fs::read(&copy).unwrap(), b"first");
    assert_eq!(staged_names(&copy), [realm_ca_copy_name(b"first")], "no temp files or duplicates");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn a_rotated_certificate_gets_a_new_file_and_never_clobbers_the_previous_one() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let old = stage_realm_ca(&data, b"old root").unwrap();
    let new = stage_realm_ca(&data, b"new root").unwrap();
    assert_ne!(old, new);
    assert_eq!(fs::read(&old).unwrap(), b"old root", "an earlier start can still open its certificate");
    assert_eq!(fs::read(&new).unwrap(), b"new root");
    assert_eq!(staged_names(&new).len(), 2);
}

#[test]
fn only_the_newest_staged_copies_are_kept_and_foreign_files_stay() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let mut copies = Vec::new();
    for i in 0..REALM_CA_KEEP + 3 {
        copies.push(stage_realm_ca(&data, format!("root {i}").as_bytes()).unwrap());
        let age = std::time::SystemTime::now() - std::time::Duration::from_secs(1000 - i as u64);
        fs::File::options().write(true).open(copies.last().unwrap()).unwrap().set_modified(age).unwrap();
    }
    fs::write(data.join(REALM_CA_DIR).join("notes.txt"), b"mine").unwrap();
    fs::write(data.join(REALM_CA_DIR).join("realm-ca-short.pem"), b"mine").unwrap();
    let newest = stage_realm_ca(&data, b"root last").unwrap();
    let names = staged_names(&newest);
    let staged = names.iter().filter(|n| n.starts_with("realm-ca-") && n.len() == "realm-ca-".len() + 20).count();
    assert_eq!(staged, REALM_CA_KEEP, "{names:?}");
    assert!(newest.exists() && copies.last().unwrap().exists() && !copies[0].exists());
    assert!(names.contains(&"notes.txt".to_string()) && names.contains(&"realm-ca-short.pem".to_string()), "{names:?}");
}

#[test]
fn the_staged_copy_keeps_the_bytes_read_even_if_the_install_file_is_replaced_afterwards() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    let ca = install.join(REL);
    fs::create_dir_all(ca.parent().unwrap()).unwrap();
    fs::write(&ca, b"trusted root").unwrap();
    let bytes = read_realm_ca(&install, REL).unwrap();

    fs::remove_file(&ca).unwrap();
    fs::write(&ca, b"attacker root").unwrap();
    #[cfg(unix)]
    {
        fs::remove_file(&ca).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("elsewhere"), &ca).unwrap();
    }
    let copy = stage_realm_ca(&tmp.path().join("data"), &bytes).unwrap();
    assert_eq!(fs::read(copy).unwrap(), b"trusted root");
}

#[cfg(unix)]
#[test]
fn staging_refuses_a_linked_private_folder_or_file() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(&data).unwrap();
    symlink(&elsewhere, data.join("realm")).unwrap();
    assert!(matches!(stage_realm_ca(&data, b"x"), Err(Error::Refused(m)) if m.contains("link")));
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);

    fs::remove_file(data.join("realm")).unwrap();
    fs::create_dir_all(data.join("realm")).unwrap();
    let target = elsewhere.join("target");
    fs::write(&target, b"keep").unwrap();
    symlink(&target, realm_ca_copy_path(&data, b"x")).unwrap();
    assert!(matches!(stage_realm_ca(&data, b"x"), Err(Error::Refused(m)) if m.contains("link")));
    assert_eq!(fs::read(&target).unwrap(), b"keep");
}
