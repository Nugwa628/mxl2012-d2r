//! The verified client and server command line (spec 6); identical tokens on both operating systems.

use std::path::{Path, PathBuf};

use crate::auth::LoginAuthArgs;
use crate::brand::{Brand, BrandRealm};
use crate::confine;
use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientPaths {
    pub client_exe: String,
    pub server_exe: String,
    pub mods_dir: String,
    pub d2r_dir: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub shared_stash: bool,
}

/// Environment variables removed from the client process; `D2R_NO_MODS` would silently disable every mod.
pub const SCRUB_ENV: &[&str] = &[
    "D2R_NO_MODS",
    "D2R_MODS_DIR",
    "D2R_TCPIP_SERVER_EXE",
    "D2R_TCPIP_SERVER_DATA",
    "D2R_TCPIP_SERVER_DATA_DIR",
    "D2R_GAME_FILES",
];

/// Removed as well for an online start: the brand's realm is the only transport and trust, and no ambient credentials leak in.
pub const REALM_SCRUB_ENV: &[&str] =
    &["D2R_REALM_TRANSPORT", "D2R_REALM_CA_CERT", "D2R_REALM_PASSWORD", "D2R_REALM_GAME_PASSWORD"];

/// The variables removed from the client process: [`SCRUB_ENV`], plus [`REALM_SCRUB_ENV`] when `realm` is set.
pub fn client_scrub_env(realm: Option<&BrandRealm>) -> Vec<String> {
    let realm_vars = if realm.is_some() { REALM_SCRUB_ENV } else { &[] };
    SCRUB_ENV.iter().chain(realm_vars).map(|name| (*name).to_string()).collect()
}

const RESERVED: &[&str] = &[
    "--d2r",
    "--shared-stash",
    "--cookie-path",
    "--machine-guid",
    "--volume-serial",
    "--rust-gateway",
    "--realm-terror-zones",
    "--quic-only",
    "--realm-ca-cert",
    "--realm-spki-pin",
    "--server",
    "--mods-dir",
    "--no-mods",
    "--server-exe",
    "--server-data",
    "--server-data-dir",
    "--data-dir",
    "--data",
    "--mod-dir",
    "realm",
    "serve-control",
];

/// `d2r-client --d2r [--shared-stash] --mods-dir <mods> realm --server-exe <srv> --server-data d2r --server-data-dir <d2r>`.
pub fn client_args(p: &ClientPaths, o: &LaunchOptions) -> Vec<String> {
    client_args_with_auth(p, o, &LoginAuthArgs::default())
}

/// `d2r-client` argv with optional native-Linux login flags inserted before `--mods-dir`.
pub fn client_args_with_auth(p: &ClientPaths, o: &LaunchOptions, auth: &LoginAuthArgs) -> Vec<String> {
    let mut args = vec!["--d2r".to_string()];
    if o.shared_stash {
        args.push("--shared-stash".to_string());
    }
    push_auth(&mut args, auth);
    args.extend([
        "--mods-dir".to_string(),
        p.mods_dir.clone(),
        "realm".to_string(),
        "--server-exe".to_string(),
        p.server_exe.clone(),
        "--server-data".to_string(),
        "d2r".to_string(),
        "--server-data-dir".to_string(),
        p.d2r_dir.clone(),
    ]);
    args
}

