//! Windows syscall shims (registry, Toolhelp, process start, shell); every function compiles on all OSes.
//!
//! The Win32 calls sit behind `cfg(windows)`; path matching, detection candidates and the child-process setup are
//! plain Rust so they are unit-tested on Linux.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::game_end::GameProcess;
use crate::types::{D2rInstall, LaunchCommand};

/// `DisplayName` of the Battle.net uninstall entry of the game.
pub const D2R_DISPLAY_NAME: &str = "Diablo II Resurrected";
/// The same name with the colon, as other launchers and stores write it.
pub const D2R_DISPLAY_NAME_COLON: &str = "Diablo II: Resurrected";
/// Default install folders probed after the registry and Steam.
pub const DEFAULT_INSTALL_DIRS: &[&str] =
    &[r"C:\Program Files (x86)\Diablo II Resurrected", r"C:\Program Files\Diablo II Resurrected"];
/// Image names of the game client and its server, the only processes `game_running` considers.
pub const GAME_EXE_NAMES: &[&str] = &["d2r-client.exe", "d2-server.exe"];
/// Folder segment holding a launcher-managed game-server node binary (`...\node\d2-server.exe`).
pub const MANAGED_NODE_DIR_SEGMENT: &str = "node";

// ------------------------------------------------------------------ pure path matching

/// Lower-cased, `\`-separated form of a Windows path with `.`/`..`, repeated and trailing separators and the `\\?\` prefix removed.
pub fn normalize_win_path(path: &str) -> String {
    let mut s = path.replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\").or_else(|| s.strip_prefix(r"\\?\unc\")) {
        s = format!(r"\\{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix(r"\\.\")) {
        s = rest.to_string();
    }
    let prefix = if s.starts_with(r"\\") {
        r"\\"
    } else if s.starts_with('\\') {
        "\\"
    } else {
        ""
    };
    let mut parts: Vec<String> = Vec::new();
    for part in s.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other.to_lowercase()),
        }
    }
    format!("{prefix}{}", parts.join("\\"))
}

/// True when `path` is `dir` or lies below it (whole components, case-insensitive, either separator).
pub fn path_is_under(path: &str, dir: &str) -> bool {
    let dir = normalize_win_path(dir);
    if dir.is_empty() {
        return false;
    }
    let path = normalize_win_path(path);
    path == dir || path.strip_prefix(&dir).is_some_and(|rest| rest.starts_with('\\') || dir.ends_with('\\'))
}

/// True when the last component of `image` is the game client or server executable.
pub fn is_game_exe(image: &str) -> bool {
    let name = normalize_win_path(image);
    let name = name.rsplit('\\').next().unwrap_or_default();
    GAME_EXE_NAMES.contains(&name)
}

/// True when `image` ends in `...\node\d2-server.exe`, identifying a launcher-managed game-server node.
pub fn is_managed_node_image(image: &str) -> bool {
    let norm = normalize_win_path(image);
    let mut parts = norm.rsplit('\\');
    matches!((parts.next(), parts.next()), (Some("d2-server.exe"), Some(MANAGED_NODE_DIR_SEGMENT)))
}

/// The per-user stable-path folder the client relaunches itself from, with the folder it resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Junction {
    pub app_dir: String,
    /// Canonical target of `app_dir`; `None` when it cannot be resolved (then the junction never matches).
    pub target: Option<String>,
}

/// Where the processes of one install may run from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameDirs {
    pub client_dir: String,
    pub junction: Option<Junction>,
}

/// True when a process with this image path is the game client or server of the install in `dirs`.
///
/// An image under the junction folder only counts when the junction resolves into `client_dir`, so another install's
/// client started through the same stable path is not mistaken for this one.
pub fn image_belongs_to_game(image: &str, dirs: &GameDirs) -> bool {
    if is_managed_node_image(image) || !is_game_exe(image) {
        return false;
    }
    if path_is_under(image, &dirs.client_dir) {
        return true;
    }
    dirs.junction.as_ref().is_some_and(|j| {
        path_is_under(image, &j.app_dir) && j.target.as_deref().is_some_and(|t| path_is_under(t, &dirs.client_dir))
    })
}

/// `<install>\client`, with `/` turned into `\` and no trailing separator.
pub fn client_dir_of(install_dir: &Path) -> String {
    let install = install_dir.to_string_lossy().replace('/', "\\");
    format!(r"{}\client", install.trim_end_matches('\\'))
}

