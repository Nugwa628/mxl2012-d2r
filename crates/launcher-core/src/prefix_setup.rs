//! Linux prefix bootstrap, Battle.net installer and desktop entry (spec 8.2).

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::brand::Brand;
use crate::detect;
use crate::error::{Error, Result};
use crate::events::{Event, NullSink, Sink};
use crate::platform::Platform;
use crate::play_linux::LinuxPlatform;
use crate::types::{LaunchCommand, PrefixReport, PrefixSetupRequest, Runner, RunnerChoice};
use crate::wine::HostEnv;

/// Set to `1` to make only the prefix folders and skip every runner call (offline layout tests).
pub const LAYOUT_ONLY_ENV: &str = "LAUNCHER_PREFIX_LAYOUT_ONLY";
const PREFIX_DIR: &str = "pfx";
const D2R_REL: &str = "drive_c/Program Files (x86)/Diablo II Resurrected";
const LAYOUT_DIRS: [&str; 3] = ["drive_c/Program Files (x86)", "drive_c/windows/system32", "dosdevices"];
const WINEBOOT_ERROR_LINES: usize = 12;
const PROGRESS_STEP: u64 = 16 * 1024 * 1024;

/// The launcher's own prefix folder below its data folder.
pub fn default_prefix_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(PREFIX_DIR)
}

/// Where a linked or copied D2R lives inside `prefix`.
pub fn prefix_d2r_dir(prefix: &Path) -> PathBuf {
    prefix.join(D2R_REL)
}

/// True for a layout-only request: the variable is exactly `1`.
pub fn layout_only_requested() -> bool {
    layout_only_from(std::env::var(LAYOUT_ONLY_ENV).ok().as_deref())
}

fn layout_only_from(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Bootstrap a fresh prefix (`wineboot -u` through the runner), then link or copy an existing D2R; `LAUNCHER_PREFIX_LAYOUT_ONLY=1` only makes the folders.
pub fn setup_prefix(brand: &Brand, data_dir: &Path, req: &PrefixSetupRequest, sink: &dyn Sink) -> Result<PrefixReport> {
    bootstrap_prefix(brand, data_dir, req, sink)
}

/// [`setup_prefix`] with the environment read from the process.
pub fn bootstrap_prefix(brand: &Brand, data_dir: &Path, req: &PrefixSetupRequest, sink: &dyn Sink) -> Result<PrefixReport> {
    bootstrap_prefix_in(&HostEnv::from_process(), layout_only_requested(), brand, data_dir, req, sink)
}

/// [`bootstrap_prefix`] with the host and the layout-only switch passed in, so tests never touch the process environment.
pub fn bootstrap_prefix_in(
    env: &HostEnv,
    layout_only: bool,
    brand: &Brand,
    data_dir: &Path,
    req: &PrefixSetupRequest,
    sink: &dyn Sink,
) -> Result<PrefixReport> {
    if !cfg!(unix) {
        return Err(Error::Unsupported("setting up a Wine prefix needs Linux".to_string()));
    }
    if let Some(src) = &req.existing_d2r {
        detect::validate_d2r_dir_for_brand(src, brand)?;
    }
    let prefix = absolute(&req.prefix.clone().unwrap_or_else(|| default_prefix_dir(data_dir)))?;

    sink.emit(Event::Stage("Preparing the Wine prefix".to_string()));
    create_layout(&prefix, layout_only)?;
    if layout_only {
        sink.emit(Event::Log(format!("{LAYOUT_ONLY_ENV}=1: made only the folders of {}", prefix.display())));
    } else {
        let runner = match &req.runner {
            Some(r) => r.clone(),
            None => env.select_runner(&RunnerChoice::Auto)?,
        };
        sink.emit(Event::Stage(format!("Initializing the prefix with {} (wineboot -u)", runner.name)));
        let cmd = plan_wineboot_in(env, &prefix, &runner)?;
        run_to_completion("wineboot", &cmd, sink)?;
        create_layout(&prefix, false)?;
    }

    let mut message = format!("Prefix ready at {}", prefix.display());
    let d2r_dir = match &req.existing_d2r {
        Some(src) => {
            sink.emit(Event::Stage(
                if req.copy_data { "Copying Diablo II: Resurrected" } else { "Linking Diablo II: Resurrected" }.to_string(),
            ));
            let dir = link_or_copy_existing_d2r_with(src, &prefix, req.copy_data, brand, sink)?;
            message.push_str(&format!("; Diablo II: Resurrected {} at {}", if req.copy_data { "copied" } else { "linked" }, dir.display()));
            Some(dir)
        }
        None => None,
    };
    Ok(PrefixReport { prefix, d2r_dir, layout_only, message })
}

/// The `wineboot -u` command that creates or updates a prefix.
pub fn plan_wineboot_in(env: &HostEnv, prefix: &Path, runner: &Runner) -> Result<LaunchCommand> {
    let extra_env: Vec<(String, String)> = if env.var("WINEDLLOVERRIDES").is_none() {
        vec![("WINEDLLOVERRIDES".to_string(), "mscoree,mshtml=".to_string())]
    } else {
        Vec::new()
    };
    env.wrap_command(prefix, runner, Path::new("wineboot"), &["-u".to_string()], prefix, &extra_env, &[])
}

fn create_layout(prefix: &Path, with_links: bool) -> Result<()> {
    for rel in LAYOUT_DIRS {
        fs::create_dir_all(prefix.join(rel))?;
    }
    if with_links {
        ensure_symlink(Path::new("../drive_c"), &prefix.join("dosdevices/c:"))?;
        ensure_symlink(Path::new("/"), &prefix.join("dosdevices/z:"))?;
    }
    Ok(())
}

fn ensure_symlink(target: &Path, link: &Path) -> Result<()> {
    if fs::symlink_metadata(link).is_ok() {
        return Ok(());
    }
    make_symlink(target, link)
}

#[cfg(unix)]
fn make_symlink(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link).map_err(Error::from)
}

