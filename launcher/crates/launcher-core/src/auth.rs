//! Native Linux Battle.net auth helpers: validators, prefix readers and redaction.

use std::cmp::Reverse;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

const MACHINE_GUID_ERR: &str =
    "invalid machine GUID: expected a 36-character hyphenated hex GUID (xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx)";
const VOLUME_SERIAL_ERR: &str =
    "invalid volume serial: expected an 8-digit hex volume serial (XXXXXXXX or XXXX-XXXX, optional 0x prefix)";
const COOKIE_PATH_ERR: &str = "invalid cookie path";
const CRYPTOGRAPHY_SECTION: &str = r"software\microsoft\cryptography";
const COOKIE_REL_PARTS: &[&str] = &["AppData", "Local", "Blizzard Entertainment", "ClientSdk", "cookie.bin"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthValueSource {
    Override,
    Saved,
    Prefix,
    #[default]
    Missing,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinuxAuthSummary {
    pub cookie_path: AuthValueSource,
    pub machine_guid: AuthValueSource,
    pub volume_serial: AuthValueSource,
}

/// Resolved native-Linux login arguments passed to `d2r-client`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LoginAuthArgs {
    pub cookie_path: Option<String>,
    pub machine_guid: Option<String>,
    pub volume_serial: Option<String>,
}

pub(crate) fn redacted_opt<T>(value: &Option<T>) -> Option<&'static str> {
    value.as_ref().map(|_| "<redacted>")
}

impl fmt::Debug for LoginAuthArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginAuthArgs")
            .field("cookie_path", &self.cookie_path)
            .field("machine_guid", &redacted_opt(&self.machine_guid))
            .field("volume_serial", &redacted_opt(&self.volume_serial))
            .finish()
    }
}

/// Validates a hyphenated 36-char GUID (optional outer `{...}`), preserving exact ASCII hex case.
pub fn normalize_machine_guid(input: &str) -> Result<String> {
    let trimmed = input.trim();
    let inner = if trimmed.starts_with('{') && trimmed.ends_with('}') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    let bytes = inner.as_bytes();
    let valid = bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    if !valid {
        return Err(Error::InvalidArgs(MACHINE_GUID_ERR.to_string()));
    }
    Ok(inner.to_string())
}

/// Parses an 8-digit hex volume serial (`XXXXXXXX` or `XXXX-XXXX`, optional `0x` prefix).
pub fn parse_volume_serial(input: &str) -> Result<u32> {
    let trimmed = input.trim();
    let body = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")).unwrap_or(trimmed);
    let bytes = body.as_bytes();
    let parsed = if bytes.len() == 8 && bytes.iter().all(u8::is_ascii_hexdigit) {
        u32::from_str_radix(body, 16).ok()
    } else if bytes.len() == 9
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_hexdigit)
        && bytes[5..].iter().all(u8::is_ascii_hexdigit)
    {
        let mut hex = String::with_capacity(8);
        hex.push_str(&body[..4]);
        hex.push_str(&body[5..]);
        u32::from_str_radix(&hex, 16).ok()
    } else {
        None
    };
    parsed.ok_or_else(|| Error::InvalidArgs(VOLUME_SERIAL_ERR.to_string()))
}

/// Formats a validated volume serial as 8-digit zero-padded uppercase hex.
pub fn normalize_volume_serial(input: &str) -> Result<String> {
    let serial = parse_volume_serial(input)?;
    Ok(format!("{serial:08X}"))
}

/// Validates a `cookie.bin` path token and returns its trimmed `PathBuf`.
pub fn validate_cookie_path(path: &Path) -> Result<PathBuf> {
    let err = || Error::InvalidArgs(COOKIE_PATH_ERR.to_string());
    let raw = path.to_str().ok_or_else(err)?;
    if raw.contains(['\0', '\r', '\n']) {
        return Err(err());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(err());
    }
    Ok(PathBuf::from(trimmed))
}

