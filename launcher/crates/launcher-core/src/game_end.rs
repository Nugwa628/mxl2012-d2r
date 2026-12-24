//! How a started game ended, told from its exit status and the end of its log.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    /// Any other early exit or error.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub success: bool,
    pub after: Duration,
}

/// A started, detached process; `exit` is filled in once it ends.
#[derive(Debug, Clone)]
pub struct GameProcess {
    pub pid: u32,
    started: Instant,
    exit: Arc<Mutex<Option<ExitInfo>>>,
}

impl GameProcess {
    /// Waits for `child` on its own thread.
    pub fn watch(mut child: Child) -> GameProcess {
        let started = Instant::now();
        let process = GameProcess { pid: child.id(), started, exit: Arc::default() };
        let exit = Arc::clone(&process.exit);
        std::thread::spawn(move || {
            let success = child.wait().is_ok_and(|status| status.success());
            *exit.lock().unwrap_or_else(|e| e.into_inner()) = Some(ExitInfo { success, after: started.elapsed() });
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
    pub log: PathBuf,
}

impl LastGame {
    /// How the game ended, or `None` while it runs without a refusal in its log.
    pub fn end(&self) -> Option<GameEnd> {
        match self.process.exit() {
            Some(exit) => Some(classify(&log_tail(&self.log), exit)),
            None => (self.process.started.elapsed() < REFUSAL_WATCH && sign_in_refused(&log_tail(&self.log)))
                .then_some(GameEnd::SignIn),
        }
    }
}

fn sign_in_refused(log: &str) -> bool {
    log.lines()
        .filter_map(|line| line.trim().strip_prefix(CLIENT_PREFIX))
        .any(|reason| SIGN_IN_REASONS.iter().any(|start| reason.starts_with(start)))
}

pub fn classify(log: &str, exit: ExitInfo) -> GameEnd {
    if exit.success && exit.after >= EARLY_EXIT {
        return GameEnd::Closed;
    }
    if sign_in_refused(log) {
        GameEnd::SignIn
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

    const REFUSED: ExitInfo = ExitInfo { success: false, after: Duration::from_millis(300) };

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
            assert_eq!(classify(&log, REFUSED), GameEnd::SignIn, "{reason}");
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
            assert_eq!(classify(log, REFUSED), GameEnd::Failed, "{log}");
        }
        let quick = ExitInfo { success: true, after: Duration::from_secs(2) };
        assert_eq!(classify("", quick), GameEnd::Failed);
        let crash = ExitInfo { success: false, after: Duration::from_secs(3600) };
        assert_eq!(classify("", crash), GameEnd::Failed);
    }

    #[test]
    fn a_normal_exit_is_closed() {
        let exit = ExitInfo { success: true, after: Duration::from_secs(60) };
        assert_eq!(classify("d2r-client: loaded 11 mod(s)\n", exit), GameEnd::Closed);
    }

    #[test]
    fn a_refusal_counts_while_the_client_still_shows_its_message() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("client.log");
        let process = GameProcess { pid: 1, started: Instant::now(), exit: Arc::default() };
        let game = LastGame { process, log: log.clone() };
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
