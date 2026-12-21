//! The verified client and server command line (spec 6); identical tokens on both operating systems.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::auth::LoginAuthArgs;
use crate::brand::{Brand, BrandRealm};
use crate::confine;
use crate::error::{Error, Result};
use crate::types::PlayRequest;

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
pub const REALM_SCRUB_ENV: &[&str] = &[
    "D2R_REALM_TRANSPORT",
    "D2R_REALM_CA_CERT",
    "D2R_REALM_PASSWORD",
    "D2R_REALM_GAME_PASSWORD",
    "D2R_REALM_SPKI_PINS",
    "D2R_REALM_PRESET",
];

/// The variables removed from the client process: [`SCRUB_ENV`], plus [`REALM_SCRUB_ENV`] when `realm` is set.
pub fn client_scrub_env(realm: Option<&BrandRealm>) -> Vec<String> {
    let realm_vars = if realm.is_some() { REALM_SCRUB_ENV } else { &[] };
    SCRUB_ENV.iter().chain(realm_vars).map(|name| (*name).to_string()).collect()
}

/// The variables removed for a Play start: the realm set whenever the start is online or carries the brand's realm preset.
pub fn play_scrub_env(req: &PlayRequest) -> Vec<String> {
    client_scrub_env(req.realm.as_ref().or(req.realm_preset.as_ref()))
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
    "--realm-preset",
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
    client_args_with_preset(p, o, auth, None)
}

/// [`client_args_with_auth`] plus `--realm-preset <preset>` before `--mods-dir`, so the offline client can offer the realm.
pub fn client_args_with_preset(p: &ClientPaths, o: &LaunchOptions, auth: &LoginAuthArgs, preset: Option<&str>) -> Vec<String> {
    let mut args = vec!["--d2r".to_string()];
    if o.shared_stash {
        args.push("--shared-stash".to_string());
    }
    push_auth(&mut args, auth);
    if let Some(preset) = preset {
        args.extend(["--realm-preset".to_string(), preset.to_string()]);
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

/// Folder below the launcher data folder that holds the content-addressed realm CA copies.
pub const REALM_CA_DIR: &str = "realm";

/// The newest staged copies kept, so a rotation never removes a certificate an earlier start may still open.
pub const REALM_CA_KEEP: usize = 4;

const MAX_REALM_CA_BYTES: u64 = 1 << 20;

/// `realm-ca-<first 16 lower-case hex of the SHA-256 of the CA bytes>.pem`.
pub fn realm_ca_copy_name(bytes: &[u8]) -> String {
    format!("realm-ca-{}.pem", &hex::encode(Sha256::digest(bytes))[..16])
}

/// Where the owner-only copy of the realm CA `bytes` lives; the name follows the content.
pub fn realm_ca_copy_path(data_dir: &Path, bytes: &[u8]) -> PathBuf {
    data_dir.join(REALM_CA_DIR).join(realm_ca_copy_name(bytes))
}

fn is_staged_name(name: &str) -> bool {
    name.strip_prefix("realm-ca-")
        .and_then(|rest| rest.strip_suffix(".pem"))
        .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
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

/// Atomically writes the content-addressed owner-only (Unix) copy of the realm CA and prunes all but the newest [`REALM_CA_KEEP`].
pub fn stage_realm_ca(data_dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    use std::io::Write;
    let name = realm_ca_copy_name(bytes);
    let folder = confine::Dir::open_root(data_dir)?.ensure(REALM_CA_DIR)?;
    folder.write_atomic_with(&name, |file| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(bytes)?;
        Ok(())
    })?;
    let mut staged: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(folder.path())?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let file_name = entry.file_name().into_string().ok()?;
            let modified = entry.metadata().ok()?.modified().ok()?;
            (is_staged_name(&file_name) && file_name != name).then_some((modified, file_name))
        })
        .collect();
    staged.sort_by(|a, b| b.cmp(a));
    for (_, stale) in staged.into_iter().skip(REALM_CA_KEEP - 1) {
        let _ = folder.remove_file(&stale);
    }
    Ok(realm_ca_copy_path(data_dir, bytes))
}

/// File name of the realm preset inside [`REALM_CA_DIR`].
pub const REALM_PRESET_FILE: &str = "realm.json";

/// Where the owner-only realm preset the offline client reads lives.
pub fn realm_preset_path(data_dir: &Path) -> PathBuf {
    data_dir.join(REALM_CA_DIR).join(REALM_PRESET_FILE)
}

