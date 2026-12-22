use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use launcher_core::brand::Brand;
use launcher_core::types::HostNodeSettings;
use node_supervisor::supervisor::format_lease_countdown;
use node_supervisor::{
    discover, probe_reachability, DiscoveredPaths, EnrollmentCredentials, EnrollmentMode, LogEntry,
    LogStream, NodeConfig, NodeState, NodeStatus, NodeSupervisor, StartParams, Zeroizing,
    DEFAULT_DRAIN_TIMEOUT, DEFAULT_LISTEN_PORT, EXIT_CODE_SUPERSEDED,
    EXIT_CODE_VERSION_REFUSED, EXIT_CODE_WELCOME_TIMEOUT,
};

use crate::cli::CliArgs;

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_DONE: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();
static MAIN_WAKE: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();

fn shutdown_done() -> &'static (Mutex<bool>, Condvar) {
    SHUTDOWN_DONE.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

fn main_wake() -> &'static (Mutex<bool>, Condvar) {
    MAIN_WAKE.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

fn notify_main_wake() {
    let (lock, cvar) = main_wake();
    let mut notified = lock.lock().unwrap_or_else(|e| e.into_inner());
    *notified = true;
    cvar.notify_all();
}

fn signal_shutdown_done() {
    let (lock, cvar) = shutdown_done();
    let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
    *done = true;
    cvar.notify_all();
}

#[cfg(any(windows, test))]
fn wait_for_shutdown_done(timeout: Duration) -> bool {
    let (lock, cvar) = shutdown_done();
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let (after, _) = cvar
        .wait_timeout_while(guard, timeout, |done| !*done)
        .unwrap_or_else(|e| e.into_inner());
    *after
}

struct ShutdownDoneGuard;

impl ShutdownDoneGuard {
    fn enter() -> Self {
        let (lock, _) = shutdown_done();
        let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
        *done = false;
        Self
    }
}

impl Drop for ShutdownDoneGuard {
    fn drop(&mut self) {
        signal_shutdown_done();
    }
}

pub fn request_stop() {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
    notify_main_wake();
}

pub fn stop_requested() -> bool {
    STOP_REQUESTED.load(Ordering::SeqCst)
}

pub fn install_signal_handlers() {
    let _ = main_wake();
    let _ = shutdown_done();
    STOP_REQUESTED.store(false, Ordering::SeqCst);

    #[cfg(unix)]
    {
        extern "C" fn handle_signal(_sig: libc::c_int) {
            STOP_REQUESTED.store(true, Ordering::SeqCst);
        }
        // SAFETY: handle_signal only performs an async-signal-safe atomic store.
        unsafe {
            libc::signal(libc::SIGINT, handle_signal as *const () as libc::sighandler_t);
            libc::signal(libc::SIGTERM, handle_signal as *const () as libc::sighandler_t);
        }
    }

    #[cfg(windows)]
    {
        use windows_sys::core::BOOL;
        use windows_sys::Win32::System::Console::{
            SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT,
            CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
        };

        unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
            match ctrl_type {
                CTRL_C_EVENT | CTRL_BREAK_EVENT => {
                    STOP_REQUESTED.store(true, Ordering::SeqCst);
                    notify_main_wake();
                    1
                }
                CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
                    STOP_REQUESTED.store(true, Ordering::SeqCst);
                    notify_main_wake();
                    // Hold handler until headless::run() finishes draining or the OS kills the process on return.
                    let _ = wait_for_shutdown_done(DEFAULT_DRAIN_TIMEOUT + Duration::from_secs(2));
                    1
                }
                _ => 0,
            }
        }
        // SAFETY: console_ctrl_handler matches PHANDLER_ROUTINE and sync primitives are initialized above.
        unsafe {
            SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
        }
    }
}

fn emit_log(entry: &LogEntry) {
    match entry.stream {
        LogStream::System => println!("[node] {}", entry.line),
        LogStream::Stdout => println!("[stdout] {}", entry.line),
        LogStream::Stderr => eprintln!("[stderr] {}", entry.line),
    }
}

