//! Linux play planning through Wine/Proton (spec 8.2).

use std::path::{Path, PathBuf};

use crate::brand::Brand;
use crate::detect;
use crate::error::{Error, Result};
use crate::launch::{self, ClientPaths, LaunchOptions};
use crate::platform::Platform;
use crate::prefixes;
use crate::types::{
    D2rInstall, LaunchCommand, PlayRequest, Runner, RunnerChoice, SignInInfo, VerifyDataRequest,
};
use crate::wine::{self, HostEnv};

/// Makes Wine load vkd3d-proton's and DXVK's native DLLs; kept when the user set their own `WINEDLLOVERRIDES`.
pub const DEFAULT_DLL_OVERRIDES: &str = "d3d12=n;d3d12core=n;dxgi=n";
const GAME_EXES: [&str; 2] = ["d2r-client.exe", "d2-server.exe"];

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

    fn plan_verify_data(&self, req: &VerifyDataRequest) -> Result<LaunchCommand> {
        plan_verify_data_in(&HostEnv::from_process(), req)
    }

    #[cfg(unix)]
    fn spawn(&self, cmd: &LaunchCommand, log: &Path) -> Result<u32> {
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
        let mut child = command
            .spawn()
            .map_err(|e| Error::Launch(format!("{} could not be started: {e}", cmd.program.display())))?;
        let pid = child.id();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(pid)
    }

    #[cfg(not(unix))]
    fn spawn(&self, _cmd: &LaunchCommand, _log: &Path) -> Result<u32> {
        Err(Error::Unsupported("starting a game through Wine needs Linux".to_string()))
    }

    fn sign_in_info(&self, req: &PlayRequest) -> Option<SignInInfo> {
        let prefix = req.prefix.clone().or_else(|| prefixes::infer_prefix(&req.d2r_dir))?;
        let account_ts = detect::read_wine_user_reg_account_ts(&prefix.join("user.reg"));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        Some(detect::sign_in_info(account_ts, now))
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
}

/// Valid D2R folders in Steam libraries and every discovered prefix, with the brand's protected paths refused.
pub fn detect_installs_in(env: &HostEnv, launcher_data_dir: Option<&Path>, brand: &Brand) -> Vec<D2rInstall> {
    detect::detect_from_roots(&prefixes::d2r_candidates(env, launcher_data_dir), brand)
}

/// The Play command: `d2r-client.exe` through the runner, paths in Windows form, scrubbed environment.
pub fn plan_play_in(env: &HostEnv, req: &PlayRequest) -> Result<LaunchCommand> {
    let plan = Plan::resolve(env, &req.install_dir, &req.d2r_dir, req.prefix.as_deref(), req.runner.as_ref())?;
    let options = LaunchOptions { shared_stash: req.launch.shared_stash };
    let mut extra_env = plan.base_env();
    if env.var("WINEDLLOVERRIDES").is_none() {
        extra_env.push(("WINEDLLOVERRIDES".to_string(), DEFAULT_DLL_OVERRIDES.to_string()));
    }
    plan.wrap(env, &plan.client_exe, &launch::client_args(&plan.paths, &options), &extra_env)
}

/// The piped `d2-server serve-control` command of `verify_data`, started the same way as the client.
pub fn plan_verify_data_in(env: &HostEnv, req: &VerifyDataRequest) -> Result<LaunchCommand> {
    let plan = Plan::resolve(env, &req.install_dir, &req.d2r_dir, req.prefix.as_deref(), req.runner.as_ref())?;
    let options = LaunchOptions { shared_stash: req.launch.shared_stash };
    plan.wrap(env, &plan.server_exe, &launch::verify_server_args(&plan.paths, &options), &plan.base_env())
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
        let prefix = prefix.map(Path::to_path_buf).or_else(|| prefixes::infer_prefix(d2r_dir)).ok_or_else(|| {
            Error::Launch(format!(
                "no Wine prefix: {} is not inside a prefix's drive_c; choose a prefix",
                d2r_dir.display()
            ))
        })?;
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

    fn wrap(&self, env: &HostEnv, program: &Path, args: &[String], extra_env: &[(String, String)]) -> Result<LaunchCommand> {
        let scrub: Vec<String> = launch::SCRUB_ENV.iter().map(|s| (*s).to_string()).collect();
        env.wrap_command(&self.prefix, &self.runner, program, args, &self.client_dir, extra_env, &scrub)
    }
}

/// True when a `/proc/<pid>/cmdline` (NUL separated) runs `d2r-client.exe` or `d2-server.exe` from `install_dir`,
/// written as a unix path or in its `Z:\` form; the folder must match whole path segments.
pub fn cmdline_matches_install(cmdline: &[u8], install_dir: &Path) -> bool {
    let text = String::from_utf8_lossy(cmdline).replace('\0', "\n").to_lowercase();
    if !GAME_EXES.iter().any(|exe| text.contains(exe)) {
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

/// `needle` occurs in `text` followed by a path separator, an argument break or the end.
fn contains_path(text: &str, needle: &str) -> bool {
    text.match_indices(needle).any(|(at, _)| {
        text[at + needle.len()..].chars().next().is_none_or(|c| matches!(c, '/' | '\\' | '\n'))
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
