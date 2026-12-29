//! Sending a crash report: the request, the note beside the zip, refusals, a lost answer, redirects and cancelling.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant, SystemTime};

use launcher_core::error::{Error, Result};
use launcher_core::events::Cancel;
use launcher_core::http::Http;
use launcher_core::report::MAX_REPORT_BYTES;
use launcher_core::send::{self, Deleted, SentReport};

const CODE: &str = "EX-7KQ4-M2XD";

/// Answers one connection per entry; an empty answer closes the connection after the request was read.
struct Server {
    url: String,
    requests: Receiver<(String, Vec<u8>)>,
}

fn serve(answers: Vec<String>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/reports/", listener.local_addr().unwrap());
    let (tx, requests) = channel();
    std::thread::spawn(move || {
        for answer in answers {
            let (mut link, _) = listener.accept().unwrap();
            let _ = tx.send(read_request(&mut link));
            let _ = link.write_all(answer.as_bytes());
        }
    });
    Server { url, requests }
}

fn read_request(link: &mut TcpStream) -> (String, Vec<u8>) {
    let (mut data, mut buf) = (Vec::new(), [0u8; 65536]);
    loop {
        let n = link.read(&mut buf).unwrap();
        data.extend_from_slice(&buf[..n]);
        let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8(data[..end].to_vec()).unwrap().to_ascii_lowercase();
        let len = head.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |v| v.parse().unwrap());
        if data.len() >= end + 4 + len || n == 0 {
            return (head, data[end + 4..].to_vec());
        }
    }
}

fn answer(status: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn taken() -> String {
    answer("201 Created", &format!("{{\"code\":\"{CODE}\"}}"))
}

struct Setup {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    zip: PathBuf,
}

impl Setup {
    fn new(bytes: &[u8]) -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        fs::create_dir_all(data.join("logs")).unwrap();
        let zip = data.join("logs/EX-report-20261227-101500.zip");
        fs::write(&zip, bytes).unwrap();
        Setup { _tmp: tmp, data, zip }
    }

    fn send(&self, url: &str) -> Result<SentReport> {
        send::send(&http(), url, &self.data, &self.zip, &Cancel::new(), &mut |_, _| {})
    }

    fn note(&self) -> serde_json::Value {
        serde_json::from_slice(&fs::read(self.data.join("logs/EX-report-20261227-101500.sent.json")).unwrap()).unwrap()
    }

    fn write_note(&self, name: &str, code: Option<&str>, age_days: u64) {
        let at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() - age_days * 86_400;
        let note = serde_json::json!({ "key": "0123456789abcdef0123456789abcdef", "code": code, "at": at });
        fs::write(self.data.join("logs").join(name), note.to_string()).unwrap();
    }
}

fn http() -> Http {
    Http::new("Example").unwrap()
}

fn status_of(result: Result<SentReport>) -> u16 {
    match result {
        Err(Error::Http { status, .. }) => status,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_report_is_sent_as_it_is_and_can_be_deleted() {
    let zip: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
    let s = Setup::new(&zip);
    let server = serve(vec![taken(), answer("202 Accepted", "{}")]);
    let mut steps = Vec::new();
    let sent = send::send(&http(), &server.url, &s.data, &s.zip, &Cancel::new(), &mut |done, total| steps.push((done, total))).unwrap();
    assert_eq!((sent.code.as_str(), &sent.path), (CODE, &s.zip));
    assert_eq!((steps.first(), steps.last()), (Some(&(0, 300_000)), Some(&(300_000, 300_000))));
    let (head, body) = server.requests.recv().unwrap();
    let key = s.note()["key"].as_str().unwrap().to_string();
    assert!(head.starts_with("post /reports/ http/1.1") && head.contains(&format!("authorization: bearer {key}")), "{head}");
    assert!(!head.contains("transfer-encoding"), "{head}");
    assert_eq!(body, zip);
    assert_eq!(send::sent_reports(&s.data).unwrap().iter().map(|r| r.code.as_str()).collect::<Vec<_>>(), [CODE]);

    assert_eq!(send::delete(&http(), &server.url, &s.data, &s.zip).unwrap(), Deleted::Soon);
    let (head, _) = server.requests.recv().unwrap();
    assert!(head.starts_with(&format!("delete /reports/{} ", CODE.to_lowercase())) && head.contains(&key), "{head}");
    assert!(send::sent_reports(&s.data).unwrap().is_empty() && s.zip.exists());
    assert!(matches!(send::delete(&http(), &server.url, &s.data, &s.zip), Err(Error::Refused(_))));
}

#[test]
fn a_lost_answer_is_asked_for_again_with_the_same_key() {
    let s = Setup::new(b"zip");
    let server = serve(vec![String::new(), taken()]);
    assert_eq!(status_of(s.send(&server.url)), 0);
    let first = s.note();
    assert!(first.get("code").is_none());
    assert!(send::sent_reports(&s.data).unwrap().is_empty());
    s.send(&server.url).unwrap();
    assert_eq!(first["key"], s.note()["key"]);
    assert_ne!(first["key"], { let t = Setup::new(b"zip"); let _ = t.send("http://127.0.0.1:1/"); t.note()["key"].clone() });
}

#[test]
fn refusals_have_one_short_reason() {
    let s = Setup::new(b"zip");
    for (line, code, says) in [
        ("422 Unprocessable Content", 422, "did not accept"),
        ("429 Too Many Requests", 429, "Too many reports"),
        ("502 Bad Gateway", 502, "has a problem"),
        ("507 Insufficient Storage", 507, "no room"),
    ] {
        let error = s.send(&serve(vec![answer(line, "{}")]).url).unwrap_err();
        assert!(matches!(error, Error::Http { status, .. } if status == code), "{error}");
        assert!(send::problem_text(&error).contains(says), "{}", send::problem_text(&error));
    }
    let error = s.send("http://127.0.0.1:1/").unwrap_err();
    assert!(send::problem_text(&error).contains("could not be reached"), "{error}");
    for body in ["", "{}", "{\"code\":\"<b>\"}", "{\"code\":\"abc/../x\"}"] {
        assert_eq!(status_of(s.send(&serve(vec![answer("200 OK", body)]).url)), 200, "{body}");
    }
    assert!(send::sent_reports(&s.data).unwrap().is_empty());
}

#[test]
fn a_redirect_is_not_followed_and_plain_http_stays_on_this_pc() {
    let s = Setup::new(b"zip");
    let target = serve(vec![taken()]);
    let redirect = format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", target.url);
    assert_eq!(status_of(s.send(&serve(vec![redirect]).url)), 307);
    assert!(target.requests.try_recv().is_err());
    assert_eq!(status_of(s.send("http://localhost:1/")), 0);
}

#[test]
fn cancel_works_while_the_line_is_stuck() {
    let s = Setup::new(&vec![7; MAX_REPORT_BYTES]);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let cancel = Cancel::new();
    let (link, stop) = (std::thread::spawn(move || listener.accept().unwrap()), cancel.clone());
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        stop.cancel();
    });
    let started = Instant::now();
    let result = send::send(&http(), &url, &s.data, &s.zip, &cancel, &mut |_, _| {});
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    timer.join().unwrap();
    drop(link.join().unwrap());
    assert!(s.note()["key"].is_string(), "the next try uses the same key");
}

