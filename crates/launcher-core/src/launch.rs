//! The verified client and server command line (spec 6); identical tokens on both operating systems.

use crate::auth::LoginAuthArgs;
use crate::brand::Brand;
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

const RESERVED: &[&str] = &[
    "--d2r",
    "--shared-stash",
    "--cookie-path",
    "--machine-guid",
    "--volume-serial",
    "--rust-gateway",
    "--realm-terror-zones",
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
    if let Some(path) = &auth.cookie_path {
        args.push("--cookie-path".to_string());
        args.push(path.clone());
    }
    if let Some(guid) = &auth.machine_guid {
        args.push("--machine-guid".to_string());
        args.push(guid.clone());
    }
    if let Some(serial) = &auth.volume_serial {
        args.push("--volume-serial".to_string());
        args.push(serial.clone());
    }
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
