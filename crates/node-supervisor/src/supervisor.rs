use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::net::Ipv6Addr;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::{NodeConfig, DEFAULT_LISTEN_PORT};
use crate::discovery::DiscoveredPaths;
use crate::enrollment::{
    BundleFileEnrollmentProvider, CommunityEnrollmentStubProvider, EnrollmentProvider,
    EnrollmentRequest,
};
use crate::error::{Error, Result};
use crate::identity::ensure_node_identity;
use crate::reachability::{
    is_global_unicast_ipv6, probe_reachability, ReachabilityReport, ReachabilityStatus,
};
use crate::staging::sync_staged_server;

pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(13);
pub const LOG_RING_CAPACITY: usize = 500;

const MAX_ADVERTISE_IPV6_ADDRS: usize = 4;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const EXIT_CODE_SUPERSEDED: i32 = 75;
const EXIT_CODE_WELCOME_TIMEOUT: i32 = 76;
const EXIT_CODE_VERSION_REFUSED: i32 = 78;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStream {
    System,
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub timestamp_unix_secs: u64,
    pub stream: LogStream,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeState {
    Stopped,
    Starting,
    Running,
    Draining,
    Error(String),
}

impl NodeState {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Draining)
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Stopped => "Stopped",
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Draining => "Draining",
            Self::Error(_) => "Error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkState {
    Disconnected,
    Connecting,
    Listening,
    Linked,
    Refused(String),
    Draining,
}

