use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use bnet_crypt_vm::{
    STATUS_BUSY, STATUS_DECRYPT_FAILED, STATUS_EXPIRED, STATUS_INVALID, STATUS_INVALID_SIGNATURE,
    STATUS_NO_ENTRY, STATUS_WRONG_GAME_ID,
};
use zeroize::Zeroizing;

use crate::enrollment::CookieProofInputs;
use crate::error::{Error, Result};

pub const MAX_COOKIE_BYTES: usize = 64 * 1024;
pub const MAX_IDENTITY_TOKEN_LEN: usize = 4096;
pub const MAX_IDENTITY_PROOF_LEN: usize = 8192;

#[derive(Clone, PartialEq, Eq)]
pub struct IdentityProofPayload {
    pub token: Vec<u8>,
    pub machine_hash: [u8; 20],
    pub proof: Vec<u8>,
}

impl fmt::Debug for IdentityProofPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityProofPayload")
            .field("token", &format!("<redacted {} bytes>", self.token.len()))
            .field("machine_hash", &"<redacted 20 bytes>")
            .field("proof", &format!("<redacted {} bytes>", self.proof.len()))
            .finish()
    }
}

pub trait IdentityProver: Send + Sync {
    fn prove(&self, nonce: [u8; 32], exporter: [u8; 32]) -> Result<IdentityProofPayload>;
}

#[derive(Clone)]
pub struct BnetCryptVmProver {
    cookie_bytes: Zeroizing<Vec<u8>>,
    machine_guid: Zeroizing<String>,
    volume_serial_dec: Zeroizing<String>,
}

impl fmt::Debug for BnetCryptVmProver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BnetCryptVmProver")
            .field("cookie_bytes", &format!("<redacted {} bytes>", self.cookie_bytes.len()))
            .field("machine_guid", &"<redacted>")
            .field("volume_serial_dec", &"<redacted>")
            .finish()
    }
}

pub fn validate_machine_guid(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let valid = trimmed.len() == 36
        && trimmed.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    if valid {
        Ok(trimmed.to_owned())
    } else {
        Err(Error::Enrollment(
            "invalid MachineGuid: expected a 36-character hyphenated hex GUID without braces (xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx)"
                .to_owned(),
        ))
    }
}

pub fn normalize_volume_serial_decimal(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if let Ok(serial) = launcher_core::auth::parse_volume_serial(trimmed) {
        return Ok(serial.to_string());
    }
    let is_canonical_decimal = (1..=10).contains(&trimmed.len())
        && (trimmed.len() == 1 || !trimmed.starts_with('0'))
        && trimmed.bytes().all(|b| b.is_ascii_digit());
    if is_canonical_decimal {
        if let Ok(serial) = trimmed.parse::<u32>() {
            return Ok(serial.to_string());
        }
    }
    Err(Error::Enrollment(
        "invalid volume serial: expected an 8-digit hex serial (XXXXXXXX or XXXX-XXXX, optional 0x prefix) or an unsigned 32-bit decimal integer"
            .to_owned(),
    ))
}

impl BnetCryptVmProver {
    pub fn from_inputs(inputs: &CookieProofInputs) -> Result<Self> {
        let cookie_path = resolve_cookie_path(inputs)?;
        let cookie_bytes = read_cookie_file(&cookie_path)?;
        let machine_guid = resolve_machine_guid(inputs)?;
        let volume_serial_dec = resolve_volume_serial_decimal(inputs)?;

        let vm = bnet_crypt_vm::Vm::embedded().ok_or_else(|| {
            Error::Enrollment(
                "embedded Battle.net login verifier image is missing or corrupt".to_owned(),
            )
        })?;
        let ready = vm
            .prepare_cookie(&cookie_bytes, &machine_guid, &volume_serial_dec)
            .map_err(vm_status_error)?;
        if ready.token().len() > MAX_IDENTITY_TOKEN_LEN {
            return Err(Error::Enrollment(format!(
                "identity token exceeds maximum length of {MAX_IDENTITY_TOKEN_LEN} bytes"
            )));
        }
        drop(ready);

        Ok(Self {
            cookie_bytes,
            machine_guid,
            volume_serial_dec,
        })
    }
}

