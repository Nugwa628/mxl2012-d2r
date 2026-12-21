//! Wine/Proton/umu runners, Windows path mapping and command wrapping (spec 8.2); reused by the setup lane.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};
use crate::prefixes;
use crate::types::{LaunchCommand, PreflightWarning, Runner, RunnerChoice, RunnerKind};

pub const GAMEID_DEFAULT: &str = "umu-default";
const D3D12CORE_REL: &str = "drive_c/windows/system32/d3d12core.dll";
const ENV_VARS: &[&str] =
    &["WINEPREFIX", "PROTONPATH", "GAMEID", "WINEDLLOVERRIDES", "STEAM_COMPAT_CLIENT_INSTALL_PATH"];

/// The slice of the host the planners read, injectable so tests never depend on the real home or environment.
#[derive(Debug, Clone, Default)]
pub struct HostEnv {
    pub home: Option<PathBuf>,
    pub path_dirs: Vec<PathBuf>,
    /// Non-empty values of `WINEPREFIX`, `PROTONPATH`, `GAMEID`, `WINEDLLOVERRIDES`, `STEAM_COMPAT_CLIENT_INSTALL_PATH`.
    pub vars: BTreeMap<String, String>,
}

impl HostEnv {
    pub fn from_process() -> Self {
        let vars = ENV_VARS
            .iter()
            .filter_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()).map(|v| ((*k).to_string(), v)))
            .collect();
        let path_dirs = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).filter(|d| !d.as_os_str().is_empty()).collect())
            .unwrap_or_default();
        Self { home: dirs::home_dir(), path_dirs, vars }
    }

    /// A non-empty variable value.
    pub fn var(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }

    /// The first executable file `name` on `path_dirs`.
    pub fn find_executable(&self, name: &str) -> Option<PathBuf> {
        self.path_dirs.iter().map(|d| d.join(name)).find(|p| is_executable(p))
    }

    /// Runners in selection order: `umu-run`, Proton newest first, `wine`.
    pub fn discover_runners(&self) -> Vec<Runner> {
        let mut out = Vec::new();
        if let Some(path) = self.find_executable("umu-run") {
            out.push(self.umu_runner(path));
        }
        out.extend(self.discover_proton());
        if let Some(path) = self.find_executable("wine") {
            out.push(Runner { kind: RunnerKind::Wine, path, name: "wine".to_string(), proton_path: None });
        }
        out
    }

    /// Resolve a choice (saved or explicit) to a runner; `Auto` picks the first discovered one.
    pub fn select_runner(&self, choice: &RunnerChoice) -> Result<Runner> {
        match choice {
            RunnerChoice::Auto => self.discover_runners().into_iter().next().ok_or_else(|| {
                Error::Launch(
                    "no Windows runner found (umu-run, Proton or wine); install one or choose it in the runner list"
                        .to_string(),
                )
            }),
            RunnerChoice::Kind(kind) => {
                self.discover_runners().into_iter().find(|r| r.kind == *kind).ok_or_else(|| {
                    Error::Launch(format!("no {kind} runner found on this machine"))
                })
            }
            RunnerChoice::Explicit { kind, path } => self.explicit_runner(*kind, path),
        }
    }

    fn umu_runner(&self, path: PathBuf) -> Runner {
        let proton_path = self.var("PROTONPATH").map(PathBuf::from);
        Runner { kind: RunnerKind::UmuRun, path, name: "umu-run".to_string(), proton_path }
    }

    fn explicit_runner(&self, kind: RunnerKind, path: &Path) -> Result<Runner> {
        let bad = |why: &str| Error::InvalidArgs(format!("runner {kind}={}: {why}", path.display()));
        match kind {
            RunnerKind::Proton => {
                let root = if path.file_name().is_some_and(|n| n == "proton") && path.is_file() {
                    path.parent().map(Path::to_path_buf).ok_or_else(|| bad("has no folder"))?
                } else {
                    path.to_path_buf()
                };
                if !root.join("proton").is_file() {
                    return Err(bad("is not a Proton folder (no `proton` script)"));
                }
                Ok(proton_runner(root))
            }
            RunnerKind::UmuRun | RunnerKind::Wine => {
                let bare = path.components().count() == 1;
                let exe = if bare { self.find_executable(&path.to_string_lossy()) } else { Some(path.to_path_buf()) };
                let exe = exe.filter(|p| is_executable(p)).ok_or_else(|| bad("is not an executable file"))?;
                if kind == RunnerKind::UmuRun {
                    Ok(self.umu_runner(exe))
                } else {
                    Ok(Runner { kind, path: exe, name: "wine".to_string(), proton_path: None })
                }
            }
        }
    }

    fn discover_proton(&self) -> Vec<Runner> {
        let mut found: Vec<PathBuf> = Vec::new();
        for steam in self.steam_roots() {
            for library in prefixes::steam_libraries(&steam) {
                found.extend(prefixes::child_dirs(&library.join("steamapps/common")).into_iter().filter(|d| {
                    d.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("proton"))
                }));
            }
            found.extend(prefixes::child_dirs(&steam.join("compatibilitytools.d")));
        }
        let mut runners: Vec<Runner> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for dir in found.into_iter().filter(|d| d.join("proton").is_file()) {
            if seen.insert(canonical_or_normalized(&dir)) {
                runners.push(proton_runner(dir));
            }
        }
        runners.sort_by_cached_key(|r| std::cmp::Reverse(proton_rank(&r.name)));
        runners
    }

    /// Existing Steam roots below the home folder.
    pub fn steam_roots(&self) -> Vec<PathBuf> {
        self.home.as_deref().map(prefixes::steam_roots).unwrap_or_default()
    }

    /// The Steam client root for `STEAM_COMPAT_CLIENT_INSTALL_PATH`: the root the runner lives in, else the first default root.
    fn steam_client_root(&self, runner: &Runner) -> Option<PathBuf> {
        let from_runner = runner.path.ancestors().skip(1).find_map(|a| {
            let name = a.file_name()?;
            let holder = name == "steamapps" || name == "compatibilitytools.d";
            holder.then(|| a.parent()).flatten().filter(|root| root.join("config").is_dir()).map(Path::to_path_buf)
        });
        from_runner.or_else(|| self.steam_roots().into_iter().next())
    }

    /// Wrap `program args` (a unix path and its Windows-form arguments) in the runner's command line.
    ///
    /// Sets `WINEPREFIX` and the runner's variables, then `extra_env` (which wins), and removes `remove_env` from the child.
    #[allow(clippy::too_many_arguments)]
    pub fn wrap_command(
        &self,
        prefix: &Path,
        runner: &Runner,
        program: &Path,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
        remove_env: &[String],
    ) -> Result<LaunchCommand> {
        let text = |p: &Path, what: &str| {
            p.to_str().map(str::to_string).ok_or_else(|| Error::Launch(format!("the {what} path is not valid UTF-8")))
        };
        let program = text(program, "program")?;
        let mut env = vec![("WINEPREFIX".to_string(), text(prefix, "prefix")?)];
        let mut argv: Vec<String> = Vec::new();
        let exe = match runner.kind {
            RunnerKind::UmuRun => {
                if let Some(proton) = &runner.proton_path {
                    set_env(&mut env, "PROTONPATH", text(proton, "PROTONPATH")?);
                }
                let user_gameid = self.var("GAMEID").is_some() || extra_env.iter().any(|(k, _)| k == "GAMEID");
                if !user_gameid {
                    set_env(&mut env, "GAMEID", GAMEID_DEFAULT.to_string());
                }
                runner.path.clone()
            }
            RunnerKind::Proton => {
                set_env(&mut env, "STEAM_COMPAT_DATA_PATH", text(&compat_data_path(prefix)?, "compat data")?);
                if self.var("STEAM_COMPAT_CLIENT_INSTALL_PATH").is_none() {
                    if let Some(steam) = self.steam_client_root(runner) {
                        set_env(&mut env, "STEAM_COMPAT_CLIENT_INSTALL_PATH", text(&steam, "Steam")?);
                    }
                }
                argv.push(text(&proton_script(&runner.path), "proton script")?);
                argv.push("run".to_string());
                PathBuf::from("python3")
            }
            RunnerKind::Wine => runner.path.clone(),
        };
        argv.push(program);
        argv.extend(args.iter().cloned());
        for (key, value) in extra_env {
            set_env(&mut env, key, value.clone());
        }
        let mut env_remove: Vec<String> = Vec::new();
        for key in remove_env {
            if !env.iter().any(|(k, _)| k == key) && !env_remove.contains(key) {
                env_remove.push(key.clone());
            }
        }
        Ok(LaunchCommand { program: exe, args: argv, cwd: cwd.to_path_buf(), env_set: env, env_remove })
    }
}