#[test]
fn only_reports_of_the_right_size_and_place_are_sent() {
    let s = Setup::new(&vec![0; MAX_REPORT_BYTES + 1]);
    assert!(matches!(s.send("http://127.0.0.1:1/"), Err(Error::Refused(_))));
    let elsewhere = s.data.join("EX.zip");
    fs::write(&elsewhere, b"x").unwrap();
    for path in [elsewhere, s.data.join("logs/client.log"), s.data.join("logs/../EX.zip")] {
        let result = send::send(&http(), "http://127.0.0.1:1/", &s.data, &path, &Cancel::new(), &mut |_, _| {});
        assert!(matches!(result, Err(Error::Refused(_))), "{path:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_data_folder_behind_a_link_works_and_the_way_up_is_refused() {
    let mut s = Setup::new(b"zip");
    let link = s._tmp.path().join("link");
    std::os::unix::fs::symlink(&s.data, &link).unwrap();
    (s.data, s.zip) = (link.clone(), link.join("logs/EX-report-20261227-101500.zip"));
    let server = serve(vec![taken(), answer("200 OK", "{}")]);
    let sent = s.send(&server.url).unwrap();
    assert_eq!(send::sent_reports(&s.data).unwrap(), [SentReport { at: send::sent_reports(&s.data).unwrap()[0].at, ..sent }]);
    assert_eq!(send::delete(&http(), &server.url, &s.data, &s.zip).unwrap(), Deleted::Done);
    for path in ["logs/../logs/EX-report-20261227-101500.zip", "../link/logs/EX-report-20261227-101500.zip"] {
        assert!(link.join(path).exists());
        let result = send::send(&http(), "http://127.0.0.1:1/", &s.data, &link.join(path), &Cancel::new(), &mut |_, _| {});
        assert!(matches!(result, Err(Error::Refused(_))), "{path}: {result:?}");
        assert!(matches!(send::delete(&http(), "http://127.0.0.1:1/", &s.data, &link.join(path)), Err(Error::Refused(_))));
    }
}

#[cfg(unix)]
#[test]
fn the_note_with_the_key_is_for_the_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let s = Setup::new(b"zip");
    let note = s.data.join("logs/EX-report-20261227-101500.sent.json");
    let mode = || fs::metadata(&note).unwrap().permissions().mode() & 0o777;
    s.send("http://127.0.0.1:1/").unwrap_err();
    assert_eq!(mode(), 0o600, "before the first answer");
    fs::set_permissions(&note, fs::Permissions::from_mode(0o644)).unwrap();
    s.send(&serve(vec![taken()]).url).unwrap();
    assert_eq!(mode(), 0o600, "an older, open note is replaced");
}

#[test]
fn codes_are_listed_for_30_days_newest_first() {
    let s = Setup::new(b"zip");
    s.write_note("a.sent.json", Some("EX-AAAA"), 29);
    s.write_note("b.sent.json", Some("EX-BBBB"), 1);
    s.write_note("c.sent.json", None, 1);
    s.write_note("d.sent.json", Some("EX-DDDD"), 31);
    s.write_note("e.sent.json", Some("not a code"), 1);
    fs::write(s.data.join("logs/f.sent.json"), b"{").unwrap();
    let codes: Vec<String> = send::sent_reports(&s.data).unwrap().into_iter().map(|r| r.code).collect();
    assert_eq!(codes, ["EX-BBBB", "EX-AAAA"]);
    assert!(!s.data.join("logs/d.sent.json").exists() && s.data.join("logs/c.sent.json").exists());
    assert!(send::sent_reports(&s.data.join("missing")).unwrap().is_empty());
}