impl LinkState {
    pub fn label(&self) -> String {
        match self {
            Self::Disconnected => "Disconnected".to_owned(),
            Self::Connecting => "Connecting".to_owned(),
            Self::Listening => "Listening".to_owned(),
            Self::Linked => "Linked".to_owned(),
            Self::Refused(reason) => format!("Refused: {reason}"),
            Self::Draining => "Draining".to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct NodeStatus {
    pub state: NodeState,
    pub pid: Option<u32>,
    pub identity_fp: Option<String>,
    pub node_id: Option<String>,
    pub gsid: Option<u32>,
    pub region: String,
    pub label: String,
    pub listen_port: u16,
    pub active_games: u32,
    pub active_players: u32,
    pub last_save_flush: Option<String>,
    pub link_state: LinkState,
    pub reachability: ReachabilityReport,
    pub last_error: Option<String>,
    pub logs: VecDeque<LogEntry>,
    pub exit_code: Option<i32>,
}

impl Default for NodeStatus {
    fn default() -> Self {
        Self {
            state: NodeState::Stopped,
            pid: None,
            identity_fp: None,
            node_id: None,
            gsid: None,
            region: String::new(),
            label: String::new(),
            listen_port: DEFAULT_LISTEN_PORT,
            active_games: 0,
            active_players: 0,
            last_save_flush: None,
            link_state: LinkState::Disconnected,
            reachability: ReachabilityReport {
                status: ReachabilityStatus::Checking,
                global_ipv6_addrs: Vec::new(),
                listen_port: DEFAULT_LISTEN_PORT,
                detail: "Not checked yet.".to_owned(),
            },
            last_error: None,
            logs: VecDeque::with_capacity(LOG_RING_CAPACITY),
            exit_code: None,
        }
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl NodeStatus {
    pub fn push_log(&mut self, stream: LogStream, line: impl Into<String>) {
        while self.logs.len() >= LOG_RING_CAPACITY {
            self.logs.pop_front();
        }
        self.logs.push_back(LogEntry {
            timestamp_unix_secs: unix_now_secs(),
            stream,
            line: line.into(),
        });
    }
}

#[derive(Debug, Clone)]
pub struct ServeRealmArgsInput<'a> {
    pub config: &'a NodeConfig,
    pub d2r_dir: &'a Path,
    pub mods_dir: Option<&'a Path>,
    pub identity_base: &'a Path,
    pub bundle_path: &'a Path,
    pub gsid: u32,
    pub advertise_ipv6: &'a [Ipv6Addr],
}

pub fn build_serve_realm_args(input: &ServeRealmArgsInput<'_>) -> Vec<OsString> {
    let mut args = Vec::with_capacity(32);
    if let Some(mods_dir) = input.mods_dir {
        args.push(OsString::from("--mods-dir"));
        args.push(mods_dir.as_os_str().to_owned());
    }

    let (eff_slots, seats_per_game) = input.config.effective_slots_and_seats();
    let listen_port = input.config.listen_port;

    for flag in [
        "serve-realm",
        "--d2r",
        "--shared-stash",
        "--write-saves",
        "--live-world",
        "--quic-only",
        "--realm-proof",
    ] {
        args.push(OsString::from(flag));
    }

    args.push(OsString::from("--quic-identity"));
    args.push(input.identity_base.as_os_str().to_owned());
    args.push(OsString::from("--data-dir"));
    args.push(input.d2r_dir.as_os_str().to_owned());
    args.push(OsString::from("--gsid"));
    args.push(OsString::from(input.gsid.to_string()));
    args.push(OsString::from("--game-id"));
    args.push(OsString::from("1"));
    args.push(OsString::from("--game-count"));
    args.push(OsString::from("unlimited"));
    args.push(OsString::from("--game-slots"));
    args.push(OsString::from(eff_slots.to_string()));
    args.push(OsString::from("--seats"));
    args.push(OsString::from(seats_per_game.to_string()));
    args.push(OsString::from("--listen"));
    args.push(OsString::from(format!("[::]:{listen_port}")));

    let mut advertised = Vec::with_capacity(MAX_ADVERTISE_IPV6_ADDRS);
    for &ip in input.advertise_ipv6 {
        if !is_global_unicast_ipv6(ip) || advertised.contains(&ip) {
            continue;
        }
        args.push(OsString::from("--advertise"));
        args.push(OsString::from(format!("[{ip}]:{listen_port}")));
        advertised.push(ip);
        if advertised.len() >= MAX_ADVERTISE_IPV6_ADDRS {
            break;
        }
    }

    args.push(OsString::from("--link-bundle"));
    args.push(input.bundle_path.as_os_str().to_owned());
    args.push(OsString::from("--exit-on-input-end"));

    args
}

fn is_hub_link_refusal(lower: &str) -> bool {
    lower.contains("hub refused")
        || lower.contains("version refused")
        || lower.contains("hello refused")
        || lower.contains("link refused")
}

fn is_save_failure(lower: &str) -> bool {
    lower.contains("did not commit")
        || lower.contains("failed")
        || lower.contains("refused")
        || lower.contains("abort")
        || lower.contains("error")
}

pub fn parse_server_log_line(status: &mut NodeStatus, stream: LogStream, line: &str) {
    status.push_log(stream, line);
    let lower = line.to_ascii_lowercase();

    if lower.contains("realm quic listening") || lower.contains("listening on") {
        if !matches!(
            status.link_state,
            LinkState::Draining | LinkState::Linked | LinkState::Refused(_)
        ) {
            status.link_state = LinkState::Listening;
        }
    } else if (lower.contains("hub welcome")
        || lower.contains("link welcome")
        || lower.contains("linked to hub"))
        && !matches!(status.link_state, LinkState::Draining)
    {
        status.link_state = LinkState::Linked;
    }

    if lower.contains("save")
        && (lower.contains("flush") || lower.contains("commit"))
        && !is_save_failure(&lower)
    {
        status.last_save_flush = Some(line.trim().to_owned());
    }

    if lower.contains("refused")
        || lower.contains("failed")
        || lower.contains("did not commit")
        || lower.contains("aborting")
        || lower.contains("aborted")
        || lower.contains("superseded")
    {
        let trimmed = line.trim().to_owned();
        status.last_error = Some(trimmed.clone());
        if is_hub_link_refusal(&lower) && !matches!(status.link_state, LinkState::Draining) {
            status.link_state = LinkState::Refused(trimmed);
        }
    }
}

#[derive(Clone)]
pub struct StartParams {
    pub config: NodeConfig,
    pub discovered: DiscoveredPaths,
    pub enrollment: Option<Arc<dyn EnrollmentProvider>>,
    pub drain_timeout: Duration,
}

impl fmt::Debug for StartParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartParams")
            .field("config", &self.config)
            .field("discovered", &self.discovered)
            .field("enrollment", &self.enrollment.as_ref().map(|p| p.name()))
            .field("drain_timeout", &self.drain_timeout)
            .finish()
    }
}

impl StartParams {
    pub fn new(config: NodeConfig, discovered: DiscoveredPaths) -> Self {
        Self {
            config,
            discovered,
            enrollment: None,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
        }
    }
}

type DoneSignal = Arc<(Mutex<bool>, Condvar)>;

struct WorkerSlot {
    handle: JoinHandle<()>,
    done: DoneSignal,
}

struct DoneGuard(DoneSignal);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
        *finished = true;
        cvar.notify_all();
    }
}

type OnChangeCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
struct SupervisorContext {
    status: Arc<Mutex<NodeStatus>>,
    stop_flag: Arc<AtomicBool>,
    on_change: Option<OnChangeCallback>,
}

impl SupervisorContext {
    fn notify(&self) {
        if let Some(cb) = &self.on_change {
            cb();
        }
    }

    fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut NodeStatus),
    {
        {
            let mut guard = self.status.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut guard);
        }
        self.notify();
    }

    fn stop_requested(&self) -> bool {
        self.stop_flag.load(Ordering::SeqCst)
    }

    fn fail(&self, message: impl Into<String>) {
        let message = message.into();
        self.update(|st| {
            st.pid = None;
            st.state = NodeState::Error(message.clone());
            st.link_state = LinkState::Disconnected;
            st.last_error = Some(message.clone());
            st.push_log(LogStream::System, format!("Error: {message}"));
        });
    }
}

pub struct NodeSupervisor {
    status: Arc<Mutex<NodeStatus>>,
    stop_flag: Arc<AtomicBool>,
    worker: Mutex<Option<WorkerSlot>>,
    on_change: Option<OnChangeCallback>,
}

impl Default for NodeSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeSupervisor {
    pub fn new() -> Self {
        Self::build(None)
    }

    pub fn with_on_change(cb: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::build(Some(cb))
    }

    fn build(on_change: Option<OnChangeCallback>) -> Self {
        Self {
            status: Arc::new(Mutex::new(NodeStatus::default())),
            stop_flag: Arc::new(AtomicBool::new(false)),
            worker: Mutex::new(None),
            on_change,
        }
    }

    pub fn status_handle(&self) -> Arc<Mutex<NodeStatus>> {
        Arc::clone(&self.status)
    }

    pub fn status_snapshot(&self) -> NodeStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_active(&self) -> bool {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .is_active()
    }

    pub fn set_reachability(&self, report: ReachabilityReport) {
        {
            let mut guard = self.status.lock().unwrap_or_else(|e| e.into_inner());
            guard.reachability = report;
        }
        if let Some(cb) = &self.on_change {
            cb();
        }
    }

    pub fn start(&self, params: StartParams) -> Result<()> {
        let mut worker_guard = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = worker_guard.take() {
            if slot.handle.is_finished() {
                let _ = slot.handle.join();
            } else {
                *worker_guard = Some(slot);
                return Err(Error::Process("node supervisor is already active".to_owned()));
            }
        }

        if self.is_active() {
            return Err(Error::Process("node supervisor is already active".to_owned()));
        }

        self.stop_flag.store(false, Ordering::SeqCst);

        {
            let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
            st.state = NodeState::Starting;
            st.pid = None;
            st.identity_fp = None;
            st.node_id = None;
            st.gsid = None;
            st.region = params.config.region.clone();
            st.label = params.config.label.clone();
            st.listen_port = params.config.listen_port;
            st.active_games = 0;
            st.active_players = 0;
            st.last_save_flush = None;
            st.link_state = LinkState::Disconnected;
            st.reachability = ReachabilityReport {
                status: ReachabilityStatus::Checking,
                global_ipv6_addrs: Vec::new(),
                listen_port: params.config.listen_port,
                detail: "Checking reachability...".to_owned(),
            };
            st.last_error = None;
            st.exit_code = None;
            st.logs.clear();
            st.push_log(LogStream::System, "Starting node supervisor...");
        }

        let done: DoneSignal = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_done = Arc::clone(&done);
        let ctx = SupervisorContext {
            status: Arc::clone(&self.status),
            stop_flag: Arc::clone(&self.stop_flag),
            on_change: self.on_change.clone(),
        };

        let spawn_result = thread::Builder::new()
            .name("node-supervisor".to_owned())
            .spawn(move || {
                let _done_guard = DoneGuard(thread_done);
                run_supervisor(ctx, params);
            });

        let handle = match spawn_result {
            Ok(handle) => handle,
            Err(e) => {
                let msg = format!("failed to spawn node-supervisor thread: {e}");
                {
                    let mut st = self.status.lock().unwrap_or_else(|g| g.into_inner());
                    st.state = NodeState::Error(msg.clone());
                    st.last_error = Some(msg.clone());
                    st.push_log(LogStream::System, format!("Error: {msg}"));
                }
                drop(worker_guard);
                if let Some(cb) = &self.on_change {
                    cb();
                }
                return Err(Error::Process(msg));
            }
        };

        *worker_guard = Some(WorkerSlot { handle, done });
        drop(worker_guard);
        if let Some(cb) = &self.on_change {
            cb();
        }
        Ok(())
    }

