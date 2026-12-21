//! Portable D2R detection helpers shared by both platforms (spec 8): folder validation, `.build.info`, sign-in info.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::types::{D2rBuildInfo, D2rInstall, SignInInfo, SignInVerdict};

const DAY_SECS: i64 = 86_400;
/// The longest time since the last Battle.net sign-in for D2R (retail's offline sign-in interval).
pub const SIGN_IN_MAX_AGE_SECS: i64 = 30 * DAY_SECS;
/// A sign-in time this far ahead of the local clock still counts (clock drift).
pub const SIGN_IN_CLOCK_SLACK_SECS: i64 = DAY_SECS;
/// The Battle.net launch options section of D2R (product code `OSI`) in a Wine `user.reg`.
pub const WINE_OSI_SECTION: &str = r"Software\Blizzard Entertainment\Battle.net\Launch Options\OSI";
/// The sign-in time value inside that section.
pub const ACCOUNT_TS_VALUE: &str = "ACCOUNT_TS";

const CLASSIC_EXES: &[&str] = &["Diablo II.exe", "Game.exe"];
const CLASSIC_DATA: &[&str] = &["d2data.mpq", "d2char.mpq", "d2sfx.mpq"];

// ------------------------------------------------------------------ folder validation

/// `dir/name` or, when only the case differs (Linux filesystems), the existing sibling with that name.
pub(crate) fn find_child_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.symlink_metadata().is_ok() {
        return Some(exact);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

fn has_file(dir: &Path, name: &str) -> bool {
    find_child_ci(dir, name).is_some_and(|p| p.is_file())
}

fn has_dir(dir: &Path, name: &str) -> bool {
    find_child_ci(dir, name).is_some_and(|p| p.is_dir())
}

fn looks_classic(dir: &Path) -> bool {
    CLASSIC_EXES.iter().any(|n| has_file(dir, n)) && CLASSIC_DATA.iter().any(|n| has_file(dir, n))
}

/// Accepts a folder holding `D2R.exe` and `Data/`; `.build.info` is read opportunistically and never required.
///
/// Refuses a classic Diablo II folder. Use [`validate_d2r_dir_for_brand`] to also refuse the brand's protected paths.
pub fn validate_d2r_dir(dir: &Path) -> Result<Option<D2rBuildInfo>> {
    if !dir.is_dir() {
        return Err(Error::Refused(format!("{} is not a folder", dir.display())));
    }
    let (exe, data) = (has_file(dir, "D2R.exe"), has_dir(dir, "Data"));
    if exe && data {
        return Ok(read_build_info(dir));
    }
    if !exe && looks_classic(dir) {
        return Err(Error::Refused(format!(
            "{} is a classic Diablo II folder, not Diablo II: Resurrected",
            dir.display()
        )));
    }
    let missing: Vec<&str> = [(exe, "D2R.exe"), (data, "Data/")].iter().filter(|(ok, _)| !ok).map(|(_, n)| *n).collect();
    Err(Error::Refused(format!(
        "{} is not a Diablo II: Resurrected folder (missing {})",
        dir.display(),
        missing.join(", ")
    )))
}

/// [`validate_d2r_dir`] that first refuses a folder the brand protects (see [`is_protected_d2r_dir`]).
pub fn validate_d2r_dir_for_brand(dir: &Path, brand: &Brand) -> Result<Option<D2rBuildInfo>> {
    if is_protected_d2r_dir(dir, brand) {
        return Err(Error::Refused(format!("{} is a protected folder", dir.display())));
    }
    validate_d2r_dir(dir)
}

/// Lower-case, `/`-separated, no trailing `/`, no `\\?\` prefix.
fn norm_path_text(s: &str) -> String {
    let mut t = s.replace('\\', "/").to_lowercase();
    if let Some(rest) = t.strip_prefix("//?/") {
        t = rest.to_string();
    }
    t.trim_end_matches('/').to_string()
}

/// Normalised texts of `dir` as given (dot segments resolved) and of the target it resolves to.
fn path_texts(dir: &Path) -> Vec<String> {
    let mut texts = vec![norm_path_text(&lexical_normalize(dir).to_string_lossy())];
    if let Ok(real) = dir.canonicalize() {
        texts.push(norm_path_text(&real.to_string_lossy()));
    }
    texts
}

/// True for an entry that names more than one folder level, a root or an environment variable.
fn is_path_entry(entry: &str) -> bool {
    entry.contains(['/', '\\', '%'])
}

/// Normalised forms of a protected entry: the literal text and, for a leading `%VAR%`, its expansion when `VAR` is set.
fn entry_forms(entry: &str) -> Vec<String> {
    let mut forms = vec![norm_path_text(entry)];
    let trimmed = entry.trim();
    if let Some((var, rest)) = trimmed.strip_prefix('%').and_then(|r| r.split_once('%')) {
        if let Some(value) = std::env::var(var).ok().filter(|v| !v.trim().is_empty()) {
            let base = value.trim().trim_end_matches(['\\', '/']);
            let tail = rest.trim_start_matches(['\\', '/']);
            let joined = if tail.is_empty() { base.to_string() } else { format!("{base}/{tail}") };
            forms.push(norm_path_text(&joined));
        }
    }
    forms.retain(|f| !f.is_empty());
    forms
}

/// True when the whole-component run `entry` (normalised) occurs anywhere in one of `texts`.
fn run_matches(texts: &[String], entry: &str) -> bool {
    let needle = format!("/{}/", entry.trim_start_matches('/'));
    texts.iter().any(|t| format!("/{}/", t.trim_start_matches('/')).contains(&needle))
}

/// True when `dir`, or the target it resolves to, is or lies inside one of `brand.protectedPaths` (case-insensitive).
///
/// An entry matches as a run of whole path components anywhere in the path, so both absolute folders and bare names work.
pub fn is_protected(dir: &Path, brand: &Brand) -> bool {
    let texts = path_texts(dir);
    brand.protected_paths.iter().flat_map(|p| entry_forms(p)).any(|p| run_matches(&texts, &p))
}

/// Like [`is_protected`], but a bare single-folder-name entry only counts when it is the folder's own name.
///
/// Entries with a separator, a root or `%VAR%` still match anywhere in the path, so folders below them stay refused.
/// A game folder merely inside a folder named like a bare entry (`Diablo II\Diablo II Resurrected`) is not protected.
pub fn is_protected_d2r_dir(dir: &Path, brand: &Brand) -> bool {
    let texts = path_texts(dir);
    let leaves: Vec<&str> = texts.iter().filter_map(|t| t.rsplit('/').next()).collect();
    brand.protected_paths.iter().any(|entry| {
        if is_path_entry(entry) {
            entry_forms(entry).iter().any(|f| run_matches(&texts, f))
        } else {
            let name = norm_path_text(entry);
            !name.is_empty() && leaves.iter().any(|leaf| *leaf == name)
        }
    })
}

/// Resolves `.` and `..` without touching the filesystem.
fn lexical_normalize(path: &Path) -> PathBuf {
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

/// Validates each `(path, source)` candidate, drops invalid, protected and duplicate (same real folder) ones, and
/// attaches the `.build.info` data. The first candidate of a folder wins and keeps its source.
pub fn detect_from_roots<P: AsRef<Path>, S: AsRef<str>>(candidates: &[(P, S)], brand: &Brand) -> Vec<D2rInstall> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (path, source) in candidates {
        let path = lexical_normalize(path.as_ref());
        let Ok(build_info) = validate_d2r_dir_for_brand(&path, brand) else { continue };
        let key = path
            .canonicalize()
            .map_or_else(|_| norm_path_text(&path.to_string_lossy()), |p| norm_path_text(&p.to_string_lossy()));
        if seen.insert(key) {
            out.push(D2rInstall { path, source: source.as_ref().to_string(), build_info });
        }
    }
    out
}

// ------------------------------------------------------------------ .build.info

/// Reads and parses `<dir>/.build.info` (file name matched case-insensitively); information only.
pub fn read_build_info(dir: &Path) -> Option<D2rBuildInfo> {
    let path = find_child_ci(dir, ".build.info")?;
    let bytes = std::fs::read(path).ok()?;
    parse_build_info(&String::from_utf8_lossy(&bytes))
}

/// Parse the pipe-separated `.build.info` text: the `Active == 1` row, else the first row with a version.
pub fn parse_build_info(text: &str) -> Option<D2rBuildInfo> {
    let mut lines =
        text.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.trim().is_empty() && !l.starts_with('#'));
    let header: Vec<String> =
        lines.next()?.split('|').map(|c| c.split('!').next().unwrap_or("").trim().to_ascii_lowercase()).collect();
    let col = |name: &str| header.iter().position(|h| h == name);
    let version_col = col("version")?;
    let (active_col, branch_col) = (col("active"), col("branch"));
    let cell = |cols: &[&str], c: Option<usize>| c.and_then(|i| cols.get(i)).map_or("", |s| s.trim()).to_string();

    let mut first = None;
    for line in lines {
        let cols: Vec<&str> = line.split('|').collect();
        let version = cell(&cols, Some(version_col));
        if version.is_empty() {
            continue;
        }
        let info = D2rBuildInfo {
            build: last_digit_run(&version),
            branch: cell(&cols, branch_col),
            version,
            raw: text.to_string(),
        };
        if active_col.is_some_and(|_| cell(&cols, active_col) == "1") {
            return Some(info);
        }
        first.get_or_insert(info);
    }
    first
}