/// Finds the newest `cookie.bin` under `<prefix>/drive_c/users` without opening the file.
pub fn find_prefix_cookie_bin(prefix: &Path) -> Option<PathBuf> {
    let drive_c = crate::detect::find_child_ci(prefix, "drive_c")?;
    let users_dir = crate::detect::find_child_ci(&drive_c, "users")?;
    let entries = std::fs::read_dir(&users_dir).ok()?;
    let mut candidates: Vec<(Option<SystemTime>, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let user_dir = entry.path();
        if !user_dir.is_dir() {
            continue;
        }
        let Some(cookie) = resolve_rel_ci(&user_dir, COOKIE_REL_PARTS) else { continue };
        if !cookie.is_file() {
            continue;
        }
        let mtime = cookie.metadata().and_then(|m| m.modified()).ok();
        candidates.push((mtime, cookie));
    }
    candidates.sort_by(|(a_time, a_path), (b_time, b_path)| {
        Reverse(*a_time).cmp(&Reverse(*b_time)).then_with(|| a_path.cmp(b_path))
    });
    candidates.into_iter().next().map(|(_, path)| path)
}

/// Parses `MachineGuid` from Wine `system.reg` text, preserving exact ASCII hex case.
pub fn parse_system_reg_machine_guid(contents: &str) -> Option<String> {
    let text = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    let mut in_section = false;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_section = is_cryptography_section(line);
            continue;
        }
        if !in_section || !line.starts_with('"') {
            continue;
        }
        let Some((key, rest)) = parse_reg_quoted(line) else { continue };
        if !key.eq_ignore_ascii_case("MachineGuid") {
            continue;
        }
        let Some(rhs) = rest.trim_start().strip_prefix('=').map(str::trim_start) else { continue };
        let Some((val, trailing)) = parse_reg_quoted(rhs) else { continue };
        if !trailing.trim().is_empty() {
            continue;
        }
        if let Ok(guid) = normalize_machine_guid(&val) {
            return Some(guid);
        }
    }
    None
}

/// Reads `MachineGuid` from `<prefix>/system.reg` (lossily tolerating non-UTF-8 bytes in unrelated entries).
pub fn read_prefix_machine_guid(prefix: &Path) -> Option<String> {
    let path = crate::detect::find_child_ci(prefix, "system.reg")?;
    let bytes = std::fs::read(path).ok()?;
    parse_system_reg_machine_guid(&String::from_utf8_lossy(&bytes))
}

/// Parses Wine `.windows-serial` contents (1..=8 hex digits or `XXXX-XXXX`) into 8-digit uppercase hex.
pub fn parse_windows_serial(contents: &str) -> Option<String> {
    let trimmed = contents.trim();
    if trimmed.is_empty() {
        return None;
    }
    let body = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")).unwrap_or(trimmed);
    let bytes = body.as_bytes();
    let serial = if bytes.len() == 9
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_hexdigit)
        && bytes[5..].iter().all(u8::is_ascii_hexdigit)
    {
        let mut hex = String::with_capacity(8);
        hex.push_str(&body[..4]);
        hex.push_str(&body[5..]);
        u32::from_str_radix(&hex, 16).ok()?
    } else if (1..=8).contains(&bytes.len()) && bytes.iter().all(u8::is_ascii_hexdigit) {
        u32::from_str_radix(body, 16).ok()?
    } else {
        return None;
    };
    Some(format!("{serial:08X}"))
}

/// The serial Wine reports for C: when nothing sets one (`get_default_uuid` in mountmgr: the drive letter in the top byte).
#[cfg(unix)]
const WINE_DEFAULT_C_SERIAL: &str = "43000000";

/// The C: volume serial of a Wine prefix as 8-digit uppercase hex: `<prefix>/drive_c/.windows-serial`, or Wine's own
/// default when that file is absent or zero. `None` if the file is not valid, or if C: is a separate file system
/// (Wine then derives the serial from that file system's UUID).
pub fn read_prefix_volume_serial(prefix: &Path) -> Option<String> {
    let drive_c = crate::detect::find_child_ci(prefix, "drive_c")?;
    if let Some(path) = crate::detect::find_child_ci(&drive_c, ".windows-serial") {
        let bytes = std::fs::read(path).ok()?;
        let serial = parse_windows_serial(&String::from_utf8_lossy(&bytes))?;
        if serial != "00000000" {
            return Some(serial);
        }
    }
    default_prefix_volume_serial(prefix, &drive_c)
}