/// A planned offline realm preset: the file to write, its content, and the `--realm-preset` value in the client's path form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealmPresetPlan {
    pub data_dir: PathBuf,
    pub file: PathBuf,
    pub arg: String,
    pub json: Vec<u8>,
}

impl RealmPresetPlan {
    /// Atomically writes the preset (owner-only on Unix) below the planned data folder through confined folder handles.
    pub fn write(&self) -> Result<()> {
        use std::io::Write;
        let folder = confine::Dir::open_root(&self.data_dir)?.ensure(REALM_CA_DIR)?;
        folder.write_atomic_with(REALM_PRESET_FILE, |file| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            file.write_all(&self.json)?;
            Ok(())
        })
    }
}

/// Plans the preset of `realm`: its JSON with `caCert` replaced by the staged copy; `form` renders a native path in the client's path form.
pub fn plan_realm_preset(
    realm: &BrandRealm,
    data_dir: &Path,
    staged_ca: Option<&Path>,
    form: &dyn Fn(&Path) -> Result<String>,
) -> Result<RealmPresetPlan> {
    if data_dir.as_os_str().is_empty() {
        return Err(Error::Launch("launcher data dir is empty".to_string()));
    }
    let ca = realm_ca_for(realm, staged_ca)?.map(form).transpose()?;
    if let Some(ca) = &ca {
        validate_realm_ca(ca)?;
    }
    let file = realm_preset_path(data_dir);
    let arg = form(&file)?;
    check_arg_path("realm preset path", &arg)?;
    let preset = BrandRealm { ca_cert: ca, ..realm.clone() };
    let json = serde_json::to_vec_pretty(&preset).map_err(|e| Error::Launch(format!("realm preset: {e}")))?;
    Ok(RealmPresetPlan { data_dir: data_dir.to_path_buf(), file, arg, json })
}

/// The preset an offline start carries: only when the request has no online realm and names a realm preset.
pub fn offline_realm_preset(req: &PlayRequest, form: &dyn Fn(&Path) -> Result<String>) -> Result<Option<RealmPresetPlan>> {
    match (&req.realm, &req.realm_preset) {
        (None, Some(realm)) => plan_realm_preset(realm, &req.data_dir, req.realm_ca.as_deref(), form).map(Some),
        _ => Ok(None),
    }
}

/// The resolved realm CA path obeys the same rules as the other client paths.
pub fn validate_realm_ca(path: &str) -> Result<()> {
    check_arg_path("realm CA path", path)
}

