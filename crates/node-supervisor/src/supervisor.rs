use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use launcher_core::brand::BrandRealm;

use crate::config::{NodeConfig, DEFAULT_LISTEN_PORT};
use crate::discovery::DiscoveredPaths;
use crate::enrollment::{
    BundleFileEnrollmentProvider, CookieProofInputs, EnrollmentCredentials, EnrollmentMode,
    EnrollmentProvider, EnrollmentRequest, EnrollmentResult, EnrollmentSource,
    QuicCommunityEnrollmentProvider, DEFAULT_RENEWAL_MARGIN_SECS,
};
use crate::error::{Error, Result};
pub use crate::identity::{scrub_child_env, SCRUBBED_PASSWORD_ENV_VARS};
use crate::identity::ensure_node_identity_with_scrub;
use crate::reachability::{
    is_global_unicast_ipv6, probe_reachability, ReachabilityReport, ReachabilityStatus,
};
use crate::staging::sync_staged_server;

pub const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_secs(13);
pub const LOG_RING_CAPACITY: usize = 500;

const MAX_ADVERTISE_IPV6_ADDRS: usize = 4;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// The server's exit codes with a meaning of their own. A headless host exits with the same one.
pub const EXIT_CODE_SUPERSEDED: i32 = 75;
pub const EXIT_CODE_WELCOME_TIMEOUT: i32 = 76;
pub const EXIT_CODE_VERSION_REFUSED: i32 = 78;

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
    pub enrollment_source: Option<EnrollmentSource>,
    pub enrolled_account: Option<String>,
    pub lease_expires_at_unix: Option<u64>,
    pub lease_renewals: u32,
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
            enrollment_source: None,
            enrolled_account: None,
            lease_expires_at_unix: None,
            lease_renewals: 0,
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