/// The last run of ASCII digits (`1.6.95032` -> `95032`), empty when there is none.
fn last_digit_run(s: &str) -> String {
    s.split(|c: char| !c.is_ascii_digit()).rfind(|p| !p.is_empty()).unwrap_or("").to_string()
}

// ------------------------------------------------------------------ sign-in info

/// Verdict for an `ACCOUNT_TS` value (seconds) at time `now` (seconds): 30 days valid, 1 day clock slack.
pub fn sign_in_from_account_ts(account_ts: Option<i64>, now: i64) -> SignInInfo {
    sign_in_info(account_ts, now)
}

/// Status of the last Battle.net sign-in; information only, never blocks (same rule as the client's ownership check).
pub fn sign_in_info(account_ts: Option<i64>, now_unix: i64) -> SignInInfo {
    let info = |verdict, age_days, message: String| SignInInfo { verdict, account_ts, age_days, message };
    let Some(ts) = account_ts else {
        return info(
            SignInVerdict::Missing,
            None,
            "No Battle.net sign-in record found. Start Diablo II: Resurrected once through the Battle.net app and sign in."
                .to_string(),
        );
    };
    if ts > now_unix.saturating_add(SIGN_IN_CLOCK_SLACK_SECS) {
        return info(
            SignInVerdict::ClockSkew,
            None,
            "The Battle.net sign-in time lies in the future. Check the system clock.".to_string(),
        );
    }
    let age = now_unix.saturating_sub(ts).max(0);
    let days = age / DAY_SECS;
    if age > SIGN_IN_MAX_AGE_SECS {
        return info(
            SignInVerdict::Expired,
            Some(days),
            format!(
                "The last Battle.net sign-in was {days} days ago; the game needs one within {} days. Start the Battle.net app and sign in.",
                SIGN_IN_MAX_AGE_SECS / DAY_SECS
            ),
        );
    }
    let ago = match days {
        0 => "today".to_string(),
        1 => "1 day ago".to_string(),
        n => format!("{n} days ago"),
    };
    info(SignInVerdict::Valid, Some(days), format!("Signed in to Battle.net {ago}."))
}

