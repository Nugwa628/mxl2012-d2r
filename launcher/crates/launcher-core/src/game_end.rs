//! How a started game ended, told from its exit status and the end of its log.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::datadir;
use crate::report::Run;

/// A game that ends sooner than this never got going, whatever its exit code says.
pub const EARLY_EXIT: Duration = Duration::from_secs(10);

/// How long a running client is watched for a refusal: on Windows it stays open behind its own message box.
const REFUSAL_WATCH: Duration = Duration::from_secs(120);
const LOG_TAIL: u64 = 64 * 1024;
const CLIENT_PREFIX: &str = "d2r-client: ";

/// How the client's sign-in refusals begin.
const SIGN_IN_REASONS: [&str; 14] = [
    "On Linux and macOS, pass --",
    "No Battle.net cookie was found",
    "The cookie path `",
    "The cookie file `",
    "The Battle.net cookie at `",
    "The Battle.net login check for `",
    "Could not resolve %LOCALAPPDATA%",
    "Your Battle.net session has expired.",
    "The Windows MachineGuid",
    "Could not read MachineGuid",
    "Could not read the volume serial",
    "invalid --machine-guid",
    "invalid --volume-serial",
    "--cookie-path requires",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameEnd {
    /// The player closed the game.
    Closed,
    /// The client could not confirm the Battle.net sign-in.
    SignIn,
    /// The game crashed, hung or was killed.
    Crashed,
    /// Any other early exit or error.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub success: bool,
    pub code: Option<i32>,
    /// The signal that ended the process; Unix only.
    pub signal: Option<i32>,
    pub after: Duration,
}

/// The client reports its own errors with these codes, after it has shown why.
const EXPLAINED_CODES: [i32; 2] = [1, 2];
/// An error this late is no failed start.
const LATE_ERROR: Duration = Duration::from_secs(120);
/// SIGHUP, SIGINT and SIGTERM: someone closed the game, or the session ended.
const CLOSING_SIGNALS: [i32; 3] = [1, 2, 15];
/// STATUS_CONTROL_C_EXIT and DBG_TERMINATE_PROCESS: Windows closes a program at sign-out with these.
const CLOSING_CODES: [i32; 2] = [0xC000_013A_u32 as i32, 0x4001_0004];

impl ExitInfo {
    fn new(status: std::io::Result<ExitStatus>, after: Duration) -> ExitInfo {
        let status = status.ok();
        #[cfg(unix)]
        let signal = status.and_then(|s| std::os::unix::process::ExitStatusExt::signal(&s));
        #[cfg(not(unix))]
        let signal = None;
        ExitInfo { success: status.is_some_and(|s| s.success()), code: status.and_then(|s| s.code()), signal, after }
    }

    fn was_closed(&self) -> bool {
        self.signal.is_some_and(|s| CLOSING_SIGNALS.contains(&s)) || self.code.is_some_and(|c| CLOSING_CODES.contains(&c))
    }

    fn is_crash(&self) -> bool {
        match (self.signal, self.code) {
            (Some(_), _) => true,
            (None, Some(0)) => false,
            (None, Some(code)) if EXPLAINED_CODES.contains(&code) => self.after >= LATE_ERROR,
            (None, code) => code.is_some(),
        }
    }
}

/// A started, detached process; `exit` is filled in once it ends.
#[derive(Debug, Clone)]
pub struct GameProcess {
    pub pid: u32,
    started: Instant,
    pub started_at: SystemTime,
    exit: Arc<Mutex<Option<ExitInfo>>>,
}

impl GameProcess {
    /// Waits for `child` on its own thread.
    pub fn watch(mut child: Child) -> GameProcess {
        let started = Instant::now();
        let process = GameProcess { pid: child.id(), started, started_at: SystemTime::now(), exit: Arc::default() };
        let exit = Arc::clone(&process.exit);
        std::thread::spawn(move || {
            let status = child.wait();
            *exit.lock().unwrap_or_else(|e| e.into_inner()) = Some(ExitInfo::new(status, started.elapsed()));
        });
        process
    }

    pub fn exit(&self) -> Option<ExitInfo> {
        *self.exit.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The game started last, until its end was reported.
#[derive(Debug)]
pub struct LastGame {
    pub process: GameProcess,
    pub run: Run,
}

impl LastGame {
    /// How the game ended, or `None` while it runs without a refusal in its log.
    pub fn end(&self) -> Option<GameEnd> {
        match self.process.exit() {
            Some(exit) => {
                let reported = datadir::has_crash_report_since(&self.run.client_dirs, self.run.started);
                Some(classify(&log_tail(&self.run.log), exit, reported))
            }
            None => (self.process.started.elapsed() < REFUSAL_WATCH && sign_in_refused(&log_tail(&self.run.log)))
                .then_some(GameEnd::SignIn),
        }
    }
}

fn sign_in_refused(log: &str) -> bool {
    log.lines()
        .filter_map(|line| line.trim().strip_prefix(CLIENT_PREFIX))
        .any(|reason| SIGN_IN_REASONS.iter().any(|start| reason.starts_with(start)))
}

/// `reported`: the client wrote a crash or hang report during this run.
pub fn classify(log: &str, exit: ExitInfo, reported: bool) -> GameEnd {
    if reported {
        return GameEnd::Crashed;
    }
    if exit.was_closed() {
        return GameEnd::Closed;
    }
    if exit.success && exit.after >= EARLY_EXIT {
        return GameEnd::Closed;
    }
    if sign_in_refused(log) {
        GameEnd::SignIn
    } else if exit.is_crash() {
        GameEnd::Crashed
    } else {
        GameEnd::Failed
    }
}

/// The last part of the log; empty when it cannot be read.
pub fn log_tail(path: &Path) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(LOG_TAIL)))?;
        let mut bytes = Vec::new();
        file.take(LOG_TAIL).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    String::from_utf8_lossy(&read().unwrap_or_default()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFUSED: ExitInfo = ExitInfo { success: false, code: Some(1), signal: None, after: Duration::from_millis(300) };

    fn exit(code: i32, secs: u64) -> ExitInfo {
        ExitInfo { success: code == 0, code: Some(code), signal: None, after: Duration::from_secs(secs) }
    }

    fn signal(signal: i32, secs: u64) -> ExitInfo {
        ExitInfo { success: false, code: None, signal: Some(signal), after: Duration::from_secs(secs) }
    }

    #[test]
    fn crashes_hangs_and_kills_are_told_from_closing_and_explained_errors() {
        let violation = 0xC000_0005_u32 as i32;
        for (exit, reported) in [
            (exit(101, 3), false),
            (exit(101, 600), false),
            (exit(3, 600), false),
            (exit(violation, 600), false),
            (exit(5, 600), false),
            (signal(11, 1), false),
            (signal(6, 600), false),
            (signal(9, 600), false),
            (exit(1, 3600), false),
            (exit(1, 3), true),
            (exit(0, 600), true),
            (signal(15, 600), true),
        ] {
            assert_eq!(classify("d2r-client: loaded 11 mod(s)\n", exit, reported), GameEnd::Crashed, "{exit:?} {reported}");
        }
        for exit in [exit(0, 600), signal(15, 3), signal(2, 600), exit(CLOSING_CODES[0], 600)] {
            assert_eq!(classify("", exit, false), GameEnd::Closed, "{exit:?}");
        }
        for exit in [exit(0, 2), exit(1, 2), exit(1, 40), exit(2, 2)] {
            assert_eq!(classify("d2r-client: no usable GPU\n", exit, false), GameEnd::Failed, "{exit:?}");
        }
        let refused = "d2r-client: Your Battle.net session has expired. Sign in again.\n";
        assert_eq!(classify(refused, exit(1, 3600), false), GameEnd::SignIn);
    }

    #[cfg(unix)]
    #[test]
    fn the_exit_of_a_real_process_is_read() {
        let end = |script: &str| {
            let child = std::process::Command::new("/bin/sh").args(["-c", script]).spawn().unwrap();
            let process = GameProcess::watch(child);
            loop {
                if let Some(exit) = process.exit() {
                    return (exit.success, exit.code, exit.signal);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert_eq!(end("exit 0"), (true, Some(0), None));
        assert_eq!(end("exit 101"), (false, Some(101), None));
        assert_eq!(end("kill -SEGV $$"), (false, None, Some(11)));
    }

    #[test]
    fn sign_in_refusals_are_recognised_by_the_reason_in_the_log() {
        for reason in [
            "On Linux and macOS, pass --cookie-path <PATH> to the Battle.net cookie.",
            "No Battle.net cookie was found at `C:\\x\\cookie.bin`. Start the game once.",
            "The cookie file `/x/cookie.bin` could not be read: denied",
            "The Battle.net cookie at `/x/cookie.bin` is damaged",
            "The Battle.net login check for `/x/cookie.bin` failed",
            "Your Battle.net session has expired. Sign in again.",
            "The Windows MachineGuid is missing",
            "invalid --volume-serial",
        ] {
            let log = format!("d2r-client: loaded 11 mod(s)\r\nd2r-client: {reason}\r\n");
            assert_eq!(classify(&log, REFUSED, false), GameEnd::SignIn, "{reason}");
        }
    }

    #[test]
    fn other_early_exits_are_plain_failures() {
        for log in [
            "",
            "d2r-client: loaded 11 mod(s)\n",
            "d2r-client: verified Battle.net login cookie at `/x/cookie.bin`\nd2r-client: no usable GPU\n",
            "d2r-client: The Battle.net login verifier is busy. Try again.\n",
            "d2r-client: The login verifier could not be initialized\n",
            "note: Your Battle.net session has expired.\n",
        ] {
            assert_eq!(classify(log, REFUSED, false), GameEnd::Failed, "{log}");
        }
    }

    #[test]
    fn a_normal_exit_is_closed() {
        assert_eq!(classify("d2r-client: loaded 11 mod(s)\n", exit(0, 60), false), GameEnd::Closed);
    }

    #[test]
    fn a_refusal_counts_while_the_client_still_shows_its_message() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("client.log");
        let started_at = SystemTime::now();
        let process = GameProcess { pid: 1, started: Instant::now(), started_at, exit: Arc::default() };
        let run = Run {
            version: String::new(),
            runner: None,
            log: log.clone(),
            client_dirs: Vec::new(),
            started: started_at,
            exit: None,
        };
        let game = LastGame { process, run };
        assert_eq!(game.end(), None);
        std::fs::write(&log, "d2r-client: loaded 11 mod(s)\n").unwrap();
        assert_eq!(game.end(), None);
        std::fs::write(&log, "d2r-client: No Battle.net cookie was found at `x`\n").unwrap();
        assert_eq!(game.end(), Some(GameEnd::SignIn));
    }

    #[test]
    fn the_log_tail_keeps_the_end_and_survives_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("client.log");
        std::fs::write(&log, format!("{}\nd2r-client: end\n", "x".repeat(200_000))).unwrap();
        let tail = log_tail(&log);
        assert_eq!(tail.len() as u64, LOG_TAIL);
        assert!(tail.ends_with("d2r-client: end\n"));
        assert_eq!(log_tail(&dir.path().join("missing")), "");
    }
}