impl NodeStatus {
    /// Enrolled as a community node on a realm that sets no expiry.
    pub fn never_expires(&self) -> bool {
        self.enrollment_source == Some(EnrollmentSource::CommunityEnrollment)
            && self.lease_expires_at_unix.is_none()
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn format_lease_countdown(expires_at_unix: u64, now_unix: u64) -> String {
    if expires_at_unix <= now_unix {
        return "Expired".to_owned();
    }
    let remaining = expires_at_unix - now_unix;
    if remaining < 60 {
        return "< 1m".to_owned();
    }
    let total_mins = remaining / 60;
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

pub fn compute_next_renewal_unix(
    now_unix: u64,
    expires_at_unix: u64,
    margin_secs: u64,
) -> Option<u64> {
    if expires_at_unix <= now_unix {
        return Some(now_unix);
    }
    let remaining = expires_at_unix - now_unix;
    if remaining > margin_secs.saturating_mul(2) {
        Some(expires_at_unix.saturating_sub(margin_secs))
    } else {
        let delay = (remaining / 6)
            .saturating_mul(5)
            .saturating_add((remaining % 6) * 5 / 6)
            .max(1);
        Some(now_unix.saturating_add(delay))
    }
}

fn renewal_retry_backoff_secs(failures: u32, margin_secs: u64) -> u64 {
    if margin_secs <= 10 {
        match failures {
            0 | 1 => 1,
            _ => 2,
        }
    } else {
        match failures {
            0 | 1 => 300,
            2 => 600,
            _ => 900,
        }
    }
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
    pub enrollment_mode: EnrollmentMode,
    pub credentials: Option<EnrollmentCredentials>,
    pub realm: Option<BrandRealm>,
    pub install_dir: Option<PathBuf>,
    pub cookie_inputs: CookieProofInputs,
    pub realm_ca_pem_override: Option<Vec<u8>>,
    pub spki_pins_override: Vec<[u8; 32]>,
    pub renewal_margin: Option<Duration>,
    pub scrub_env_vars: Vec<String>,
}

impl fmt::Debug for StartParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartParams")
            .field("config", &self.config)
            .field("discovered", &self.discovered)
            .field("enrollment", &self.enrollment.as_ref().map(|p| p.name()))
            .field("drain_timeout", &self.drain_timeout)
            .field("enrollment_mode", &self.enrollment_mode)
            .field("credentials", &self.credentials)
            .field("realm", &self.realm)
            .field("install_dir", &self.install_dir)
            .field("cookie_inputs", &self.cookie_inputs)
            .field(
                "realm_ca_pem_override",
                &self.realm_ca_pem_override.as_ref().map(|b| format!("<{} bytes>", b.len())),
            )
            .field("spki_pins_override_len", &self.spki_pins_override.len())
            .field("renewal_margin", &self.renewal_margin)
            .field("scrub_env_vars", &self.scrub_env_vars)
            .finish()
    }
}

impl StartParams {
    pub fn new(config: NodeConfig, discovered: DiscoveredPaths) -> Self {
        let enrollment_mode = if config.bundle_path.is_some() {
            EnrollmentMode::BundleFile
        } else {
            EnrollmentMode::CommunityAutoEnroll
        };
        let realm = discovered.realm.clone();
        let install_dir = config
            .install_dir_override
            .clone()
            .or_else(|| discovered.install_dir.clone());
        let cookie_inputs = CookieProofInputs {
            cookie_path: discovered.cookie_path.clone(),
            machine_guid: discovered.machine_guid.clone(),
            volume_serial: discovered.volume_serial.clone(),
            wine_prefix: discovered.wine_prefix.clone(),
            d2r_dir: config
                .d2r_dir_override
                .clone()
                .or_else(|| discovered.d2r_dir.clone()),
        };
        Self {
            config,
            discovered,
            enrollment: None,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
            enrollment_mode,
            credentials: None,
            realm,
            install_dir,
            cookie_inputs,
            realm_ca_pem_override: None,
            spki_pins_override: Vec::new(),
            renewal_margin: None,
            scrub_env_vars: Vec::new(),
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
        self.fail_with_exit_code(message, None);
    }

    fn fail_with_exit_code(&self, message: impl Into<String>, exit_code: Option<i32>) {
        let message = message.into();
        self.update(|st| {
            st.pid = None;
            st.exit_code = exit_code;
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
            st.enrollment_source = None;
            st.enrolled_account = None;
            st.lease_expires_at_unix = None;
            st.lease_renewals = 0;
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
                let msg = "Node replaced by another instance or revoked by the realm (exit code 75)".to_owned();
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

struct LeaseRenewer {
    provider: Arc<dyn EnrollmentProvider>,
    request: EnrollmentRequest,
    margin_secs: u64,
    launched_node_id: String,
    launched_gsid: u32,
    launched_hub_addrs: Vec<SocketAddr>,
    next_renewal_unix: Option<u64>,
    failures: u32,
    cancel: Arc<AtomicBool>,
    in_flight: Option<mpsc::Receiver<Result<EnrollmentResult>>>,
    in_flight_handle: Option<JoinHandle<()>>,
}

impl LeaseRenewer {
    fn new(
        provider: Arc<dyn EnrollmentProvider>,
        request: EnrollmentRequest,
        initial: &EnrollmentResult,
        margin_secs: u64,
    ) -> Self {
        let now = unix_now_secs();
        let next_renewal_unix = initial
            .expires_at_unix
            .and_then(|exp| compute_next_renewal_unix(now, exp, margin_secs));
        Self {
            provider,
            request,
            margin_secs,
            launched_node_id: initial.bundle.node_id.clone(),
            launched_gsid: initial.bundle.gsid,
            launched_hub_addrs: initial.bundle.hub_addrs.clone(),
            next_renewal_unix,
            failures: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            in_flight: None,
            in_flight_handle: None,
        }
    }

    fn shutdown(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.in_flight = None;
        if let Some(handle) = self.in_flight_handle.take() {
            let _ = handle.join();
        }
    }

    fn record_failure(&mut self, ctx: &SupervisorContext, detail: &str) {
        self.failures = self.failures.saturating_add(1);
        let backoff = renewal_retry_backoff_secs(self.failures, self.margin_secs);
        self.next_renewal_unix = Some(unix_now_secs().saturating_add(backoff));
        ctx.update(|st| {
            st.push_log(
                LogStream::System,
                format!("Community node lease renewal failed (will retry): {detail}"),
            );
        });
    }

    fn tick(&mut self, ctx: &SupervisorContext, allow_spawn: bool) {
        let mut clear_rx = false;
        enum PollOutcome {
            None,
            Ok(EnrollmentResult),
            Err(String),
        }
        let outcome = if let Some(rx) = self.in_flight.as_ref() {
            match rx.try_recv() {
                Ok(Ok(renewed)) => {
                    clear_rx = true;
                    PollOutcome::Ok(renewed)
                }
                Ok(Err(err)) => {
                    clear_rx = true;
                    PollOutcome::Err(err.to_string())
                }
                Err(mpsc::TryRecvError::Empty) => PollOutcome::None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    clear_rx = true;
                    PollOutcome::Err("renewal worker terminated unexpectedly".to_owned())
                }
            }
        } else {
            PollOutcome::None
        };
        if clear_rx {
            self.in_flight = None;
            if let Some(handle) = self.in_flight_handle.take() {
                let _ = handle.join();
            }
        }

        match outcome {
            PollOutcome::None => {}
            PollOutcome::Ok(renewed) => {
                self.failures = 0;
                let now = unix_now_secs();
                let mut clock_skew_exp = None;
                self.next_renewal_unix = renewed.expires_at_unix.and_then(|exp| {
                    if exp <= now {
                        clock_skew_exp = Some(exp);
                        Some(now.saturating_add(renewal_retry_backoff_secs(1, self.margin_secs)))
                    } else {
                        compute_next_renewal_unix(now, exp, self.margin_secs)
                            .map(|t| t.max(now.saturating_add(1)))
                    }
                });
                let routing_changed = renewed.bundle.node_id != self.launched_node_id
                    || renewed.bundle.gsid != self.launched_gsid
                    || renewed.bundle.hub_addrs != self.launched_hub_addrs;
                ctx.update(|st| {
                    st.node_id = Some(renewed.bundle.node_id.clone());
                    st.gsid = Some(renewed.bundle.gsid);
                    st.lease_expires_at_unix = renewed.expires_at_unix;
                    if let Some(acct) = renewed.enrolled_account.clone() {
                        st.enrolled_account = Some(acct);
                    }
                    st.lease_renewals = st.lease_renewals.saturating_add(1);
                    let expires_label = renewed
                        .expires_at_unix
                        .map_or_else(|| "never".to_owned(), |exp| exp.to_string());
                    st.push_log(
                        LogStream::System,
                        format!(
                            "Renewed community node lease (node_id={}, gsid={}, expires_at={expires_label})",
                            renewed.bundle.node_id, renewed.bundle.gsid
                        ),
                    );
                    if let Some(exp) = clock_skew_exp {
                        st.push_log(
                            LogStream::System,
                            format!(
                                "Community node lease expiry ({exp}) is not ahead of local clock ({now}); backing off renewal to avoid rate limiting"
                            ),
                        );
                    }
                    if routing_changed {
                        st.push_log(
                            LogStream::System,
                            "Warning: renewed bundle changed hub routing (node_id/gsid/hub_addrs); restart the node to apply new hub routing.",
                        );
                    }
                });
            }
            PollOutcome::Err(detail) => {
                self.record_failure(ctx, &detail);
            }
        }

        if allow_spawn
            && self.in_flight.is_none()
            && self.next_renewal_unix.is_some_and(|target| unix_now_secs() >= target)
        {
            let (tx, rx) = mpsc::sync_channel(1);
            let provider = Arc::clone(&self.provider);
            let mut renew_req = self.request.clone();
            renew_req.cancel = Some(Arc::clone(&self.cancel));
            match thread::Builder::new()
                .name("node-lease-renew".to_owned())
                .spawn(move || {
                    let res = provider.enroll(&renew_req);
                    let _ = tx.send(res);
                }) {
                Ok(handle) => {
                    self.in_flight = Some(rx);
                    self.in_flight_handle = Some(handle);
                }
                Err(err) => {
                    self.record_failure(ctx, &format!("failed to spawn renewal thread: {err}"));
                }
            }
        }
    }
}

impl Drop for LeaseRenewer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn fail_enrollment(ctx: &SupervisorContext, err: Error) {
    let exit_code = match &err {
        Error::EnrollmentRefused(_) => Some(EXIT_CODE_SUPERSEDED),
        _ => None,
    };
    ctx.fail_with_exit_code(err.to_string(), exit_code);
}

fn run_supervisor(ctx: SupervisorContext, mut params: StartParams) {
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

    let identity = match ensure_node_identity_with_scrub(
        &staged.exe_path,
        &params.discovered.identity_dir,
        &params.scrub_env_vars,
    ) {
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

    let provider: Arc<dyn EnrollmentProvider> = if let Some(custom) = params.enrollment.clone() {
        custom
    } else {
        match params.enrollment_mode {
            EnrollmentMode::BundleFile => {
                let Some(bundle_path) = params.config.bundle_path.as_ref() else {
                    ctx.fail("Bundle file enrollment mode requires a link bundle path");
                    return;
                };
                Arc::new(BundleFileEnrollmentProvider::new(bundle_path))
            }
            EnrollmentMode::CommunityAutoEnroll => Arc::new(QuicCommunityEnrollmentProvider::new()),
        }
    };

    let mut cookie_inputs = params.cookie_inputs.clone();
    if cookie_inputs.d2r_dir.is_none() {
        cookie_inputs.d2r_dir = Some(d2r_dir.clone());
    }

    let enroll_req = EnrollmentRequest {
        identity: identity.clone(),
        config: params.config.clone(),
        realm_host: params
            .realm
            .as_ref()
            .map(|r| r.host.clone())
            .or_else(|| params.discovered.realm_host.clone()),
        mods_dir: mods_dir.clone(),
        realm: params.realm.clone(),
        install_dir: params.install_dir.clone(),
        node_dir: params.discovered.node_dir.clone(),
        credentials: params.credentials.take(),
        cookie_inputs,
        realm_ca_pem_override: params.realm_ca_pem_override.clone(),
        spki_pins_override: params.spki_pins_override.clone(),
        cancel: Some(Arc::clone(&ctx.stop_flag)),
    };

    let enrolled = match provider.enroll(&enroll_req) {
        Ok(res) => res,
        Err(err) => {
            if abort_if_stopped(&ctx) {
                return;
            }
            fail_enrollment(&ctx, err);
            return;
        }
    };
    ctx.update(|st| {
        st.node_id = Some(enrolled.bundle.node_id.clone());
        st.gsid = Some(enrolled.bundle.gsid);
        st.enrollment_source = Some(enrolled.source.clone());
        st.enrolled_account = enrolled.enrolled_account.clone();
        st.lease_expires_at_unix = enrolled.expires_at_unix;
        let lease_suffix = match enrolled.expires_at_unix {
            Some(exp) => format!(
                ", lease expires in {}",
                format_lease_countdown(exp, unix_now_secs())
            ),
            None if st.never_expires() => ", no expiry".to_owned(),
            None => String::new(),
        };
        st.push_log(
            LogStream::System,
            format!(
                "Enrolled via {} (node_id={}, gsid={}{lease_suffix})",
                enrolled.source.label(),
                enrolled.bundle.node_id,
                enrolled.bundle.gsid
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
    scrub_child_env(&mut cmd, &params.scrub_env_vars);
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

    let renewal_margin_secs = params
        .renewal_margin
        .map_or(DEFAULT_RENEWAL_MARGIN_SECS, |d| d.as_secs());
    let mut lease_renewer = LeaseRenewer::new(provider, enroll_req, &enrolled, renewal_margin_secs);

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
            lease_renewer.cancel.store(true, Ordering::SeqCst);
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
        } else {
            lease_renewer.tick(&ctx, !ctx.stop_requested());
        }

        thread::sleep(POLL_INTERVAL);
    };

    lease_renewer.shutdown();
    drop(lease_renewer);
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use launcher_core::types::HostNodeSettings;

    use super::*;
    use crate::bundle::{LinkBundle, LINK_PROTOCOL_VERSION};
    use crate::identity::NodeIdentity;

    fn dummy_discovered() -> DiscoveredPaths {
        DiscoveredPaths {
            brand_product_id: "test-mod".into(),
            brand_display_name: "Test Mod".into(),
            realm_host: Some("realm.example.invalid".into()),
            realm: None,
            data_dir: PathBuf::from("/tmp/data"),
            node_dir: PathBuf::from("/tmp/data/node"),
            identity_dir: PathBuf::from("/tmp/data/node/identity"),
            d2r_dir: Some(PathBuf::from("/tmp/d2r")),
            d2r_build: None,
            install_dir: Some(PathBuf::from("/tmp/install")),
            install_version: None,
            mods_dir: None,
            source_server_exe: None,
            saved_host_settings: HostNodeSettings::default(),
            cookie_path: Some(PathBuf::from("/tmp/cookie.bin")),
            machine_guid: Some("11112222-3333-4444-5555-666677778888".into()),
            volume_serial: Some("CAFEBABE".into()),
            wine_prefix: None,
        }
    }

    fn sample_bundle(node_id: &str, gsid: u32) -> LinkBundle {
        LinkBundle {
            version: LINK_PROTOCOL_VERSION,
            node_id: node_id.to_owned(),
            gsid,
            hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
            hub_cert_sha256: [0xab; 32],
            node_cert_sha256: [0x01; 32],
            lease_ttl_ms: 30_000,
            fence_margin_ms: 5_000,
            heartbeat_ms: 2_000,
        }
    }

    fn sample_enroll_request() -> EnrollmentRequest {
        EnrollmentRequest {
            identity: NodeIdentity {
                base_path: PathBuf::from("/tmp/node"),
                cert_path: PathBuf::from("/tmp/node.crt"),
                key_path: PathBuf::from("/tmp/node.key"),
                fingerprint: "01".repeat(32),
            },
            config: NodeConfig::default(),
            realm_host: Some("realm.example.invalid".into()),
            mods_dir: None,
            realm: None,
            install_dir: None,
            node_dir: PathBuf::from("/tmp/node"),
            credentials: Some(EnrollmentCredentials::new("tester", "secret-pass")),
            cookie_inputs: CookieProofInputs::default(),
            realm_ca_pem_override: None,
            spki_pins_override: Vec::new(),
            cancel: None,
        }
    }

    #[test]
    fn compute_next_renewal_unix_handles_long_short_and_expired_leases() {
        let now = 1_700_000_000;
        assert_eq!(
            compute_next_renewal_unix(now, now + 24 * 3600, DEFAULT_RENEWAL_MARGIN_SECS),
            Some(now + 20 * 3600)
        );
        assert_eq!(
            compute_next_renewal_unix(now, now + 12, DEFAULT_RENEWAL_MARGIN_SECS),
            Some(now + 10)
        );
        assert_eq!(
            compute_next_renewal_unix(now, now + 6, DEFAULT_RENEWAL_MARGIN_SECS),
            Some(now + 5)
        );
        assert_eq!(
            compute_next_renewal_unix(now, now + 1, DEFAULT_RENEWAL_MARGIN_SECS),
            Some(now + 1)
        );
        assert_eq!(
            compute_next_renewal_unix(now, now, DEFAULT_RENEWAL_MARGIN_SECS),
            Some(now)
        );
        assert_eq!(
            compute_next_renewal_unix(now, now - 60, DEFAULT_RENEWAL_MARGIN_SECS),
            Some(now)
        );
    }

    #[test]
    fn format_lease_countdown_formats_all_ranges() {
        let now = 1_700_000_000;
        assert_eq!(
            format_lease_countdown(now + 23 * 3600 + 45 * 60 + 30, now),
            "23h 45m"
        );
        assert_eq!(format_lease_countdown(now + 12 * 60 + 5, now), "12m");
        assert_eq!(format_lease_countdown(now + 59, now), "< 1m");
        assert_eq!(format_lease_countdown(now + 1, now), "< 1m");
        assert_eq!(format_lease_countdown(now, now), "Expired");
        assert_eq!(format_lease_countdown(now - 10, now), "Expired");
    }

    #[test]
    fn start_params_debug_redacts_secrets() {
        let discovered = dummy_discovered();
        let mut params = StartParams::new(NodeConfig::default(), discovered);
        params.credentials = Some(EnrollmentCredentials::new(
            "host-account",
            "super-secret-password-999",
        ));
        params.cookie_inputs.machine_guid = Some("deadbeef-0000-1111-2222-333344445555".into());
        params.cookie_inputs.volume_serial = Some("F00DCAFE".into());
        params.scrub_env_vars.push("CUSTOM_PASSWORD_ENV".into());

        let dbg = format!("{params:?}");
        assert!(dbg.contains("host-account"), "{dbg}");
        assert!(dbg.contains("CUSTOM_PASSWORD_ENV"), "{dbg}");
        assert!(dbg.contains("<redacted>"), "{dbg}");
        assert!(!dbg.contains("super-secret-password-999"), "{dbg}");
        assert!(!dbg.contains("deadbeef-0000-1111-2222-333344445555"), "{dbg}");
        assert!(!dbg.contains("11112222-3333-4444-5555-666677778888"), "{dbg}");
        assert!(!dbg.contains("F00DCAFE"), "{dbg}");
        assert!(!dbg.contains("CAFEBABE"), "{dbg}");
    }

    struct MockRenewProvider {
        calls: AtomicU32,
        fail_first: bool,
        change_gsid: bool,
    }

    impl EnrollmentProvider for MockRenewProvider {
        fn name(&self) -> &'static str {
            "mock-renew"
        }

        fn enroll(&self, _req: &EnrollmentRequest) -> Result<EnrollmentResult> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_first && n == 0 {
                return Err(Error::Enrollment("transient hub timeout".into()));
            }
            let gsid = if self.change_gsid { 99 } else { 42 };
            Ok(EnrollmentResult {
                bundle: sample_bundle("node-a", gsid),
                bundle_path: PathBuf::from("/tmp/community.bundle"),
                source: EnrollmentSource::CommunityEnrollment,
                expires_at_unix: Some(unix_now_secs() + 600),
                enrolled_account: Some("tester".into()),
            })
        }
    }

    #[test]
    fn lease_renewer_retries_on_failure_and_updates_status_on_success() {
        let provider = Arc::new(MockRenewProvider {
            calls: AtomicU32::new(0),
            fail_first: true,
            change_gsid: true,
        });
        let initial = EnrollmentResult {
            bundle: sample_bundle("node-a", 42),
            bundle_path: PathBuf::from("/tmp/community.bundle"),
            source: EnrollmentSource::CommunityEnrollment,
            expires_at_unix: Some(unix_now_secs()),
            enrolled_account: Some("tester".into()),
        };
        let ctx = SupervisorContext {
            status: Arc::new(Mutex::new(NodeStatus {
                state: NodeState::Running,
                ..NodeStatus::default()
            })),
            stop_flag: Arc::new(AtomicBool::new(false)),
            on_change: None,
        };

        let mut renewer = LeaseRenewer::new(provider, sample_enroll_request(), &initial, 2);

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            renewer.tick(&ctx, true);
            let st = ctx.status.lock().unwrap();
            if st.lease_renewals >= 1 {
                break;
            }
            drop(st);
            thread::sleep(Duration::from_millis(25));
        }

        let st = ctx.status.lock().unwrap();
        assert_eq!(st.state, NodeState::Running);
        assert_eq!(st.lease_renewals, 1);
        assert_eq!(st.gsid, Some(99));
        assert!(st.lease_expires_at_unix.is_some());
        assert!(
            st.logs.iter().any(|e| e.line.contains("lease renewal failed (will retry)")),
            "expected failure retry warning in logs: {:?}",
            st.logs
        );
        assert!(
            st.logs.iter().any(|e| e.line.contains("Renewed community node lease")),
            "expected renewal success log: {:?}",
            st.logs
        );
        assert!(
            st.logs.iter().any(|e| e.line.contains("restart the node to apply new hub routing")),
            "expected routing change warning: {:?}",
            st.logs
        );
    }

    /// A node enrolled before the realm dropped expiry renews once, learns it never expires, and stops renewing.
    #[test]
    fn lease_renewer_stops_once_the_realm_sends_no_expiry() {
        struct NeverExpires(AtomicU32);
        impl EnrollmentProvider for NeverExpires {
            fn name(&self) -> &'static str {
                "never-expires"
            }
            fn enroll(&self, _req: &EnrollmentRequest) -> Result<EnrollmentResult> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(EnrollmentResult {
                    bundle: sample_bundle("node-a", 42),
                    bundle_path: PathBuf::from("/tmp/community.bundle"),
                    source: EnrollmentSource::CommunityEnrollment,
                    expires_at_unix: None,
                    enrolled_account: Some("tester".into()),
                })
            }
        }

        let provider = Arc::new(NeverExpires(AtomicU32::new(0)));
        let mut initial = EnrollmentResult {
            bundle: sample_bundle("node-a", 42),
            bundle_path: PathBuf::from("/tmp/community.bundle"),
            source: EnrollmentSource::CommunityEnrollment,
            expires_at_unix: Some(unix_now_secs()),
            enrolled_account: Some("tester".into()),
        };
        let ctx = SupervisorContext {
            status: Arc::new(Mutex::new(NodeStatus {
                state: NodeState::Running,
                enrollment_source: Some(EnrollmentSource::CommunityEnrollment),
                lease_expires_at_unix: initial.expires_at_unix,
                ..NodeStatus::default()
            })),
            stop_flag: Arc::new(AtomicBool::new(false)),
            on_change: None,
        };
        let renewer = |initial: &EnrollmentResult| {
            LeaseRenewer::new(
                Arc::clone(&provider) as Arc<dyn EnrollmentProvider>,
                sample_enroll_request(),
                initial,
                1,
            )
        };

        let mut upgraded = renewer(&initial);
        let deadline = Instant::now() + Duration::from_secs(5);
        while ctx.status.lock().unwrap().lease_renewals == 0 && Instant::now() < deadline {
            upgraded.tick(&ctx, true);
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(upgraded.next_renewal_unix, None);
        let st = ctx.status.lock().unwrap().clone();
        assert!(st.never_expires());
        assert!(st.logs.iter().any(|e| e.line.contains("expires_at=never")), "{:?}", st.logs);

        initial.expires_at_unix = None;
        let mut fresh = renewer(&initial);
        assert_eq!(fresh.next_renewal_unix, None);
        for _ in 0..3 {
            upgraded.tick(&ctx, true);
            fresh.tick(&ctx, true);
        }
        assert!(upgraded.in_flight.is_none() && fresh.in_flight.is_none());
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn lease_renewer_shutdown_cancels_and_joins_in_flight_thread() {
        struct BlockingCancelProvider {
            started: Arc<(Mutex<bool>, Condvar)>,
            saw_cancelled: Arc<AtomicBool>,
            finished: Arc<AtomicBool>,
        }

        impl EnrollmentProvider for BlockingCancelProvider {
            fn name(&self) -> &'static str {
                "blocking-cancel"
            }

            fn enroll(&self, req: &EnrollmentRequest) -> Result<EnrollmentResult> {
                assert!(req.cancel.is_some());
                {
                    let (lock, cvar) = &*self.started;
                    *lock.lock().unwrap() = true;
                    cvar.notify_all();
                }
                let deadline = Instant::now() + Duration::from_secs(5);
                while !req.is_cancelled() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                self.saw_cancelled.store(req.is_cancelled(), Ordering::SeqCst);
                thread::sleep(Duration::from_millis(15));
                self.finished.store(true, Ordering::SeqCst);
                Err(Error::Enrollment("Enrollment cancelled".into()))
            }
        }

        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let saw_cancelled = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let provider = Arc::new(BlockingCancelProvider {
            started: Arc::clone(&started),
            saw_cancelled: Arc::clone(&saw_cancelled),
            finished: Arc::clone(&finished),
        });
        let initial = EnrollmentResult {
            bundle: sample_bundle("node-a", 42),
            bundle_path: PathBuf::from("/tmp/community.bundle"),
            source: EnrollmentSource::CommunityEnrollment,
            expires_at_unix: Some(unix_now_secs()),
            enrolled_account: Some("tester".into()),
        };
        let ctx = SupervisorContext {
            status: Arc::new(Mutex::new(NodeStatus {
                state: NodeState::Running,
                ..NodeStatus::default()
            })),
            stop_flag: Arc::new(AtomicBool::new(false)),
            on_change: None,
        };

        let mut renewer = LeaseRenewer::new(provider, sample_enroll_request(), &initial, 2);
        renewer.tick(&ctx, true);

        let (lock, cvar) = &*started;
        let mut guard = lock.lock().unwrap();
        while !*guard {
            let (g, res) = cvar.wait_timeout(guard, Duration::from_secs(3)).unwrap();
            assert!(!res.timed_out(), "renewal worker did not start");
            guard = g;
        }
        drop(guard);

        assert!(renewer.in_flight_handle.is_some());
        assert!(!finished.load(Ordering::SeqCst));

        drop(renewer);

        assert!(saw_cancelled.load(Ordering::SeqCst));
        assert!(finished.load(Ordering::SeqCst));
    }

    #[test]
    fn lease_renewer_clock_skew_applies_backoff_and_logs_warning() {
        struct SkewedExpiryProvider {
            calls: AtomicU32,
        }

        impl EnrollmentProvider for SkewedExpiryProvider {
            fn name(&self) -> &'static str {
                "skewed-expiry"
            }

            fn enroll(&self, _req: &EnrollmentRequest) -> Result<EnrollmentResult> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(EnrollmentResult {
                    bundle: sample_bundle("node-a", 42),
                    bundle_path: PathBuf::from("/tmp/community.bundle"),
                    source: EnrollmentSource::CommunityEnrollment,
                    expires_at_unix: Some(unix_now_secs().saturating_sub(60)),
                    enrolled_account: Some("tester".into()),
                })
            }
        }

        let provider = Arc::new(SkewedExpiryProvider {
            calls: AtomicU32::new(0),
        });
        let initial = EnrollmentResult {
            bundle: sample_bundle("node-a", 42),
            bundle_path: PathBuf::from("/tmp/community.bundle"),
            source: EnrollmentSource::CommunityEnrollment,
            expires_at_unix: Some(unix_now_secs()),
            enrolled_account: Some("tester".into()),
        };
        let ctx = SupervisorContext {
            status: Arc::new(Mutex::new(NodeStatus {
                state: NodeState::Running,
                ..NodeStatus::default()
            })),
            stop_flag: Arc::new(AtomicBool::new(false)),
            on_change: None,
        };

        let mut renewer = LeaseRenewer::new(
            Arc::clone(&provider) as Arc<dyn EnrollmentProvider>,
            sample_enroll_request(),
            &initial,
            DEFAULT_RENEWAL_MARGIN_SECS,
        );

        let before = unix_now_secs();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            renewer.tick(&ctx, true);
            if ctx.status.lock().unwrap().lease_renewals >= 1 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }

        let expected_backoff = renewal_retry_backoff_secs(1, DEFAULT_RENEWAL_MARGIN_SECS);
        let next = renewer.next_renewal_unix.expect("next renewal scheduled");
        assert!(
            next >= before.saturating_add(expected_backoff),
            "expected backoff >= {}s from {before}, got {next}",
            expected_backoff
        );
        assert!(renewer.in_flight_handle.is_none());

        renewer.tick(&ctx, true);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);