#[cfg(not(unix))]
fn make_symlink(_target: &Path, _link: &Path) -> Result<()> {
    Err(Error::Unsupported("linking folders into a Wine prefix needs Linux".to_string()))
}

fn run_to_completion(name: &str, cmd: &LaunchCommand, sink: &dyn Sink) -> Result<()> {
    let mut command = Command::new(&cmd.program);
    command.args(&cmd.args).current_dir(&cmd.cwd);
    for key in &cmd.env_remove {
        command.env_remove(key);
    }
    for (key, value) in &cmd.env_set {
        command.env(key, value);
    }
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::Launch(format!("{} could not be started: {e}", cmd.program.display())))?;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    for line in &lines {
        sink.emit(Event::Log((*line).to_string()));
    }
    if output.status.success() {
        return Ok(());
    }
    let tail = lines[lines.len().saturating_sub(WINEBOOT_ERROR_LINES)..].join("\n");
    Err(Error::Launch(format!("{name} failed ({}){}", output.status, if tail.is_empty() { String::new() } else { format!(":\n{tail}") })))
}

/// Link or copy a validated D2R folder into `<prefix>/drive_c/Program Files (x86)/Diablo II Resurrected`; never writes to `src`.
///
/// Link mode symlinks `Data` and copies the small top-level files; copy mode copies every regular file.
pub fn link_or_copy_existing_d2r(src: &Path, prefix: &Path, copy_data: bool, brand: &Brand) -> Result<PathBuf> {
    link_or_copy_existing_d2r_with(src, prefix, copy_data, brand, &NullSink)
}

/// [`link_or_copy_existing_d2r`] reporting byte progress of the copy to `sink`.
pub fn link_or_copy_existing_d2r_with(src: &Path, prefix: &Path, copy_data: bool, brand: &Brand, sink: &dyn Sink) -> Result<PathBuf> {
    detect::validate_d2r_dir_for_brand(src, brand)?;
    let real_src = src.canonicalize()?;
    let prefix = absolute(prefix)?;
    let target = prefix_d2r_dir(&prefix);
    let parent = target.parent().ok_or_else(|| Error::InvalidArgs("the prefix has no Program Files folder".to_string()))?;
    fs::create_dir_all(parent)?;
    let real_target = parent.canonicalize()?.join(target.file_name().unwrap_or_default());
    if real_target == real_src || real_target.starts_with(&real_src) || real_src.starts_with(&real_target) {
        return Err(Error::Refused(format!(
            "{} and the prefix's {} are the same or nested folders",
            src.display(),
            target.display()
        )));
    }
    if fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(Error::Refused(format!("{} is a link; remove it first", target.display())));
    }
    fs::create_dir_all(&target)?;

    let mut plan = CopyPlan::default();
    if copy_data {
        plan.walk(&real_src, &target)?;
    } else {
        let data_name = child_dir_ci(&real_src, "Data")
            .ok_or_else(|| Error::Refused(format!("{} has no Data folder", src.display())))?;
        plan.top_level_files(&real_src, &target)?;
        link_data(&real_src.join(&data_name), &target.join(&data_name))?;
    }
    if plan.skipped_links > 0 {
        sink.emit(Event::Warning(format!("skipped {} symbolic links in {}", plan.skipped_links, src.display())));
    }
    plan.run(sink)?;
    detect::validate_d2r_dir(&target)?;
    Ok(target)
}