/// `ACCOUNT_TS` from the text of a Wine `user.reg`, `None` when the section, the value or a usable number is missing.
pub fn parse_wine_user_reg_account_ts(contents: &str) -> Option<i64> {
    let mut in_section = false;
    let mut pending: Option<String> = None;
    for raw in contents.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(mut acc) = pending.take() {
            acc.push_str(line.trim());
            if acc.ends_with('\\') {
                acc.pop();
                pending = Some(acc);
                continue;
            }
            if let Some(ts) = account_ts_from_assignment(&acc) {
                return Some(ts);
            }
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            in_section = section_matches(trimmed);
            continue;
        }
        if !in_section || !trimmed.starts_with('"') {
            continue;
        }
        let mut acc = trimmed.trim_end().to_string();
        if acc.ends_with('\\') && assignment_value(&acc).is_some_and(|v| v.starts_with("hex")) {
            acc.pop();
            pending = Some(acc);
            continue;
        }
        if let Some(ts) = account_ts_from_assignment(&acc) {
            return Some(ts);
        }
    }
    None
}

/// [`parse_wine_user_reg_account_ts`] on the file at `user_reg` (a prefix's `user.reg`); `None` when unreadable.
pub fn read_wine_user_reg_account_ts(user_reg: &Path) -> Option<i64> {
    let bytes = std::fs::read(user_reg).ok()?;
    parse_wine_user_reg_account_ts(&String::from_utf8_lossy(&bytes))
}