/// The `\\?\`-free canonical form of `path`, `None` when it does not resolve.
fn resolved(path: &Path) -> Option<String> {
    fs::canonicalize(path).ok().map(|p| normalize_win_path(&p.to_string_lossy()))
}

/// Folders to match processes against: the install's client folder as given and, when it resolves, its canonical form.
pub fn game_dirs_for(install_dir: &Path, local_app_data: Option<&Path>) -> Vec<GameDirs> {
    let client = client_dir_of(install_dir);
    let junction = local_app_data.map(|base| {
        let app = base.join("d2r-client").join("app");
        Junction { app_dir: app.to_string_lossy().into_owned(), target: resolved(&app) }
    });
    let mut dirs = vec![GameDirs { client_dir: client.clone(), junction: junction.clone() }];
    if let Some(real) = resolved(Path::new(&client)).filter(|r| *r != normalize_win_path(&client)) {
        dirs.push(GameDirs { client_dir: real, junction });
    }
    dirs
}

// ------------------------------------------------------------------ detection candidates

/// Value of an uninstall entry: its install folder when `display_name` is the game's, trimmed of quotes and separators.
pub fn uninstall_install_location(display_name: &str, install_location: &str) -> Option<PathBuf> {
    let name = display_name.trim();
    if !name.eq_ignore_ascii_case(D2R_DISPLAY_NAME) && !name.eq_ignore_ascii_case(D2R_DISPLAY_NAME_COLON) {
        return None;
    }
    let location = install_location.trim().trim_matches('"').trim_end_matches(['\\', '/']);
    (!location.is_empty()).then(|| PathBuf::from(location))
}

/// Pushes `path` unless an entry equal ignoring case and separator style is already there.
fn push_unique(out: &mut Vec<PathBuf>, path: PathBuf) {
    let key = normalize_win_path(&path.to_string_lossy());
    if !out.iter().any(|p| normalize_win_path(&p.to_string_lossy()) == key) {
        out.push(path);
    }
}

/// Returns the upper-case drive letter of a plain absolute local Windows path (`C:\...` or `C:/...`).
fn plain_drive_letter(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let drive = chars.next()?;
    let colon = chars.next()?;
    let sep = chars.next()?;
    (drive.is_ascii_alphabetic() && colon == ':' && (sep == '\\' || sep == '/')).then(|| drive.to_ascii_uppercase())
}