impl IdentityProver for BnetCryptVmProver {
    fn prove(&self, nonce: [u8; 32], exporter: [u8; 32]) -> Result<IdentityProofPayload> {
        let vm = bnet_crypt_vm::Vm::embedded().ok_or_else(|| {
            Error::Enrollment(
                "embedded Battle.net login verifier image is missing or corrupt".to_owned(),
            )
        })?;
        let ready = vm
            .prepare_cookie(&self.cookie_bytes, &self.machine_guid, &self.volume_serial_dec)
            .map_err(vm_status_error)?;
        let token = ready.token();
        if token.len() > MAX_IDENTITY_TOKEN_LEN {
            return Err(Error::Enrollment(format!(
                "identity token exceeds maximum length of {MAX_IDENTITY_TOKEN_LEN} bytes"
            )));
        }
        let proof = ready.prove(nonce, exporter).ok_or_else(|| {
            Error::Enrollment(
                "failed to generate Battle.net identity proof (login session may have expired)"
                    .to_owned(),
            )
        })?;
        if proof.len() > MAX_IDENTITY_PROOF_LEN {
            return Err(Error::Enrollment(format!(
                "identity proof exceeds maximum length of {MAX_IDENTITY_PROOF_LEN} bytes"
            )));
        }
        Ok(IdentityProofPayload {
            token: token.to_vec(),
            machine_hash: ready.machine_hash(),
            proof: proof.to_vec(),
        })
    }
}

fn validate_explicit_cookie_path(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(Error::Enrollment("Battle.net cookie path must not be empty".to_owned()));
    }
    if let Some(raw) = path.to_str() {
        if raw.contains(['\0', '\r', '\n']) {
            return Err(Error::Enrollment(
                "Battle.net cookie path contains invalid control characters".to_owned(),
            ));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(Error::Enrollment("Battle.net cookie path must not be empty".to_owned()));
        }
        return Ok(PathBuf::from(trimmed));
    }
    Ok(path.to_path_buf())
}

#[cfg(any(windows, test))]
fn default_windows_cookie_path(local_app_data: Option<&Path>) -> Result<PathBuf> {
    let base = local_app_data
        .filter(|p| !p.as_os_str().is_empty())
        .filter(|p| p.to_str().is_none_or(|s| !s.trim().is_empty()))
        .ok_or_else(|| {
            Error::Enrollment(
                "could not resolve %LOCALAPPDATA% to locate Battle.net cookie.bin; provide an explicit cookie path"
                    .to_owned(),
            )
        })?;
    Ok(base.join("Blizzard Entertainment").join("ClientSdk").join("cookie.bin"))
}

fn resolve_cookie_path(inputs: &CookieProofInputs) -> Result<PathBuf> {
    if let Some(ref explicit) = inputs.cookie_path {
        return validate_explicit_cookie_path(explicit);
    }
    #[cfg(windows)]
    {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        default_windows_cookie_path(local_app_data.as_deref())
    }
    #[cfg(not(windows))]
    {
        let Some(ref prefix) = inputs.wine_prefix else {
            return Err(Error::Enrollment(
                "Battle.net cookie.bin path is required on non-Windows hosts; specify a cookie path or Wine prefix"
                    .to_owned(),
            ));
        };
        launcher_core::auth::find_prefix_cookie_bin(prefix).ok_or_else(|| {
            Error::Enrollment(format!(
                "could not find Battle.net cookie.bin inside Wine prefix `{}`; specify an explicit cookie path or launch Battle.net in the prefix",
                prefix.display()
            ))
        })
    }
}

fn read_cookie_file(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let meta = fs::metadata(path).map_err(|err| {
        Error::Enrollment(format!(
            "could not access Battle.net cookie file `{}`: {err}",
            path.display()
        ))
    })?;
    if !meta.is_file() {
        return Err(Error::Enrollment(format!(
            "Battle.net cookie path `{}` is not a regular file",
            path.display()
        )));
    }
    if meta.len() == 0 {
        return Err(Error::Enrollment(format!(
            "Battle.net cookie file `{}` is empty",
            path.display()
        )));
    }
    if meta.len() > MAX_COOKIE_BYTES as u64 {
        return Err(Error::Enrollment(format!(
            "Battle.net cookie file `{}` exceeds maximum size of {MAX_COOKIE_BYTES} bytes",
            path.display()
        )));
    }
    let file = fs::File::open(path).map_err(|err| {
        Error::Enrollment(format!(
            "failed to open Battle.net cookie file `{}`: {err}",
            path.display()
        ))
    })?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(meta.len().min(MAX_COOKIE_BYTES as u64) as usize));
    file.take((MAX_COOKIE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|err| {
            Error::Enrollment(format!(
                "failed to read Battle.net cookie file `{}`: {err}",
                path.display()
            ))
        })?;
    if bytes.is_empty() {
        return Err(Error::Enrollment(format!(
            "Battle.net cookie file `{}` is empty",
            path.display()
        )));
    }
    if bytes.len() > MAX_COOKIE_BYTES {
        return Err(Error::Enrollment(format!(
            "Battle.net cookie file `{}` exceeds maximum size of {MAX_COOKIE_BYTES} bytes",
            path.display()
        )));
    }
    Ok(bytes)
}

