//! What the crash report says about this computer, and the names it must not say.

use std::sync::OnceLock;

use crate::redact::private::Private;

/// One line each; empty when the system does not tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    pub system: String,
    /// Wine or Proton when the launcher itself runs in it.
    pub wine: String,
    pub processor: String,
    pub memory: String,
    pub graphics: String,
    pub graphics_driver: String,
}

static LAUNCHER_GRAPHICS: OnceLock<(String, String)> = OnceLock::new();

/// The card and driver the launcher's own window uses, for a game that crashed before it named them.
pub fn set_launcher_graphics(card: &str, driver: &str) {
    let _ = LAUNCHER_GRAPHICS.set((card.to_string(), driver.to_string()));
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

fn env(key: &str) -> Option<String> {
    std::env::var_os(key).map(|v| v.to_string_lossy().trim().to_string()).filter(|v| !v.is_empty())
}

/// The names of this user and computer as the system gives them.
pub fn private_names() -> Private {
    let mut private = Private::default();
    // Wine gives a Windows program the Linux home as WINEHOMEDIR (`\??\unix\...`).
    let homes = ["HOME", "USERPROFILE", "WINEHOMEDIR"].iter().filter_map(|k| env(k)).chain(dirs::home_dir().map(|d| d.to_string_lossy().into_owned()));
    for home in homes {
        let home = home.trim_start_matches("\\??\\unix").trim_end_matches(['/', '\\']).to_string();
        let home = if home.starts_with('\\') { home.replace('\\', "/") } else { home };
        let folder = home.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
        private.users.push(folder);
        private.homes.push(home);
    }
    private.users.extend(["USERNAME", "USER", "LOGNAME", "WINEUSERNAME"].iter().filter_map(|k| env(k)));
    private.computers.extend(["COMPUTERNAME", "HOSTNAME", "USERDOMAIN"].iter().filter_map(|k| env(k)));
    system::add_names(&mut private);
    let short: Vec<String> = private
        .computers
        .iter()
        .flat_map(|name| [name.split('.').next().unwrap_or_default().to_string(), name.chars().take(15).collect()])
        .collect();
    private.computers.extend(short);
    for names in [&mut private.homes, &mut private.users, &mut private.computers] {
        names.retain(|n| !n.is_empty());
        names.sort();
        names.dedup();
    }
    private
}

pub fn describe() -> Machine {
    let mut machine = system::describe();
    if let Ok(threads) = std::thread::available_parallelism() {
        machine.processor = format!("{} ({threads} threads)", machine.processor.trim());
    }
    if let Some((card, driver)) = LAUNCHER_GRAPHICS.get() {
        machine.graphics = format!("{card} (used by the launcher)");
        machine.graphics_driver = driver.clone();
    } else if !machine.graphics.is_empty() {
        machine.graphics.push_str(" (from the system)");
    }
    machine
}

#[cfg(unix)]
mod system {
    use std::ffi::CStr;
    use std::fs;

    use super::{gigabytes, Machine};
    use crate::redact::private::Private;

    pub fn add_names(private: &mut Private) {
        let mut host = [0u8; 256];
        // SAFETY: the buffer is valid for its length, and one byte is kept for the terminator.
        if unsafe { libc::gethostname(host.as_mut_ptr().cast(), host.len() - 1) } == 0 {
            if let Ok(name) = CStr::from_bytes_until_nul(&host) {
                private.computers.push(name.to_string_lossy().into_owned());
            }
        }
        let mut entry = std::mem::MaybeUninit::<libc::passwd>::zeroed();
        let mut buffer = [0u8; 4096];
        let mut found = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call; `found` is checked before the entry is read.
        unsafe {
            let done = libc::getpwuid_r(libc::getuid(), entry.as_mut_ptr(), buffer.as_mut_ptr().cast(), buffer.len(), &mut found);
            if done == 0 && !found.is_null() {
                let entry = entry.assume_init();
                private.users.push(CStr::from_ptr(entry.pw_name).to_string_lossy().into_owned());
                private.homes.push(CStr::from_ptr(entry.pw_dir).to_string_lossy().into_owned());
            }
        }
    }

    fn read(path: &str) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    fn field<'a>(text: &'a str, name: &str, separator: char) -> &'a str {
        text.lines()
            .filter_map(|line| line.split_once(separator))
            .find(|(key, _)| key.trim() == name)
            .map_or("", |(_, value)| value.trim().trim_matches('"'))
    }

    pub fn describe() -> Machine {
        let release = read("/etc/os-release");
        let kernel = read("/proc/sys/kernel/osrelease");
        let kilobytes = field(&read("/proc/meminfo"), "MemTotal", ':').trim_end_matches(" kB").parse::<u64>().unwrap_or(0);
        let (graphics, graphics_driver) = graphics().unwrap_or_default();
        Machine {
            system: format!("{} (Linux {})", field(&release, "PRETTY_NAME", '='), kernel.trim()),
            wine: String::new(),
            processor: field(&read("/proc/cpuinfo"), "model name", ':').to_string(),
            memory: gigabytes(kilobytes * 1024),
            graphics,
            graphics_driver,
        }
    }

    /// PCI ids and kernel driver of the first card; the game's log has the names.
    fn graphics() -> Option<(String, String)> {
        let id = |card: &str, name: &str| {
            let text = read(&format!("/sys/class/drm/{card}/device/{name}"));
            text.trim().trim_start_matches("0x").to_string()
        };
        let mut cards: Vec<String> =
            fs::read_dir("/sys/class/drm").ok()?.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        cards.sort();
        let card = cards.iter().find(|c| c.starts_with("card") && !c.contains('-') && !id(c, "vendor").is_empty())?;
        let driver = fs::read_link(format!("/sys/class/drm/{card}/device/driver")).ok()?;
        let driver = driver.file_name()?.to_string_lossy().into_owned();
        Some((format!("PCI {} {}", id(card, "vendor"), id(card, "device")), driver))
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::{c_char, CStr};

    use windows_registry::LOCAL_MACHINE;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    use super::{gigabytes, Machine};
    use crate::redact::private::Private;

    const VERSION_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    const PROCESSOR_KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    const DISPLAY_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000";

    pub fn add_names(_private: &mut Private) {}

    fn text(key: &str, name: &str) -> String {
        LOCAL_MACHINE.open(key).and_then(|key| key.get_string(name)).unwrap_or_default().trim().to_string()
    }

    pub fn describe() -> Machine {
        let build = text(VERSION_KEY, "CurrentBuildNumber");
        let mut name = text(VERSION_KEY, "ProductName");
        // Windows 11 still calls itself Windows 10 here.
        if build.parse::<u32>().is_ok_and(|b| b >= 22_000) {
            name = name.replace("Windows 10", "Windows 11");
        }
        Machine {
            system: format!("{name} {} (build {build})", text(VERSION_KEY, "DisplayVersion")),
            wine: wine(),
            processor: text(PROCESSOR_KEY, "ProcessorNameString"),
            memory: memory(),
            graphics: text(DISPLAY_KEY, "DriverDesc"),
            graphics_driver: text(DISPLAY_KEY, "DriverVersion"),
        }
    }

    fn memory() -> String {
        let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: the structure is valid and carries its own size.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
            return String::new();
        }
        gigabytes(status.ullTotalPhys)
    }

    /// The build Wine reports through its own `ntdll` export; empty on Windows.
    fn wine() -> String {
        let ntdll: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        // SAFETY: ntdll is always loaded, and the export has this signature in every Wine version.
        unsafe {
            let module = GetModuleHandleW(ntdll.as_ptr());
            let Some(export) = GetProcAddress(module, c"wine_get_build_id".as_ptr().cast()) else {
                return String::new();
            };
            let build_id: unsafe extern "C" fn() -> *const c_char = std::mem::transmute(export);
            CStr::from_ptr(build_id()).to_string_lossy().into_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_has_names_to_hide_and_facts_to_show() {
        let private = private_names();
        assert!(!private.homes.is_empty() && !private.users.is_empty());
        let machine = describe();
        assert!(!machine.system.is_empty() && machine.memory.ends_with(" GB"), "{machine:?}");
    }
}