#[cfg(unix)]
fn default_prefix_volume_serial(prefix: &Path, drive_c: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let (root, c) = (std::fs::metadata(prefix).ok()?, std::fs::metadata(drive_c).ok()?);
    (c.is_dir() && root.dev() == c.dev()).then(|| WINE_DEFAULT_C_SERIAL.to_string())
}

#[cfg(not(unix))]
fn default_prefix_volume_serial(_prefix: &Path, _drive_c: &Path) -> Option<String> {
    None
}

/// Returns a copy of `args` with `--machine-guid` and `--volume-serial` values replaced by `<redacted>`.
pub fn redact_launch_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;
    for arg in args {
        if redact_next {
            out.push("<redacted>".to_string());
            redact_next = false;
        } else if arg == "--machine-guid" || arg == "--volume-serial" {
            out.push(arg.clone());
            redact_next = true;
        } else if arg.starts_with("--machine-guid=") {
            out.push("--machine-guid=<redacted>".to_string());
        } else if arg.starts_with("--volume-serial=") {
            out.push("--volume-serial=<redacted>".to_string());
        } else {
            out.push(arg.clone());
        }
    }
    out
}

fn resolve_rel_ci(base: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut cur = base.to_path_buf();
    for part in parts {
        cur = crate::detect::find_child_ci(&cur, part)?;
    }
    Some(cur)
}

fn is_cryptography_section(line: &str) -> bool {
    let Some(end) = line.find(']') else { return false };
    let normalized = line[1..end].trim().replace("\\\\", "\\");
    let lower = normalized.to_ascii_lowercase();
    let path = lower
        .strip_prefix("hkey_local_machine\\")
        .or_else(|| lower.strip_prefix("hklm\\"))
        .unwrap_or(&lower);
    path == CRYPTOGRAPHY_SECTION
}