fn drain_logs(supervisor: &NodeSupervisor) {
    let entries: Vec<LogEntry> = {
        let handle = supervisor.status_handle();
        let mut guard = handle.lock().unwrap_or_else(|e| e.into_inner());
        guard.logs.drain(..).collect()
    };
    for entry in &entries {
        emit_log(entry);
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read_password_line<R: BufRead>(mut reader: R) -> Result<Zeroizing<String>, String> {
    let mut line = Zeroizing::new(String::new());
    reader
        .read_line(&mut line)
        .map_err(|e| format!("failed to read realm password from stdin: {e}"))?;
    while line.ends_with(['\n', '\r']) {
        line.pop();
    }
    if line.is_empty() {
        return Err("realm password from stdin is empty".to_owned());
    }
    Ok(line)
}

#[cfg(unix)]
fn prompt_password_no_echo(password_env: &str) -> Result<Zeroizing<String>, String> {
    struct EchoRestoreGuard {
        orig: libc::termios,
    }
    impl Drop for EchoRestoreGuard {
        fn drop(&mut self) {
            // SAFETY: restores the saved termios flags on STDIN_FILENO.
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.orig);
            }
        }
    }

    let mut orig: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut orig) } != 0 {
        return Err(format!(
            "cannot disable terminal echo for password prompt; set {password_env} or pass --password-stdin"
        ));
    }
    let mut no_echo = orig;
    no_echo.c_lflag &= !libc::ECHO;
    if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &no_echo) } != 0 {
        return Err(format!(
            "cannot disable terminal echo for password prompt; set {password_env} or pass --password-stdin"
        ));
    }
    let _restore = EchoRestoreGuard { orig };

    let mut stderr = io::stderr();
    let _ = write!(stderr, "Realm password: ");
    let _ = stderr.flush();
    let res = read_password_line(io::stdin().lock());
    let _ = writeln!(stderr);
    res
}

#[cfg(windows)]
fn prompt_password_no_echo(password_env: &str) -> Result<Zeroizing<String>, String> {
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE,
    };

    struct EchoRestoreGuard {
        handle: HANDLE,
        orig_mode: u32,
    }
    impl Drop for EchoRestoreGuard {
        fn drop(&mut self) {
            // SAFETY: restores the saved console input mode on the stdin handle.
            unsafe {
                SetConsoleMode(self.handle, self.orig_mode);
            }
        }
    }

    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(format!(
            "cannot disable console echo for password prompt; set {password_env} or pass --password-stdin"
        ));
    }
    let mut orig_mode: u32 = 0;
    if unsafe { GetConsoleMode(handle, &mut orig_mode) } == 0 {
        return Err(format!(
            "cannot disable console echo for password prompt; set {password_env} or pass --password-stdin"
        ));
    }
    if unsafe { SetConsoleMode(handle, orig_mode & !ENABLE_ECHO_INPUT) } == 0 {
        return Err(format!(
            "cannot disable console echo for password prompt; set {password_env} or pass --password-stdin"
        ));
    }
    let _restore = EchoRestoreGuard { handle, orig_mode };

    let mut stderr = io::stderr();
    let _ = write!(stderr, "Realm password: ");
    let _ = stderr.flush();
    let res = read_password_line(io::stdin().lock());
    let _ = writeln!(stderr);
    res
}

#[cfg(not(any(unix, windows)))]
fn prompt_password_no_echo(password_env: &str) -> Result<Zeroizing<String>, String> {
    Err(format!(
        "interactive password prompt without echo is unsupported on this platform; set {password_env} or pass --password-stdin"
    ))
}

fn resolve_password_with<R, FEnv, FPrompt>(
    cli: &CliArgs,
    stdin_reader: R,
    stdin_is_tty: bool,
    get_env: FEnv,
    prompt_tty: FPrompt,
) -> Result<Zeroizing<String>, String>
where
    R: BufRead,
    FEnv: FnOnce(&str) -> Option<String>,
    FPrompt: FnOnce(&str) -> Result<Zeroizing<String>, String>,
{
    if cli.password_stdin {
        return read_password_line(stdin_reader);
    }
    if let Some(val) = get_env(&cli.password_env) {
        let pw = Zeroizing::new(val);
        if !pw.is_empty() {
            return Ok(pw);
        }
    }
    if stdin_is_tty {
        return prompt_tty(&cli.password_env);
    }
    Err(format!(
        "Realm password required: set {} or pass --password-stdin (never pass passwords as CLI flags)",
        cli.password_env
    ))
}

