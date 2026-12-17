//! The verified client and server command line (spec 6); identical tokens on both operating systems.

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
    let mut args = vec!["--d2r".to_string()];
    if o.shared_stash {
        args.push("--shared-stash".to_string());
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