/// `[Software\\...\\OSI] 1700000000` (the trailing number is Wine's write time).
fn section_matches(line: &str) -> bool {
    let Some(end) = line.find(']') else { return false };
    let name = line[1..end].replace("\\\\", "\\");
    name.eq_ignore_ascii_case(WINE_OSI_SECTION)
}

/// The text after the `=` of `"name"=value`, trimmed.
fn assignment_value(line: &str) -> Option<&str> {
    let (_, rest) = split_quoted_name(line)?;
    rest.trim_start().strip_prefix('=').map(str::trim)
}

/// `(unescaped name, rest)` of a line starting with a quoted name.
fn split_quoted_name(line: &str) -> Option<(String, &str)> {
    let body = line.strip_prefix('"')?;
    let mut name = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((name, &body[i + 1..])),
            '\\' => name.push(chars.next()?.1),
            c => name.push(c),
        }
    }
    None
}

fn account_ts_from_assignment(line: &str) -> Option<i64> {
    let (name, _) = split_quoted_name(line)?;
    if !name.eq_ignore_ascii_case(ACCOUNT_TS_VALUE) {
        return None;
    }
    decode_reg_number(assignment_value(line)?)
}

/// A registry value in Wine's text form as a non-negative Unix time.
fn decode_reg_number(value: &str) -> Option<i64> {
    let lower = value.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix("dword:") {
        return i64::from_str_radix(hex.trim(), 16).ok();
    }
    if value.starts_with('"') {
        return parse_unix_time(&unescape_quoted(value)?);
    }
    if lower.starts_with("str") {
        let (_, quoted) = value.split_once(':')?;
        return parse_unix_time(&unescape_quoted(quoted.trim())?);
    }
    if lower.starts_with("hex") {
        let (kind, data) = lower.split_once(':')?;
        let bytes = data
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .map(|s| u8::from_str_radix(s.trim(), 16))
            .collect::<std::result::Result<Vec<u8>, _>>()
            .ok()?;
        return decode_hex_value(kind, &bytes);
    }
    None
}

fn decode_hex_value(kind: &str, bytes: &[u8]) -> Option<i64> {
    match kind {
        "hex(4)" => le_number(bytes, 4),
        "hex(b)" => le_number(bytes, 8),
        _ => {
            if let Some(ts) = parse_unix_time(&ascii_text(bytes)?) {
                return Some(ts);
            }
            let units: Vec<u16> =
                bytes.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let text = String::from_utf16(&units).ok()?;
            parse_unix_time(text.trim_end_matches('\0'))
        }
    }
}

fn le_number(bytes: &[u8], width: usize) -> Option<i64> {
    let slice = bytes.get(..width)?;
    let mut n: u64 = 0;
    for (i, b) in slice.iter().enumerate() {
        n |= u64::from(*b) << (8 * i);
    }
    i64::try_from(n).ok()
}

fn ascii_text(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    bytes[..end].is_ascii().then(|| String::from_utf8_lossy(&bytes[..end]).into_owned())
}

fn parse_unix_time(text: &str) -> Option<i64> {
    let t = text.trim();
    (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten()
}

/// The content of a `"quoted"` registry string with `\\` and `\"` unescaped.
fn unescape_quoted(text: &str) -> Option<String> {
    let (value, rest) = split_quoted_name(text)?;
    rest.trim().is_empty().then_some(value)
}