        let st = ctx.status.lock().unwrap();
        assert!(
            st.logs.iter().any(|e| {
                e.line.contains("is not ahead of local clock")
                    && e.line.contains("backing off renewal to avoid rate limiting")
            }),
            "expected clock-skew warning in logs: {:?}",
            st.logs
        );
    }

    #[test]
    fn fail_enrollment_sets_permanent_exit_code_only_for_refused_errors() {
        let make_ctx = || SupervisorContext {
            status: Arc::new(Mutex::new(NodeStatus {
                state: NodeState::Starting,
                ..NodeStatus::default()
            })),
            stop_flag: Arc::new(AtomicBool::new(false)),
            on_change: None,
        };

        let refused_ctx = make_ctx();
        fail_enrollment(
            &refused_ctx,
            Error::EnrollmentRefused("This account is not permitted to host community nodes".into()),
        );
        let refused_st = refused_ctx.status.lock().unwrap();
        assert_eq!(refused_st.exit_code, Some(EXIT_CODE_SUPERSEDED));
        assert!(matches!(refused_st.state, NodeState::Error(ref m) if m.contains("not permitted")));

        let transient_ctx = make_ctx();
        fail_enrollment(&transient_ctx, Error::Enrollment("Timed out connecting to realm gateway".into()));
        let transient_st = transient_ctx.status.lock().unwrap();
        assert_eq!(transient_st.exit_code, None);
        assert!(matches!(transient_st.state, NodeState::Error(ref m) if m.contains("Timed out")));
    }
}
