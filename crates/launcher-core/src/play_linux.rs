//! Linux play planning through Wine/Proton (spec 8.2).

use std::path::{Path, PathBuf};

use crate::auth::{self, AuthValueSource, LinuxAuthSummary, LoginAuthArgs};
use crate::brand::Brand;
use crate::detect;
use crate::error::{Error, Result};
use crate::game_end::GameProcess;
use crate::launch::{self, ClientPaths, LaunchOptions, RealmPresetPlan};
use crate::platform::Platform;
use crate::prefixes;
use crate::types::{
    D2rInstall, LaunchCommand, PlayRequest, PreflightWarning, Runner, RunnerChoice, SignInInfo,
    SignInVerdict, VerifyDataRequest,
};
use crate::wine::{self, HostEnv};

/// Makes Wine load vkd3d-proton's and DXVK's native DLLs; kept when the user set their own `WINEDLLOVERRIDES`.
pub const DEFAULT_DLL_OVERRIDES: &str = "d3d12=n;d3d12core=n;dxgi=n";
const GAME_EXES: [&str; 4] = ["d2r-client.exe", "d2-server.exe", "d2r-client", "d2-server"];
const CLIENT_EXES: [&str; 2] = ["d2r-client.exe", "d2r-client"];
const SERVER_EXES: [&str; 2] = ["d2-server.exe", "d2-server"];

pub struct LinuxPlatform;

impl Platform for LinuxPlatform {
    fn detect_installs(&self, brand: &Brand) -> Vec<D2rInstall> {
        let data_dir = crate::datadir::resolve_data_dir(brand, None).ok();
        detect_installs_in(&HostEnv::from_process(), data_dir.as_deref(), brand)
    }

    fn game_running(&self, install_dir: &Path) -> bool {
        let mut dirs = vec![install_dir.to_path_buf()];
        if let Ok(real) = install_dir.canonicalize() {
            if real != install_dir {
                dirs.push(real);
            }
        }
        let own_pid = std::process::id().to_string();
        let Ok(entries) = std::fs::read_dir("/proc") else { return false };
        entries.flatten().any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == own_pid.as_str() || name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            std::fs::read(entry.path().join("cmdline"))
                .is_ok_and(|cmdline| dirs.iter().any(|d| cmdline_matches_install(&cmdline, d)))
        })
    }

    fn plan_play(&self, req: &PlayRequest) -> Result<LaunchCommand> {
        plan_play_in(&HostEnv::from_process(), req)
    }

    fn plan_realm_preset(&self, req: &PlayRequest) -> Result<Option<RealmPresetPlan>> {
        plan_realm_preset(req)
    }

    fn plan_verify_data(&self, req: &VerifyDataRequest) -> Result<LaunchCommand> {
        plan_verify_data_in(&HostEnv::from_process(), req)
    }

    #[cfg(unix)]
    fn spawn(&self, cmd: &LaunchCommand, log: &Path) -> Result<GameProcess> {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        if let Some(dir) = log.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let out = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
        let err = out.try_clone()?;
        let mut command = Command::new(&cmd.program);
        command.args(&cmd.args).current_dir(&cmd.cwd);
        for key in &cmd.env_remove {
            command.env_remove(key);
        }
        for (key, value) in &cmd.env_set {
            command.env(key, value);
        }
        command.stdin(Stdio::null()).stdout(out).stderr(err).process_group(0);
        let child = command
            .spawn()
            .map_err(|e| Error::Launch(format!("{} could not be started: {e}", cmd.program.display())))?;
        Ok(GameProcess::watch(child))
    }

    #[cfg(not(unix))]
    fn spawn(&self, _cmd: &LaunchCommand, _log: &Path) -> Result<GameProcess> {
        Err(Error::Unsupported("starting a game through Wine needs Linux".to_string()))
    }

    fn sign_in_info(&self, req: &PlayRequest) -> Option<SignInInfo> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        sign_in_info_in(&HostEnv::from_process(), req, now)
    }

    fn open_url(&self, url: &str) -> Result<()> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(Error::InvalidArgs(format!("only http and https links can be opened, not '{url}'")));
        }
        xdg_open(url)
    }

    fn open_folder(&self, dir: &Path) -> Result<()> {
        let real = dir.canonicalize().map_err(|e| Error::Launch(format!("{} cannot be opened: {e}", dir.display())))?;
        if !real.is_dir() {
            return Err(Error::Launch(format!("{} is not a folder", dir.display())));
        }
        xdg_open(&real.to_string_lossy())
    }

    fn open_file(&self, file: &Path) -> Result<()> {
        if !file.is_file() {
            return Err(Error::Launch(format!("{} is not a file", file.display())));
        }
        xdg_open(&file.to_string_lossy())
    }

    fn show_file(&self, file: &Path) -> Result<()> {
        if !file.is_file() {
            return Err(Error::Launch(format!("{} is not a file", file.display())));
        }
        if show_in_file_manager(file) {
            return Ok(());
        }
        self.open_folder(file.parent().unwrap_or(file))
    }
}

