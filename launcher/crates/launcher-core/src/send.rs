//! Sending a crash report to the brand's upload address, and taking it back.

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::confine::Dir;
use crate::datadir;
use crate::error::{Error, Result};
use crate::events::Cancel;
use crate::http::Http;
use crate::report::MAX_REPORT_BYTES;

/// Reports are deleted on the server after this time, and so is what the launcher remembers about them.
pub const KEPT_DAYS: u64 = 30;
const KEPT: Duration = Duration::from_secs(KEPT_DAYS * 86_400);
const NOTE_SUFFIX: &str = ".sent.json";
const MAX_NOTE_BYTES: u64 = 4096;

/// A report the server has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentReport {
    pub path: PathBuf,
    pub code: String,
    pub at: SystemTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    Done,
    /// The server has accepted it and finishes it on its own.
    Soon,
    /// The server no longer had the report.
    Unknown,
}

/// `<report>.sent.json`: the delete key, written before the first try, and the server's code.
#[derive(Serialize, Deserialize)]
struct Note {
    key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    /// Seconds since 1970: the first try, then when the server took it.
    at: u64,
}

#[derive(Deserialize)]
struct Answer {
    code: String,
}

/// Uploads the report as it is on disk. A second try sends the same key, so the server answers with the same code.
pub fn send(
    http: &Http,
    upload: &str,
    data_dir: &Path,
    report: &Path,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<SentReport> {
    let logs = open_logs(data_dir)?;
    let (zip_name, note_name) = names(&logs, report)?;
    let mut bytes = Vec::new();
    logs.open_read(&zip_name)?.take(MAX_REPORT_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_REPORT_BYTES {
        return Err(Error::Refused("the report is too large to send".to_string()));
    }
    let mut note = match read_note(&logs, &note_name) {
        Some(note) => note,
        None => Note { key: new_key()?, code: None, at: now() },
    };
    write_note(&logs, &note_name, &note)?;
    let (status, body) = http.upload(upload, &note.key, bytes, cancel, progress)?;
    if !matches!(status, 200 | 201) {
        return Err(refused(status, upload));
    }
    let code = serde_json::from_slice::<Answer>(&body).ok().map(|a| a.code).filter(|c| is_code(c));
    let Some(code) = code else { return Err(refused(status, upload)) };
    note.code = Some(code.clone());
    note.at = now();
    write_note(&logs, &note_name, &note)?;
    Ok(SentReport { path: logs.path().join(zip_name), code, at: time(note.at) })
}

/// Asks the server to delete a sent report and forgets its code; the zip on this PC stays.
pub fn delete(http: &Http, upload: &str, data_dir: &Path, report: &Path) -> Result<Deleted> {
    let logs = open_logs(data_dir)?;
    let (_, note_name) = names(&logs, report)?;
    let note = read_note(&logs, &note_name);
    let Some((key, code)) = note.and_then(|n| Some((n.key, n.code?))) else {
        return Err(Error::Refused("this report was not sent".to_string()));
    };
    let deleted = match http.delete(&format!("{upload}{code}"), &key)? {
        200 => Deleted::Done,
        202 => Deleted::Soon,
        404 => Deleted::Unknown,
        status => return Err(refused(status, upload)),
    };
    logs.remove_file(&note_name)?;
    Ok(deleted)
}

/// The reports the server still has, newest first. Notes older than [`KEPT_DAYS`] are removed.
pub fn sent_reports(data_dir: &Path) -> Result<Vec<SentReport>> {
    let Some(logs) = Dir::open_existing_root(data_dir)?.map(|d| d.descend("logs", false)).transpose()?.flatten() else {
        return Ok(Vec::new());
    };
    let mut sent = Vec::new();
    for entry in fs::read_dir(logs.path())? {
        let name = entry?.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_suffix(NOTE_SUFFIX) else { continue };
        let Some(note) = read_note(&logs, name) else { continue };
        if time(note.at) + KEPT <= SystemTime::now() {
            logs.remove_file(name)?;
        } else if let Some(code) = note.code {
            sent.push(SentReport { path: logs.path().join(format!("{stem}.zip")), code, at: time(note.at) });
        }
    }
    sent.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.path.cmp(&a.path)));
    Ok(sent)
}

