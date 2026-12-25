//! The crash report: one zip with the cleaned logs of a run, for the player to look at and pass on.

use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::confine::Dir;
use crate::datadir::{self, LogSource};
use crate::error::{Error, Result};
use crate::game_end::ExitInfo;
use crate::machine::Machine;
use crate::redact::private::{Cleaner, Private};
use crate::zip::ZipWriter;

/// Chat services take files up to 8 MB; this leaves room.
pub const MAX_REPORT_BYTES: usize = 7_500_000;
/// Reports kept in `logs/`.
pub const REPORTS_KEPT: usize = 5;
pub const REPORT_FILE: &str = "report.txt";
pub const MAX_PLAYER_TEXT: usize = 4_000;

const FIRST_FILE_CAP: u64 = 8 * 1024 * 1024;
const SMALLEST_FILE_CAP: u64 = 64 * 1024;

/// The run a report is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub version: String,
    /// What runs a Windows game on Linux, by name.
    pub runner: Option<String>,
    pub log: PathBuf,
    pub client_dirs: Vec<PathBuf>,
    pub started: SystemTime,
    pub exit: Option<ExitInfo>,
}

/// Everything the report says that is not a log.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub product: String,
    pub launcher_version: String,
    pub game_version: String,
    pub channel: String,
    pub player_text: String,
    pub machine: Machine,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportFile {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashReport {
    pub path: PathBuf,
    pub size: u64,
    pub files: Vec<ReportFile>,
    /// Files that stayed out, with the reason.
    pub left_out: Vec<(String, String)>,
}

/// Writes `<data>/logs/<base>-<stamp>.zip` and keeps the newest [`REPORTS_KEPT`].
pub fn create(
    data_dir: &Path,
    client_dirs: &[PathBuf],
    base: &str,
    run: Option<&Run>,
    facts: &Facts,
    private: &Private,
    at: SystemTime,
) -> Result<CrashReport> {
    let logs = Dir::open_root(data_dir)?.ensure("logs")?;
    let mut sources = datadir::report_logs(data_dir, client_dirs, run)?;
    let (bytes, files, left_out) = pack(&mut sources, run, facts, private, MAX_REPORT_BYTES)?;
    let name = free_name(&logs, base, at)?;
    logs.write_atomic(&name, &bytes)?;
    datadir::prune_reports(&logs, base, &name, REPORTS_KEPT);
    Ok(CrashReport { path: logs.path().join(name), size: bytes.len() as u64, files, left_out })
}

type Packed = (Vec<u8>, Vec<ReportFile>, Vec<(String, String)>);

/// Cuts every log to a common cap and halves the cap until the zip fits; the least important log goes last.
fn pack(sources: &mut Vec<LogSource>, run: Option<&Run>, facts: &Facts, private: &Private, limit: usize) -> Result<Packed> {
    let mut cap = FIRST_FILE_CAP;
    let mut dropped = Vec::new();
    loop {
        let packed = pack_with_cap(sources, run, facts, private, cap, &dropped)?;
        if packed.0.len() <= limit {
            return Ok(packed);
        }
        if cap > SMALLEST_FILE_CAP {
            cap /= 2;
        } else if let Some(last) = sources.pop() {
            dropped.push((last.name, "the report would have been too large".to_string()));
        } else {
            return Err(Error::Refused("the report does not fit into one file".to_string()));
        }
    }
}

fn pack_with_cap(
    sources: &mut [LogSource],
    run: Option<&Run>,
    facts: &Facts,
    private: &Private,
    cap: u64,
    dropped: &[(String, String)],
) -> Result<Packed> {
    let mut left_out = dropped.to_vec();
    let mut texts = Vec::new();
    for source in sources {
        match read_log(source, cap) {
            Ok(Some(log)) => texts.push((source.name.clone(), log)),
            Ok(None) => left_out.push((source.name.clone(), "not a text file, so private data could not be removed".to_string())),
            Err(e) => left_out.push((source.name.clone(), format!("could not be read: {e}"))),
        }
    }

    let mut cleaner = Cleaner::new(private);
    cleaner.learn(&facts.player_text);
    for (_, log) in &texts {
        cleaner.learn(&log.text);
    }
    for (_, log) in &mut texts {
        log.text = cleaner.clean(&log.text);
    }
    let cut: Vec<(&str, u64)> = texts.iter().filter(|(_, log)| log.cut > 0).map(|(name, log)| (name.as_str(), log.cut)).collect();
    let report = report_text(run, facts, &texts, &cut, &left_out);

    let mut zip = ZipWriter::default();
    let mut files = Vec::new();
    let mut add = |name: &str, text: &str| -> Result<()> {
        zip.add(name, text.as_bytes())?;
        files.push(ReportFile { name: name.to_string(), size: text.len() as u64 });
        Ok(())
    };
    add(REPORT_FILE, &cleaner.clean(&report))?;
    for (name, log) in &texts {
        add(name, &log.text)?;
    }
    Ok((zip.finish(), files, left_out))
}

struct LogText {
    text: String,
    /// Bytes taken out of the middle.
    cut: u64,
}

/// The log as text, `None` when it is not text. Over `cap` only its first quarter and last three quarters stay.
fn read_log(source: &mut LogSource, cap: u64) -> Result<Option<LogText>> {
    source.file.seek(SeekFrom::Start(0))?;
    let len = source.len;
    let mut head = Vec::new();
    if len <= cap {
        Read::by_ref(&mut source.file).take(len).read_to_end(&mut head)?;
        return Ok(as_text(&head).map(|text| LogText { text, cut: 0 }));
    }
    let keep_head = cap / 4;
    Read::by_ref(&mut source.file).take(keep_head).read_to_end(&mut head)?;
    source.file.seek(SeekFrom::Start(len - (cap - keep_head)))?;
    let mut tail = Vec::new();
    Read::by_ref(&mut source.file).take(cap - keep_head).read_to_end(&mut tail)?;
    // Whole lines only: half a name at a cut would not be recognised.
    head.truncate(head.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1));
    tail.drain(..tail.iter().position(|b| *b == b'\n').map_or(tail.len(), |n| n + 1));
    let cut = len - (head.len() + tail.len()) as u64;
    let (Some(head), Some(tail)) = (as_text(&head), as_text(&tail)) else { return Ok(None) };
    Ok(Some(LogText { text: format!("{head}\n[... {cut} bytes cut here by the launcher ...]\n\n{tail}"), cut }))
}