/// Online realm argv (rules, auth, QUIC trust, `--mods-dir`, `realm --server`); `ca_cert` is the resolved path the client opens.
pub fn client_args_online(
    p: &ClientPaths,
    o: &LaunchOptions,
    auth: &LoginAuthArgs,
    realm: &BrandRealm,
    ca_cert: Option<&str>,
) -> Result<Vec<String>> {
    if let Some(ca) = ca_cert {
        validate_realm_ca(ca)?;
    }
    let mut args = Vec::new();
    if realm.rust_gateway {
        args.push("--rust-gateway".to_string());
    }
    if realm.d2r {
        args.push("--d2r".to_string());
        if o.shared_stash {
            args.push("--shared-stash".to_string());
        }
    }
    push_auth(&mut args, auth);
    if realm.quic_only {
        args.push("--quic-only".to_string());
        if let Some(ca) = ca_cert {
            args.extend(["--realm-ca-cert".to_string(), ca.to_string()]);
        }
        for pin in &realm.spki_pins {
            args.extend(["--realm-spki-pin".to_string(), pin.clone()]);
        }
    }
    args.extend([
        "--mods-dir".to_string(),
        p.mods_dir.clone(),
        "realm".to_string(),
        "--server".to_string(),
        realm.server(),
    ]);
    Ok(args)
}

fn push_auth(args: &mut Vec<String>, auth: &LoginAuthArgs) {
    for (flag, value) in [
        ("--cookie-path", &auth.cookie_path),
        ("--machine-guid", &auth.machine_guid),
        ("--volume-serial", &auth.volume_serial),
    ] {
        if let Some(value) = value {
            args.extend([flag.to_string(), value.clone()]);
        }
    }
}

/// `d2-server --mods-dir <mods> serve-control --data-dir <d2r> --data d2r --d2r [--shared-stash]`; the global flag precedes the mode.
pub fn verify_server_args(p: &ClientPaths, o: &LaunchOptions) -> Vec<String> {
    let mut args = vec![
        "--mods-dir".to_string(),
        p.mods_dir.clone(),
        "serve-control".to_string(),
        "--data-dir".to_string(),
        p.d2r_dir.clone(),
        "--data".to_string(),
        "d2r".to_string(),
        "--d2r".to_string(),
    ];
    if o.shared_stash {
        args.push("--shared-stash".to_string());
    }
    args
}

/// Variables the client needs; `D2R_GAME` lets its asset source find a non-default D2R install.
pub fn client_env(p: &ClientPaths) -> Vec<(String, String)> {
    vec![("D2R_GAME".to_string(), p.d2r_dir.clone())]
}

/// The launcher-owned copy of the realm CA that the client opens, below the launcher data folder.
pub const REALM_CA_COPY: &str = "realm/realm-ca.pem";

const MAX_REALM_CA_BYTES: u64 = 1 << 20;

pub fn realm_ca_copy_path(data_dir: &Path) -> PathBuf {
    data_dir.join(REALM_CA_COPY)
}

/// The staged CA copy the client gets; an error when the realm has a CA but none was staged.
pub fn realm_ca_for<'a>(realm: &BrandRealm, staged: Option<&'a Path>) -> Result<Option<&'a Path>> {
    match (&realm.ca_cert, staged) {
        (None, _) => Ok(None),
        (Some(_), Some(path)) => Ok(Some(path)),
        (Some(_), None) => Err(Error::Launch("the realm CA copy was not prepared".to_string())),
    }
}

/// Reads the realm CA through confined folder handles: a link, a folder or an escape on the way is refused.
pub fn read_realm_ca(install_dir: &Path, rel: &str) -> Result<Vec<u8>> {
    use std::io::Read;
    let missing = || Error::Refused(format!("realm CA certificate {rel} is missing from the install; run Repair"));
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let root = confine::Dir::open_existing_root(install_dir)?.ok_or_else(missing)?;
    let parent = root.descend(dir, false)?.ok_or_else(missing)?;
    let file = match parent.open_read(name) {
        Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(missing()),
        other => other?,
    };
    let mut bytes = Vec::new();
    file.take(MAX_REALM_CA_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_REALM_CA_BYTES {
        return Err(Error::Refused(format!("realm CA certificate {rel} is larger than {MAX_REALM_CA_BYTES} bytes")));
    }
    Ok(bytes)
}

/// Atomically rewrites the single private copy of the realm CA below `data_dir`, owner-only on Unix.
pub fn stage_realm_ca(data_dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    use std::io::Write;
    confine::write_atomic_with(data_dir, REALM_CA_COPY, |file| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        Ok(())
    })?;
    Ok(realm_ca_copy_path(data_dir))
}