/// One short reason for the player why sending or deleting did not work.
pub fn problem_text(error: &Error) -> String {
    let text = match error {
        Error::Http { status: 0, .. } => "The server could not be reached. Check your internet connection.",
        Error::Http { status: 429, .. } => "Too many reports were sent just now. Try again later.",
        Error::Http { status: 507, .. } => "The server has no room for more reports at the moment. Try again later.",
        Error::Http { status: 408, .. } => "The upload took too long.",
        Error::Http { status: 400..=499, .. } => "The server did not accept this report.",
        Error::Http { .. } => "The server has a problem at the moment. Try again later.",
        other => return other.to_string(),
    };
    text.to_string()
}

fn open_logs(data_dir: &Path) -> Result<Dir> {
    Dir::open_root(data_dir)?.ensure("logs")
}

/// The file names of the zip and its note; only a zip directly in the logs folder is a report.
fn names(logs: &Dir, report: &Path) -> Result<(String, String)> {
    let walks_up = report.components().any(|c| c == Component::ParentDir);
    let folder = report.parent().and_then(|p| p.canonicalize().ok());
    let inside = !walks_up && folder.as_deref() == Some(logs.path());
    let name = report.file_name().and_then(|n| n.to_str()).filter(|_| inside);
    match name.and_then(|name| Some((name, name.strip_suffix(".zip")?))) {
        Some((name, stem)) => Ok((name.to_string(), format!("{stem}{NOTE_SUFFIX}"))),
        None => Err(Error::Refused(format!("{} is not a report", report.display()))),
    }
}

/// `None` when there is no note or it is damaged: then the report counts as never sent.
fn read_note(logs: &Dir, name: &str) -> Option<Note> {
    let mut bytes = Vec::new();
    logs.open_read(name).ok()?.take(MAX_NOTE_BYTES).read_to_end(&mut bytes).ok()?;
    let note: Note = serde_json::from_slice(&bytes).ok()?;
    (is_key(&note.key) && note.code.as_deref().is_none_or(is_code)).then_some(note)
}

fn write_note(logs: &Dir, name: &str, note: &Note) -> Result<()> {
    logs.write_atomic_private(name, &serde_json::to_vec(note)?)
}

fn is_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_code(code: &str) -> bool {
    (4..=32).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

fn refused(status: u16, url: &str) -> Error {
    Error::Http { status, url: url.to_string(), message: "unexpected answer".to_string() }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn time(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs.min(u64::from(u32::MAX)))
}

/// 128 random bits of the operating system.
fn new_key() -> Result<String> {
    let mut key = [0u8; 16];
    random(&mut key)?;
    Ok(hex::encode(key))
}

#[cfg(unix)]
fn random(out: &mut [u8]) -> Result<()> {
    Ok(fs::File::open("/dev/urandom")?.read_exact(out)?)
}

#[cfg(windows)]
fn random(out: &mut [u8]) -> Result<()> {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

    // SAFETY: `out` is valid for writes of its length, and no algorithm handle is needed with this flag.
    let status = unsafe {
        BCryptGenRandom(std::ptr::null_mut(), out.as_mut_ptr(), out.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
    };
    if status == 0 {
        Ok(())
    } else {
        Err(Error::Unsupported(format!("no random numbers from Windows (0x{status:08X})")))
    }
}

/// The day a report sent at `at` is deleted, `YYYY-MM-DD`.
pub fn deleted_on(at: SystemTime) -> String {
    let stamp = datadir::format_stamp(at + KEPT);
    format!("{}-{}-{}", &stamp[..4], &stamp[4..6], &stamp[6..8])
}