/// Text with at most a few damaged characters (two threads may write into one line).
fn as_text(bytes: &[u8]) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    let damaged = match &text {
        std::borrow::Cow::Borrowed(_) => 0,
        std::borrow::Cow::Owned(text) => text.matches('\u{FFFD}').count(),
    };
    (damaged * 100 <= bytes.len()).then(|| text.into_owned())
}

fn free_name(logs: &Dir, base: &str, at: SystemTime) -> Result<String> {
    let stamp = datadir::format_stamp(at);
    for n in 1..=1_000u32 {
        let name = if n == 1 { format!("{base}-{stamp}.zip") } else { format!("{base}-{stamp}-{n}.zip") };
        match fs::symlink_metadata(logs.path().join(&name)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(name),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
    }
    Err(Error::Io(std::io::Error::new(ErrorKind::AlreadyExists, "no free report name in this second")))
}

// ---------------------------------------------------------------- report.txt

fn utc(at: SystemTime) -> String {
    let s = datadir::format_stamp(at);
    format!("{}-{}-{} {}:{}:{} UTC", &s[..4], &s[4..6], &s[6..8], &s[9..11], &s[11..13], &s[13..15])
}

/// How the process ended, in the words of the system it ran on.
pub fn exit_text(exit: &ExitInfo) -> String {
    match (exit.signal, exit.code) {
        (Some(signal), _) => {
            let name = match signal {
                4 => " (illegal instruction)",
                6 => " (abort)",
                7 => " (bus error)",
                8 => " (arithmetic error)",
                9 => " (killed)",
                11 => " (memory access)",
                _ => "",
            };
            format!("ended by signal {signal}{name}")
        }
        (None, Some(code)) if !(0..=0xFFFF).contains(&code) => format!("{code} (0x{code:08X})"),
        (None, Some(code)) => code.to_string(),
        (None, None) => "unknown".to_string(),
    }
}

/// The first non-empty value the game wrote for `keys`.
fn logged<'a>(texts: &'a [(String, LogText)], keys: &[&str]) -> Option<&'a str> {
    let value = |text: &'a str, key: &str| {
        text.match_indices(key).find_map(|(at, _)| {
            let rest = &text[at + key.len()..];
            let end = if key.ends_with('"') { rest.find(['"', '\n']) } else { rest.find('\n') };
            Some(rest[..end.unwrap_or(rest.len())].trim()).filter(|v| !v.is_empty())
        })
    };
    keys.iter().find_map(|key| texts.iter().find_map(|(_, log)| value(&log.text, key)))
}