/// Returns the upper-case drive letter of an absolute local Windows path (`C:\...`, `C:/...`, or `\\?\C:\...`).
fn local_drive_letter(path_text: &str) -> Option<char> {
    let s = path_text.strip_prefix(r"\\?\").or_else(|| path_text.strip_prefix("//?/")).unwrap_or(path_text);
    plain_drive_letter(s)
}

/// True when `path` is an absolute local Windows path whose drive letter is in `fixed_drives`.
pub fn is_on_fixed_drive(path: &Path, fixed_drives: &[char]) -> bool {
    let Some(drive) = local_drive_letter(&path.to_string_lossy()) else {
        return false;
    };
    fixed_drives.iter().any(|d| d.to_ascii_uppercase() == drive)
}

/// Cleaned absolute local Windows directory path from Battle.net config.
///
/// Rejects empty strings, UNC paths, relative / drive-relative paths, and `..` traversal, and preserves drive roots (`D:\`).
fn clean_local_win_dir(value: &str) -> Option<String> {
    let cleaned = value.trim().trim_matches('"').trim();
    let stripped = cleaned.strip_prefix(r"\\?\").or_else(|| cleaned.strip_prefix("//?/")).unwrap_or(cleaned);
    if plain_drive_letter(stripped).is_none() {
        return None;
    }
    let rest = &stripped[3..];
    if rest.split(['\\', '/']).any(|seg| seg == "..") {
        return None;
    }
    let trimmed = stripped.trim_end_matches(['\\', '/']);
    if trimmed.len() == 2 {
        Some(format!(r"{trimmed}\"))
    } else {
        Some(trimmed.to_string())
    }
}

/// The game folder under a Battle.net `DefaultInstallPath`: the path itself when it already names the game.
fn bnet_default_install_dir(base: &str) -> Option<PathBuf> {
    let base = clean_local_win_dir(base)?;
    if base.ends_with('\\') {
        return Some(PathBuf::from(format!("{base}{D2R_DISPLAY_NAME}")));
    }
    let last = base.rsplit(['\\', '/']).next().unwrap_or(&base).trim();
    if last.eq_ignore_ascii_case(D2R_DISPLAY_NAME) || last.eq_ignore_ascii_case(D2R_DISPLAY_NAME_COLON) {
        Some(PathBuf::from(base))
    } else {
        Some(PathBuf::from(format!(r"{base}\{D2R_DISPLAY_NAME}")))
    }
}

/// Install folders named by the text of `%APPDATA%\Battle.net\Battle.net.config`; empty on invalid JSON or missing keys.
///
/// Reads `Client.Install.DefaultInstallPath` (and a top-level `DefaultInstallPath`) as a library folder that holds
/// `Diablo II Resurrected`, and `Games.osi.InstallPath` as the game folder itself.
pub fn parse_bnet_config_install_dirs(json: &str) -> Vec<PathBuf> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json.trim_start_matches('\u{feff}')) else {
        return Vec::new();
    };
    let text = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_str()).map(str::to_owned);
    let mut out = Vec::new();
    let defaults = [
        text(root.pointer("/Client/Install/DefaultInstallPath")),
        text(root.get("DefaultInstallPath")),
    ];
    for base in defaults.into_iter().flatten() {
        if let Some(dir) = bnet_default_install_dir(&base) {
            push_unique(&mut out, dir);
        }
    }
    if let Some(dir) = text(root.pointer("/Games/osi/InstallPath")).as_deref().and_then(clean_local_win_dir) {
        push_unique(&mut out, PathBuf::from(dir));
    }
    out
}

/// Upper-cased `A`-`Z` drive letters without duplicates, in order.
fn drive_letters(drives: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for letter in drives.iter().map(char::to_ascii_uppercase).filter(char::is_ascii_uppercase) {
        if !out.contains(&letter) {
            out.push(letter);
        }
    }
    out
}

/// Common D2R install folders on each given drive letter.
pub fn drive_candidate_dirs(drives: &[char]) -> Vec<PathBuf> {
    const TAILS: &[&str] = &[
        r"Program Files (x86)\Diablo II Resurrected",
        r"Program Files\Diablo II Resurrected",
        r"Games\Diablo II Resurrected",
        r"Battle.net\Diablo II Resurrected",
        r"Blizzard\Diablo II Resurrected",
        r"Diablo II Resurrected",
    ];
    drive_letters(drives).into_iter().flat_map(|d| TAILS.iter().map(move |t| PathBuf::from(format!(r"{d}:\{t}")))).collect()
}

/// Common Steam root folders on each given drive letter.
pub fn drive_steam_roots(drives: &[char]) -> Vec<PathBuf> {
    const TAILS: &[&str] =
        &[r"Program Files (x86)\Steam", "Steam", "SteamLibrary", r"Games\Steam", r"Games\SteamLibrary"];
    drive_letters(drives).into_iter().flat_map(|d| TAILS.iter().map(move |t| PathBuf::from(format!(r"{d}:\{t}")))).collect()
}

/// `(folder, source)` candidates in priority order from per-source folder lists; the defaults come last.
pub fn candidate_roots(registry: Vec<PathBuf>, steam: Vec<PathBuf>) -> Vec<(PathBuf, &'static str)> {
    registry
        .into_iter()
        .map(|p| (p, "registry"))
        .chain(steam.into_iter().map(|p| (p, "steam")))
        .chain(DEFAULT_INSTALL_DIRS.iter().map(|d| (PathBuf::from(d), "default")))
        .collect()
}

/// [`candidate_roots`] with the Battle.net config folders after the registry and the per-drive defaults after the built-in ones.
///
/// Duplicates (ignoring case and separator style) are dropped; the first source of a folder wins.
pub fn candidate_roots_with_extras(
    registry: Vec<PathBuf>,
    bnet_config: Vec<PathBuf>,
    steam: Vec<PathBuf>,
    drives: &[char],
) -> Vec<(PathBuf, &'static str)> {
    let defaults = DEFAULT_INSTALL_DIRS.iter().map(PathBuf::from).chain(drive_candidate_dirs(drives));
    let all = registry
        .into_iter()
        .map(|p| (p, "registry"))
        .chain(bnet_config.into_iter().map(|p| (p, "battle.net")))
        .chain(steam.into_iter().map(|p| (p, "steam")))
        .chain(defaults.map(|p| (p, "default")));
    let mut seen = std::collections::HashSet::new();
    all.filter(|(p, _)| seen.insert(normalize_win_path(&p.to_string_lossy()))).collect()
}

/// `ACCOUNT_TS` from the registry value forms Battle.net uses: a decimal string or a 32/64-bit number.
pub fn parse_account_ts_string(text: &str) -> Option<i64> {
    text.trim().trim_matches('"').parse::<i64>().ok().filter(|ts| *ts > 0)
}

/// Only `http` and `https` links are handed to the shell.
pub fn validate_open_url(url: &str) -> Result<()> {
    let lower = url.to_ascii_lowercase();
    let ok = (lower.starts_with("http://") || lower.starts_with("https://"))
        && !url.chars().any(|c| c.is_control() || c.is_whitespace());
    if ok {
        Ok(())
    } else {
        Err(Error::InvalidArgs(format!("only http and https links can be opened: {url}")))
    }
}

// ------------------------------------------------------------------ child process setup

/// The command of `cmd` with its working directory and environment applied and stdout and stderr appended to `log`.
pub fn build_command(cmd: &LaunchCommand, log: &Path) -> Result<Command> {
    if let Some(parent) = log.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let out = File::options().create(true).append(true).open(log)?;
    let err = out.try_clone()?;
    let mut command = Command::new(&cmd.program);
    command.args(&cmd.args).current_dir(&cmd.cwd).stdin(Stdio::null()).stdout(out).stderr(err);
    for name in &cmd.env_remove {
        command.env_remove(name);
    }
    for (name, value) in &cmd.env_set {
        command.env(name, value);
    }
    Ok(command)
}

// ------------------------------------------------------------------ Windows implementation

#[cfg(windows)]
mod sys {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};

    use windows_registry::{Key, Type, CURRENT_USER, LOCAL_MACHINE};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    use super::{
        candidate_roots_with_extras, drive_steam_roots, game_dirs_for, image_belongs_to_game, is_game_exe, is_on_fixed_drive,
        parse_account_ts_string, parse_bnet_config_install_dirs, uninstall_install_location,
    };
    use crate::error::{Error, Result};
    use crate::game_end::GameProcess;
    use crate::steam;
    use crate::types::LaunchCommand;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const KEY_WOW64_64KEY: u32 = 0x0100;
    const KEY_WOW64_32KEY: u32 = 0x0200;
    const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const OSI_KEY: &str = r"Software\Blizzard Entertainment\Battle.net\Launch Options\OSI";
    const SW_SHOWNORMAL: i32 = 1;
    const DRIVE_FIXED: u32 = 3;

    // Declared here because windows-sys gates it behind a feature the workspace does not request for this crate.
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(hwnd: *mut c_void, verb: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> *mut c_void;
    }

    fn open_view(root: &Key, path: &str, view: u32) -> Option<Key> {
        root.options().read().access(view).open(path).ok()
    }

    pub fn registry_paths() -> Vec<PathBuf> {
        let mut found = Vec::new();
        for root in [LOCAL_MACHINE, CURRENT_USER] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                let Some(uninstall) = open_view(root, UNINSTALL_KEY, view) else { continue };
                let Ok(names) = uninstall.keys() else { continue };
                for name in names {
                    let Some(entry) = open_view(&uninstall, &name, view) else { continue };
                    let (Ok(display), Ok(location)) = (entry.get_string("DisplayName"), entry.get_string("InstallLocation"))
                    else {
                        continue;
                    };
                    if let Some(dir) = uninstall_install_location(&display, &location) {
                        if !found.contains(&dir) {
                            found.push(dir);
                        }
                    }
                }
            }
        }
        found
    }

    /// Letters of the local fixed drives only; removable, optical and network drives are never probed.
    pub fn fixed_drives() -> Vec<char> {
        // SAFETY: plain call without arguments.
        let mask = unsafe { GetLogicalDrives() };
        ('A'..='Z')
            .enumerate()
            .filter(|(bit, _)| mask & (1 << bit) != 0)
            .map(|(_, letter)| letter)
            .filter(|letter| {
                let root: Vec<u16> = format!(r"{letter}:\").encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: `root` is NUL-terminated and outlives the call.
                unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
            })
            .collect()
    }

    pub fn bnet_config_paths() -> Vec<PathBuf> {
        let Some(appdata) = std::env::var_os("APPDATA") else { return Vec::new() };
        let config = Path::new(&appdata).join("Battle.net").join("Battle.net.config");
        std::fs::read(config).map_or_else(|_| Vec::new(), |bytes| parse_bnet_config_install_dirs(&String::from_utf8_lossy(&bytes)))
    }

    pub fn steam_paths(drives: &[char]) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Some(key) = open_view(CURRENT_USER, r"Software\Valve\Steam", 0) {
            if let Ok(root) = key.get_string("SteamPath") {
                roots.push(PathBuf::from(root.trim()));
            }
        }
        roots.extend(drive_steam_roots(drives));
        let mut found = Vec::new();
        for root in roots.iter().filter(|r| is_on_fixed_drive(r, drives) && r.is_dir()) {
            for dir in steam::find_d2r_in_steam_root_filtered(root, |lib| is_on_fixed_drive(lib, drives)) {
                if is_on_fixed_drive(&dir, drives) && !found.contains(&dir) {
                    found.push(dir);
                }
            }
        }
        found
    }

    pub fn candidates() -> Vec<(PathBuf, &'static str)> {
        let drives = fixed_drives();
        candidate_roots_with_extras(registry_paths(), bnet_config_paths(), steam_paths(&drives), &drives)
            .into_iter()
            .filter(|(path, _)| is_on_fixed_drive(path, &drives))
            .collect()
    }

    pub fn account_ts() -> Option<i64> {
        let key = open_view(CURRENT_USER, OSI_KEY, 0)?;
        let value = key.get_value("ACCOUNT_TS").ok()?;
        match value.ty() {
            Type::U32 | Type::U64 => u64::try_from(value).ok().and_then(|n| i64::try_from(n).ok()).filter(|n| *n > 0),
            Type::String | Type::ExpandString => String::try_from(value).ok().and_then(|s| parse_account_ts_string(&s)),
            _ => None,
        }
    }

    fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn image_path(pid: u32) -> Option<String> {
        // SAFETY: the handle is closed on every path and the buffer length is passed in and out as documented.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 32_768];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            (ok != 0).then(|| OsString::from_wide(&buf[..len as usize]).to_string_lossy().into_owned())
        }
    }

    pub fn game_running(install_dir: &Path) -> bool {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let dirs = game_dirs_for(install_dir, local.as_deref());
        // SAFETY: the snapshot handle is closed before returning and the entry is initialised with its size.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut running = false;
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more && !running {
                let name_len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
                let name = OsString::from_wide(&entry.szExeFile[..name_len]).to_string_lossy().into_owned();
                if is_game_exe(&name) {
                    running = image_path(entry.th32ProcessID).is_some_and(|image| dirs.iter().any(|d| image_belongs_to_game(&image, d)));
                }
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
            running
        }
    }

    pub fn spawn_detached(cmd: &LaunchCommand, log: &Path) -> Result<GameProcess> {
        let mut command = super::build_command(cmd, log)?;
        command.creation_flags(CREATE_NO_WINDOW);
        let child = command.spawn().map_err(|e| Error::Launch(format!("{}: {e}", cmd.program.display())))?;
        Ok(GameProcess::watch(child))
    }

    pub fn attach_parent_console() {
        // SAFETY: plain call; failure (no parent console) is expected and ignored.
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }

    pub fn shell_open(target: &str, parameters: Option<&str>) -> Result<()> {
        let verb = wide("open".as_ref());
        let file = wide(target.as_ref());
        let parameters = parameters.map(|p| wide(p.as_ref()));
        let parameters = parameters.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
        // SAFETY: the strings are NUL-terminated and outlive the call.
        let result = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), parameters, std::ptr::null(), SW_SHOWNORMAL) };
        if result as usize > 32 {
            Ok(())
        } else {
            Err(Error::Launch(format!("the shell could not open {target} (code {})", result as usize)))
        }
    }

}