/// Runners found on this machine, in selection order: `umu-run`, newest Proton, `wine`.
pub fn discover_runners() -> Vec<Runner> {
    HostEnv::from_process().discover_runners()
}

/// Resolve a choice (saved or explicit) to a runner; `Auto` picks the first discovered one.
pub fn select_runner(choice: &RunnerChoice) -> Result<Runner> {
    HostEnv::from_process().select_runner(choice)
}

/// Wrap `program args` in the runner's command line (`WINEPREFIX`, runner env, `extra_env`, `remove_env`); `args` are passed through unchanged.
pub fn wrap_command(
    prefix: &Path,
    runner: &Runner,
    program: &Path,
    args: &[String],
    cwd: &Path,
    extra_env: &[(String, String)],
    remove_env: &[String],
) -> Result<LaunchCommand> {
    HostEnv::from_process().wrap_command(prefix, runner, program, args, cwd, extra_env, remove_env)
}

/// Warnings, never blocking: no runner, or a plain `wine` runner without vkd3d-proton's `d3d12core.dll` in the prefix.
pub fn preflight_warnings(prefix: &Path, runner: Option<&Runner>) -> Vec<PreflightWarning> {
    let warn = |code: &str, message: &str| PreflightWarning { code: code.to_string(), message: message.to_string() };
    match runner {
        None => vec![warn(
            "runner-missing",
            "No Windows runner (umu-run, Proton or wine) was found. Install one or choose it in the runner list.",
        )],
        Some(r) if r.kind == RunnerKind::Wine && !prefix.join(D3D12CORE_REL).is_file() => vec![warn(
            "d3d12core-missing",
            "The wine runner has no vkd3d-proton (d3d12core.dll) in this prefix; use Proton/umu-run or install vkd3d-proton.",
        )],
        Some(_) => Vec::new(),
    }
}

