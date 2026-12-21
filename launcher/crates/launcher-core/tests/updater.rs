use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use launcher_core::apply::{self, MARKER_FILE};
use launcher_core::brand::Brand;
use launcher_core::confine::Dir;
use launcher_core::download::{self, Sleeper};
use launcher_core::error::Error;
use launcher_core::events::{Cancel, Event, FnSink, NullSink, Sink};
use launcher_core::http::{self, Http, Part};
use launcher_core::selfupdate;
use launcher_core::types::*;
use sha2::{Digest, Sha256};

const BRAND_EXAMPLE: &str = include_str!("../../../brand.example.json");

// ---------------------------------------------------------------- in-test HTTP/1.1 server

enum Route {
    /// Honours `Range`.
    Data(Vec<u8>),
    /// Answers every request with the whole body and 200.
    NoRange(Vec<u8>),
    Status(u16),
    /// Declares the full length but closes after `cut_at` bytes, `cuts` times.
    CutOnce {
        data: Vec<u8>,
        cut_at: usize,
        cuts: usize,
    },
    /// Answers `status` `fails` times, then the data.
    FailThen {
        status: u16,
        fails: usize,
        data: Vec<u8>,
    },
    /// Like `Data`, sent in small chunks with pauses.
    Slow(Vec<u8>),
}

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    range: Option<String>,
    user_agent: Option<String>,
}

#[derive(Default)]
struct State {
    routes: Mutex<HashMap<String, Route>>,
    seen: Mutex<Vec<Seen>>,
    stop: AtomicBool,
    active: AtomicUsize,
    peak: AtomicUsize,
    delay_ms: AtomicUsize,
}

struct Server {
    addr: SocketAddr,
    state: Arc<State>,
    handle: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(State::default());
        let shared = state.clone();
        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                if shared.stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let state = shared.clone();
                thread::spawn(move || handle_connection(stream, &state));
            }
        });
        Server { addr, state, handle: Some(handle) }
    }

    fn root(&self) -> String {
        format!("http://{}/", self.addr)
    }

    fn route(&self, path: &str, route: Route) {
        self.state.routes.lock().unwrap().insert(path.to_string(), route);
    }

    fn set_delay(&self, ms: usize) {
        self.state.delay_ms.store(ms, Ordering::SeqCst);
    }

    fn requests(&self, path: &str) -> Vec<Seen> {
        self.state.seen.lock().unwrap().iter().filter(|s| s.path == path).cloned().collect()
    }

    fn total_requests(&self) -> usize {
        self.state.seen.lock().unwrap().len()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct Reply {
    status: u16,
    extra: Vec<(String, String)>,
    /// Length announced in `Content-Length`.
    declared: usize,
    body: Vec<u8>,
    slow: bool,
}

fn handle_connection(stream: TcpStream, state: &State) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (mut range, mut user_agent) = (None, None);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.to_ascii_lowercase().as_str() {
                "range" => range = Some(value.trim().to_string()),
                "user-agent" => user_agent = Some(value.trim().to_string()),
                _ => {}
            }
        }
    }
    state.seen.lock().unwrap().push(Seen { path: path.clone(), range: range.clone(), user_agent });
    let now = state.active.fetch_add(1, Ordering::SeqCst) + 1;
    state.peak.fetch_max(now, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(state.delay_ms.load(Ordering::SeqCst) as u64));
    let reply = decide(state, &path, range.as_deref());
    let _ = write_reply(stream, &reply);
    state.active.fetch_sub(1, Ordering::SeqCst);
}

fn offset_of(range: Option<&str>) -> Option<usize> {
    range?.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok()
}

fn ranged(data: &[u8], range: Option<&str>, slow: bool) -> Reply {
    let total = data.len();
    match offset_of(range) {
        Some(start) if start >= total => Reply {
            status: 416,
            extra: vec![("Content-Range".into(), format!("bytes */{total}"))],
            declared: 0,
            body: Vec::new(),
            slow: false,
        },
        Some(start) => Reply {
            status: 206,
            extra: vec![("Content-Range".into(), format!("bytes {start}-{}/{total}", total - 1))],
            declared: total - start,
            body: data[start..].to_vec(),
            slow,
        },
        None => Reply { status: 200, extra: Vec::new(), declared: total, body: data.to_vec(), slow },
    }
}

fn decide(state: &State, path: &str, range: Option<&str>) -> Reply {
    let mut routes = state.routes.lock().unwrap();
    match routes.get_mut(path) {
        None => Reply { status: 404, extra: Vec::new(), declared: 0, body: Vec::new(), slow: false },
        Some(Route::Status(status)) => {
            Reply { status: *status, extra: Vec::new(), declared: 0, body: Vec::new(), slow: false }
        }
        Some(Route::Data(data)) => ranged(data, range, false),
        Some(Route::Slow(data)) => ranged(data, range, true),
        Some(Route::NoRange(data)) => {
            Reply { status: 200, extra: Vec::new(), declared: data.len(), body: data.clone(), slow: false }
        }
        Some(Route::FailThen { status, fails, data }) => {
            if *fails > 0 {
                *fails -= 1;
                Reply { status: *status, extra: Vec::new(), declared: 0, body: Vec::new(), slow: false }
            } else {
                ranged(data, range, false)
            }
        }
        Some(Route::CutOnce { data, cut_at, cuts }) => {
            let mut reply = ranged(data, range, false);
            if *cuts > 0 && reply.body.len() > *cut_at {
                *cuts -= 1;
                reply.body.truncate(*cut_at);
            }
            reply
        }
    }
}

fn write_reply(mut stream: TcpStream, reply: &Reply) -> std::io::Result<()> {
    let mut head =
        format!("HTTP/1.1 {} X\r\nConnection: close\r\nContent-Length: {}\r\n", reply.status, reply.declared);
    for (name, value) in &reply.extra {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if reply.slow {
        for chunk in reply.body.chunks(16 * 1024) {
            stream.write_all(chunk)?;
            stream.flush()?;
            thread::sleep(Duration::from_millis(5));
        }
    } else {
        stream.write_all(&reply.body)?;
    }
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Ok(())
}

// ---------------------------------------------------------------- helpers

struct Recorder(Mutex<Vec<Duration>>);

impl Recorder {
    fn new() -> Recorder {
        Recorder(Mutex::new(Vec::new()))
    }

    fn seconds(&self) -> Vec<u64> {
        self.0.lock().unwrap().iter().map(Duration::as_secs).collect()
    }
}

impl Sleeper for Recorder {
    fn sleep(&self, duration: Duration, _interrupted: &dyn Fn() -> bool) {
        self.0.lock().unwrap().push(duration);
    }
}

fn data(seed: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i.wrapping_mul(31) + usize::from(seed) * 7 + i / 251) as u8).collect()
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn manifest_file(path: &str, bytes: &[u8]) -> ManifestFile {
    ManifestFile { path: path.to_string(), size: bytes.len() as u64, sha256: sha(bytes), executable: false }
}

fn object_route(file: &ManifestFile) -> String {
    format!("/objects/{}/{}", &file.sha256[..2], file.sha256)
}

fn part_in<'a>(dir: &'a Dir, name: &'a str) -> Part<'a> {
    Part { dir, name }
}

fn object_path(dest: &Path, file: &ManifestFile) -> PathBuf {
    dest.join(&file.sha256[..2]).join(&file.sha256)
}

fn http_client() -> Http {
    Http::new("Test-Agent").unwrap()
}

