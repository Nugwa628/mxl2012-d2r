//! Windows play planning (spec 8.1): the pure planners plus the `Platform` implementation over `platform_win`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::auth::LoginAuthArgs;
use crate::brand::Brand;
use crate::detect;
use crate::error::{Error, Result};
use crate::game_end::GameProcess;
use crate::launch::{self, ClientPaths, LaunchOptions, RealmPresetPlan};
use crate::platform::Platform;
use crate::platform_win;
use crate::types::{D2rInstall, LaunchCommand, PlayRequest, SignInInfo, VerifyDataRequest};

pub struct WinPlatform;

/// `\`-separated, trailing-separator-free form of a folder path as given by the caller.
fn win_dir(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_string()
}

fn client_paths(install_dir: &Path, d2r_dir: &Path) -> Result<ClientPaths> {
    let install = win_dir(install_dir);
    if install.is_empty() {
        return Err(Error::Launch("install dir is empty".to_string()));
    }
    let client = format!(r"{install}\client");
    let paths = ClientPaths {
        client_exe: format!(r"{client}\d2r-client.exe"),
        server_exe: format!(r"{client}\d2-server.exe"),
        mods_dir: format!(r"{client}\mods"),
        d2r_dir: win_dir(d2r_dir),
    };
    launch::validate(&paths)?;
    Ok(paths)
}

fn command(program: &str, args: Vec<String>, paths: &ClientPaths, scrub: Vec<String>) -> LaunchCommand {
    let client_dir = paths.client_exe.rsplit_once('\\').map_or(String::new(), |(dir, _)| dir.to_string());
    LaunchCommand {
        program: PathBuf::from(program),
        args,
        cwd: PathBuf::from(client_dir),
        env_set: launch::client_env(paths),
        env_remove: scrub,
    }
}

/// The offline realm preset in Windows path form; `None` when the request has none.
pub fn plan_realm_preset_command(req: &PlayRequest) -> Result<Option<RealmPresetPlan>> {
    launch::offline_realm_preset(req, &|path| Ok(win_dir(path)))
}

/// `<install>\client\d2r-client.exe` with the verified realm arguments; pure, nothing is injected or copied.
pub fn plan_play_command(req: &PlayRequest) -> Result<LaunchCommand> {
    let paths = client_paths(&req.install_dir, &req.d2r_dir)?;
    let options = LaunchOptions { shared_stash: req.launch.shared_stash };
    let args = match &req.realm {
        Some(realm) => {
            let ca = launch::realm_ca_for(realm, req.realm_ca.as_deref())?.map(win_dir);
            launch::client_args_online(&paths, &options, &LoginAuthArgs::default(), realm, ca.as_deref())?
        }
        None => {
            let preset = plan_realm_preset_command(req)?;
            launch::client_args_with_preset(&paths, &options, &LoginAuthArgs::default(), preset.as_ref().map(|p| p.arg.as_str()))
        }
    };
    Ok(command(&paths.client_exe, args, &paths, launch::play_scrub_env(req)))
}

/// `<install>\client\d2-server.exe serve-control` over the same data; pure.
pub fn plan_verify_data_command(req: &VerifyDataRequest) -> Result<LaunchCommand> {
    let paths = client_paths(&req.install_dir, &req.d2r_dir)?;
    let args = launch::verify_server_args(&paths, &LaunchOptions { shared_stash: req.launch.shared_stash });
    Ok(command(&paths.server_exe, args, &paths, launch::client_scrub_env(None)))
}

impl Platform for WinPlatform {
    fn detect_installs(&self, brand: &Brand) -> Vec<D2rInstall> {
        platform_win::registry_installs(brand)
    }

    fn game_running(&self, install_dir: &Path) -> bool {
        platform_win::game_process_running(install_dir)
    }

    fn plan_play(&self, req: &PlayRequest) -> Result<LaunchCommand> {
        plan_play_command(req)
    }

    fn plan_realm_preset(&self, req: &PlayRequest) -> Result<Option<RealmPresetPlan>> {
        plan_realm_preset_command(req)
    }

    fn plan_verify_data(&self, req: &VerifyDataRequest) -> Result<LaunchCommand> {
        plan_verify_data_command(req)
    }

    fn spawn(&self, cmd: &LaunchCommand, log: &Path) -> Result<GameProcess> {
        platform_win::spawn_detached(cmd, log)
    }

    fn sign_in_info(&self, _req: &PlayRequest) -> Option<SignInInfo> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok())?;
        Some(detect::sign_in_info(platform_win::account_ts(), now))
    }

    fn open_url(&self, url: &str) -> Result<()> {
        platform_win::open_url(url)
    }

    fn open_folder(&self, dir: &Path) -> Result<()> {
        platform_win::open_folder(dir)
    }

    fn open_file(&self, file: &Path) -> Result<()> {
        platform_win::open_file(file)
    }

    fn show_file(&self, file: &Path) -> Result<()> {
        platform_win::show_file(file)
    }
}