    pub fn request_drain_and_stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }

    pub fn drain_and_stop_blocking(&self, timeout: Duration) -> bool {
        self.stop_flag.store(true, Ordering::SeqCst);

        let done = {
            let worker_guard = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            worker_guard.as_ref().map(|slot| Arc::clone(&slot.done))
        };

        let Some(done) = done else {
            return true;
        };

        let deadline = Instant::now() + timeout;
        let (lock, cvar) = &*done;
        let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !*finished {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, wait_res) = cvar
                .wait_timeout(finished, remaining)
                .unwrap_or_else(|e| e.into_inner());
            finished = guard;
            if wait_res.timed_out() && !*finished {
                return false;
            }
        }
        drop(finished);

        let slot = {
            let mut worker_guard = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            match worker_guard.as_ref() {
                Some(s) if Arc::ptr_eq(&s.done, &done) => worker_guard.take(),
                _ => None,
            }
        };
        if let Some(slot) = slot {
            let _ = slot.handle.join();
        }
        true
    }
}

impl Drop for NodeSupervisor {
    fn drop(&mut self) {
        if self.is_active() {
            let _ = self.drain_and_stop_blocking(DEFAULT_DRAIN_TIMEOUT + Duration::from_secs(2));
        } else {
            let slot = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(slot) = slot {
                let _ = slot.handle.join();
            }
        }
    }
}

fn spawn_log_reader<R: Read + Send + 'static>(
    name: &'static str,
    reader: R,
    stream: LogStream,
    ctx: SupervisorContext,
) -> Option<JoinHandle<()>> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let mut buf_reader = BufReader::new(reader);
            let mut raw = Vec::new();
            loop {
                raw.clear();
                match buf_reader.read_until(b'\n', &mut raw) {
                    Ok(0) => break,
                    Ok(_) => {
                        while matches!(raw.last(), Some(b'\n' | b'\r')) {
                            raw.pop();
                        }
                        let line = String::from_utf8_lossy(&raw).into_owned();
                        ctx.update(|st| parse_server_log_line(st, stream, &line));
                    }
                    Err(_) => break,
                }
            }
        })
        .ok()
}

fn abort_if_stopped(ctx: &SupervisorContext) -> bool {
    if ctx.stop_requested() {
        ctx.update(|st| {
            st.pid = None;
            st.state = NodeState::Stopped;
            st.link_state = LinkState::Disconnected;
            st.push_log(LogStream::System, "Stop requested before launch; node stopped.");
        });
        true
    } else {
        false
    }
}