/// Asks the desktop's file manager to show the file selected; false when none answers.
fn show_in_file_manager(file: &Path) -> bool {
    use std::process::{Command, Stdio};
    Command::new("dbus-send")
        .args(["--session", "--print-reply", "--reply-timeout=4000", "--dest=org.freedesktop.FileManager1"])
        .args(["/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems"])
        .args([format!("array:string:{}", file_uri(file)), "string:".to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Percent-encodes everything unusual; `dbus-send` splits its lists at commas.
fn file_uri(file: &Path) -> String {
    let mut uri = String::from("file://");
    for b in file.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(b) {
            uri.push(char::from(*b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Valid D2R folders in Steam libraries and every discovered prefix, with the brand's protected paths refused.
pub fn detect_installs_in(env: &HostEnv, launcher_data_dir: Option<&Path>, brand: &Brand) -> Vec<D2rInstall> {
    detect::detect_from_roots(&prefixes::d2r_candidates(env, launcher_data_dir), brand)
}

pub fn is_native_linux_install(install_dir: &Path) -> bool {
    install_dir.join("client").join("d2r-client").is_file()
}

pub fn is_native_linux_server(install_dir: &Path) -> bool {
    install_dir.join("client").join("d2-server").is_file()
}

pub fn is_wine_install(install_dir: &Path) -> bool {
    !is_native_linux_install(install_dir) && install_dir.join("client").join("d2r-client.exe").is_file()
}

fn is_valid_cookie_file(path: &Path) -> bool {
    auth::validate_cookie_path(path).is_ok_and(|valid| valid.is_file())
}

fn find_valid_prefix_cookie(prefix: &Path) -> Option<PathBuf> {
    auth::find_prefix_cookie_bin(prefix)
        .and_then(|p| auth::validate_cookie_path(&p).ok())
        .filter(|valid| valid.is_file())
}

pub fn resolve_auth_prefix_in(
    env: &HostEnv,
    data_dir: Option<&Path>,
    d2r_dir: &Path,
    explicit_prefix: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(prefix) = explicit_prefix.filter(|p| !p.as_os_str().is_empty()) {
        return Some(prefix.to_path_buf());
    }
    if !d2r_dir.as_os_str().is_empty() {
        if let Some(inferred) = prefixes::infer_prefix(d2r_dir) {
            return Some(inferred);
        }
    }
    let discovered = prefixes::discover_prefixes_in(env, data_dir);
    discovered
        .iter()
        .find(|p| p.has_d2r)
        .or_else(|| discovered.first())
        .map(|p| p.path.clone())
}

pub fn sign_in_info_in(env: &HostEnv, req: &PlayRequest, now: i64) -> Option<SignInInfo> {
    let data_dir = (!req.data_dir.as_os_str().is_empty()).then_some(req.data_dir.as_path());
    let resolved_prefix = resolve_auth_prefix_in(env, data_dir, &req.d2r_dir, req.prefix.as_deref());
    let account_ts = resolved_prefix
        .as_deref()
        .and_then(|prefix| detect::read_wine_user_reg_account_ts(&prefix.join("user.reg")));

    enum CookieStatus {
        OverrideValid,
        OverrideInvalid,
        PrefixFound,
        None,
    }

    let cookie = match req.cookie_path.as_deref() {
        Some(raw) => {
            if is_valid_cookie_file(raw) {
                CookieStatus::OverrideValid
            } else {
                CookieStatus::OverrideInvalid
            }
        }
        None => match resolved_prefix.as_deref().and_then(find_valid_prefix_cookie) {
            Some(_) => CookieStatus::PrefixFound,
            None => CookieStatus::None,
        },
    };

    let native_install = is_native_linux_install(&req.install_dir);
    let wine_install = is_wine_install(&req.install_dir);

    if wine_install {
        resolved_prefix.as_ref()?;
        if account_ts.is_some() {
            return Some(detect::sign_in_info(account_ts, now));
        }
        return match cookie {
            CookieStatus::OverrideValid | CookieStatus::PrefixFound => Some(SignInInfo {
                verdict: SignInVerdict::Valid,
                account_ts: None,
                age_days: None,
                message: "Ready".to_string(),
            }),
            CookieStatus::OverrideInvalid | CookieStatus::None => Some(detect::sign_in_info(None, now)),
        };
    }

    if matches!(cookie, CookieStatus::OverrideInvalid) {
        return Some(SignInInfo {
            verdict: SignInVerdict::Missing,
            account_ts,
            age_days: None,
            message: "Configured Battle.net cookie file was not found.".to_string(),
        });
    }

    let has_machine_guid = match req.machine_guid.as_deref() {
        Some(guid) => auth::normalize_machine_guid(guid).is_ok(),
        None => resolved_prefix.as_deref().and_then(auth::read_prefix_machine_guid).is_some(),
    };
    let has_volume_serial = match req.volume_serial.as_deref() {
        Some(serial) => auth::normalize_volume_serial(serial).is_ok(),
        None => resolved_prefix.as_deref().and_then(auth::read_prefix_volume_serial).is_some(),
    };

    match cookie {
        CookieStatus::OverrideValid | CookieStatus::PrefixFound => {
            if has_machine_guid && has_volume_serial {
                return Some(SignInInfo {
                    verdict: SignInVerdict::Valid,
                    account_ts,
                    age_days: None,
                    message: "Ready".to_string(),
                });
            }
            let message = match (has_machine_guid, has_volume_serial) {
                (false, false) => "Battle.net cookie found, but MachineGuid and volume serial are missing.",
                (false, true) => "Battle.net cookie found, but MachineGuid is missing.",
                (true, false) => "Battle.net cookie found, but volume serial is missing.",
                (true, true) => unreachable!(),
            };
            Some(SignInInfo {
                verdict: SignInVerdict::Missing,
                account_ts,
                age_days: None,
                message: message.to_string(),
            })
        }
        CookieStatus::None => {
            if native_install {
                if resolved_prefix.is_some() {
                    Some(SignInInfo {
                        verdict: SignInVerdict::Missing,
                        account_ts,
                        age_days: None,
                        message: "No Battle.net cookie.bin found in the selected prefix. Start Diablo II: Resurrected once through Battle.net or set Cookie file in Settings."
                            .to_string(),
                    })
                } else if req.machine_guid.is_some() || req.volume_serial.is_some() {
                    Some(SignInInfo {
                        verdict: SignInVerdict::Missing,
                        account_ts: None,
                        age_days: None,
                        message: "No Battle.net cookie file found. Configure Cookie file or Battle.net prefix in Settings."
                            .to_string(),
                    })
                } else {
                    None
                }
            } else if resolved_prefix.is_some() {
                Some(detect::sign_in_info(account_ts, now))
            } else if req.machine_guid.is_some() || req.volume_serial.is_some() {
                Some(SignInInfo {
                    verdict: SignInVerdict::Missing,
                    account_ts: None,
                    age_days: None,
                    message: "No Battle.net cookie file found. Configure Cookie file or Battle.net prefix in Settings."
                        .to_string(),
                })
            } else {
                None
            }
        }
        CookieStatus::OverrideInvalid => unreachable!(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_linux_auth_in(
    env: &HostEnv,
    data_dir: Option<&Path>,
    d2r_dir: &Path,
    explicit_prefix: Option<&Path>,
    override_cookie: Option<&Path>,
    override_guid: Option<&str>,
    override_serial: Option<&str>,
    saved_cookie: Option<&Path>,
    saved_guid: Option<&str>,
    saved_serial: Option<&str>,
) -> Result<(LoginAuthArgs, LinuxAuthSummary)> {
    let needs_prefix = (override_cookie.is_none() && saved_cookie.is_none())
        || (override_guid.is_none() && saved_guid.is_none())
        || (override_serial.is_none() && saved_serial.is_none());
    let prefix = if needs_prefix {
        resolve_auth_prefix_in(env, data_dir, d2r_dir, explicit_prefix)
    } else {
        None
    };

    let (cookie_path, cookie_src) = if let Some(path) = override_cookie {
        let valid = auth::validate_cookie_path(path)?;
        let src = if valid.is_file() { AuthValueSource::Override } else { AuthValueSource::Missing };
        (Some(valid.to_string_lossy().into_owned()), src)
    } else if let Some(path) = saved_cookie {
        let valid = auth::validate_cookie_path(path)?;
        let src = if valid.is_file() { AuthValueSource::Saved } else { AuthValueSource::Missing };
        (Some(valid.to_string_lossy().into_owned()), src)
    } else if let Some(valid) = prefix.as_deref().and_then(find_valid_prefix_cookie) {
        (Some(valid.to_string_lossy().into_owned()), AuthValueSource::Prefix)
    } else {
        (None, AuthValueSource::Missing)
    };

    let (machine_guid, guid_src) = if let Some(guid) = override_guid {
        (Some(auth::normalize_machine_guid(guid)?), AuthValueSource::Override)
    } else if let Some(guid) = saved_guid {
        (Some(auth::normalize_machine_guid(guid)?), AuthValueSource::Saved)
    } else if let Some(guid) = prefix.as_deref().and_then(auth::read_prefix_machine_guid) {
        (Some(guid), AuthValueSource::Prefix)
    } else {
        (None, AuthValueSource::Missing)
    };

    let (volume_serial, serial_src) = if let Some(serial) = override_serial {
        (Some(auth::normalize_volume_serial(serial)?), AuthValueSource::Override)
    } else if let Some(serial) = saved_serial {
        (Some(auth::normalize_volume_serial(serial)?), AuthValueSource::Saved)
    } else if let Some(serial) = prefix.as_deref().and_then(auth::read_prefix_volume_serial) {
        (Some(serial), AuthValueSource::Prefix)
    } else {
        (None, AuthValueSource::Missing)
    };

    Ok((
        LoginAuthArgs { cookie_path, machine_guid, volume_serial },
        LinuxAuthSummary { cookie_path: cookie_src, machine_guid: guid_src, volume_serial: serial_src },
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn summarize_linux_auth_in(
    env: &HostEnv,
    data_dir: Option<&Path>,
    d2r_dir: &Path,
    explicit_prefix: Option<&Path>,
    override_cookie: Option<&Path>,
    override_guid: Option<&str>,
    override_serial: Option<&str>,
    saved_cookie: Option<&Path>,
    saved_guid: Option<&str>,
    saved_serial: Option<&str>,
) -> LinuxAuthSummary {
    let needs_prefix = (override_cookie.is_none() && saved_cookie.is_none())
        || (override_guid.is_none() && saved_guid.is_none())
        || (override_serial.is_none() && saved_serial.is_none());
    let prefix = if needs_prefix {
        resolve_auth_prefix_in(env, data_dir, d2r_dir, explicit_prefix)
    } else {
        None
    };

    let cookie_path = match override_cookie {
        Some(path) => {
            if is_valid_cookie_file(path) {
                AuthValueSource::Override
            } else {
                AuthValueSource::Missing
            }
        }
        None => match saved_cookie {
            Some(path) => {
                if is_valid_cookie_file(path) {
                    AuthValueSource::Saved
                } else {
                    AuthValueSource::Missing
                }
            }
            None => match prefix.as_deref().and_then(find_valid_prefix_cookie) {
                Some(_) => AuthValueSource::Prefix,
                None => AuthValueSource::Missing,
            },
        },
    };

    let machine_guid = match override_guid {
        Some(guid) => {
            if auth::normalize_machine_guid(guid).is_ok() {
                AuthValueSource::Override
            } else {
                AuthValueSource::Missing
            }
        }
        None => match saved_guid {
            Some(guid) => {
                if auth::normalize_machine_guid(guid).is_ok() {
                    AuthValueSource::Saved
                } else {
                    AuthValueSource::Missing
                }
            }
            None => match prefix.as_deref().and_then(auth::read_prefix_machine_guid) {
                Some(_) => AuthValueSource::Prefix,
                None => AuthValueSource::Missing,
            },
        },
    };

    let volume_serial = match override_serial {
        Some(serial) => {
            if auth::normalize_volume_serial(serial).is_ok() {
                AuthValueSource::Override
            } else {
                AuthValueSource::Missing
            }
        }
        None => match saved_serial {
            Some(serial) => {
                if auth::normalize_volume_serial(serial).is_ok() {
                    AuthValueSource::Saved
                } else {
                    AuthValueSource::Missing
                }
            }
            None => match prefix.as_deref().and_then(auth::read_prefix_volume_serial) {
                Some(_) => AuthValueSource::Prefix,
                None => AuthValueSource::Missing,
            },
        },
    };

    LinuxAuthSummary { cookie_path, machine_guid, volume_serial }
}

pub fn native_auth_warnings(summary: &LinuxAuthSummary) -> Vec<PreflightWarning> {
    let mut warnings = Vec::new();
    if summary.cookie_path == AuthValueSource::Missing {
        warnings.push(PreflightWarning {
            code: "cookie-path-missing".to_string(),
            message: "No Battle.net sign-in found. Start Diablo II: Resurrected once through the Battle.net app and sign in, or set Cookie file in Settings.".to_string(),
        });
    }
    if summary.machine_guid == AuthValueSource::Missing {
        warnings.push(PreflightWarning {
            code: "machine-guid-missing".to_string(),
            message: "No Windows MachineGuid found. Set Machine GUID in Settings.".to_string(),
        });
    }
    if summary.volume_serial == AuthValueSource::Missing {
        warnings.push(PreflightWarning {
            code: "volume-serial-missing".to_string(),
            message: "No Windows volume serial found. Set Volume serial in Settings.".to_string(),
        });
    }
    warnings
}

fn native_path_form(path: &Path) -> Result<String> {
    path.to_str().map(str::to_string).ok_or_else(|| Error::Launch("realm preset path is not valid UTF-8".to_string()))
}

/// The offline realm preset in the client's path form: native paths for a native install, Windows paths in the prefix under Wine.
pub fn plan_realm_preset(req: &PlayRequest) -> Result<Option<RealmPresetPlan>> {
    if req.realm_preset.is_none() || req.realm.is_some() {
        return Ok(None);
    }
    if is_native_linux_install(&req.install_dir) {
        return launch::offline_realm_preset(req, &native_path_form);
    }
    let prefix = resolve_prefix(req.prefix.as_deref(), &req.d2r_dir)?;
    launch::offline_realm_preset(req, &|path| wine::to_windows_path(&prefix, path))
}

fn resolve_prefix(prefix: Option<&Path>, d2r_dir: &Path) -> Result<PathBuf> {
    prefix.map(Path::to_path_buf).or_else(|| prefixes::infer_prefix(d2r_dir)).ok_or_else(|| {
        Error::Launch(format!("no Wine prefix: {} is not inside a prefix's drive_c; choose a prefix", d2r_dir.display()))
    })
}

/// The Play command: native Linux `d2r-client` when present, else `d2r-client.exe` through Wine/Proton.
pub fn plan_play_in(env: &HostEnv, req: &PlayRequest) -> Result<LaunchCommand> {
    if is_native_linux_install(&req.install_dir) {
        let data_dir = (!req.data_dir.as_os_str().is_empty()).then_some(req.data_dir.as_path());
        let (auth_args, _) = resolve_linux_auth_in(
            env,
            data_dir,
            &req.d2r_dir,
            req.prefix.as_deref(),
            req.cookie_path.as_deref(),
            req.machine_guid.as_deref(),
            req.volume_serial.as_deref(),
            None,
            None,
            None,
        )?;
        let client_dir = req.install_dir.join("client");
        let client_exe = client_dir.join("d2r-client");
        let server_exe = client_dir.join("d2-server");
        let mods_dir = client_dir.join("mods");
        let paths = native_client_paths(&client_exe, &server_exe, &mods_dir, &req.d2r_dir)?;
        let options = LaunchOptions { shared_stash: req.launch.shared_stash };
        let args = match &req.realm {
            Some(realm) => {
                let ca = launch::realm_ca_for(realm, req.realm_ca.as_deref())?
                    .map(|path| {
                        path.to_str().map(str::to_string).ok_or_else(|| Error::Launch("realm CA path is not valid UTF-8".to_string()))
                    })
                    .transpose()?;
                launch::client_args_online(&paths, &options, &auth_args, realm, ca.as_deref())?
            }
            None => {
                let preset = launch::offline_realm_preset(req, &native_path_form)?;
                launch::client_args_with_preset(&paths, &options, &auth_args, preset.as_ref().map(|p| p.arg.as_str()))
            }
        };
        return Ok(LaunchCommand {
            program: client_exe,
            args,
            cwd: client_dir,
            env_set: launch::client_env(&paths),
            env_remove: launch::play_scrub_env(req),
        });
    }
    let plan = Plan::resolve(env, &req.install_dir, &req.d2r_dir, req.prefix.as_deref(), req.runner.as_ref())?;
    let options = LaunchOptions { shared_stash: req.launch.shared_stash };
    let mut extra_env = plan.base_env();
    if env.var("WINEDLLOVERRIDES").is_none() {
        extra_env.push(("WINEDLLOVERRIDES".to_string(), DEFAULT_DLL_OVERRIDES.to_string()));
    }
    let args = match &req.realm {
        Some(realm) => {
            let ca = launch::realm_ca_for(realm, req.realm_ca.as_deref())?
                .map(|path| wine::to_windows_path(&plan.prefix, path))
                .transpose()?;
            launch::client_args_online(&plan.paths, &options, &LoginAuthArgs::default(), realm, ca.as_deref())?
        }
        None => {
            let preset = launch::offline_realm_preset(req, &|path| wine::to_windows_path(&plan.prefix, path))?;
            launch::client_args_with_preset(&plan.paths, &options, &LoginAuthArgs::default(), preset.as_ref().map(|p| p.arg.as_str()))
        }
    };
    plan.wrap(env, &plan.client_exe, &args, &extra_env, &launch::play_scrub_env(req))
}

/// The piped `d2-server serve-control` command of `verify_data`, native on Linux when present else through Wine/Proton.
pub fn plan_verify_data_in(env: &HostEnv, req: &VerifyDataRequest) -> Result<LaunchCommand> {
    if is_native_linux_server(&req.install_dir) {
        let client_dir = req.install_dir.join("client");
        let client_exe = client_dir.join("d2r-client");
        let server_exe = client_dir.join("d2-server");
        let mods_dir = client_dir.join("mods");
        let paths = native_client_paths(&client_exe, &server_exe, &mods_dir, &req.d2r_dir)?;
        let options = LaunchOptions { shared_stash: req.launch.shared_stash };
        let args = launch::verify_server_args(&paths, &options);
        return Ok(LaunchCommand {
            program: server_exe,
            args,
            cwd: client_dir,
            env_set: launch::client_env(&paths),
            env_remove: launch::SCRUB_ENV.iter().map(|s| (*s).to_string()).collect(),
        });
    }
    let plan = Plan::resolve(env, &req.install_dir, &req.d2r_dir, req.prefix.as_deref(), req.runner.as_ref())?;
    let options = LaunchOptions { shared_stash: req.launch.shared_stash };
    plan.wrap(env, &plan.server_exe, &launch::verify_server_args(&plan.paths, &options), &plan.base_env(), &launch::client_scrub_env(None))
}

fn native_client_paths(client_exe: &Path, server_exe: &Path, mods_dir: &Path, d2r_dir: &Path) -> Result<ClientPaths> {
    let utf8 = |name: &str, p: &Path| {
        p.to_str().map(str::to_string).ok_or_else(|| Error::Launch(format!("{name} is not valid UTF-8")))
    };
    let paths = ClientPaths {
        client_exe: utf8("client exe", client_exe)?,
        server_exe: utf8("server exe", server_exe)?,
        mods_dir: utf8("mods dir", mods_dir)?,
        d2r_dir: utf8("D2R dir", d2r_dir)?,
    };
    launch::validate(&paths)?;
    Ok(paths)
}

struct Plan {
    prefix: PathBuf,
    runner: Runner,
    client_dir: PathBuf,
    client_exe: PathBuf,
    server_exe: PathBuf,
    paths: ClientPaths,
}

impl Plan {
    fn resolve(
        env: &HostEnv,
        install_dir: &Path,
        d2r_dir: &Path,
        prefix: Option<&Path>,
        runner: Option<&Runner>,
    ) -> Result<Self> {
        let prefix = resolve_prefix(prefix, d2r_dir)?;
        let runner = match runner {
            Some(r) => r.clone(),
            None => env.select_runner(&RunnerChoice::Auto)?,
        };
        let client_dir = install_dir.join("client");
        let (client_exe, server_exe, mods_dir) =
            (client_dir.join("d2r-client.exe"), client_dir.join("d2-server.exe"), client_dir.join("mods"));
        let windows = |p: &Path| wine::to_windows_path(&prefix, p);
        let paths = ClientPaths {
            client_exe: windows(&client_exe)?,
            server_exe: windows(&server_exe)?,
            mods_dir: windows(&mods_dir)?,
            d2r_dir: windows(d2r_dir)?,
        };
        launch::validate(&paths)?;
        Ok(Self { prefix, runner, client_dir, client_exe, server_exe, paths })
    }

    fn base_env(&self) -> Vec<(String, String)> {
        let mut env = launch::client_env(&self.paths);
        env.push(("D2R_STABLE_PATH".to_string(), "0".to_string()));
        env
    }

    fn wrap(
        &self,
        env: &HostEnv,
        program: &Path,
        args: &[String],
        extra_env: &[(String, String)],
        scrub: &[String],
    ) -> Result<LaunchCommand> {
        env.wrap_command(&self.prefix, &self.runner, program, args, &self.client_dir, extra_env, scrub)
    }
}

/// True when a `/proc/<pid>/cmdline` belongs to a launcher-managed game-server node rather than a Play session.
pub fn is_managed_node_cmdline(cmdline: &[u8]) -> bool {
    let text = String::from_utf8_lossy(cmdline).replace('\0', "\n").to_lowercase();
    if CLIENT_EXES.iter().any(|exe| contains_exe(&text, exe))
        || !SERVER_EXES.iter().any(|exe| contains_exe(&text, exe))
    {
        return false;
    }
    let argv: Vec<&str> = text.split('\n').filter(|arg| !arg.is_empty()).collect();
    let is_node_path = |raw: &str, allow_relative: bool| {
        let norm = raw.trim_matches(['"', '\'']).replace('\\', "/");
        norm.ends_with("/node/d2-server")
            || norm.ends_with("/node/d2-server.exe")
            || (allow_relative && matches!(norm.as_str(), "node/d2-server" | "node/d2-server.exe"))
    };
    let is_serve_realm = |raw: &str| raw.trim_matches(['"', '\'']) == "serve-realm";
    let is_link_bundle = |raw: &str| {
        let a = raw.trim_matches(['"', '\'']);
        a == "--link-bundle" || a.starts_with("--link-bundle=")
    };
    if argv.len() > 1 {
        if argv.iter().any(|arg| is_node_path(arg, true)) {
            return true;
        }
        return argv.iter().any(|arg| is_serve_realm(arg)) && argv.iter().any(|arg| is_link_bundle(arg));
    }
    let Some(single) = argv.first().copied() else {
        return false;
    };
    if is_node_path(single, true) {
        return true;
    }
    let tokens: Vec<&str> = single.split_ascii_whitespace().collect();
    if tokens.iter().enumerate().any(|(i, tok)| is_node_path(tok, i == 0)) {
        return true;
    }
    tokens.iter().any(|tok| is_serve_realm(tok)) && tokens.iter().any(|tok| is_link_bundle(tok))
}

/// True when a `/proc/<pid>/cmdline` runs native or Wine `d2r-client` / `d2-server` from `install_dir`.
pub fn cmdline_matches_install(cmdline: &[u8], install_dir: &Path) -> bool {
    if is_managed_node_cmdline(cmdline) {
        return false;
    }
    let text = String::from_utf8_lossy(cmdline).replace('\0', "\n").to_lowercase();
    if !GAME_EXES.iter().any(|exe| contains_exe(&text, exe)) {
        return false;
    }
    let unix = install_dir.to_string_lossy().to_lowercase();
    let unix = unix.trim_end_matches('/');
    if unix.is_empty() {
        return false;
    }
    let windows = format!("z:{}", unix.replace('/', "\\"));
    [unix.to_string(), windows].iter().any(|needle| contains_path(&text, needle))
}

fn contains_exe(text: &str, exe: &str) -> bool {
    text.match_indices(exe).any(|(at, _)| {
        let before_ok = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| matches!(c, '/' | '\\' | '\n' | '"' | '\'') || c.is_ascii_whitespace());
        let after_ok = text[at + exe.len()..]
            .chars()
            .next()
            .is_none_or(|c| matches!(c, '\n' | '"' | '\'') || c.is_ascii_whitespace());
        before_ok && after_ok
    })
}

/// `needle` occurs in `text` at a token boundary followed by a path separator, an argument break or the end.
fn contains_path(text: &str, needle: &str) -> bool {
    text.match_indices(needle).any(|(at, _)| {
        let before_ok = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| matches!(c, '\n' | '"' | '\'' | '=') || c.is_ascii_whitespace());
        let after_ok = text[at + needle.len()..].chars().next().is_none_or(|c| matches!(c, '/' | '\\' | '\n'));
        before_ok && after_ok
    })
}

fn xdg_open(target: &str) -> Result<()> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Error::Launch(format!("xdg-open could not be started: {e}")))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod file_uri_tests {
    use super::*;

    #[test]
    fn file_uris_are_plain_ascii() {
        assert_eq!(file_uri(Path::new("/a b/ü,1/r-2.zip")), "file:///a%20b/%C3%BC%2C1/r-2.zip");
    }
}