fn child_dir_ci(dir: &Path, name: &str) -> Option<std::ffi::OsString> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name) && e.path().is_dir())
        .map(|e| e.file_name())
}

fn link_data(src_data: &Path, link: &Path) -> Result<()> {
    match fs::symlink_metadata(link) {
        Ok(m) if m.file_type().is_symlink() => fs::remove_file(link)?,
        Ok(_) => {
            return Err(Error::Refused(format!(
                "{} already exists and is not a link; remove it to link the game data",
                link.display()
            )))
        }
        Err(_) => {}
    }
    make_symlink(src_data, link)
}

#[derive(Default)]
struct CopyPlan {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, PathBuf, u64)>,
    skipped_links: u64,
}

impl CopyPlan {
    fn top_level_files(&mut self, src: &Path, dst: &Path) -> Result<()> {
        for entry in sorted_entries(src)? {
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                self.skipped_links += 1;
            } else if kind.is_file() {
                self.files.push((entry.path(), dst.join(entry.file_name()), entry.metadata()?.len()));
            }
        }
        Ok(())
    }

    fn walk(&mut self, src: &Path, dst: &Path) -> Result<()> {
        for entry in sorted_entries(src)? {
            let kind = entry.file_type()?;
            let to = dst.join(entry.file_name());
            if kind.is_symlink() {
                self.skipped_links += 1;
            } else if kind.is_dir() {
                self.dirs.push(to.clone());
                self.walk(&entry.path(), &to)?;
            } else if kind.is_file() {
                self.files.push((entry.path(), to, entry.metadata()?.len()));
            }
        }
        Ok(())
    }

    fn run(&self, sink: &dyn Sink) -> Result<()> {
        for dir in &self.dirs {
            replace_link_with_dir(dir)?;
        }
        let total: u64 = self.files.iter().map(|f| f.2).sum();
        let (mut done, mut reported) = (0u64, 0u64);
        for (from, to, size) in &self.files {
            if fs::symlink_metadata(to).is_ok_and(|m| m.file_type().is_symlink()) {
                fs::remove_file(to)?;
            }
            fs::copy(from, to).map_err(|e| Error::Io(std::io::Error::new(e.kind(), format!("copy {}: {e}", from.display()))))?;
            done += size;
            if done - reported >= PROGRESS_STEP || done == total {
                reported = done;
                let label = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                sink.emit(Event::Progress { done, total, label });
            }
        }
        Ok(())
    }
}

fn replace_link_with_dir(dir: &Path) -> Result<()> {
    if fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
        fs::remove_file(dir)?;
    }
    fs::create_dir_all(dir)?;
    Ok(())
}

fn sorted_entries(dir: &Path) -> Result<Vec<fs::DirEntry>> {
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}

/// The command that starts the Battle.net installer inside the prefix through the runner.
pub fn plan_battle_net_installer(prefix: &Path, installer_exe: &Path, runner: &Runner) -> Result<LaunchCommand> {
    plan_battle_net_installer_in(&HostEnv::from_process(), prefix, installer_exe, runner)
}

/// [`plan_battle_net_installer`] with the host passed in.
pub fn plan_battle_net_installer_in(env: &HostEnv, prefix: &Path, installer_exe: &Path, runner: &Runner) -> Result<LaunchCommand> {
    let installer = absolute(installer_exe)?;
    if !installer.is_file() {
        return Err(Error::InvalidArgs(format!("{} is not a file", installer.display())));
    }
    let prefix = absolute(prefix)?;
    if !prefix.is_dir() {
        return Err(Error::InvalidArgs(format!("{} is not a Wine prefix folder", prefix.display())));
    }
    env.wrap_command(&prefix, runner, &installer, &[], &prefix, &[], &[])
}