fn resolve_machine_guid(inputs: &CookieProofInputs) -> Result<Zeroizing<String>> {
    if let Some(ref explicit) = inputs.machine_guid {
        return validate_machine_guid(explicit).map(Zeroizing::new);
    }
    #[cfg(windows)]
    {
        let guid = win::read_machine_guid().ok_or_else(|| {
            Error::Enrollment(
                "could not read MachineGuid from HKLM\\SOFTWARE\\Microsoft\\Cryptography; supply a MachineGuid override"
                    .to_owned(),
            )
        })?;
        validate_machine_guid(&guid).map(Zeroizing::new)
    }
    #[cfg(not(windows))]
    {
        let Some(ref prefix) = inputs.wine_prefix else {
            return Err(Error::Enrollment(
                "MachineGuid is required on non-Windows hosts; supply a MachineGuid override or Wine prefix"
                    .to_owned(),
            ));
        };
        let guid = launcher_core::auth::read_prefix_machine_guid(prefix)
            .map(Zeroizing::new)
            .ok_or_else(|| {
                Error::Enrollment(format!(
                    "could not read MachineGuid from Wine prefix `{}` (system.reg); supply a MachineGuid override",
                    prefix.display()
                ))
            })?;
        validate_machine_guid(&guid).map(Zeroizing::new)
    }
}

#[cfg(any(windows, test))]
fn windows_drive_root(path: &Path) -> Option<String> {
    let raw = path.to_str()?;
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/')
    {
        let letter = (bytes[0] as char).to_ascii_uppercase();
        return Some(format!("{letter}:\\"));
    }
    None
}

#[cfg(any(windows, test))]
fn resolve_windows_volume_root(d2r_dir: Option<&Path>, system_drive: Option<&str>) -> String {
    if let Some(root) = d2r_dir.and_then(windows_drive_root) {
        return root;
    }
    if let Some(root) = system_drive.and_then(|sys| windows_drive_root(Path::new(sys.trim()))) {
        return root;
    }
    "C:\\".to_owned()
}

fn resolve_volume_serial_decimal(inputs: &CookieProofInputs) -> Result<Zeroizing<String>> {
    if let Some(ref explicit) = inputs.volume_serial {
        return normalize_volume_serial_decimal(explicit).map(Zeroizing::new);
    }
    #[cfg(windows)]
    {
        let sys_drive = std::env::var("SystemDrive").ok();
        let root = resolve_windows_volume_root(inputs.d2r_dir.as_deref(), sys_drive.as_deref());
        let serial = win::read_volume_serial(&root).ok_or_else(|| {
            Error::Enrollment(format!(
                "could not read Windows volume serial for drive root `{root}`; supply a volume serial override"
            ))
        })?;
        Ok(Zeroizing::new(serial.to_string()))
    }
    #[cfg(not(windows))]
    {
        let Some(ref prefix) = inputs.wine_prefix else {
            return Err(Error::Enrollment(
                "volume serial is required on non-Windows hosts; supply a volume serial override or Wine prefix"
                    .to_owned(),
            ));
        };
        let raw = launcher_core::auth::read_prefix_volume_serial(prefix)
            .map(Zeroizing::new)
            .ok_or_else(|| {
                Error::Enrollment(format!(
                    "could not read volume serial from Wine prefix `{}` (drive_c/.windows-serial); supply a volume serial override",
                    prefix.display()
                ))
            })?;
        normalize_volume_serial_decimal(&raw).map(Zeroizing::new)
    }
}