fn resolve_password(cli: &CliArgs) -> Result<Zeroizing<String>, String> {
    let stdin_is_tty = io::stdin().is_terminal();
    resolve_password_with(
        cli,
        io::stdin().lock(),
        stdin_is_tty,
        |var| std::env::var(var).ok(),
        prompt_password_no_echo,
    )
}

type AnnouncedEnrollment = (Option<String>, Option<u32>, Option<u64>, u32);

fn format_enrollment_status(status: &NodeStatus, now_unix: u64) -> Option<String> {
    let (node_id, gsid) = (status.node_id.as_deref()?, status.gsid?);
    let mut parts = vec![format!("node_id={node_id}"), format!("gsid={gsid}")];
    if let Some(acct) = status.enrolled_account.as_deref() {
        parts.push(format!("account={acct}"));
    }
    if let Some(exp) = status.lease_expires_at_unix {
        let countdown = format_lease_countdown(exp, now_unix);
        if status.lease_renewals > 0 {
            parts.push(format!(
                "lease_expires_in={countdown} (renewed #{})",
                status.lease_renewals
            ));
        } else {
            parts.push(format!("lease_expires_in={countdown}"));
        }
    } else if status.never_expires() {
        parts.push("lease=no-expiry".to_owned());
    }
    Some(format!("[node] Enrolled: {}", parts.join("  ")))
}

fn maybe_report_enrollment(status: &NodeStatus, last: &mut Option<AnnouncedEnrollment>) {
    if status.node_id.is_none() || status.gsid.is_none() {
        return;
    }
    let key = (
        status.node_id.clone(),
        status.gsid,
        status.lease_expires_at_unix,
        status.lease_renewals,
    );
    if last.as_ref() != Some(&key) {
        if let Some(line) = format_enrollment_status(status, unix_now_secs()) {
            eprintln!("{line}");
        }
        *last = Some(key);
    }
}

fn format_opt_path(path: Option<&Path>) -> String {
    path.map_or_else(|| "<not found>".to_owned(), |p| p.display().to_string())
}

fn resolve_headless_config(saved: &HostNodeSettings, cli: &CliArgs) -> Result<NodeConfig, String> {
    cli.validate()?;
    let mut config = NodeConfig::from(saved);
    cli.apply_to_config(&mut config);
    if config.listen_port == 0 {
        config.listen_port = DEFAULT_LISTEN_PORT;
    }
    config.headless = true;
    Ok(config)
}

fn build_start_params(
    config: NodeConfig,
    discovered: DiscoveredPaths,
    enrollment_mode: EnrollmentMode,
    credentials: Option<EnrollmentCredentials>,
    cli: &CliArgs,
) -> Result<StartParams, String> {
    let mut start_params = StartParams::new(config, discovered);
    start_params.enrollment_mode = enrollment_mode;
    start_params.credentials = credentials;
    cli.enrollment_overrides().apply_to_start_params(&mut start_params)?;
    Ok(start_params)
}

/// Returns 0 on clean stop, passes through known non-generic codes (75, 76, 78), and 1 otherwise.
fn exit_code(status: &NodeStatus) -> i32 {
    match &status.state {
        NodeState::Stopped => 0,
        NodeState::Error(msg) => {
            eprintln!("node-host: {msg}");
            let own = [EXIT_CODE_SUPERSEDED, EXIT_CODE_WELCOME_TIMEOUT, EXIT_CODE_VERSION_REFUSED];
            status.exit_code.filter(|code| own.contains(code)).unwrap_or(1)
        }
        _ => 1,
    }
}