/// Start `Battle.net-Setup.exe` detached inside the prefix, logging to `log_path`; returns the pid.
pub fn run_battle_net_installer(prefix: &Path, installer_exe: &Path, runner: &Runner, log_path: &Path) -> Result<u32> {
    let cmd = plan_battle_net_installer(prefix, installer_exe, runner)?;
    LinuxPlatform.spawn(&cmd, log_path)
}

/// Start `Battle.net-Setup.exe` inside the prefix; returns the pid. The log goes to `<prefix>/battle-net-installer.log`.
pub fn start_battlenet_installer(prefix: &Path, runner: &Runner, installer: &Path) -> Result<u32> {
    run_battle_net_installer(prefix, installer, runner, &prefix.join("battle-net-installer.log"))
}

/// Write `~/.local/share/applications/<productId>-launcher.desktop` for `exe`; returns its path.
pub fn write_desktop_entry(brand: &Brand, exe: &Path) -> Result<PathBuf> {
    let dir = dirs::data_dir()
        .ok_or_else(|| Error::InvalidArgs("no user data folder to hold the desktop entry".to_string()))?
        .join("applications");
    write_desktop_entry_in(brand, exe, None, &dir)
}

/// [`write_desktop_entry`] into `applications_dir`, with an optional icon.
pub fn write_desktop_entry_in(brand: &Brand, exe: &Path, icon: Option<&Path>, applications_dir: &Path) -> Result<PathBuf> {
    let text = desktop_entry_text(brand, exe, icon)?;
    fs::create_dir_all(applications_dir)?;
    let path = applications_dir.join(format!("{}-launcher.desktop", brand.product_id));
    let mut file = fs::File::create(&path)?;
    file.write_all(text.as_bytes())?;
    Ok(path)
}

/// The FreeDesktop entry text for `exe`.
pub fn desktop_entry_text(brand: &Brand, exe: &Path, icon: Option<&Path>) -> Result<String> {
    let exe = absolute(exe)?;
    let mut text = String::from("[Desktop Entry]\nType=Application\nVersion=1.0\n");
    text.push_str(&format!("Name={}\n", escape_value(&brand.launcher_name)));
    text.push_str(&format!("Exec={}\n", exec_arg(&path_text(&exe)?)));
    text.push_str("Terminal=false\nCategories=Game;\n");
    if let Some(icon) = icon {
        text.push_str(&format!("Icon={}\n", escape_value(&path_text(&absolute(icon)?)?)));
    }
    Ok(text)
}

fn path_text(path: &Path) -> Result<String> {
    let text = path.to_str().ok_or_else(|| Error::InvalidArgs(format!("{} is not valid UTF-8", path.display())))?;
    if text.chars().any(char::is_control) {
        return Err(Error::InvalidArgs(format!("{text:?} has control characters")));
    }
    Ok(text.to_string())
}

/// Escapes a `string` value: backslash first, then line breaks.
fn escape_value(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}

/// One `Exec` argument: `%` doubled, quoted when it holds a reserved character, with the string-level backslash escape applied after the quoting escape.
fn exec_arg(arg: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    let arg = arg.replace('%', "%%");
    if !arg.chars().any(|c| RESERVED.contains(c)) {
        return arg;
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '\\' => out.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn absolute(path: &Path) -> Result<PathBuf> {
    std::path::absolute(path).map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_only_switch_is_exactly_one() {
        assert!(layout_only_from(Some("1")));
        assert!(layout_only_from(Some(" 1 ")));
        assert!(!layout_only_from(Some("0")));
        assert!(!layout_only_from(Some("true")));
        assert!(!layout_only_from(Some("")));
        assert!(!layout_only_from(None));
    }

    #[test]
    fn exec_args_follow_the_desktop_entry_quoting_rules() {
        assert_eq!(exec_arg("/opt/launcher/bin"), "/opt/launcher/bin");
        assert_eq!(exec_arg("/opt/my launcher/bin"), "\"/opt/my launcher/bin\"");
        assert_eq!(exec_arg("/opt/100%/bin"), "/opt/100%%/bin");
        assert_eq!(exec_arg("/opt/a$b"), "\"/opt/a\\\\$b\"");
        assert_eq!(exec_arg("/opt/a\"b"), "\"/opt/a\\\\\"b\"");
        assert_eq!(exec_arg("/opt/a`b"), "\"/opt/a\\\\`b\"");
        assert_eq!(exec_arg("/opt/a\\b"), "\"/opt/a\\\\\\\\b\"");
    }
}