fn apply_exit_status(ctx: &SupervisorContext, exit_status: ExitStatus, drain_timed_out: bool) {
    let code = exit_status.code();
    ctx.update(|st| {
        st.pid = None;
        st.exit_code = code;

        if drain_timed_out {
            let msg = "Drain timed out; server terminated".to_owned();
            st.state = NodeState::Error(msg.clone());
            st.link_state = LinkState::Disconnected;
            st.last_error = Some(msg.clone());
            st.push_log(LogStream::System, msg);
            return;
        }

        match code {
            Some(0) => {
                st.state = NodeState::Stopped;
                st.link_state = LinkState::Disconnected;
                st.push_log(LogStream::System, "Server stopped cleanly (exit code 0).");
            }
            Some(EXIT_CODE_SUPERSEDED) => {
                let msg = "Node superseded by another instance (exit code 75)".to_owned();
                st.state = NodeState::Error(msg.clone());
                st.link_state = LinkState::Disconnected;
                st.last_error = Some(msg.clone());
                st.push_log(LogStream::System, msg);
            }
            Some(EXIT_CODE_WELCOME_TIMEOUT) => {
                let msg = "Hub did not welcome this node in time (exit code 76)".to_owned();
                st.state = NodeState::Error(msg.clone());
                st.link_state = LinkState::Disconnected;
                st.last_error = Some(msg.clone());
                st.push_log(LogStream::System, msg);
            }
            Some(EXIT_CODE_VERSION_REFUSED) => {
                let msg = "Hub refused this node's version (exit code 78)".to_owned();
                st.state = NodeState::Error(msg.clone());
                st.link_state = LinkState::Refused(msg.clone());
                st.last_error = Some(msg.clone());
                st.push_log(LogStream::System, msg);
            }
            Some(other) => {
                let msg = format!("Server exited unexpectedly with code {other}");
                st.state = NodeState::Error(msg.clone());
                st.link_state = LinkState::Disconnected;
                st.last_error = Some(msg.clone());
                st.push_log(LogStream::System, msg);
            }
            None => {
                let msg = "Server terminated by signal".to_owned();
                st.state = NodeState::Error(msg.clone());
                st.link_state = LinkState::Disconnected;
                st.last_error = Some(msg.clone());
                st.push_log(LogStream::System, msg);
            }
        }
    });
}