fn brand() -> Brand {
    Brand::from_str(BRAND_EXAMPLE).unwrap()
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn fetch_objects(
    server: &Server,
    files: &[ManifestFile],
    dest: &Path,
    sleeper: &dyn Sleeper,
    cancel: &Cancel,
) -> Result<u64, Error> {
    let dest = Dir::open_root(dest).unwrap();
    download::download_objects_with(&http_client(), &server.root(), "objects/", files, &dest, &NullSink, cancel, sleeper)
}

// ---------------------------------------------------------------- site roots and transport

#[test]
fn site_root_normalizes_urls_and_folders() {
    assert_eq!(http::site_root("https://example.invalid/a").unwrap(), "https://example.invalid/a/");
    assert_eq!(http::site_root("http://example.invalid/a/").unwrap(), "http://example.invalid/a/");
    let dir = tempfile::tempdir().unwrap();
    let root = http::site_root(dir.path().to_str().unwrap()).unwrap();
    assert!(root.starts_with("file:///") && root.ends_with('/'), "{root}");
    assert_eq!(http::site_root(&root).unwrap(), root);
    assert!(matches!(http::site_root("ftp://example.invalid/"), Err(Error::Unsupported(_))));
    assert!(matches!(http::site_root("  "), Err(Error::InvalidArgs(_))));
    assert_eq!(http::join_url("https://example.invalid/", "/objects/ab"), "https://example.invalid/objects/ab");
}

#[test]
fn status_helpers_classify_failures() {
    for status in [403, 404, 410] {
        assert!(http::is_fatal_status(status));
    }
    for status in [0, 200, 400, 408, 429, 500, 502, 503] {
        assert!(!http::is_fatal_status(status));
    }
    let transient = Error::Http { status: 503, url: String::new(), message: String::new() };
    let fatal = Error::Http { status: 404, url: String::new(), message: String::new() };
    assert!(http::is_retryable(&transient) && !http::is_retryable(&fatal) && !http::is_retryable(&Error::Cancelled));
}

#[test]
fn get_bytes_sends_the_user_agent_and_maps_statuses() {
    let server = Server::start();
    server.route("/doc.json", Route::Data(b"{\"ok\":true}".to_vec()));
    server.route("/gone", Route::Status(410));
    server.route("/boom", Route::Status(500));
    let client = http_client();
    assert_eq!(client.user_agent(), format!("Test-Agent/{}", env!("CARGO_PKG_VERSION")));
    let cancel = Cancel::new();
    let url = |p: &str| format!("{}{p}", server.root());

    assert_eq!(client.get_bytes(&url("doc.json"), 1024, &cancel).unwrap(), b"{\"ok\":true}");
    assert_eq!(server.requests("/doc.json")[0].user_agent.as_deref(), Some(client.user_agent()));

    match client.get_bytes(&url("gone"), 1024, &cancel) {
        Err(Error::Http { status: 410, .. }) => {}
        other => panic!("{other:?}"),
    }
    match client.get_bytes(&url("boom"), 1024, &cancel) {
        Err(e @ Error::Http { status: 500, .. }) => assert!(http::is_retryable(&e)),
        other => panic!("{other:?}"),
    }
    match client.get_bytes(&url("missing"), 1024, &cancel) {
        Err(e @ Error::Http { status: 404, .. }) => assert!(!http::is_retryable(&e)),
        other => panic!("{other:?}"),
    }
    assert!(matches!(client.get_bytes(&url("doc.json"), 4, &cancel), Err(Error::Refused(_))));
    cancel.cancel();
    assert!(matches!(client.get_bytes(&url("doc.json"), 1024, &cancel), Err(Error::Cancelled)));
}

#[test]
fn transport_failure_is_status_zero() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let result = http_client().get_bytes(&format!("http://127.0.0.1:{port}/x"), 10, &Cancel::new());
    match result {
        Err(e @ Error::Http { status: 0, .. }) => assert!(http::is_retryable(&e)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn get_to_file_resumes_with_a_range_and_appends_on_206() {
    let server = Server::start();
    let body = data(1, 100_000);
    server.route("/f", Route::Data(body.clone()));
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("f.part");
    let folder = Dir::open_root(dir.path()).unwrap();
    fs::write(&part, &body[..40_000]).unwrap();
    let mut positions = Vec::new();
    let size = http_client()
        .get_to_file_with(&format!("{}f", server.root()), part_in(&folder, "f.part"), &|| false, &mut |p| positions.push(p))
        .unwrap();
    assert_eq!(size, 100_000);
    assert_eq!(fs::read(&part).unwrap(), body);
    assert_eq!(server.requests("/f")[0].range.as_deref(), Some("bytes=40000-"));
    assert_eq!(positions.first(), Some(&40_000));
    assert_eq!(positions.last(), Some(&100_000));
}

#[test]
fn get_to_file_restarts_when_the_server_ignores_the_range() {
    let server = Server::start();
    let body = data(2, 50_000);
    server.route("/f", Route::NoRange(body.clone()));
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("f.part");
    fs::write(&part, vec![0xAA; 10_000]).unwrap();
    let folder = Dir::open_root(dir.path()).unwrap();
    let size = http_client().get_to_file(&format!("{}f", server.root()), part_in(&folder, "f.part"), &Cancel::new()).unwrap();
    assert_eq!(size, 50_000);
    assert_eq!(fs::read(&part).unwrap(), body, "a 200 answer must replace the part, not extend it");
    assert_eq!(server.requests("/f")[0].range.as_deref(), Some("bytes=10000-"));
}

#[test]
fn get_to_file_handles_416() {
    let server = Server::start();
    let body = data(3, 20_000);
    server.route("/f", Route::Data(body.clone()));
    let dir = tempfile::tempdir().unwrap();
    let url = format!("{}f", server.root());
    let client = http_client();
    let folder = Dir::open_root(dir.path()).unwrap();

    let complete = dir.path().join("complete.part");
    fs::write(&complete, &body).unwrap();
    assert_eq!(client.get_to_file(&url, part_in(&folder, "complete.part"), &Cancel::new()).unwrap(), 20_000);
    assert_eq!(fs::read(&complete).unwrap(), body);
    assert_eq!(server.requests("/f").len(), 1, "a complete part needs no second request");

    let oversized = dir.path().join("oversized.part");
    fs::write(&oversized, data(9, 30_000)).unwrap();
    assert_eq!(client.get_to_file(&url, part_in(&folder, "oversized.part"), &Cancel::new()).unwrap(), 20_000);
    assert_eq!(fs::read(&oversized).unwrap(), body);
    let ranges: Vec<_> = server.requests("/f").iter().map(|s| s.range.clone()).collect();
    assert_eq!(ranges, [Some("bytes=20000-".to_string()), Some("bytes=30000-".to_string()), None]);
}

#[test]
fn get_to_file_reports_a_cut_body_and_keeps_the_part() {
    let server = Server::start();
    let body = data(4, 90_000);
    server.route("/f", Route::CutOnce { data: body.clone(), cut_at: 30_000, cuts: 1 });
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("f.part");
    let url = format!("{}f", server.root());
    let client = http_client();
    let folder = Dir::open_root(dir.path()).unwrap();
    match client.get_to_file(&url, part_in(&folder, "f.part"), &Cancel::new()) {
        Err(e @ Error::Http { status: 0, .. }) => assert!(http::is_retryable(&e)),
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read(&part).unwrap(), body[..30_000]);
    assert_eq!(client.get_to_file(&url, part_in(&folder, "f.part"), &Cancel::new()).unwrap(), 90_000);
    assert_eq!(fs::read(&part).unwrap(), body);
}

#[test]
fn file_urls_and_plain_folders_work_as_sites() {
    let site = tempfile::tempdir().unwrap();
    let body = data(5, 70_000);
    write(&site.path().join("objects/doc.bin"), &body);
    let client = http_client();
    let cancel = Cancel::new();
    for root in [site.path().to_str().unwrap().to_string(), format!("file://{}", site.path().display())] {
        let root = http::site_root(&root).unwrap();
        assert!(root.starts_with("file:///"));
        let url = http::join_url(&root, "objects/doc.bin");
        assert_eq!(client.get_bytes(&url, 100_000, &cancel).unwrap(), body);
        let out = tempfile::tempdir().unwrap();
        let part = out.path().join("doc.part");
        let folder = Dir::open_root(out.path()).unwrap();
        fs::write(&part, &body[..1000]).unwrap();
        assert_eq!(client.get_to_file(&url, part_in(&folder, "doc.part"), &cancel).unwrap(), 70_000);
        assert_eq!(fs::read(&part).unwrap(), body);
        assert_eq!(client.get_to_file(&url, part_in(&folder, "doc.part"), &cancel).unwrap(), 70_000);
        match client.get_bytes(&http::join_url(&root, "nope"), 10, &cancel) {
            Err(Error::Http { status: 404, .. }) => {}
            other => panic!("{other:?}"),
        }
    }
}

// ---------------------------------------------------------------- downloads

#[test]
fn objects_download_once_per_hash_across_workers() {
    let server = Server::start();
    server.set_delay(60);
    let dest = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    let mut expected_bytes = 0;
    for i in 0..24u8 {
        let bytes = data(i, 5_000 + usize::from(i) * 100);
        let file = manifest_file(&format!("client/f{i}.bin"), &bytes);
        server.route(&object_route(&file), Route::Data(bytes.clone()));
        expected_bytes += bytes.len() as u64;
        files.push(file);
    }
    let shared = data(99, 3_000);
    for name in ["client/a/dup1.bin", "client/b/dup2.bin", "client/dup3.bin"] {
        let file = manifest_file(name, &shared);
        server.route(&object_route(&file), Route::Data(shared.clone()));
        files.push(file);
    }
    expected_bytes += shared.len() as u64;
    let events = Mutex::new(Vec::new());
    let sink = FnSink(|e: Event| events.lock().unwrap().push(e));
    let sleeper = Recorder::new();
    let got = download::download_objects_with(
        &http_client(),
        &server.root(),
        "objects/",
        &files,
        &Dir::open_root(dest.path()).unwrap(),
        &sink,
        &Cancel::new(),
        &sleeper,
    )
    .unwrap();
    assert_eq!(got, expected_bytes);
    assert_eq!(server.total_requests(), 25, "24 unique objects plus one shared hash");
    for file in &files {
        assert_eq!(sha(&fs::read(object_path(dest.path(), file)).unwrap()), file.sha256);
        assert!(!object_path(dest.path(), file).with_extension("part").exists());
    }
    let peak = server.state.peak.load(Ordering::SeqCst);
    assert!((2..=8).contains(&peak), "peak concurrency {peak}");
    assert!(sleeper.seconds().is_empty());
    let events = events.into_inner().unwrap();
    let last = events.iter().rev().find_map(|e| match e {
        Event::Progress { done, total, .. } => Some((*done, *total)),
        _ => None,
    });
    assert_eq!(last, Some((expected_bytes, expected_bytes)));

    let again = fetch_objects(&server, &files, dest.path(), &sleeper, &Cancel::new()).unwrap();
    assert_eq!(again, 0, "complete objects are verified, not fetched again");
    assert_eq!(server.total_requests(), 25);
}

#[test]
fn objects_resume_a_partial_file() {
    let server = Server::start();
    let bytes = data(7, 200_000);
    let file = manifest_file("client/big.bin", &bytes);
    server.route(&object_route(&file), Route::Data(bytes.clone()));
    let dest = tempfile::tempdir().unwrap();
    let final_path = object_path(dest.path(), &file);
    fs::create_dir_all(final_path.parent().unwrap()).unwrap();
    let mut part_name = final_path.file_name().unwrap().to_os_string();
    part_name.push(".part");
    fs::write(final_path.with_file_name(part_name), &bytes[..120_000]).unwrap();
    let got =
        fetch_objects(&server, std::slice::from_ref(&file), dest.path(), &Recorder::new(), &Cancel::new()).unwrap();
    assert_eq!(got, 80_000);
    assert_eq!(fs::read(&final_path).unwrap(), bytes);
    assert_eq!(server.requests(&object_route(&file))[0].range.as_deref(), Some("bytes=120000-"));
}

#[test]
fn a_cut_body_is_retried_and_resumed() {
    let server = Server::start();
    let bytes = data(8, 120_000);
    let file = manifest_file("client/cut.bin", &bytes);
    server.route(&object_route(&file), Route::CutOnce { data: bytes.clone(), cut_at: 50_000, cuts: 2 });
    let dest = tempfile::tempdir().unwrap();
    let sleeper = Recorder::new();
    let got = fetch_objects(&server, std::slice::from_ref(&file), dest.path(), &sleeper, &Cancel::new()).unwrap();
    assert_eq!(got, 120_000);
    assert_eq!(fs::read(object_path(dest.path(), &file)).unwrap(), bytes);
    assert_eq!(sleeper.seconds(), [2, 4]);
    let ranges: Vec<_> = server.requests(&object_route(&file)).iter().map(|s| s.range.clone()).collect();
    assert_eq!(ranges, [None, Some("bytes=50000-".to_string()), Some("bytes=100000-".to_string())]);
}

#[test]
fn transient_server_errors_back_off_and_succeed() {
    let server = Server::start();
    let bytes = data(10, 4_000);
    let file = manifest_file("client/flaky.bin", &bytes);
    server.route(&object_route(&file), Route::FailThen { status: 500, fails: 3, data: bytes.clone() });
    let dest = tempfile::tempdir().unwrap();
    let sleeper = Recorder::new();
    fetch_objects(&server, std::slice::from_ref(&file), dest.path(), &sleeper, &Cancel::new()).unwrap();
    assert_eq!(sleeper.seconds(), [2, 4, 8]);
    assert_eq!(server.requests(&object_route(&file)).len(), 4);
}

#[test]
fn five_failed_attempts_give_up_after_2_4_8_16_seconds() {
    let server = Server::start();
    let bytes = data(11, 1_000);
    let file = manifest_file("client/down.bin", &bytes);
    server.route(&object_route(&file), Route::Status(503));
    let dest = tempfile::tempdir().unwrap();
    let sleeper = Recorder::new();
    match fetch_objects(&server, std::slice::from_ref(&file), dest.path(), &sleeper, &Cancel::new()) {
        Err(Error::Http { status: 503, .. }) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(sleeper.seconds(), [2, 4, 8, 16]);
    assert_eq!(server.requests(&object_route(&file)).len(), 5);
}

#[test]
fn fatal_statuses_stop_at_once() {
    for status in [403u16, 404, 410] {
        let server = Server::start();
        let bytes = data(12, 1_000);
        let file = manifest_file("client/x.bin", &bytes);
        server.route(&object_route(&file), Route::Status(status));
        let dest = tempfile::tempdir().unwrap();
        let sleeper = Recorder::new();
        match fetch_objects(&server, std::slice::from_ref(&file), dest.path(), &sleeper, &Cancel::new()) {
            Err(Error::Http { status: got, .. }) => assert_eq!(got, status),
            other => panic!("{other:?}"),
        }
        assert!(sleeper.seconds().is_empty());
        assert_eq!(server.total_requests(), 1);
        assert!(!object_path(dest.path(), &file).exists());
    }
}

#[test]
fn corrupt_data_is_discarded_and_reported_after_the_retries() {
    let server = Server::start();
    let wanted = data(13, 6_000);
    let file = manifest_file("client/bad.bin", &wanted);
    server.route(&object_route(&file), Route::Data(data(14, 6_000)));
    let dest = tempfile::tempdir().unwrap();
    let sleeper = Recorder::new();
    match fetch_objects(&server, std::slice::from_ref(&file), dest.path(), &sleeper, &Cancel::new()) {
        Err(Error::HashMismatch { .. }) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(sleeper.seconds(), [2, 4, 8, 16]);
    let final_path = object_path(dest.path(), &file);
    assert!(!final_path.exists());
    assert!(fs::read_dir(final_path.parent().unwrap()).unwrap().next().is_none(), "no part may stay behind");
}

#[test]
fn hostile_hashes_are_rejected_before_any_request() {
    let server = Server::start();
    let dest = tempfile::tempdir().unwrap();
    let file = ManifestFile { path: "client/x".into(), size: 1, sha256: "../../etc/passwd".into(), executable: false };
    assert!(matches!(
        fetch_objects(&server, &[file], dest.path(), &Recorder::new(), &Cancel::new()),
        Err(Error::Manifest(_))
    ));
    assert_eq!(server.total_requests(), 0);
}

#[test]
fn cancel_keeps_finished_objects_and_the_part_for_resume() {
    let server = Server::start();
    let small = data(20, 2_000);
    let big = data(21, 1_200_000);
    let small_file = manifest_file("client/small.bin", &small);
    let big_file = manifest_file("client/big.bin", &big);
    server.route(&object_route(&small_file), Route::Data(small.clone()));
    server.route(&object_route(&big_file), Route::Slow(big.clone()));
    let dest = tempfile::tempdir().unwrap();
    let files = [small_file.clone(), big_file.clone()];
    let cancel = Cancel::new();
    let small_final = object_path(dest.path(), &small_file);
    let sink = {
        let cancel = cancel.clone();
        let small_final = small_final.clone();
        FnSink(move |e: Event| {
            if matches!(e, Event::Progress { done, .. } if done >= 300_000) && small_final.exists() {
                cancel.cancel();
            }
        })
    };
    let result = download::download_objects_with(
        &http_client(),
        &server.root(),
        "objects/",
        &files,
        &Dir::open_root(dest.path()).unwrap(),
        &sink,
        &cancel,
        &Recorder::new(),
    );
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(fs::read(&small_final).unwrap(), small);
    let big_final = object_path(dest.path(), &big_file);
    let mut part_name = big_final.file_name().unwrap().to_os_string();
    part_name.push(".part");
    let part = big_final.with_file_name(part_name);
    assert!(!big_final.exists());
    let kept = fs::metadata(&part).unwrap().len();
    assert!(kept > 0 && kept < big.len() as u64, "kept {kept}");

    let got = fetch_objects(&server, &files, dest.path(), &Recorder::new(), &Cancel::new()).unwrap();
    assert_eq!(got, big.len() as u64 - kept);
    assert_eq!(fs::read(&big_final).unwrap(), big);
    assert!(!part.exists());
    assert_eq!(server.requests(&object_route(&big_file)).last().unwrap().range, Some(format!("bytes={kept}-")));
}

#[test]
fn objects_download_from_a_plain_folder_site() {
    let site = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for i in 0..5u8 {
        let bytes = data(30 + i, 10_000 + usize::from(i));
        let file = manifest_file(&format!("client/g{i}"), &bytes);
        write(&site.path().join("objects").join(&file.sha256[..2]).join(&file.sha256), &bytes);
        files.push(file);
    }
    let root = http::site_root(site.path().to_str().unwrap()).unwrap();
    let got =
        download::download_objects(&http_client(), &root, "objects/", &files, &Dir::open_root(dest.path()).unwrap(), &NullSink, &Cancel::new())
            .unwrap();
    assert_eq!(got, files.iter().map(|f| f.size).sum::<u64>());
    for file in &files {
        assert_eq!(sha(&fs::read(object_path(dest.path(), file)).unwrap()), file.sha256);
    }
    let missing = ManifestFile { path: "client/none".into(), size: 3, sha256: sha(b"nope"), executable: false };
    match download::download_objects(
        &http_client(),
        &root,
        "objects/",
        &[missing],
        &Dir::open_root(dest.path()).unwrap(),
        &NullSink,
        &Cancel::new(),
    ) {
        Err(Error::Http { status: 404, .. }) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn archive_downloads_resume_and_verify() {
    let server = Server::start();
    let bytes = data(40, 300_000);
    let archive = ArchiveInfo {
        name: "pack-1.0.7z".into(),
        path: "releases/1.0/pack-1.0.7z".into(),
        size: bytes.len() as u64,
        sha256: sha(&bytes),
    };
    server.route("/releases/1.0/pack-1.0.7z", Route::Data(bytes.clone()));
    let dest = tempfile::tempdir().unwrap();
    fs::write(dest.path().join("pack-1.0.7z.part"), &bytes[..100_000]).unwrap();
    let sleeper = Recorder::new();
    let path = download::download_archive_with(
        &http_client(),
        &server.root(),
        &archive,
        &Dir::open_root(dest.path()).unwrap(),
        &NullSink,
        &Cancel::new(),
        &sleeper,
    )
    .unwrap();
    assert_eq!(path, dest.path().join("pack-1.0.7z"));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!dest.path().join("pack-1.0.7z.part").exists());
    assert_eq!(server.requests("/releases/1.0/pack-1.0.7z")[0].range.as_deref(), Some("bytes=100000-"));

    let again = download::download_archive_with(
        &http_client(),
        &server.root(),
        &archive,
        &Dir::open_root(dest.path()).unwrap(),
        &NullSink,
        &Cancel::new(),
        &sleeper,
    )
    .unwrap();
    assert_eq!(again, path);
    assert_eq!(server.total_requests(), 1, "a verified archive is reused");

    let bad = ArchiveInfo { sha256: sha(b"other"), ..archive.clone() };
    let other_dest = tempfile::tempdir().unwrap();
    match download::download_archive_with(
        &http_client(),
        &server.root(),
        &bad,
        &Dir::open_root(other_dest.path()).unwrap(),
        &NullSink,
        &Cancel::new(),
        &sleeper,
    ) {
        Err(Error::HashMismatch { .. }) => {}
        other => panic!("{other:?}"),
    }
    assert!(fs::read_dir(other_dest.path()).unwrap().next().is_none());

    let unsafe_name = ArchiveInfo { name: "../escape.7z".into(), ..archive };
    assert!(matches!(
        download::download_archive(
            &http_client(),
            &server.root(),
            &unsafe_name,
            &Dir::open_root(dest.path()).unwrap(),
            &NullSink,
            &Cancel::new()
        ),
        Err(Error::UnsafePath(_))
    ));
}

// ---------------------------------------------------------------- apply

const OLD_VERSION: &str = "1.0.0";
const NEW_VERSION: &str = "1.1.0";

struct Fixture {
    root: tempfile::TempDir,
    brand: Brand,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture { root: tempfile::tempdir().unwrap(), brand: brand() }
    }

    fn install(&self) -> PathBuf {
        self.root.path().join("install")
    }

    fn stage(&self) -> PathBuf {
        self.install().join(".download/stage/run1")
    }

    fn old_marker(&self) -> InstallMarker {
        InstallMarker { made_by: self.brand.product_id.clone(), id: "old-id".into(), version: OLD_VERSION.into() }
    }

    fn new_marker(&self) -> InstallMarker {
        InstallMarker { made_by: self.brand.product_id.clone(), id: "new-id".into(), version: NEW_VERSION.into() }
    }

    fn put_installed(&self, rel: &str, bytes: &[u8]) {
        write(&self.install().join(rel), bytes);
    }

    fn stage_file(&self, rel: &str, bytes: &[u8]) -> ManifestFile {
        write(&self.stage().join(rel), bytes);
        manifest_file(rel, bytes)
    }

    fn manifest(&self, files: &[ManifestFile]) -> ReleaseManifest {
        ReleaseManifest {
            schema_version: SCHEMA_VERSION,
            product: self.brand.product_id.clone(),
            name: "Test".into(),
            version: NEW_VERSION.into(),
            complete: true,
            launcher_min: None,
            objects_base: "objects/".into(),
            components: Components {
                client: ClientComponent {
                    version: "1".into(),
                    revision: "r".into(),
                    exe: "client/d2r-client.exe".into(),
                    platform: "windows".into(),
                },
                server: ServerComponent {
                    version: "1".into(),
                    revision: "r".into(),
                    exe: "client/d2-server.exe".into(),
                },
                mods: Vec::new(),
            },
            launch: LaunchConfig::default(),
            d2r: None,
            empty_dirs: Vec::new(),
            archive: None,
            launcher: Default::default(),
            file_count: files.len() as u64,
            total_size: files.iter().map(|f| f.size).sum(),
            files: files.to_vec(),
        }
    }

    fn run(
        &self,
        plan: &InstallPlan,
        manifest: &ReleaseManifest,
        sink: &dyn Sink,
        cancel: &Cancel,
    ) -> Result<(ApplyResult, InstalledRecord), Error> {
        apply::apply(&self.install(), &self.stage(), plan, manifest, &self.brand, &self.new_marker(), sink, cancel)
    }
}

fn plan(fetch: &[ManifestFile], keep: &[ManifestFile]) -> InstallPlan {
    InstallPlan { fetch: fetch.to_vec(), keep: keep.to_vec(), ..Default::default() }
}

fn read(path: PathBuf) -> Vec<u8> {
    fs::read(path).unwrap()
}

#[test]
fn marker_round_trips_and_is_absent_when_missing() {
    let fx = Fixture::new();
    fs::create_dir_all(fx.install()).unwrap();
    assert_eq!(apply::read_marker(&fx.install()).unwrap(), None);
    apply::write_marker(&fx.install(), &fx.old_marker()).unwrap();
    assert_eq!(apply::read_marker(&fx.install()).unwrap(), Some(fx.old_marker()));
    apply::write_marker(&fx.install(), &fx.new_marker()).unwrap();
    assert_eq!(apply::read_marker(&fx.install()).unwrap(), Some(fx.new_marker()));
    assert!(!fx.install().join(format!("{MARKER_FILE}.tmp")).exists());
    fs::write(fx.install().join(MARKER_FILE), "not json").unwrap();
    assert!(matches!(apply::read_marker(&fx.install()), Err(Error::Json(_))));
}

#[test]
fn apply_installs_replaces_removes_and_writes_the_marker_last() {
    let fx = Fixture::new();
    fx.put_installed("client/d2r-client.exe", b"old client");
    fx.put_installed("client/gone/old.dat", b"retired");
    fx.put_installed("client/kept.dat", b"unchanged");
    fx.put_installed("client/own-note.txt", b"the player's");
    fx.put_installed("client/d2r-saves/hero.d2s", b"SAVE");
    fx.put_installed("client/mods/mods-state.json", b"{\"state\":1}");
    apply::write_marker(&fx.install(), &fx.old_marker()).unwrap();

    let client = fx.stage_file("client/d2r-client.exe", b"new client");
    let added = fx.stage_file("client/mods/m1/mod.toml", b"id = 'm1'");
    let kept = manifest_file("client/kept.dat", b"unchanged");
    let mut p = plan(&[client.clone(), added.clone()], std::slice::from_ref(&kept));
    p.remove = vec![
        "client/gone/old.dat".into(),
        "client/d2r-saves/hero.d2s".into(),
        "client/kept.dat".into(),
        "client/own-note.txt".into(),
    ];
    p.foreign = vec!["client/own-note.txt".into()];
    p.empty_dirs = vec!["client/logs".into()];
    let manifest = fx.manifest(&[client.clone(), added.clone(), kept.clone()]);

    let marker_ids = Mutex::new(Vec::new());
    let install = fx.install();
    let sink = FnSink(|e: Event| {
        if matches!(e, Event::Progress { .. }) {
            marker_ids.lock().unwrap().push(apply::read_marker(&install).unwrap().unwrap().id);
        }
    });
    let (result, record) = fx.run(&p, &manifest, &sink, &Cancel::new()).unwrap();

    let ids = marker_ids.into_inner().unwrap();
    assert!(!ids.is_empty() && ids.iter().all(|id| id == "old-id"), "the marker changed before the end: {ids:?}");
    assert_eq!(apply::read_marker(&fx.install()).unwrap(), Some(fx.new_marker()));
    assert_eq!(result, ApplyResult { written: 2, removed: 1, kept: 1, foreign: vec!["client/own-note.txt".into()] });
    assert_eq!(read(fx.install().join("client/d2r-client.exe")), b"new client");
    assert_eq!(read(fx.install().join("client/mods/m1/mod.toml")), b"id = 'm1'");
    assert_eq!(read(fx.install().join("client/kept.dat")), b"unchanged");
    assert_eq!(read(fx.install().join("client/own-note.txt")), b"the player's");
    assert_eq!(read(fx.install().join("client/d2r-saves/hero.d2s")), b"SAVE");
    assert_eq!(read(fx.install().join("client/mods/mods-state.json")), b"{\"state\":1}");
    assert!(!fx.install().join("client/gone").exists(), "the emptied folder is pruned");
    assert!(fx.install().join("client/logs").is_dir());
    assert!(!fx.install().join(".download").exists());

    assert_eq!(record.version, NEW_VERSION);
    assert_eq!(record.marker_id, "new-id");
    let paths: Vec<_> = record.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["client/d2r-client.exe", "client/kept.dat", "client/mods/m1/mod.toml"]);
    for file in &record.files {
        let on_disk = read(fx.install().join(&file.path));
        assert_eq!((file.size, file.sha256.clone()), (on_disk.len() as u64, sha(&on_disk)), "{}", file.path);
        assert!(file.mtime > 1_000_000_000, "{}", file.path);
    }
}

#[test]
fn a_failure_rolls_everything_back_in_reverse() {
    let fx = Fixture::new();
    fx.put_installed("client/a.bin", b"old a");
    fx.put_installed("client/retire.bin", b"retire me");
    fx.put_installed("client/blocked", b"x");
    fs::remove_file(fx.install().join("client/blocked")).unwrap();
    fs::create_dir_all(fx.install().join("client/blocked")).unwrap();
    apply::write_marker(&fx.install(), &fx.old_marker()).unwrap();

    let a = fx.stage_file("client/a.bin", b"new a");
    let fresh = fx.stage_file("client/newdir/deep/fresh.bin", b"fresh");
    let blocked = fx.stage_file("client/blocked", b"cannot replace a folder");
    let mut p = plan(&[a.clone(), fresh.clone(), blocked.clone()], &[]);
    p.remove = vec!["client/retire.bin".into()];
    let manifest = fx.manifest(&[a, fresh, blocked]);
    let result = fx.run(&p, &manifest, &NullSink, &Cancel::new());
    assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");

    assert_eq!(read(fx.install().join("client/a.bin")), b"old a");
    assert_eq!(read(fx.install().join("client/retire.bin")), b"retire me");
    assert!(fx.install().join("client/blocked").is_dir());
    assert!(!fx.install().join("client/newdir").exists(), "created folders are removed again");
    assert_eq!(apply::read_marker(&fx.install()).unwrap(), Some(fx.old_marker()));
    assert_eq!(read(fx.stage().join("client/a.bin")), b"new a", "the staged file is handed back for a retry");
}

#[test]
fn a_cancel_after_the_removals_started_restores_the_removed_files() {
    let fx = Fixture::new();
    fx.put_installed("client/a.bin", b"old a");
    fx.put_installed("client/r1.bin", b"r1");
    fx.put_installed("client/sub/r2.bin", b"r2");
    apply::write_marker(&fx.install(), &fx.old_marker()).unwrap();
    let a = fx.stage_file("client/a.bin", b"new a");
    let mut p = plan(std::slice::from_ref(&a), &[]);
    p.remove = vec!["client/r1.bin".into(), "client/sub/r2.bin".into()];
    let manifest = fx.manifest(std::slice::from_ref(&a));
    let cancel = Cancel::new();
    let sink = {
        let cancel = cancel.clone();
        FnSink(move |e: Event| {
            if matches!(&e, Event::Progress { label, .. } if label == "client/r1.bin") {
                cancel.cancel();
            }
        })
    };
    assert!(matches!(fx.run(&p, &manifest, &sink, &cancel), Err(Error::Cancelled)));
    assert_eq!(read(fx.install().join("client/a.bin")), b"old a");
    assert_eq!(read(fx.install().join("client/r1.bin")), b"r1");
    assert_eq!(read(fx.install().join("client/sub/r2.bin")), b"r2");
    assert_eq!(apply::read_marker(&fx.install()).unwrap(), Some(fx.old_marker()));
}

#[test]
fn bad_staged_files_are_refused_before_anything_changes() {
    let fx = Fixture::new();
    fx.put_installed("client/a.bin", b"old a");
    let a = fx.stage_file("client/a.bin", b"new a");
    let b = fx.stage_file("client/b.bin", b"new b");
    let manifest = fx.manifest(&[a.clone(), b.clone()]);

    let wrong_hash = ManifestFile { sha256: sha(b"something else"), ..b.clone() };
    assert!(matches!(
        fx.run(&plan(&[a.clone(), wrong_hash], &[]), &manifest, &NullSink, &Cancel::new()),
        Err(Error::HashMismatch { .. })
    ));
    let wrong_size = ManifestFile { size: b.size + 1, ..b.clone() };
    assert!(matches!(
        fx.run(&plan(&[a.clone(), wrong_size], &[]), &manifest, &NullSink, &Cancel::new()),
        Err(Error::SizeMismatch { .. })
    ));
    let unstaged = manifest_file("client/c.bin", b"never staged");
    assert!(matches!(
        fx.run(&plan(&[a.clone(), unstaged], &[]), &manifest, &NullSink, &Cancel::new()),
        Err(Error::Io(_))
    ));
    let missing_kept = manifest_file("client/lost.bin", b"lost");
    assert!(matches!(
        fx.run(&plan(std::slice::from_ref(&a), &[missing_kept]), &manifest, &NullSink, &Cancel::new()),
        Err(Error::Refused(_))
    ));
    assert_eq!(read(fx.install().join("client/a.bin")), b"old a");
    assert!(!fx.install().join("client/b.bin").exists());
}

#[test]
fn hostile_paths_and_player_data_are_refused() {
    let fx = Fixture::new();
    for bad in [
        "../outside",
        "/abs",
        "client//x",
        "client/./x",
        "client\\x",
        "C:/x",
        ".launcher-install.json",
        ".download/stage",
    ] {
        let file = ManifestFile { path: bad.into(), size: 1, sha256: sha(b"x"), executable: false };
        let manifest = fx.manifest(std::slice::from_ref(&file));
        assert!(
            matches!(
                fx.run(&plan(std::slice::from_ref(&file), &[]), &manifest, &NullSink, &Cancel::new()),
                Err(Error::UnsafePath(_))
            ),
            "{bad}"
        );
    }
    for player in ["client/d2r-saves/hero.d2s", "client/1.14d-saves/x", "client/mods/mods-state.json"] {
        let file = fx.stage_file(player, b"shipped");
        let manifest = fx.manifest(std::slice::from_ref(&file));
        assert!(
            matches!(
                fx.run(&plan(std::slice::from_ref(&file), &[]), &manifest, &NullSink, &Cancel::new()),
                Err(Error::ForbiddenContent(_))
            ),
            "{player}"
        );
    }
    let foreign = InstallMarker { made_by: "another-product".into(), id: "x".into(), version: "1".into() };
    let manifest = fx.manifest(&[]);
    let result = apply::apply(
        &fx.install(),
        &fx.stage(),
        &plan(&[], &[]),
        &manifest,
        &fx.brand,
        &foreign,
        &NullSink,
        &Cancel::new(),
    );
    assert!(matches!(result, Err(Error::Refused(_))));
}

#[test]
fn removals_never_touch_foreign_listed_or_player_files() {
    let fx = Fixture::new();
    fx.put_installed("client/foreign.txt", b"f");
    fx.put_installed("client/still-shipped.dat", b"s");
    fx.put_installed("client/d2r-saves/hero.d2s", b"SAVE");
    fx.put_installed("client/mods/old-mod/mod.toml", b"old");
    fx.put_installed("client/mods/old-mod/extra.cfg", b"user edit");
    let shipped = fx.stage_file("client/still-shipped.dat", b"s2");
    let mut p = plan(std::slice::from_ref(&shipped), &[]);
    p.remove = vec![
        "client/foreign.txt".into(),
        "client/still-shipped.dat".into(),
        "client/d2r-saves/hero.d2s".into(),
        "client/mods/old-mod/mod.toml".into(),
        "client/mods".into(),
    ];
    p.foreign = vec!["client/foreign.txt".into()];
    let manifest = fx.manifest(std::slice::from_ref(&shipped));
    let (result, _) = fx.run(&p, &manifest, &NullSink, &Cancel::new()).unwrap();
    assert_eq!(result.removed, 1);
    assert_eq!(read(fx.install().join("client/foreign.txt")), b"f");
    assert_eq!(read(fx.install().join("client/still-shipped.dat")), b"s2");
    assert_eq!(read(fx.install().join("client/d2r-saves/hero.d2s")), b"SAVE");
    assert!(!fx.install().join("client/mods/old-mod/mod.toml").exists());
    assert_eq!(
        read(fx.install().join("client/mods/old-mod/extra.cfg")),
        b"user edit",
        "a folder with other files stays"
    );
}

#[test]
fn pruning_stops_at_declared_empty_dirs() {
    let fx = Fixture::new();
    fx.put_installed("client/cache/old.bin", b"old");
    fx.put_installed("client/other/old.bin", b"old");
    let keep_file = fx.stage_file("client/new.bin", b"n");
    let mut p = plan(std::slice::from_ref(&keep_file), &[]);
    p.remove = vec!["client/cache/old.bin".into(), "client/other/old.bin".into()];
    p.empty_dirs = vec!["client/cache".into()];
    let manifest = fx.manifest(std::slice::from_ref(&keep_file));
    fx.run(&p, &manifest, &NullSink, &Cancel::new()).unwrap();
    assert!(fx.install().join("client/cache").is_dir());
    assert!(!fx.install().join("client/other").exists());
}

#[cfg(unix)]
mod links {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn links_in_the_install_tree_are_refused_and_never_followed() {
        let fx = Fixture::new();
        let outside = fx.root.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("precious.txt"), b"precious").unwrap();
        fx.put_installed("client/a.bin", b"old a");
        fs::create_dir_all(fx.install().join("client")).unwrap();
        symlink(&outside, fx.install().join("client/mods")).unwrap();
        symlink(outside.join("precious.txt"), fx.install().join("client/linked.bin")).unwrap();
        let a = fx.stage_file("client/a.bin", b"new a");
        let manifest = fx.manifest(std::slice::from_ref(&a));

        let through_dir = fx.stage_file("client/mods/evil.dll", b"evil");
        let result = fx.run(&plan(&[a.clone(), through_dir.clone()], &[]), &manifest, &NullSink, &Cancel::new());
        assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");

        let onto_link = fx.stage_file("client/linked.bin", b"overwrite");
        let result = fx.run(&plan(&[a.clone(), onto_link], &[]), &manifest, &NullSink, &Cancel::new());
        assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");

        let mut removing = plan(std::slice::from_ref(&a), &[]);
        removing.remove = vec!["client/linked.bin".into()];
        assert!(matches!(fx.run(&removing, &manifest, &NullSink, &Cancel::new()), Err(Error::Refused(_))));

        let mut dirs = plan(std::slice::from_ref(&a), &[]);
        dirs.empty_dirs = vec!["client/mods/sub".into()];
        assert!(matches!(fx.run(&dirs, &manifest, &NullSink, &Cancel::new()), Err(Error::Refused(_))));

        assert_eq!(read(outside.join("precious.txt")), b"precious");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        assert_eq!(read(fx.install().join("client/a.bin")), b"old a", "nothing was applied");
    }

    #[test]
    fn a_staged_link_is_refused() {
        let fx = Fixture::new();
        let secret = fx.root.path().join("secret.txt");
        fs::write(&secret, b"top secret").unwrap();
        fs::create_dir_all(fx.stage().join("client")).unwrap();
        symlink(&secret, fx.stage().join("client/a.bin")).unwrap();
        let file = manifest_file("client/a.bin", b"top secret");
        let manifest = fx.manifest(std::slice::from_ref(&file));
        let result = fx.run(&plan(&[file], &[]), &manifest, &NullSink, &Cancel::new());
        assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");
        assert!(!fx.install().join("client/a.bin").exists());
    }

    #[test]
    fn uninstall_refuses_links_too() {
        let fx = Fixture::new();
        let outside = fx.root.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("x.bin"), b"x").unwrap();
        fs::create_dir_all(fx.install().join("client")).unwrap();
        symlink(&outside, fx.install().join("client/mods")).unwrap();
        let record = InstalledRecord {
            version: "1".into(),
            marker_id: "m".into(),
            launch: LaunchConfig::default(),
            files: vec![InstalledFileRecord { path: "client/mods/x.bin".into(), size: 1, mtime: 0, sha256: sha(b"x") }],
        };
        assert!(matches!(
            apply::remove_installed(&fx.install(), &record, &fx.brand, &NullSink),
            Err(Error::Refused(_))
        ));
        assert_eq!(read(outside.join("x.bin")), b"x");
    }
}

#[test]
fn remove_installed_keeps_player_data_and_foreign_files() {
    let fx = Fixture::new();
    fx.put_installed("client/d2r-client.exe", b"c");
    fx.put_installed("client/mods/m1/mod.toml", b"m");
    fx.put_installed("client/d2r-saves/hero.d2s", b"SAVE");
    fx.put_installed("client/own.txt", b"mine");
    apply::write_marker(&fx.install(), &fx.old_marker()).unwrap();
    let record = InstalledRecord {
        version: "1".into(),
        marker_id: "old-id".into(),
        launch: LaunchConfig::default(),
        files: ["client/d2r-client.exe", "client/mods/m1/mod.toml", "client/d2r-saves/hero.d2s", "client/missing.bin"]
            .iter()
            .map(|p| InstalledFileRecord { path: (*p).into(), size: 0, mtime: 0, sha256: String::new() })
            .collect(),
    };
    apply::remove_installed(&fx.install(), &record, &fx.brand, &NullSink).unwrap();
    assert!(!fx.install().join("client/d2r-client.exe").exists());
    assert!(!fx.install().join("client/mods").exists());
    assert_eq!(read(fx.install().join("client/d2r-saves/hero.d2s")), b"SAVE");
    assert_eq!(read(fx.install().join("client/own.txt")), b"mine");
    assert_eq!(apply::read_marker(&fx.install()).unwrap(), None);

    let empty = Fixture::new();
    empty.put_installed("client/a.bin", b"a");
    let only = InstalledRecord {
        version: "1".into(),
        marker_id: "m".into(),
        launch: LaunchConfig::default(),
        files: vec![InstalledFileRecord { path: "client/a.bin".into(), size: 1, mtime: 0, sha256: sha(b"a") }],
    };
    apply::remove_installed(&empty.install(), &only, &empty.brand, &NullSink).unwrap();
    assert!(!empty.install().exists(), "an install folder left empty goes away");
}

// ---------------------------------------------------------------- self-update

fn entry(version: &str, bytes: &[u8]) -> LauncherEntry {
    LauncherEntry {
        version: version.into(),
        path: "launcher/linux-x64/new-launcher".into(),
        size: bytes.len() as u64,
        sha256: sha(bytes),
    }
}

#[test]
fn needs_update_requires_newer_and_different() {
    let current = sha(b"current");
    let newer = entry("1.2.0", b"new");
    assert!(selfupdate::needs_update(&newer, "1.1.9", &current).unwrap());
    assert!(selfupdate::needs_update(&entry("v2.0.0", b"new"), "1.9.9", &current).unwrap());
    assert!(!selfupdate::needs_update(
        &LauncherEntry { sha256: current.to_uppercase(), ..newer.clone() },
        "1.1.9",
        &current
    )
    .unwrap());
    assert!(!selfupdate::needs_update(&newer, "1.2.0", &current).unwrap());
    assert!(!selfupdate::needs_update(&newer, "1.3.0", &current).unwrap());
    assert!(!selfupdate::needs_update(&entry("1.2.0-beta.1", b"new"), "1.2.0", &current).unwrap());
    assert!(matches!(selfupdate::needs_update(&entry("soon", b"new"), "1.0.0", &current), Err(Error::Manifest(_))));
}

fn exe_fixture(dir: &Path, content: &[u8]) -> PathBuf {
    let exe = dir.join("launcher-bin");
    fs::write(&exe, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    }
    exe
}

#[test]
fn self_update_swaps_the_binary_and_keeps_its_name() {
    let server = Server::start();
    let new_bytes = data(50, 150_000);
    server.route("/launcher/linux-x64/new-launcher", Route::Data(new_bytes.clone()));
    let dir = tempfile::tempdir().unwrap();
    let exe = exe_fixture(dir.path(), b"old launcher");
    fs::write(dir.path().join("launcher-bin.download"), &new_bytes[..10_000]).unwrap();
    let sleeper = Recorder::new();
    let report = selfupdate::self_update_with(
        &http_client(),
        &server.root(),
        &entry("99.0.0", &new_bytes),
        &exe,
        &NullSink,
        &Cancel::new(),
        &sleeper,
    )
    .unwrap();
    assert!(report.updated && report.restart_required);
    assert_eq!(report.latest.as_deref(), Some("99.0.0"));
    assert_eq!(report.current, env!("CARGO_PKG_VERSION"));
    assert_eq!(read(exe.clone()), new_bytes);
    assert_eq!(read(dir.path().join("launcher-bin.old")), b"old launcher");
    assert!(!dir.path().join("launcher-bin.download").exists());
    assert_eq!(server.requests("/launcher/linux-x64/new-launcher")[0].range.as_deref(), Some("bytes=10000-"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&exe).unwrap().permissions().mode() & 0o777, 0o755);
    }
    selfupdate::cleanup_old(&exe);
    assert!(!dir.path().join("launcher-bin.old").exists());
    assert_eq!(read(exe), new_bytes);
    selfupdate::cleanup_old(&dir.path().join("launcher-bin"));
}

#[test]
fn self_update_does_nothing_when_not_newer_or_identical() {
    let server = Server::start();
    let dir = tempfile::tempdir().unwrap();
    let exe = exe_fixture(dir.path(), b"same bytes");
    let same_sha = entry("99.0.0", b"same bytes");
    let older = entry("0.0.1", b"other bytes");
    for candidate in [same_sha, older] {
        let report =
            selfupdate::self_update(&http_client(), &server.root(), &candidate, &exe, &NullSink, &Cancel::new())
                .unwrap();
        assert!(!report.updated && !report.restart_required, "{report:?}");
    }
    assert_eq!(server.total_requests(), 0);
    assert_eq!(read(exe), b"same bytes");
}

#[test]
fn self_update_failures_leave_the_running_binary_alone() {
    let server = Server::start();
    let new_bytes = data(51, 5_000);
    let dir = tempfile::tempdir().unwrap();
    let exe = exe_fixture(dir.path(), b"old launcher");
    let sleeper = Recorder::new();
    let go = |entry: &LauncherEntry| {
        selfupdate::self_update_with(&http_client(), &server.root(), entry, &exe, &NullSink, &Cancel::new(), &sleeper)
    };

    assert!(matches!(go(&entry("99.0.0", &new_bytes)), Err(Error::Http { status: 404, .. })));

    server.route("/launcher/linux-x64/new-launcher", Route::Data(data(52, 5_000)));
    assert!(matches!(go(&entry("99.0.0", &new_bytes)), Err(Error::HashMismatch { .. })));
    assert!(!dir.path().join("launcher-bin.download").exists());

    let unsafe_entry = LauncherEntry { path: "../x".into(), ..entry("99.0.0", &new_bytes) };
    assert!(matches!(go(&unsafe_entry), Err(Error::UnsafePath(_))));
    assert_eq!(read(exe), b"old launcher");
    assert!(!dir.path().join("launcher-bin.old").exists());
}

#[test]
fn a_failed_swap_puts_the_old_binary_back() {
    let dir = tempfile::tempdir().unwrap();
    let exe = exe_fixture(dir.path(), b"old launcher");
    let new = dir.path().join("launcher-bin.download");
    fs::write(&new, b"new launcher").unwrap();
    let calls = AtomicUsize::new(0);
    let result = selfupdate::swap_binary_with(&exe, &new, &|from, to| {
        if calls.fetch_add(1, Ordering::SeqCst) == 1 {
            return Err(std::io::Error::other("simulated failure"));
        }
        fs::rename(from, to)
    });
    assert!(matches!(result, Err(Error::Io(_))));
    assert_eq!(calls.load(Ordering::SeqCst), 3, "old to .old, new in (fails), old back");
    assert_eq!(read(exe.clone()), b"old launcher");
    assert!(!dir.path().join("launcher-bin.old").exists());
    assert_eq!(read(new.clone()), b"new launcher");

    selfupdate::swap_binary(&exe, &new).unwrap();
    assert_eq!(read(exe.clone()), b"new launcher");
    assert_eq!(read(dir.path().join("launcher-bin.old")), b"old launcher");

    fs::write(&new, b"third").unwrap();
    selfupdate::swap_binary(&exe, &new).unwrap();
    assert_eq!(read(dir.path().join("launcher-bin.old")), b"new launcher", "a stale .old is replaced");
}

#[cfg(unix)]
#[test]
fn apply_and_prelaunch_set_unix_executable_bits_on_native_binaries_and_flagged_files() {
    use std::os::unix::fs::PermissionsExt;

    let fx = Fixture::new();
    let client = fx.stage_file("client/d2r-client", b"\x7fELFclient");
    let server = fx.stage_file("client/d2-server", b"\x7fELFserver");
    let shader = fx.stage_file("client/dxbc-shader-translator", b"\x7fELFshader");
    let win_exe = fx.stage_file("client/d2r-client.exe", b"MZwin");
    let mut custom_exec = fx.stage_file("client/helper.sh", b"#!/bin/sh\n");
    custom_exec.executable = true;

    // Ensure staged files start without execute bits (0644), matching 7z extraction.
    for rel in [
        "client/d2r-client",
        "client/d2-server",
        "client/dxbc-shader-translator",
        "client/d2r-client.exe",
        "client/helper.sh",
    ] {
        fs::set_permissions(fx.stage().join(rel), fs::Permissions::from_mode(0o644)).unwrap();
    }

    let manifest_files = vec![client.clone(), server.clone(), shader.clone(), win_exe.clone(), custom_exec.clone()];
    let manifest = fx.manifest(&manifest_files);
    let plan = InstallPlan { fetch: manifest_files.clone(), ..Default::default() };
    apply::apply(&fx.install(), &fx.stage(), &plan, &manifest, &fx.brand, &fx.new_marker(), &NullSink, &Cancel::new())
        .unwrap();

    for exec_rel in [
        "client/d2r-client",
        "client/d2-server",
        "client/dxbc-shader-translator",
        "client/helper.sh",
    ] {
        let mode = fs::metadata(fx.install().join(exec_rel)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755, "{exec_rel} should be 0755 after apply");
    }
    let win_mode = fs::metadata(fx.install().join("client/d2r-client.exe")).unwrap().permissions().mode() & 0o777;
    assert_eq!(win_mode & 0o111, 0, "Windows .exe should remain non-executable on Unix");

    // Pre-existing 0644 binaries (e.g. kept on update or prior install before Play) are healed to 0755.
    for rel in ["client/d2r-client", "client/d2-server", "client/dxbc-shader-translator"] {
        fs::set_permissions(fx.install().join(rel), fs::Permissions::from_mode(0o644)).unwrap();
    }
    let keep_plan = InstallPlan { keep: manifest_files, ..Default::default() };
    apply::apply(&fx.install(), &fx.stage(), &keep_plan, &manifest, &fx.brand, &fx.new_marker(), &NullSink, &Cancel::new())
        .unwrap();
    for rel in ["client/d2r-client", "client/d2-server", "client/dxbc-shader-translator"] {
        let mode = fs::metadata(fx.install().join(rel)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755, "{rel} should be healed to 0755 when kept");
    }

    // Direct pre-launch healer fixes 0644 -> 0755 and refuses symlinks.
    fs::set_permissions(fx.install().join("client/d2r-client"), fs::Permissions::from_mode(0o644)).unwrap();
    apply::ensure_native_executables(&fx.install()).unwrap();
    let healed = fs::metadata(fx.install().join("client/d2r-client")).unwrap().permissions().mode() & 0o777;
    assert_eq!(healed, 0o755);

    let outside = fx.root.path().join("outside-target");
    fs::write(&outside, b"x").unwrap();
    fs::remove_file(fx.install().join("client/d2-server")).unwrap();
    std::os::unix::fs::symlink(&outside, fx.install().join("client/d2-server")).unwrap();
    assert!(matches!(apply::ensure_native_executables(&fx.install()), Err(Error::Refused(_))));
}