pub fn run(cli: &CliArgs) -> i32 {
    let _shutdown_guard = ShutdownDoneGuard::enter();
    install_signal_handlers();

    if let Err(err) = cli.validate() {
        eprintln!("node-host: {err}");
        return 1;
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let brand = match Brand::load(cli.brand.as_deref(), exe_dir.as_deref()) {
        Ok(brand) => brand,
        Err(err) => {
            eprintln!("node-host: failed to load brand: {err}");
            return 1;
        }
    };

    let discovered = match discover(&brand, &cli.discovery_overrides()) {
        Ok(discovered) => discovered,
        Err(err) => {
            eprintln!("node-host: discovery failed: {err}");
            return 1;
        }
    };

    let mut config = match resolve_headless_config(&discovered.saved_host_settings, cli) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("node-host: {err}");
            return 1;
        }
    };

    let enrollment_mode =
        cli.resolve_enrollment_mode(discovered.saved_host_settings.bundle_path.as_deref());
    let credentials = match enrollment_mode {
        EnrollmentMode::BundleFile => None,
        EnrollmentMode::CommunityAutoEnroll => {
            let Some(account) = cli
                .account
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                eprintln!(
                    "node-host: Account sign-in required — pass --account <NAME> for community auto-enrollment or --bundle <PATH> for operator bundle mode"
                );
                return 1;
            };
            let password = match resolve_password(cli) {
                Ok(pw) => pw,
                Err(err) => {
                    eprintln!("node-host: {err}");
                    return 1;
                }
            };
            config.bundle_path = None;
            Some(EnrollmentCredentials {
                account: account.to_owned(),
                password,
            })
        }
    };

    let reachability = probe_reachability(config.listen_port);
    let effective_d2r = config.d2r_dir_override.as_deref().or(discovered.d2r_dir.as_deref());
    let effective_mods = config.mods_dir_override.as_deref().or(discovered.mods_dir.as_deref());
    let (eff_slots, seats_per_game) = config.effective_slots_and_seats();

    println!(
        "{} — Game Server Host (headless)",
        brand.display_name
    );
    println!("  Brand:        {} ({})", brand.display_name, brand.product_id);
    match enrollment_mode {
        EnrollmentMode::CommunityAutoEnroll => {
            let acct = credentials
                .as_ref()
                .map_or("<none>", |c| c.account.as_str());
            println!("  Enrollment:   Community Auto-Enroll (account={acct})");
        }
        EnrollmentMode::BundleFile => {
            println!(
                "  Enrollment:   Operator Bundle File ({})",
                format_opt_path(config.bundle_path.as_deref())
            );
        }
    }
    println!("  D2R Dir:      {}", format_opt_path(effective_d2r));
    println!("  Mods Dir:     {}", format_opt_path(effective_mods));
    println!("  Install Dir:  {}", format_opt_path(discovered.install_dir.as_deref()));
    println!("  Server Exe:   {}", format_opt_path(discovered.source_server_exe.as_deref()));
    println!(
        "  Listen Port:  UDP {} ({eff_slots} game slots x {seats_per_game} seats/game, max {} seats)",
        config.listen_port, config.max_seats
    );
    if !config.region.is_empty() || !config.label.is_empty() {
        println!("  Region/Label: region={:?} label={:?}", config.region, config.label);
    }
    println!(
        "  Reachability: {} — {}",
        reachability.status.label(),
        reachability.detail
    );

    let start_params =
        match build_start_params(config, discovered, enrollment_mode, credentials, cli) {
            Ok(params) => params,
            Err(err) => {
                eprintln!("node-host: {err}");
                return 1;
            }
        };

    let supervisor = NodeSupervisor::with_on_change(Arc::new(notify_main_wake));
    supervisor.set_reachability(reachability);

    if let Err(err) = supervisor.start(start_params) {
        eprintln!("node-host: failed to start supervisor: {err}");
        return 1;
    }

    let mut announced_enrollment: Option<AnnouncedEnrollment> = None;

    loop {
        drain_logs(&supervisor);
        let snapshot = supervisor.status_snapshot();
        maybe_report_enrollment(&snapshot, &mut announced_enrollment);

        if stop_requested() {
            println!("[node] Shutdown signal received; draining active games...");
            let drained =
                supervisor.drain_and_stop_blocking(DEFAULT_DRAIN_TIMEOUT + Duration::from_secs(2));
            drain_logs(&supervisor);
            if !drained {
                eprintln!("node-host: drain timed out before server exited");
                return 1;
            }
            let status = supervisor.status_snapshot();
            return exit_code(&status);
        }

        if !supervisor.is_active() {
            drain_logs(&supervisor);
            let status = supervisor.status_snapshot();
            maybe_report_enrollment(&status, &mut announced_enrollment);
            return exit_code(&status);
        }

        let (lock, cvar) = main_wake();
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !*guard {
            // Short timeout ensures Unix signals (which cannot notify the condvar) are noticed promptly.
            let (mut after, _) = cvar
                .wait_timeout(guard, Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner());
            *after = false;
        } else {
            let mut after = guard;
            *after = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn resolve_headless_config_normalizes_zero_saved_port_and_validates_cli() {
        let zero_saved = HostNodeSettings {
            listen_port: 0,
            ..HostNodeSettings::default()
        };
        let cfg = resolve_headless_config(&zero_saved, &CliArgs::default()).unwrap();
        assert_eq!(cfg.listen_port, DEFAULT_LISTEN_PORT);
        assert!(cfg.headless);

        let override_cli = CliArgs {
            port: Some(4567),
            ..CliArgs::default()
        };
        let cfg = resolve_headless_config(&zero_saved, &override_cli).unwrap();
        assert_eq!(cfg.listen_port, 4567);

        let invalid_cli = CliArgs {
            port: Some(0),
            ..CliArgs::default()
        };
        assert!(resolve_headless_config(&zero_saved, &invalid_cli).is_err());
    }

    #[test]
    fn shutdown_done_guard_unblocks_waiter_on_drop() {
        let guard = ShutdownDoneGuard::enter();
        assert!(!wait_for_shutdown_done(Duration::from_millis(15)));

        let waiter = std::thread::spawn(|| wait_for_shutdown_done(Duration::from_secs(2)));
        drop(guard);
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn resolve_password_supports_stdin_env_tty_and_error() {
        let stdin_cli = CliArgs {
            password_stdin: true,
            ..CliArgs::default()
        };
        let pw = resolve_password_with(
            &stdin_cli,
            Cursor::new(b"pw-stdin\r\nsecond-line\n"),
            false,
            |_| Some("env-ignored".to_owned()),
            |_| panic!("should not prompt tty when --password-stdin is set"),
        )
        .unwrap();
        assert_eq!(pw.as_str(), "pw-stdin");

        let empty_stdin = resolve_password_with(
            &stdin_cli,
            Cursor::new(b"\r\n"),
            false,
            |_| None,
            |_| panic!("should not prompt"),
        );
        assert!(empty_stdin.is_err());

        let env_cli = CliArgs {
            password_env: "HOST_PW_ENV".to_owned(),
            ..CliArgs::default()
        };
        let pw = resolve_password_with(
            &env_cli,
            Cursor::new(b""),
            false,
            |var| {
                assert_eq!(var, "HOST_PW_ENV");
                Some("pw-env".to_owned())
            },
            |_| panic!("should not prompt tty when env is set"),
        )
        .unwrap();
        assert_eq!(pw.as_str(), "pw-env");

        let pw = resolve_password_with(
            &env_cli,
            Cursor::new(b""),
            true,
            |_| Some(String::new()),
            |var| {
                assert_eq!(var, "HOST_PW_ENV");
                Ok(Zeroizing::new("pw-tty".to_owned()))
            },
        )
        .unwrap();
        assert_eq!(pw.as_str(), "pw-tty");

        let err = resolve_password_with(
            &env_cli,
            Cursor::new(b""),
            false,
            |_| None,
            |_| panic!("should not prompt when not tty"),
        )
        .unwrap_err();
        assert!(err.contains("HOST_PW_ENV"), "{err}");
        assert!(err.contains("--password-stdin"), "{err}");
    }

    #[test]
    fn format_enrollment_status_includes_node_id_gsid_and_lease_countdown() {
        let now = 1_700_000_000;
        let mut st = NodeStatus::default();
        assert_eq!(format_enrollment_status(&st, now), None);

        st.node_id = Some("node-home".to_owned());
        st.gsid = Some(42);
        st.enrolled_account = Some("player1".to_owned());
        st.lease_expires_at_unix = Some(now + 2 * 3600 + 15 * 60);
        let line = format_enrollment_status(&st, now).unwrap();
        assert!(line.contains("node_id=node-home"), "{line}");
        assert!(line.contains("gsid=42"), "{line}");
        assert!(line.contains("account=player1"), "{line}");
        assert!(line.contains("lease_expires_in=2h 15m"), "{line}");

        st.lease_renewals = 2;
        let renewed = format_enrollment_status(&st, now).unwrap();
        assert!(renewed.contains("renewed #2"), "{renewed}");

        st.lease_expires_at_unix = None;
        st.lease_renewals = 0;
        st.enrollment_source = Some(node_supervisor::EnrollmentSource::CommunityEnrollment);
        let never = format_enrollment_status(&st, now).unwrap();
        assert!(never.ends_with("lease=no-expiry"), "{never}");
        assert!(!never.contains("lease_expires_in"), "{never}");

        st.enrollment_source = Some(node_supervisor::EnrollmentSource::BundleFile("a.bundle".into()));
        let bundle = format_enrollment_status(&st, now).unwrap();
        assert!(!bundle.contains("lease"), "{bundle}");
    }

    #[test]
    fn build_start_params_wires_custom_password_env_scrubbing_and_realm_host() {
        let tmp = tempfile::tempdir().unwrap();
        let brand = Brand::embedded().unwrap();
        let env_var = "CUSTOM_HEADLESS_PW";
        let cli = CliArgs {
            data_dir: Some(tmp.path().join("data")),
            password_env: env_var.to_owned(),
            realm_host: Some("[::1]:6115".to_owned()),
            ..CliArgs::default()
        };
        let discovered = discover(&brand, &cli.discovery_overrides()).unwrap();
        let config = resolve_headless_config(&discovered.saved_host_settings, &cli).unwrap();
        let params = build_start_params(
            config,
            discovered,
            EnrollmentMode::CommunityAutoEnroll,
            None,
            &cli,
        )
        .unwrap();
        assert_eq!(params.scrub_env_vars, vec!["CUSTOM_HEADLESS_PW".to_owned()]);
        assert_eq!(
            params.realm.as_ref().map(|r| (r.host.as_str(), r.port)),
            Some(("::1", Some(6115)))
        );
    }

    #[test]
    fn exit_code_propagates_permanent_refusal_and_maps_transient_errors_to_one() {
        let stopped = NodeStatus {
            state: NodeState::Stopped,
            exit_code: Some(0),
            ..NodeStatus::default()
        };
        assert_eq!(exit_code(&stopped), 0);

        let banned = NodeStatus {
            state: NodeState::Error(
                "node enrollment refused: This account is not permitted to host community nodes".into(),
            ),
            exit_code: Some(EXIT_CODE_SUPERSEDED),
            ..NodeStatus::default()
        };
        assert_eq!(exit_code(&banned), EXIT_CODE_SUPERSEDED);

        let timeout = NodeStatus {
            state: NodeState::Error("Hub did not welcome this node in time (exit code 76)".into()),
            exit_code: Some(EXIT_CODE_WELCOME_TIMEOUT),
            ..NodeStatus::default()
        };
        assert_eq!(exit_code(&timeout), EXIT_CODE_WELCOME_TIMEOUT);

        let version_refused = NodeStatus {
            state: NodeState::Error("Hub refused this node's version (exit code 78)".into()),
            exit_code: Some(EXIT_CODE_VERSION_REFUSED),
            ..NodeStatus::default()
        };
        assert_eq!(exit_code(&version_refused), EXIT_CODE_VERSION_REFUSED);

        let transient = NodeStatus {
            state: NodeState::Error("node enrollment error: Timed out connecting to realm gateway".into()),
            exit_code: None,
            ..NodeStatus::default()
        };
        assert_eq!(exit_code(&transient), 1);

        let other_exit = NodeStatus {
            state: NodeState::Error("Server exited unexpectedly with code 2".into()),
            exit_code: Some(2),
            ..NodeStatus::default()
        };
        assert_eq!(exit_code(&other_exit), 1);
    }
}