fn run_supervisor(ctx: SupervisorContext, params: StartParams) {
    let d2r_dir = match params
        .config
        .d2r_dir_override
        .clone()
        .or_else(|| params.discovered.d2r_dir.clone())
    {
        Some(dir) if dir.is_dir() => dir,
        Some(dir) => {
            ctx.fail(format!("D2R data directory does not exist: {}", dir.display()));
            return;
        }
        None => {
            ctx.fail("D2R data directory is not configured or detected");
            return;
        }
    };

    let mods_dir = match params.config.mods_dir_override.clone() {
        Some(dir) if dir.is_dir() => Some(dir),
        Some(dir) => {
            ctx.fail(format!("mods directory does not exist: {}", dir.display()));
            return;
        }
        None => params.discovered.mods_dir.clone().filter(|d| d.is_dir()),
    };

    let Some(source_server_exe) = params.discovered.source_server_exe.clone() else {
        ctx.fail("d2-server executable was not found in the launcher install directory");
        return;
    };

    if abort_if_stopped(&ctx) {
        return;
    }

    let staged = match sync_staged_server(&source_server_exe, &params.discovered.node_dir) {
        Ok(staged) => staged,
        Err(err) => {
            ctx.fail(err.to_string());
            return;
        }
    };
    ctx.update(|st| {
        let action = if staged.updated { "Staged updated" } else { "Verified staged" };
        st.push_log(
            LogStream::System,
            format!("{action} server binary at {}", staged.exe_path.display()),
        );
    });

    if abort_if_stopped(&ctx) {
        return;
    }

    let identity = match ensure_node_identity(&staged.exe_path, &params.discovered.identity_dir) {
        Ok(id) => id,
        Err(err) => {
            ctx.fail(err.to_string());
            return;
        }
    };
    ctx.update(|st| {
        st.identity_fp = Some(identity.fingerprint.clone());
        st.push_log(
            LogStream::System,
            format!("Node identity ready ({})", identity.fingerprint),
        );
    });

    if abort_if_stopped(&ctx) {
        return;
    }

    let req = EnrollmentRequest {
        identity: identity.clone(),
        config: params.config.clone(),
        realm_host: params.discovered.realm_host.clone(),
        mods_dir: mods_dir.clone(),
    };
    let enrolled = if let Some(provider) = params.enrollment.as_ref() {
        provider.enroll(&req)
    } else if let Some(bundle_path) = params.config.bundle_path.as_ref() {
        BundleFileEnrollmentProvider::new(bundle_path).enroll(&req)
    } else {
        CommunityEnrollmentStubProvider.enroll(&req)
    };
    let enrolled = match enrolled {
        Ok(res) => res,
        Err(err) => {
            ctx.fail(err.to_string());
            return;
        }
    };
    ctx.update(|st| {
        st.node_id = Some(enrolled.bundle.node_id.clone());
        st.gsid = Some(enrolled.bundle.gsid);
        st.push_log(
            LogStream::System,
            format!(
                "Enrolled node {} (gsid {}) via {}",
                enrolled.bundle.node_id,
                enrolled.bundle.gsid,
                enrolled.source.label()
            ),
        );
    });

    if abort_if_stopped(&ctx) {
        return;
    }

    let reachability = probe_reachability(params.config.listen_port);
    ctx.update(|st| {
        st.reachability = reachability.clone();
        st.push_log(
            LogStream::System,
            format!("Reachability: {} — {}", reachability.status.label(), reachability.detail),
        );
    });

    if abort_if_stopped(&ctx) {
        return;
    }

    let args = build_serve_realm_args(&ServeRealmArgsInput {
        config: &params.config,
        d2r_dir: &d2r_dir,
        mods_dir: mods_dir.as_deref(),
        identity_base: &identity.base_path,
        bundle_path: &enrolled.bundle_path,
        gsid: enrolled.bundle.gsid,
        advertise_ipv6: &reachability.global_ipv6_addrs,
    });

    let mut cmd = Command::new(&staged.exe_path);
    cmd.args(&args)
        .env_remove("D2_SERVER_DEV_MENU_ACCOUNTS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            ctx.fail(format!(
                "failed to launch staged server {}: {err}",
                staged.exe_path.display()
            ));
            return;
        }
    };

    let pid = child.id();
    ctx.update(|st| {
        st.pid = Some(pid);
        st.state = NodeState::Running;
        st.link_state = LinkState::Connecting;
        st.push_log(LogStream::System, format!("Launched d2-server (pid {pid})."));
    });

    let mut child_stdin = child.stdin.take();
    let stdout_handle = child
        .stdout
        .take()
        .and_then(|out| spawn_log_reader("node-stdout", out, LogStream::Stdout, ctx.clone()));
    let stderr_handle = child
        .stderr
        .take()
        .and_then(|err| spawn_log_reader("node-stderr", err, LogStream::Stderr, ctx.clone()));

    let mut draining_since: Option<Instant> = None;
    let mut drain_timed_out = false;

    let exit_result = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(err) => break Err(err),
        }

        if draining_since.is_none() && ctx.stop_requested() {
            draining_since = Some(Instant::now());
            ctx.update(|st| {
                st.state = NodeState::Draining;
                st.link_state = LinkState::Draining;
                st.push_log(
                    LogStream::System,
                    format!(
                        "Draining node via stdin EOF (timeout {:.1}s)...",
                        params.drain_timeout.as_secs_f64()
                    ),
                );
            });
            // Close child stdin to trigger --exit-on-input-end graceful save flush and Goodbye.
            drop(child_stdin.take());
        }

        if let Some(started) = draining_since {
            if started.elapsed() >= params.drain_timeout {
                drain_timed_out = true;
                ctx.update(|st| {
                    st.push_log(
                        LogStream::System,
                        "Drain timeout reached; escalating to forceful termination.",
                    );
                });
                let _ = child.kill();
                break child.wait();
            }
        }

        thread::sleep(POLL_INTERVAL);
    };

    drop(child_stdin);
    if let Some(handle) = stdout_handle {
        let _ = handle.join();
    }
    if let Some(handle) = stderr_handle {
        let _ = handle.join();
    }

    match exit_result {
        Ok(status) => apply_exit_status(&ctx, status, drain_timed_out),
        Err(err) => ctx.fail(format!("failed waiting for d2-server: {err}")),
    }
}