fn report_text(
    run: Option<&Run>,
    facts: &Facts,
    texts: &[(String, LogText)],
    cut: &[(&str, u64)],
    left_out: &[(String, String)],
) -> String {
    let mut lines = vec![format!("{} report", facts.product), String::new()];
    let mut line = |name: &str, value: &str| {
        let value = if value.trim().is_empty() { "unknown" } else { value.trim() };
        lines.push(format!("{:<18}{value}", format!("{name}:")));
    };
    line("Launcher", &facts.launcher_version);
    line("Game", run.map_or(&facts.game_version, |r| &r.version));
    line("Channel", &facts.channel);
    match run {
        None => line("Run", "no run since the launcher was opened; the newest logs are included"),
        Some(run) => {
            line("Started", &utc(run.started));
            match &run.exit {
                None => line("Ended", "still running"),
                Some(exit) => {
                    let secs = exit.after.as_secs();
                    let ended = run.started + exit.after;
                    line("Ended", &format!("{} (after {}:{:02}:{:02})", utc(ended), secs / 3600, secs / 60 % 60, secs % 60));
                    line("Exit code", &exit_text(exit));
                }
            }
        }
    }
    let machine = &facts.machine;
    line("System", &machine.system);
    if !machine.wine.is_empty() {
        line("Wine/Proton", &machine.wine);
    }
    if let Some(runner) = run.and_then(|r| r.runner.as_deref()) {
        line("Runs with", runner);
    }
    line("Processor", &machine.processor);
    line("Memory", &machine.memory);
    match logged(texts, &["\"adapter\":\"", "gpu_adapter: "]) {
        Some(card) => line("Graphics card", &format!("{card} (from the game's log)")),
        None => line("Graphics card", &format!("{} (from the system)", machine.graphics)),
    }
    match logged(texts, &["\"driver_info\":\"", "\"driver\":\""]) {
        Some(driver) => line("Graphics driver", &format!("{driver} (from the game's log)")),
        None => line("Graphics driver", &machine.graphics_driver),
    }

    lines.extend([String::new(), "What were you doing when it happened?".to_string()]);
    let text: String = facts.player_text.trim().chars().take(MAX_PLAYER_TEXT).collect();
    lines.push(if text.is_empty() { "(no answer)".to_string() } else { text });

    lines.extend([String::new(), "Files:".to_string()]);
    lines.extend(texts.iter().map(|(name, _)| match cut.iter().find(|(n, _)| n == name) {
        Some((_, bytes)) => format!("  {name} ({bytes} bytes cut from the middle)"),
        None => format!("  {name}"),
    }));
    if texts.is_empty() {
        lines.push("  no log files were found".to_string());
    }
    if !left_out.is_empty() {
        lines.push("Left out:".to_string());
        lines.extend(left_out.iter().map(|(name, why)| format!("  {name}: {why}")));
    }
    lines.extend([
        String::new(),
        "User, computer and account names, addresses, passwords and other private data were replaced, for example by <user>."
            .to_string(),
        String::new(),
    ]);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::zip::read_back;

    const T0: u64 = 1_798_000_000;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(T0 + secs)
    }

    fn write(path: &Path, bytes: &[u8], secs: u64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        filetime::set_file_mtime(path, filetime::FileTime::from_unix_time((T0 + secs) as i64, 0)).unwrap();
    }

    struct Setup {
        _tmp: tempfile::TempDir,
        data: PathBuf,
        client: PathBuf,
        run: Run,
        facts: Facts,
        private: Private,
    }

    fn setup() -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let (data, client) = (tmp.path().join("data"), tmp.path().join("client"));
        fs::create_dir_all(&data).unwrap();
        let run = Run {
            version: "1.0.13".into(),
            runner: None,
            log: data.join("logs/client-20261223-000000.log"),
            client_dirs: vec![client.clone()],
            started: at(100),
            exit: Some(ExitInfo { success: false, code: None, signal: Some(11), after: Duration::from_secs(3725) }),
        };
        let facts = Facts { product: "Example Mod".into(), launcher_version: "1.1.4".into(), channel: "stable".into(), ..Facts::default() };
        let private = Private { users: vec!["Wilhelmina".into()], computers: vec!["tower-of-w".into()], ..Private::default() };
        Setup { _tmp: tmp, data, client, run, facts, private }
    }

    impl Setup {
        fn create(&self, run: bool, secs: u64) -> CrashReport {
            let run = run.then_some(&self.run);
            create(&self.data, std::slice::from_ref(&self.client), "EX-report", run, &self.facts, &self.private, at(secs)).unwrap()
        }

        fn files(&self, report: &CrashReport) -> Vec<(String, String)> {
            read_back(&fs::read(&report.path).unwrap()).into_iter().map(|(n, d)| (n, String::from_utf8(d).unwrap())).collect()
        }
    }

    #[test]
    fn a_crash_report_has_the_files_of_that_run_and_the_facts() {
        let mut s = setup();
        s.facts.player_text = "Wilhelmina opened the stash".into();
        write(&s.run.log, b"{\"adapter\":\"Some Card 9\",\"driver_info\":\"Mesa 1\"}\nhost tower-of-w\n", 3800);
        write(&s.data.join("logs/client-20261222-000000.log"), b"older run", 50);
        write(&s.data.join("launcher.log"), b"play 1.0.13\n", 3800);
        write(&s.client.join("logs/crash-signal.log"), b"fatal signal=SIGSEGV(11)\n", 3799);
        write(&s.client.join("logs/crash-20261221-000000.log"), b"older crash", 20);
        write(&s.client.join("perf-log.txt"), b"perf", 3700);
        write(&s.client.join("net-log.prev.txt"), b"older net", 90);
        write(&s.client.join("net-log.txt"), b"of the next run", 3900);
        write(&s.client.join("logs/crash-20261223-020000.log"), b"next crash", 3900);
        write(&s.client.join("realm-login1300.json"), b"{}", 3700);
        let report = s.create(true, 4000);
        assert_eq!(report.path.file_name().unwrap(), "EX-report-20261223-053320.zip");
        let files = s.files(&report);
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["report.txt", "crash-signal.log", "client-20261223-000000.log", "launcher.log", "perf-log.txt"]);
        assert_eq!(names, report.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>());
        let text = &files[0].1;
        for line in [
            "Launcher:         1.1.4",
            "Game:             1.0.13",
            "Channel:          stable",
            "Started:          2026-12-23 04:28:20 UTC",
            "Ended:            2026-12-23 05:30:25 UTC (after 1:02:05)",
            "Exit code:        ended by signal 11 (memory access)",
            "Graphics card:    Some Card 9 (from the game's log)",
            "Graphics driver:  Mesa 1 (from the game's log)",
            "<user> opened the stash",
        ] {
            assert!(text.contains(line), "{line} in\n{text}");
        }
        assert!(files[2].1.ends_with("host <computer>\n"), "{}", files[2].1);
    }

    #[test]
    fn without_a_run_the_newest_logs_are_taken() {
        let s = setup();
        write(&s.data.join("logs/client-20261222-000000.log"), b"newest", 50);
        write(&s.client.join("logs/crash-20261221-000000.log"), b"a crash", 20);
        let names: Vec<String> = s.create(false, 4000).files.into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["report.txt", "crash-20261221-000000.log", "client-20261222-000000.log"]);
    }

    #[test]
    fn a_file_that_is_not_text_is_left_out_and_named() {
        let s = setup();
        write(&s.run.log, b"MDMP\0\0Wilhelmina", 3800);
        write(&s.client.join("perf-log.txt"), &[0xC3; 400], 3700);
        let report = s.create(true, 4000);
        assert_eq!(report.files.len(), 1);
        let text = &s.files(&report)[0].1;
        assert!(text.contains("client-20261223-000000.log: not a text file") && text.contains("perf-log.txt: not a text file"), "{text}");
    }

    #[test]
    fn a_long_log_keeps_its_start_and_end_and_marks_the_cut() {
        let s = setup();
        let mut log = String::from("first line\n");
        while log.len() < 9 * 1024 * 1024 {
            log.push_str("Wilhelmina draws a frame\n");
        }
        log.push_str("last line\n");
        write(&s.run.log, log.as_bytes(), 3800);
        let report = s.create(true, 4000);
        let files = s.files(&report);
        let text = &files[1].1;
        assert!(text.starts_with("first line\n<user> draws") && text.ends_with("<user> draws a frame\nlast line\n"));
        assert_eq!(text.matches("bytes cut here by the launcher").count(), 1);
        assert!(!text.to_lowercase().contains("helmina"));
        assert!(files[0].1.contains("bytes cut from the middle"), "{}", files[0].1);
    }

    #[test]
    fn the_zip_stays_below_its_limit_and_drops_the_least_important_file_first() {
        let s = setup();
        // A xorshift text: about as hard to pack as a log can be.
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        let mut noise = String::new();
        while noise.len() < 1024 * 1024 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            noise.push_str(&format!("{x:016x}\n"));
        }
        write(&s.client.join("logs/crash-signal.log"), b"fatal\n", 3799);
        write(&s.run.log, noise.as_bytes(), 3800);
        write(&s.client.join("perf-log.txt"), noise.as_bytes(), 3700);
        let pack = |limit: usize| {
            let mut sources = datadir::report_logs(&s.data, &s.run.client_dirs, Some(&s.run)).unwrap();
            pack(&mut sources, Some(&s.run), &s.facts, &s.private, limit).unwrap()
        };
        let (zip, files, left_out) = pack(200_000);
        assert!(zip.len() <= 200_000 && files.len() == 4 && left_out.is_empty(), "{} {files:?}", zip.len());
        let (zip, files, left_out) = pack(50_000);
        assert!(zip.len() <= 50_000, "{}", zip.len());
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["report.txt", "crash-signal.log", "client-20261223-000000.log"]);
        assert_eq!(left_out[0].0, "perf-log.txt");
    }

    #[test]
    fn reports_of_one_second_get_their_own_names_and_only_the_newest_stay() {
        let s = setup();
        write(&s.data.join("logs/EX-report-note.zip"), b"not ours", 1);
        let first = s.create(true, 4000);
        let second = s.create(true, 4000);
        assert_ne!(first.path, second.path);
        for n in 1..=REPORTS_KEPT as u64 {
            s.create(true, 4000 + n);
        }
        assert!(!first.path.exists() && !second.path.exists());
        assert!(s.data.join("logs/EX-report-note.zip").exists());
        assert_eq!(fs::read_dir(s.data.join("logs")).unwrap().count(), REPORTS_KEPT + 1);
    }
}