/// Unix path to a Windows path through the prefix: `drive_c` first, then the longest matching `dosdevices` link; unmapped is an error.
pub fn to_windows_path(prefix: &Path, unix_path: &Path) -> Result<String> {
    let not_abs = |p: &Path| Error::Launch(format!("{} is not an absolute path", p.display()));
    if !prefix.is_absolute() {
        return Err(not_abs(prefix));
    }
    if !unix_path.is_absolute() {
        return Err(not_abs(unix_path));
    }
    let (target_lex, target_real) = (lexical_normalize(unix_path), resolve(unix_path));
    let prefix_lex = lexical_normalize(prefix);
    let drive_c = prefix_lex.join("drive_c");
    let drive_c_real = resolve(&drive_c);
    let c_rest = target_lex
        .strip_prefix(&drive_c)
        .or_else(|_| target_real.strip_prefix(&drive_c_real))
        .ok();
    if let Some(rest) = c_rest {
        return windows_form('C', rest, unix_path);
    }
    let dosdevices = prefix_lex.join("dosdevices");
    let mut best: Option<(usize, char, PathBuf)> = None;
    for (letter, link) in drive_links(&dosdevices) {
        let Ok(raw) = fs::read_link(&link) else { continue };
        let mount = if raw.is_absolute() { raw } else { dosdevices.join(raw) };
        let (mount_lex, mount_real) = (lexical_normalize(&mount), resolve(&mount));
        let rest = target_lex.strip_prefix(&mount_lex).or_else(|_| target_real.strip_prefix(&mount_real));
        let Ok(rest) = rest else { continue };
        let score = if target_lex.starts_with(&mount_lex) { mount_lex.components().count() } else { mount_real.components().count() };
        if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, letter, rest.to_path_buf()));
        }
    }
    match best {
        Some((_, letter, rest)) => windows_form(letter, &rest, unix_path),
        None => Err(Error::Launch(format!(
            "{} is not reachable from the Wine prefix {} (no drive_c or dosdevices mapping); map it to a drive letter first",
            unix_path.display(),
            prefix.display()
        ))),
    }
}