fn vm_status_error(code: u32) -> Error {
    let msg = match code {
        STATUS_EXPIRED => {
            "Battle.net login cookie has expired; launch Diablo II: Resurrected once through Battle.net to refresh your cookie"
                .to_owned()
        }
        STATUS_NO_ENTRY => {
            "Battle.net login cookie contains no Diablo II: Resurrected session; launch Diablo II: Resurrected once through Battle.net and sign in"
                .to_owned()
        }
        STATUS_INVALID_SIGNATURE => {
            "Battle.net login cookie does not have a valid Blizzard signature".to_owned()
        }
        STATUS_WRONG_GAME_ID => {
            "Battle.net login cookie is for a different Battle.net game, not Diablo II: Resurrected"
                .to_owned()
        }
        STATUS_DECRYPT_FAILED => {
            "Battle.net login cookie could not be unlocked for this machine and drive; check that MachineGuid and volume serial match the install that created cookie.bin"
                .to_owned()
        }
        STATUS_INVALID => {
            "Battle.net login cookie or device inputs could not be validated".to_owned()
        }
        STATUS_BUSY => "Battle.net login verifier is busy; please retry".to_owned(),
        other => format!("Battle.net login cookie verification failed (status code {other})"),
    };
    Error::Enrollment(msg)
}