// ------------------------------------------------------------------ public seam

/// Attach to the parent console so CLI output shows up when started from a terminal (no-op off Windows).
pub fn attach_parent_console() {
    #[cfg(windows)]
    sys::attach_parent_console();
}

/// D2R folders from the registry, Steam and the default locations; valid, unprotected and de-duplicated.
pub fn registry_installs(brand: &Brand) -> Vec<D2rInstall> {
    #[cfg(windows)]
    {
        crate::detect::detect_from_roots(&sys::candidates(), brand)
    }
    #[cfg(not(windows))]
    {
        let _ = brand;
        Vec::new()
    }
}

/// `ACCOUNT_TS` from the Battle.net launch options, when present.
pub fn account_ts() -> Option<i64> {
    #[cfg(windows)]
    {
        sys::account_ts()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Toolhelp scan for client/server processes whose image is under `<install>\client\` or the stable-path junction that resolves there.
pub fn game_process_running(install_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        sys::game_running(install_dir)
    }
    #[cfg(not(windows))]
    {
        let _ = install_dir;
        false
    }
}

/// Starts `cmd` without a console window and without waiting; output goes to `log`.
pub fn spawn_detached(cmd: &LaunchCommand, log: &Path) -> Result<GameProcess> {
    #[cfg(windows)]
    {
        sys::spawn_detached(cmd, log)
    }
    #[cfg(not(windows))]
    {
        let _ = (cmd, log);
        Err(Error::Unsupported("starting the game through the Windows shell needs Windows".to_string()))
    }
}

/// `ShellExecuteW` with the `open` verb.
pub fn shell_open(target: &str, parameters: Option<&str>) -> Result<()> {
    #[cfg(windows)]
    {
        sys::shell_open(target, parameters)
    }
    #[cfg(not(windows))]
    {
        let _ = (target, parameters);
        Err(Error::Unsupported("the Windows shell needs Windows".to_string()))
    }
}

/// Opens an `http(s)` link in the default browser.
pub fn open_url(url: &str) -> Result<()> {
    validate_open_url(url)?;
    shell_open(url, None)
}

/// Opens a folder in Explorer.
pub fn open_folder(dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        return Err(Error::InvalidArgs(format!("not a folder: {}", dir.display())));
    }
    shell_open(&dir.to_string_lossy(), None)
}

/// Opens a file with its associated program.
pub fn open_file(file: &Path) -> Result<()> {
    if !file.is_file() {
        return Err(Error::InvalidArgs(format!("not a file: {}", file.display())));
    }
    shell_open(&plain_path(file), None)
}

/// Opens the file's folder in Explorer with the file selected.
pub fn show_file(file: &Path) -> Result<()> {
    if !file.is_file() {
        return Err(Error::InvalidArgs(format!("not a file: {}", file.display())));
    }
    shell_open("explorer.exe", Some(&format!("/select,\"{}\"", plain_path(file))))
}

/// Explorer does not take the `\\?\` form that resolved paths have.
pub fn plain_path(file: &Path) -> String {
    let text = file.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn explorer_gets_plain_paths() {
        for (path, plain) in [
            (r"\\?\C:\a b\r.zip", r"C:\a b\r.zip"),
            (r"\\?\UNC\nas\x\r.zip", r"\\nas\x\r.zip"),
            (r"D:\r.zip", r"D:\r.zip"),
        ] {
            assert_eq!(plain_path(Path::new(path)), plain);
        }
    }

    fn sh(script: &str, cwd: &Path) -> LaunchCommand {
        LaunchCommand {
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".into(), script.into()],
            cwd: cwd.to_path_buf(),
            env_set: vec![("LAUNCHER_TEST_SET".into(), "x y".into())],
            env_remove: vec!["LAUNCHER_TEST_SCRUBBED".into()],
        }
    }

    #[test]
    fn build_command_applies_env_cwd_and_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("logs").join("out.log");
        let cmd = sh("echo set=$LAUNCHER_TEST_SET cwd=$(pwd); echo err >&2", dir.path());
        let mut command = build_command(&cmd, &log).unwrap();
        let removed = command.get_envs().any(|(k, v)| k == "LAUNCHER_TEST_SCRUBBED" && v.is_none());
        assert!(removed, "env_remove must reach the child");
        command.spawn().unwrap().wait().unwrap();
        let text = fs::read_to_string(&log).unwrap();
        let cwd = fs::canonicalize(dir.path()).unwrap();
        assert!(text.contains("set=x y"), "{text}");
        assert!(text.contains(&format!("cwd={}", cwd.display())), "{text}");
        assert!(text.contains("err"), "{text}");
    }

    #[test]
    fn build_command_appends_to_an_existing_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("out.log");
        fs::write(&log, "old\n").unwrap();
        build_command(&sh("echo new", dir.path()), &log).unwrap().spawn().unwrap().wait().unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap(), "old\nnew\n");
    }
}