pub(crate) fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The canonical form, with the not yet existing tail appended lexically.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    let normal = lexical_normalize(path);
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut head = normal.clone();
    loop {
        if let Ok(real) = head.canonicalize() {
            return tail.iter().rev().fold(real, |acc, c| acc.join(c));
        }
        match (head.file_name().map(ToOwned::to_owned), head.parent().map(Path::to_path_buf)) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                head = parent;
            }
            _ => return normal,
        }
    }
}

pub(crate) fn canonical_or_normalized(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| lexical_normalize(path))
}

fn windows_form(letter: char, rest: &Path, original: &Path) -> Result<String> {
    let mut parts: Vec<&str> = Vec::new();
    for c in rest.components() {
        match c {
            Component::Normal(s) => parts.push(
                s.to_str().ok_or_else(|| Error::Launch(format!("{} is not valid UTF-8", original.display())))?,
            ),
            _ => return Err(Error::Launch(format!("{} has an unexpected path component", original.display()))),
        }
    }
    Ok(format!("{}:\\{}", letter.to_ascii_uppercase(), parts.join("\\")))
}

/// `dosdevices` entries named `<letter>:`, sorted.
fn drive_links(dosdevices: &Path) -> Vec<(char, PathBuf)> {
    let Ok(entries) = fs::read_dir(dosdevices) else { return Vec::new() };
    let mut links: Vec<(char, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            let mut chars = name.chars();
            let letter = chars.next().filter(char::is_ascii_lowercase)?;
            (chars.as_str() == ":").then(|| (letter, e.path()))
        })
        .collect();
    links.sort();
    links
}

fn proton_runner(root: PathBuf) -> Runner {
    let name = root.file_name().map_or_else(|| "proton".to_string(), |n| n.to_string_lossy().into_owned());
    Runner { kind: RunnerKind::Proton, path: root, name, proton_path: None }
}

fn proton_script(path: &Path) -> PathBuf {
    if path.is_dir() || path.file_name().is_none_or(|n| n != "proton") {
        path.join("proton")
    } else {
        path.to_path_buf()
    }
}

/// `STEAM_COMPAT_DATA_PATH` is the folder holding `pfx`.
fn compat_data_path(prefix: &Path) -> Result<PathBuf> {
    match (prefix.file_name(), prefix.parent()) {
        (Some(name), Some(parent)) if name == "pfx" && parent.file_name().is_some() => Ok(parent.to_path_buf()),
        _ => Err(Error::Launch(format!(
            "direct Proton needs a `.../pfx` compatdata prefix, not {}; use umu-run or wine for this prefix",
            prefix.display()
        ))),
    }
}

/// Experimental first, then the version numbers in the name, then the name.
fn proton_rank(name: &str) -> (bool, Vec<u64>, String) {
    let experimental = name.to_ascii_lowercase().contains("experimental");
    let versions = name.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect();
    (experimental, versions, name.to_string())
}

fn set_env(env: &mut Vec<(String, String)>, key: &str, value: String) {
    match env.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => env.push((key.to_string(), value)),
    }
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