fn check_arg_path(name: &str, value: &str) -> Result<()> {
    let bad = |why: &str| Err(Error::Launch(format!("{name} {why}")));
    if value.is_empty() {
        return bad("is empty");
    }
    if value.contains(['\0', '\r', '\n']) {
        return bad("contains a NUL or line break");
    }
    if value.starts_with('-') || RESERVED.contains(&value) {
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
        check_arg_path(name, value)?;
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

    const PIN_A: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const PIN_B: &str = "2222222222222222222222222222222222222222222222222222222222222222";
    const STAGED_CA: &str = "/opt/example/data/realm/realm-ca-0123456789abcdef.pem";

    fn quic_realm() -> BrandRealm {
        serde_json::from_value(serde_json::json!({
            "host": "realm.example.invalid",
            "port": 6112,
            "rustGateway": true,
            "d2r": true,
            "quicOnly": true,
            "caCert": "client/realm/realm-ca.pem",
            "spkiPins": [PIN_A, PIN_B],
        }))
        .unwrap()
    }

    fn sample_auth() -> LoginAuthArgs {
        LoginAuthArgs {
            cookie_path: Some("/opt/example/cookie.bin".into()),
            machine_guid: Some("00112233-4455-6677-8899-aabbccddeeff".into()),
            volume_serial: Some("1234ABCD".into()),
        }
    }

    #[test]
    fn client_args_online_golden_vector() {
        let args = client_args_online(
            &sample_paths(),
            &LaunchOptions { shared_stash: true },
            &sample_auth(),
            &quic_realm(),
            Some(STAGED_CA),
        )
        .unwrap();
        assert_eq!(
            args,
            [
                "--rust-gateway",
                "--d2r",
                "--shared-stash",
                "--cookie-path",
                "/opt/example/cookie.bin",
                "--machine-guid",
                "00112233-4455-6677-8899-aabbccddeeff",
                "--volume-serial",
                "1234ABCD",
                "--quic-only",
                "--realm-ca-cert",
                STAGED_CA,
                "--realm-spki-pin",
                PIN_A,
                "--realm-spki-pin",
                PIN_B,
                "--mods-dir",
                "/opt/example/client/mods",
                "realm",
                "--server",
                "realm.example.invalid:6112",
            ]
        );
    }

    #[test]
    fn client_args_with_preset_puts_the_flag_before_mods_dir_and_none_is_byte_identical() {
        let p = sample_paths();
        let o = LaunchOptions { shared_stash: true };
        let auth = sample_auth();
        assert_eq!(client_args_with_preset(&p, &o, &auth, None), client_args_with_auth(&p, &o, &auth));
        let with = client_args_with_preset(&p, &o, &auth, Some("/opt/example/data/realm/realm.json"));
        let at = with.iter().position(|a| a == "--realm-preset").unwrap();
        assert_eq!(with[at + 1], "/opt/example/data/realm/realm.json");
        assert_eq!(with[at + 2], "--mods-dir");
        let mut without = with.clone();
        without.drain(at..at + 2);
        assert_eq!(without, client_args_with_auth(&p, &o, &auth));
    }

    #[test]
    fn the_preset_flag_is_reserved_and_the_realm_scrub_covers_all_six_variables() {
        let mut p = sample_paths();
        p.mods_dir = "--realm-preset".into();
        assert!(matches!(validate(&p), Err(Error::Launch(_))));
        assert_eq!(
            REALM_SCRUB_ENV,
            [
                "D2R_REALM_TRANSPORT",
                "D2R_REALM_CA_CERT",
                "D2R_REALM_PASSWORD",
                "D2R_REALM_GAME_PASSWORD",
                "D2R_REALM_SPKI_PINS",
                "D2R_REALM_PRESET",
            ]
        );
    }

    #[test]
    fn plan_realm_preset_rewrites_the_ca_and_serializes_the_brand_realm_schema() {
        let data = Path::new("/opt/example/data");
        let native = |p: &Path| p.to_str().map(str::to_string).ok_or_else(|| Error::Launch("path".to_string()));
        let plan = plan_realm_preset(&quic_realm(), data, Some(Path::new(STAGED_CA)), &native).unwrap();
        assert_eq!(plan.file, data.join("realm/realm.json"));
        assert_eq!(plan.arg, "/opt/example/data/realm/realm.json");
        let value: serde_json::Value = serde_json::from_slice(&plan.json).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "name": "",
                "host": "realm.example.invalid",
                "port": 6112,
                "rustGateway": true,
                "d2r": true,
                "quicOnly": true,
                "caCert": STAGED_CA,
                "spkiPins": [PIN_A, PIN_B],
                "defaultMode": "offline",
            })
        );
        assert_eq!(serde_json::from_slice::<BrandRealm>(&plan.json).unwrap().ca_cert.as_deref(), Some(STAGED_CA));
        let missing = plan_realm_preset(&quic_realm(), data, None, &native);
        assert!(matches!(missing, Err(Error::Launch(m)) if m.contains("realm CA copy")));
        let no_data = plan_realm_preset(&quic_realm(), Path::new(""), Some(Path::new(STAGED_CA)), &native);
        assert!(matches!(no_data, Err(Error::Launch(m)) if m.contains("data dir")));
    }

    #[cfg(unix)]
    #[test]
    fn writing_the_preset_is_atomic_owner_only_and_refuses_links() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let plan = RealmPresetPlan { data_dir: data.clone(), file: realm_preset_path(&data), arg: "x".into(), json: b"{\"a\":1}".to_vec() };
        plan.write().unwrap();
        let again = RealmPresetPlan { json: b"{\"a\":2}".to_vec(), ..plan.clone() };
        again.write().unwrap();
        assert_eq!(std::fs::read(&plan.file).unwrap(), b"{\"a\":2}");
        assert_eq!(std::fs::metadata(&plan.file).unwrap().permissions().mode() & 0o777, 0o600);
        let names: Vec<_> = std::fs::read_dir(data.join("realm")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["realm.json"], "no temp files remain");

        let target = tmp.path().join("elsewhere");
        std::fs::write(&target, b"keep").unwrap();
        std::fs::remove_file(&plan.file).unwrap();
        symlink(&target, &plan.file).unwrap();
        assert!(matches!(plan.write(), Err(Error::Refused(m)) if m.contains("link")));
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");

        std::fs::remove_file(&plan.file).unwrap();
        std::fs::remove_dir(data.join("realm")).unwrap();
        let other = tmp.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        symlink(&other, data.join("realm")).unwrap();
        assert!(matches!(plan.write(), Err(Error::Refused(m)) if m.contains("link")));
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0, "a linked realm folder is not followed");
    }
}