#[cfg(windows)]
mod win {
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        KEY_WOW64_64KEY, REG_SZ,
    };
    use zeroize::Zeroizing;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub(super) fn read_machine_guid() -> Option<Zeroizing<String>> {
        let subkey_w = wide(r"SOFTWARE\Microsoft\Cryptography");
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: `subkey_w` is NUL-terminated and `hkey` receives the opened handle on ERROR_SUCCESS.
        let open_status = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey_w.as_ptr(),
                0,
                KEY_READ | KEY_WOW64_64KEY,
                &mut hkey,
            )
        };
        if open_status != ERROR_SUCCESS {
            return None;
        }
        let value_w = wide("MachineGuid");
        let mut val_type: u32 = 0;
        let mut buf = Zeroizing::new(vec![0u16; 128]);
        let mut bytes = (buf.len() * std::mem::size_of::<u16>()) as u32;
        // SAFETY: `hkey` is a valid opened key, `value_w` is NUL-terminated, and `buf` holds `bytes` bytes.
        let query_status = unsafe {
            RegQueryValueExW(
                hkey,
                value_w.as_ptr(),
                std::ptr::null(),
                &mut val_type,
                buf.as_mut_ptr().cast::<u8>(),
                &mut bytes,
            )
        };
        // SAFETY: `hkey` was opened by `RegOpenKeyExW` above and is closed exactly once.
        unsafe {
            RegCloseKey(hkey);
        }
        if query_status != ERROR_SUCCESS || val_type != REG_SZ {
            return None;
        }
        let len = (bytes as usize / std::mem::size_of::<u16>()).min(buf.len());
        let text = &buf[..len];
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        Some(Zeroizing::new(
            OsString::from_wide(&text[..end]).to_string_lossy().into_owned(),
        ))
    }

    pub(super) fn read_volume_serial(root: &str) -> Option<u32> {
        let root_w = wide(root);
        let mut serial: u32 = 0;
        // SAFETY: `root_w` is NUL-terminated; all optional output buffers are null with zero size.
        let ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut serial,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        (ok != 0).then_some(serial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_GUID_LOWER: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const SAMPLE_GUID_UPPER: &str = "01234567-89AB-CDEF-0123-456789ABCDEF";
    const SAMPLE_GUID_MIXED: &str = "a1B2c3D4-e5F6-7890-aBcD-Ef0123456789";

    #[test]
    fn validate_machine_guid_accepts_valid_and_preserves_case() {
        assert_eq!(validate_machine_guid(SAMPLE_GUID_LOWER).unwrap(), SAMPLE_GUID_LOWER);
        assert_eq!(validate_machine_guid(SAMPLE_GUID_UPPER).unwrap(), SAMPLE_GUID_UPPER);
        assert_eq!(
            validate_machine_guid(&format!("  {SAMPLE_GUID_MIXED}\r\n")).unwrap(),
            SAMPLE_GUID_MIXED
        );
    }

    #[test]
    fn validate_machine_guid_rejects_malformed_without_leaking_input() {
        let braced = format!("{{{SAMPLE_GUID_LOWER}}}");
        for bad in [
            "",
            "   ",
            braced.as_str(),
            "01234567-89ab-cdef-0123-456789abcde",
            "01234567-89ab-cdef-0123-456789abcdef0",
            "01234567-89ab-cdef-0123-456789abcdeg",
            "0123456789abcdef0123456789abcdef",
            "0123456-789ab-cdef-0123-456789abcdef",
            "01234567-89ab-cdef-01234-56789abcdef",
            "01234567_89ab_cdef_0123_456789abcdef",
        ] {
            let err = validate_machine_guid(bad).unwrap_err();
            let msg = err.to_string();
            assert!(matches!(err, Error::Enrollment(_)), "bad={bad:?}");
            if bad.trim().len() > 4 {
                assert!(!msg.contains(bad.trim()), "error leaked bad guid: {msg}");
            }
        }
    }

    #[test]
    fn normalize_volume_serial_decimal_handles_hex_and_decimal_forms() {
        assert_eq!(normalize_volume_serial_decimal("1A2B-3C4D").unwrap(), "439041101");
        assert_eq!(normalize_volume_serial_decimal("1a2b-3c4d").unwrap(), "439041101");
        assert_eq!(normalize_volume_serial_decimal("0x1A2B3C4D").unwrap(), "439041101");
        assert_eq!(normalize_volume_serial_decimal("0X1a2b-3c4d").unwrap(), "439041101");
        assert_eq!(normalize_volume_serial_decimal("  1A2B3C4D \n").unwrap(), "439041101");
        assert_eq!(normalize_volume_serial_decimal("439041101").unwrap(), "439041101");
        assert_eq!(normalize_volume_serial_decimal("2586757432").unwrap(), "2586757432");
        assert_eq!(normalize_volume_serial_decimal("9A2EC938").unwrap(), "2586757432");
        assert_eq!(normalize_volume_serial_decimal("00000000").unwrap(), "0");
        assert_eq!(normalize_volume_serial_decimal("0").unwrap(), "0");
        assert_eq!(normalize_volume_serial_decimal("FFFFFFFF").unwrap(), "4294967295");
        assert_eq!(normalize_volume_serial_decimal("4294967295").unwrap(), "4294967295");
        assert_eq!(normalize_volume_serial_decimal("12345678").unwrap(), "305419896");
        assert_eq!(normalize_volume_serial_decimal("42").unwrap(), "42");
    }

    #[test]
    fn normalize_volume_serial_decimal_rejects_invalid_without_leaking_input() {
        for bad in [
            "",
            "   ",
            "0x",
            "0x1234",
            "0x123456789",
            "1A2B-3C4",
            "1A2-B3C4D",
            "1A2B3C4G",
            "4294967296",
            "99999999999",
            "-1",
            "+439041101",
            "01234",
            "not-a-serial",
        ] {
            let err = normalize_volume_serial_decimal(bad).unwrap_err();
            let msg = err.to_string();
            assert!(matches!(err, Error::Enrollment(_)), "bad={bad:?}");
            if bad.trim().len() > 4 {
                assert!(!msg.contains(bad.trim()), "error leaked bad serial: {msg}");
            }
        }
    }

    #[test]
    fn cookie_file_size_cap_and_empty_checks() {
        let dir = tempfile::tempdir().unwrap();

        let empty_path = dir.path().join("empty.bin");
        fs::write(&empty_path, b"").unwrap();
        let err = read_cookie_file(&empty_path).unwrap_err();
        assert!(err.to_string().contains("empty"), "{err}");

        let exact_path = dir.path().join("exact.bin");
        fs::write(&exact_path, vec![0xAB; MAX_COOKIE_BYTES]).unwrap();
        let ok = read_cookie_file(&exact_path).unwrap();
        assert_eq!(ok.len(), MAX_COOKIE_BYTES);

        let oversize_path = dir.path().join("oversize.bin");
        fs::write(&oversize_path, vec![0xAB; MAX_COOKIE_BYTES + 1]).unwrap();
        let err = read_cookie_file(&oversize_path).unwrap_err();
        assert!(err.to_string().contains("exceeds maximum size"), "{err}");

        let err = read_cookie_file(dir.path()).unwrap_err();
        assert!(err.to_string().contains("not a regular file"), "{err}");

        let missing_path = dir.path().join("does-not-exist.bin");
        let err = read_cookie_file(&missing_path).unwrap_err();
        assert!(err.to_string().contains("could not access"), "{err}");
    }

    #[test]
    fn missing_inputs_return_friendly_errors_without_leaking_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let cookie_path = dir.path().join("cookie.bin");
        fs::write(&cookie_path, b"synthetic-cookie-bytes").unwrap();

        #[cfg(not(windows))]
        {
            let err = BnetCryptVmProver::from_inputs(&CookieProofInputs::default()).unwrap_err();
            assert!(err.to_string().contains("cookie.bin"), "{err}");

            let empty_prefix = dir.path().join("prefix-empty");
            fs::create_dir_all(&empty_prefix).unwrap();
            let err = BnetCryptVmProver::from_inputs(&CookieProofInputs {
                wine_prefix: Some(empty_prefix),
                ..CookieProofInputs::default()
            })
            .unwrap_err();
            assert!(err.to_string().contains("Wine prefix"), "{err}");
        }

        let err = BnetCryptVmProver::from_inputs(&CookieProofInputs {
            cookie_path: Some(cookie_path.clone()),
            machine_guid: Some("bad-secret-guid-12345".to_owned()),
            volume_serial: Some("DEADBEEF".to_owned()),
            ..CookieProofInputs::default()
        })
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("MachineGuid"), "{msg}");
        assert!(!msg.contains("bad-secret-guid-12345"), "{msg}");
        assert!(!msg.contains("DEADBEEF"), "{msg}");

        let err = BnetCryptVmProver::from_inputs(&CookieProofInputs {
            cookie_path: Some(cookie_path.clone()),
            machine_guid: Some(SAMPLE_GUID_LOWER.to_owned()),
            volume_serial: Some("bad-secret-serial-99999".to_owned()),
            ..CookieProofInputs::default()
        })
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("volume serial"), "{msg}");
        assert!(!msg.contains(SAMPLE_GUID_LOWER), "{msg}");
        assert!(!msg.contains("bad-secret-serial-99999"), "{msg}");

        #[cfg(not(windows))]
        {
            let err = BnetCryptVmProver::from_inputs(&CookieProofInputs {
                cookie_path: Some(cookie_path.clone()),
                machine_guid: None,
                volume_serial: Some("1A2B-3C4D".to_owned()),
                ..CookieProofInputs::default()
            })
            .unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("MachineGuid"), "{msg}");
            assert!(!msg.contains("1A2B-3C4D"), "{msg}");

            let err = BnetCryptVmProver::from_inputs(&CookieProofInputs {
                cookie_path: Some(cookie_path),
                machine_guid: Some(SAMPLE_GUID_LOWER.to_owned()),
                volume_serial: None,
                ..CookieProofInputs::default()
            })
            .unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("volume serial"), "{msg}");
            assert!(!msg.contains(SAMPLE_GUID_LOWER), "{msg}");
        }
    }

    #[test]
    fn debug_output_redacts_payload_and_prover_secrets() {
        let payload = IdentityProofPayload {
            token: b"secret-token-bytes".to_vec(),
            machine_hash: [0x5A; 20],
            proof: b"secret-proof-bytes".to_vec(),
        };
        let payload_dbg = format!("{payload:?}");
        assert!(payload_dbg.contains("<redacted 18 bytes>"), "{payload_dbg}");
        assert!(payload_dbg.contains("<redacted 20 bytes>"), "{payload_dbg}");
        assert!(!payload_dbg.contains("secret-token"), "{payload_dbg}");
        assert!(!payload_dbg.contains("secret-proof"), "{payload_dbg}");
        assert!(!payload_dbg.contains("90, 90"), "{payload_dbg}");

        let prover = BnetCryptVmProver {
            cookie_bytes: Zeroizing::new(b"secret-cookie-contents".to_vec()),
            machine_guid: Zeroizing::new(SAMPLE_GUID_LOWER.to_owned()),
            volume_serial_dec: Zeroizing::new("439041101".to_owned()),
        };
        let prover_dbg = format!("{prover:?}");
        assert!(prover_dbg.contains("<redacted 22 bytes>"), "{prover_dbg}");
        assert!(prover_dbg.contains("<redacted>"), "{prover_dbg}");
        assert!(!prover_dbg.contains("secret-cookie"), "{prover_dbg}");
        assert!(!prover_dbg.contains(SAMPLE_GUID_LOWER), "{prover_dbg}");
        assert!(!prover_dbg.contains("439041101"), "{prover_dbg}");
    }

    #[test]
    fn from_inputs_runs_embedded_vm_and_rejects_invalid_cookie_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let cookie_path = dir.path().join("bad-cookie.bin");
        let randomish: Vec<u8> = (0u8..=255).cycle().take(512).collect();
        fs::write(&cookie_path, &randomish).unwrap();

        for serial in ["1A2B-3C4D", "0x1A2B3C4D", "1A2B3C4D", "439041101"] {
            let err = BnetCryptVmProver::from_inputs(&CookieProofInputs {
                cookie_path: Some(cookie_path.clone()),
                machine_guid: Some(SAMPLE_GUID_LOWER.to_owned()),
                volume_serial: Some(serial.to_owned()),
                ..CookieProofInputs::default()
            })
            .unwrap_err();
            let msg = err.to_string();
            assert!(matches!(err, Error::Enrollment(_)), "{msg}");
            assert!(msg.contains("Battle.net login cookie"), "unexpected error: {msg}");
            assert!(!msg.contains(SAMPLE_GUID_LOWER), "leaked guid: {msg}");
            assert!(!msg.contains(serial), "leaked serial: {msg}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn wine_prefix_resolution_reaches_embedded_vm() {
        let dir = tempfile::tempdir().unwrap();
        let cookie_path = dir
            .path()
            .join("drive_c/users/tester/AppData/Local/Blizzard Entertainment/ClientSdk/cookie.bin");
        fs::create_dir_all(cookie_path.parent().unwrap()).unwrap();
        fs::write(&cookie_path, vec![0x42u8; 256]).unwrap();
        fs::write(
            dir.path().join("system.reg"),
            format!(
                "WINE REGISTRY Version 2\n\n[Software\\\\Microsoft\\\\Cryptography] 1700000000\n\"MachineGuid\"=\"{SAMPLE_GUID_MIXED}\"\n"
            ),
        )
        .unwrap();
        fs::write(dir.path().join("drive_c/.windows-serial"), "1a2b-3c4d\n").unwrap();

        let err = BnetCryptVmProver::from_inputs(&CookieProofInputs {
            wine_prefix: Some(dir.path().to_path_buf()),
            ..CookieProofInputs::default()
        })
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Battle.net login cookie"), "expected VM rejection, got: {msg}");
        assert!(!msg.contains(SAMPLE_GUID_MIXED), "leaked guid: {msg}");
        assert!(!msg.contains("439041101"), "leaked serial: {msg}");
    }

    #[test]
    fn windows_path_and_volume_root_helpers() {
        let base = PathBuf::from(r"C:\AppData\Local");
        assert_eq!(
            default_windows_cookie_path(Some(&base)).unwrap(),
            base.join("Blizzard Entertainment").join("ClientSdk").join("cookie.bin")
        );
        assert!(default_windows_cookie_path(None).is_err());
        assert!(default_windows_cookie_path(Some(Path::new("   "))).is_err());

        assert_eq!(
            windows_drive_root(Path::new(r"d:\Games\Diablo II Resurrected")).as_deref(),
            Some("D:\\")
        );
        assert_eq!(windows_drive_root(Path::new("e:/Games/D2R")).as_deref(), Some("E:\\"));
        assert_eq!(windows_drive_root(Path::new(r"\\?\f:\D2R")).as_deref(), Some("F:\\"));
        assert_eq!(windows_drive_root(Path::new("c:")).as_deref(), Some("C:\\"));
        assert_eq!(windows_drive_root(Path::new(r"\\server\share\D2R")), None);
        assert_eq!(windows_drive_root(Path::new("relative/path")), None);

        assert_eq!(
            resolve_windows_volume_root(Some(Path::new(r"D:\Games\D2R")), Some("C:")),
            "D:\\"
        );
        assert_eq!(resolve_windows_volume_root(None, Some("E:")), "E:\\");
        assert_eq!(resolve_windows_volume_root(None, None), "C:\\");
    }

    #[test]
    fn vm_status_error_maps_all_codes() {
        assert!(vm_status_error(STATUS_EXPIRED).to_string().contains("expired"));
        assert!(vm_status_error(STATUS_NO_ENTRY).to_string().contains("no Diablo II: Resurrected"));
        assert!(vm_status_error(STATUS_INVALID_SIGNATURE).to_string().contains("signature"));
        assert!(vm_status_error(STATUS_WRONG_GAME_ID).to_string().contains("different Battle.net game"));
        assert!(vm_status_error(STATUS_DECRYPT_FAILED).to_string().contains("unlocked"));
        assert!(vm_status_error(STATUS_INVALID).to_string().contains("validated"));
        assert!(vm_status_error(STATUS_BUSY).to_string().contains("busy"));
        assert!(vm_status_error(99).to_string().contains("99"));
    }
}
