//! `verify_data`: drive `d2-server serve-control` over its JSON-lines protocol (spec 10).

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::{Error, Result};
use crate::events::{Cancel, Event, Sink};
use crate::types::{LaunchCommand, VerifyReport};

/// The client waits 120 s for the same answer.
pub(super) const VERIFY_TIMEOUT: Duration = Duration::from_secs(180);
const TICK: Duration = Duration::from_millis(100);
const EXIT_POLL: Duration = Duration::from_millis(20);
const DRAIN: Duration = Duration::from_millis(150);
const STDERR_KEPT: usize = 8;

enum Line {
    Out(String),
    Err(String),
}

/// Runs `cmd` with piped stdio and speaks the serve-control protocol: wrapper lines that are not JSON are logged and
/// kept, `ready` is answered with `shutdown`, and the run succeeds only on `bye` and exit status 0.
pub fn verify_data_command(cmd: &LaunchCommand, timeout: Duration, sink: &dyn Sink, cancel: &Cancel) -> Result<VerifyReport> {
    cancel.check()?;
    let mut command = Command::new(&cmd.program);
    command.args(&cmd.args).current_dir(&cmd.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for key in &cmd.env_remove {
        command.env_remove(key);
    }
    for (key, value) in &cmd.env_set {
        command.env(key, value);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .spawn()
        .map_err(|e| Error::Launch(format!("{} could not be started: {e}", cmd.program.display())))?;
    let (tx, rx) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        pump(out, tx.clone(), Line::Out);
    }
    if let Some(err) = child.stderr.take() {
        pump(err, tx.clone(), Line::Err);
    }
    drop(tx);
    let mut session = Session::new(sink, child.stdin.take());

    let deadline = Instant::now() + timeout;
    while !session.bye {
        if let Err(error) = interruption(cancel, deadline, timeout) {
            kill(&mut child);
            return Err(error);
        }
        let wait = deadline.saturating_duration_since(Instant::now()).min(TICK);
        match rx.recv_timeout(wait) {
            Ok(line) => {
                if let Err(message) = session.feed(line) {
                    kill(&mut child);
                    return Err(Error::Launch(format!("the data could not be read: {message}")));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    session.stdin = None;

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(Error::Io(e)),
        }
        if let Err(error) = interruption(cancel, deadline, timeout) {
            kill(&mut child);
            return Err(error);
        }
        thread::sleep(EXIT_POLL);
    };
    // The pipes end with the child; late lines are only logged.
    while let Ok(line) = rx.recv_timeout(DRAIN) {
        let _ = session.feed(line);
    }
    let tail = if session.stderr_tail.is_empty() { String::new() } else { format!(" ({})", session.stderr_tail.join(" | ")) };
    if !session.ready {
        return Err(Error::Launch(format!("the server ended with {status} before it reported ready{tail}")));
    }
    if !session.bye || !status.success() {
        return Err(Error::Launch(format!(
            "the server did not finish cleanly (bye: {}, exit: {status}){tail}",
            session.bye
        )));
    }
    Ok(session.report)
}

struct Session<'a> {
    sink: &'a dyn Sink,
    report: VerifyReport,
    ready: bool,
    bye: bool,
    stderr_tail: Vec<String>,
    stdin: Option<ChildStdin>,
}

impl<'a> Session<'a> {
    fn new(sink: &'a dyn Sink, stdin: Option<ChildStdin>) -> Self {
        Session { sink, report: VerifyReport::default(), ready: false, bye: false, stderr_tail: Vec::new(), stdin }
    }

    fn log(&self, line: String) {
        self.sink.emit(Event::Log(line));
    }

    /// `Err` carries the message of an `error` event.
    fn feed(&mut self, line: Line) -> std::result::Result<(), String> {
        let line = match line {
            Line::Err(text) => {
                self.log(text.clone());
                self.stderr_tail.push(text);
                if self.stderr_tail.len() > STDERR_KEPT {
                    self.stderr_tail.remove(0);
                }
                return Ok(());
            }
            Line::Out(text) => text,
        };
        let Some((name, object)) = event_of(&line) else {
            self.log(line.clone());
            self.report.wrapper_lines.push(line);
            return Ok(());
        };
        match name.as_str() {
            "ready" => {
                self.ready = true;
                self.report.data_build = object.get("data_build").and_then(as_count);
                self.report.load_ms = object.get("load_ms").and_then(as_count).unwrap_or(0);
                if let Some(mut pipe) = self.stdin.take() {
                    let _ = pipe.write_all(b"{\"cmd\":\"shutdown\"}\n").and_then(|()| pipe.flush());
                }
            }
            "bye" => self.bye = true,
            "error" => {
                let detail = ["message", "error"].iter().find_map(|k| object.get(k).and_then(Value::as_str));
                return Err(detail.unwrap_or(line.as_str()).to_string());
            }
            _ => self.log(line),
        }
        Ok(())
    }
}

fn interruption(cancel: &Cancel, deadline: Instant, timeout: Duration) -> Result<()> {
    cancel.check()?;
    if Instant::now() >= deadline {
        return Err(Error::Launch(format!("the server did not answer within {} s", timeout.as_secs())));
    }
    Ok(())
}

/// `(event name, whole object)` of a JSON object line with a string `event`; `None` for wrapper output.
fn event_of(line: &str) -> Option<(String, Value)> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let name = value.get("event")?.as_str()?.to_string();
    Some((name, value))
}

fn as_count(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
}

/// One reader thread per pipe so a timeout or cancel never waits on a blocked read.
fn pump<R: Read + Send + 'static>(reader: R, tx: Sender<Line>, wrap: fn(String) -> Line) {
    thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf);
                    if tx.send(wrap(text.trim_end_matches(['\r', '\n']).to_string())).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

/// Ends the child and, on Unix, its whole process group (the runner wrapper's children).
fn kill(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}