/// The resolved realm CA path obeys the same rules as the other client paths.
pub fn validate_realm_ca(path: &str) -> Result<()> {
    let bad = |why: &str| Err(Error::Launch(format!("realm CA path {why}")));
    if path.is_empty() {
        return bad("is empty");
    }
    if path.contains(['\0', '\r', '\n']) {
        return bad("contains a NUL or line break");
    }
    if path.starts_with('-') || RESERVED.contains(&path) {
        return bad("looks like a command-line flag");
    }
    Ok(())
}

/// Every value must be non-empty, free of NUL/CR/LF, not option-like and not a reserved flag or command word.
pub fn validate(p: &ClientPaths) -> Result<()> {
    for (name, value) in [
        ("client exe", &p.client_exe),
        ("server exe", &p.server_exe),
        ("mods dir", &p.mods_dir),
        ("D2R dir", &p.d2r_dir),
    ] {
        let bad = |why: &str| Err(Error::Launch(format!("{name} {why}")));
        if value.is_empty() {
            return bad("is empty");
        }
        if value.contains(['\0', '\r', '\n']) {
            return bad("contains a NUL or line break");
        }
        if value.starts_with('-') || RESERVED.contains(&value.as_str()) {
            return bad("looks like a command-line flag");
        }
    }
    Ok(())
}

/// Install-relative path (`client/...`, `/` or `\` separated) that belongs to the player and is never shipped, backed up over or removed.
pub fn is_player_data_path(rel_path: &str, brand: &Brand) -> bool {
    const BUILT_IN_DIRS: &[&str] = &["client/d2r-saves", "client/1.14d-saves"];
    const BUILT_IN_FILES: &[&str] = &["client/mods/mods-state.json"];
    let path = normalize(rel_path);
    let under = |prefix: &str| path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'));
    BUILT_IN_DIRS.iter().any(|d| under(d))
        || BUILT_IN_FILES.iter().any(|f| path == *f)
        || brand.player_data.iter().any(|extra| under(&normalize(extra)))
}

fn normalize(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_paths() -> ClientPaths {
        ClientPaths {
            client_exe: "/opt/example/client/d2r-client".into(),
            server_exe: "/opt/example/client/d2-server".into(),
            mods_dir: "/opt/example/client/mods".into(),
            d2r_dir: "/opt/example/d2r".into(),
        }
    }

    #[test]
    fn client_args_with_auth_inserts_flags_before_mods_dir() {
        let p = sample_paths();
        let auth = LoginAuthArgs {
            cookie_path: Some("/opt/example/cookie.bin".into()),
            machine_guid: Some("00112233-4455-6677-8899-aabbccddeeff".into()),
            volume_serial: Some("1234ABCD".into()),
        };
        let args = client_args_with_auth(&p, &LaunchOptions { shared_stash: true }, &auth);
        assert_eq!(
            args,
            [
                "--d2r",
                "--shared-stash",
                "--cookie-path",
                "/opt/example/cookie.bin",
                "--machine-guid",
                "00112233-4455-6677-8899-aabbccddeeff",
                "--volume-serial",
                "1234ABCD",
                "--mods-dir",
                "/opt/example/client/mods",
                "realm",
                "--server-exe",
                "/opt/example/client/d2-server",
                "--server-data",
                "d2r",
                "--server-data-dir",
                "/opt/example/d2r",
            ]
        );
    }

    #[test]
    fn validate_rejects_auth_reserved_flags() {
        for flag in ["--cookie-path", "--machine-guid", "--volume-serial"] {
            let mut p = sample_paths();
            p.mods_dir = flag.into();
            assert!(matches!(validate(&p), Err(Error::Launch(_))), "accepted {flag}");
        }
    }
}