fn parse_reg_quoted(input: &str) -> Option<(String, &str)> {
    let body = input.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &body[i + 1..])),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            }
            other => out.push(other),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use filetime::{set_file_mtime, FileTime};

    #[test]
    fn machine_guid_preserves_case_and_strips_single_braces() {
        let mixed = "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789";
        assert_eq!(normalize_machine_guid(mixed).unwrap(), mixed);
        assert_eq!(normalize_machine_guid(&format!("  {{{mixed}}}  ")).unwrap(), mixed);
        for bad in [
            "",
            "{}",
            "{",
            "}",
            &format!("{{{mixed}"),
            &format!("{mixed}}}"),
            &format!("{{{{{mixed}}}}}"),
            &format!("{{ {mixed} }}"),
            "a1b2c3d4-e5f6-7890-abcd-ef012345678g",
            "a1b2c3d4e5f67890abcdef0123456789",
            "a1b2c3d4-e5f6-7890-abcd-ef012345678",
            "a1b2c3d4-e5f6-7890-abcd-ef01234567890",
        ] {
            let err = normalize_machine_guid(bad).unwrap_err();
            let msg = err.to_string();
            assert!(matches!(err, Error::InvalidArgs(_)), "bad={bad:?}");
            if bad.len() > 4 {
                assert!(!msg.contains(bad));
            }
        }
    }

    #[test]
    fn volume_serial_accepts_hex_and_dashed_forms_only() {
        assert_eq!(parse_volume_serial("1a2b3c4d").unwrap(), 0x1A2B_3C4D);
        assert_eq!(normalize_volume_serial("  0x00ab-cdef ").unwrap(), "00ABCDEF");
        assert_eq!(normalize_volume_serial("0X12345678").unwrap(), "12345678");
        assert_eq!(normalize_volume_serial("0000-0000").unwrap(), "00000000");
        for bad in [
            "",
            "1234567",
            "123456789",
            "1234567890",
            "0x0x12345678",
            "+12345678",
            "-12345678",
            "123-45678",
            "1234-567",
            "1234 5678",
            "1234-567g",
        ] {
            let err = parse_volume_serial(bad).unwrap_err();
            assert!(matches!(err, Error::InvalidArgs(_)), "bad={bad:?}");
            if bad.len() > 4 {
                assert!(!err.to_string().contains(bad));
            }
        }
    }

    #[test]
    fn cookie_path_validation() {
        assert_eq!(validate_cookie_path(Path::new(" /opt/pfx/cookie.bin ")).unwrap(), PathBuf::from("/opt/pfx/cookie.bin"));
        for bad in ["", "   ", "-x", " --cookie-path", "a\0b", "a\nb", "a\rb", "/tmp/c\n"] {
            assert!(matches!(validate_cookie_path(Path::new(bad)), Err(Error::InvalidArgs(_))), "bad={bad:?}");
        }
    }

    #[test]
    fn system_reg_machine_guid_parsing() {
        let reg = "\u{feff}WINE REGISTRY Version 2\r\n\
; comment\r\n\
#arch=win64\r\n\
[Software\\\\Microsoft\\\\Cryptography] 1700000000 #time=1da\r\n\
\"MachineGuid\"=\"{AaBbCcDd-1122-3344-5566-77889900aAbB}\"\r\n\
[Software\\\\Other] 1700000001\r\n\
\"MachineGuid\"=\"11111111-1111-1111-1111-111111111111\"\r\n";
        assert_eq!(
            parse_system_reg_machine_guid(reg).as_deref(),
            Some("AaBbCcDd-1122-3344-5566-77889900aAbB")
        );

        let hklm = "[HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Cryptography]\n\"machineguid\"=\"00112233-4455-6677-8899-aabbccddeeff\"\n";
        assert_eq!(
            parse_system_reg_machine_guid(hklm).as_deref(),
            Some("00112233-4455-6677-8899-aabbccddeeff")
        );

        let hklm_short = "[HKLM\\Software\\Microsoft\\Cryptography]\n\"MachineGuid\"=\"00112233-4455-6677-8899-AABBCCDDEEFF\"\n";
        assert_eq!(
            parse_system_reg_machine_guid(hklm_short).as_deref(),
            Some("00112233-4455-6677-8899-AABBCCDDEEFF")
        );

        assert_eq!(parse_system_reg_machine_guid("[Software\\\\Other]\n\"MachineGuid\"=\"00112233-4455-6677-8899-aabbccddeeff\"\n"), None);
        assert_eq!(parse_system_reg_machine_guid("[Software\\\\Microsoft\\\\Cryptography]\n\"MachineGuid\"=\"bad\"\n"), None);
    }

    #[test]
    fn windows_serial_parsing() {
        assert_eq!(parse_windows_serial("1a2b\n").as_deref(), Some("00001A2B"));
        assert_eq!(parse_windows_serial("0\n").as_deref(), Some("00000000"));
        assert_eq!(parse_windows_serial("0xdeadbeef\r\n").as_deref(), Some("DEADBEEF"));
        assert_eq!(parse_windows_serial("1234-5678\n").as_deref(), Some("12345678"));
        assert_eq!(parse_windows_serial("0Xabcd-0001").as_deref(), Some("ABCD0001"));
        for bad in ["", "  \n", "1234\n5678", "123456789", "123-4567", "0x0x1234", "xyz"] {
            assert_eq!(parse_windows_serial(bad), None, "bad={bad:?}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn prefix_volume_serial_falls_back_to_the_wine_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_prefix_volume_serial(dir.path()), None);
        let drive_c = dir.path().join("drive_c");
        std::fs::create_dir(&drive_c).unwrap();
        assert_eq!(read_prefix_volume_serial(dir.path()).as_deref(), Some("43000000"));
        for (contents, want) in [("0\n", Some("43000000")), ("1a2b-3c4d\n", Some("1A2B3C4D")), ("xyz", None)] {
            std::fs::write(drive_c.join(".windows-serial"), contents).unwrap();
            assert_eq!(read_prefix_volume_serial(dir.path()).as_deref(), want, "{contents:?}");
        }
    }

    #[test]
    fn find_prefix_cookie_picks_newest_then_lexicographical() {
        let dir = tempfile::tempdir().unwrap();
        let make = |user: &str, secs: i64| -> PathBuf {
            let p = dir.path().join("drive_c/users").join(user).join("AppData/Local/Blizzard Entertainment/ClientSdk/cookie.bin");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"").unwrap();
            set_file_mtime(&p, FileTime::from_unix_time(secs, 0)).unwrap();
            p
        };
        let a = make("alice", 100);
        let b = make("bob", 100);
        assert_eq!(find_prefix_cookie_bin(dir.path()), Some(a.clone()));
        set_file_mtime(&b, FileTime::from_unix_time(200, 0)).unwrap();
        assert_eq!(find_prefix_cookie_bin(dir.path()), Some(b));
    }

    #[test]
    fn debug_and_arg_redaction_hide_secrets() {
        let auth = LoginAuthArgs {
            cookie_path: Some("/opt/cookie.bin".into()),
            machine_guid: Some("00112233-4455-6677-8899-aabbccddeeff".into()),
            volume_serial: Some("DEADBEEF".into()),
        };
        let dbg = format!("{auth:?}");
        assert!(dbg.contains("/opt/cookie.bin"));
        assert!(dbg.contains("<redacted>"));
        assert!(!dbg.contains("00112233-4455-6677-8899-aabbccddeeff"));
        assert!(!dbg.contains("DEADBEEF"));

        let args: Vec<String> = [
            "--d2r",
            "--cookie-path",
            "/opt/cookie.bin",
            "--machine-guid",
            "00112233-4455-6677-8899-aabbccddeeff",
            "--volume-serial",
            "DEADBEEF",
            "--machine-guid=SECRET-GUID",
            "--volume-serial=SECRET-SER",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let redacted = redact_launch_args(&args);
        assert_eq!(
            redacted,
            [
                "--d2r",
                "--cookie-path",
                "/opt/cookie.bin",
                "--machine-guid",
                "<redacted>",
                "--volume-serial",
                "<redacted>",
                "--machine-guid=<redacted>",
                "--volume-serial=<redacted>",
            ]
        );
    }

    #[test]
    fn auth_summary_serde_shape() {
        let summary = LinuxAuthSummary {
            cookie_path: AuthValueSource::Override,
            machine_guid: AuthValueSource::Saved,
            volume_serial: AuthValueSource::Prefix,
        };
        let v = serde_json::to_value(&summary).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "cookiePath": "override",
                "machineGuid": "saved",
                "volumeSerial": "prefix"
            })
        );
        assert_eq!(LinuxAuthSummary::default().cookie_path, AuthValueSource::Missing);
    }

    #[test]
    fn read_prefix_machine_guid_tolerates_non_utf8_bytes_in_other_sections() {
        let dir = tempfile::tempdir().unwrap();
        let mut raw = Vec::new();
        raw.extend_from_slice(b"WINE REGISTRY Version 2\n\n[Software\\\\Legacy]\n\"Name\"=\"caf");
        raw.extend_from_slice(&[0xe9, 0xff, 0xfe]);
        raw.extend_from_slice(
            b"\"\n\n[Software\\\\Microsoft\\\\Cryptography] 1700000000\n\"MachineGuid\"=\"a1B2c3D4-e5F6-7890-aBcD-Ef0123456789\"\n",
        );
        std::fs::write(dir.path().join("system.reg"), raw).unwrap();
        assert_eq!(
            read_prefix_machine_guid(dir.path()).as_deref(),
            Some("a1B2c3D4-e5F6-7890-aBcD-Ef0123456789")
        );
    }

    #[test]
    fn launch_command_debug_redacts_secrets() {
        let cmd = crate::types::LaunchCommand {
            program: PathBuf::from("/opt/client/d2r-client"),
            args: vec![
                "--d2r".into(),
                "--cookie-path".into(),
                "/opt/cookie.bin".into(),
                "--machine-guid".into(),
                "00112233-4455-6677-8899-aabbccddeeff".into(),
                "--volume-serial".into(),
                "DEADBEEF".into(),
            ],
            cwd: PathBuf::from("/opt/client"),
            env_set: Vec::new(),
            env_remove: Vec::new(),
        };
        let dbg = format!("{cmd:?}");
        assert!(dbg.contains("<redacted>"), "{dbg}");
        assert!(!dbg.contains("00112233-4455-6677-8899-aabbccddeeff"), "{dbg}");
        assert!(!dbg.contains("DEADBEEF"), "{dbg}");
    }
}
