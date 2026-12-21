use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use launcher_core::brand::Brand;
use launcher_core::types::HostNodeSettings;
use node_supervisor::{
    discover, probe_reachability, LogEntry, LogStream, NodeConfig, NodeState, NodeSupervisor,
    StartParams, DEFAULT_DRAIN_TIMEOUT, DEFAULT_LISTEN_PORT,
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

    let config = match resolve_headless_config(&discovered.saved_host_settings, cli) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("node-host: {err}");
            return 1;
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

    let supervisor = NodeSupervisor::with_on_change(Arc::new(notify_main_wake));
    supervisor.set_reachability(reachability);

    if let Err(err) = supervisor.start(StartParams::new(config, discovered)) {
        eprintln!("node-host: failed to start supervisor: {err}");
        return 1;
    }

    loop {
        drain_logs(&supervisor);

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
            return match status.state {
                NodeState::Stopped => 0,
                NodeState::Error(msg) => {
                    eprintln!("node-host: {msg}");
                    1
                }
                _ => 1,
            };
        }

        if !supervisor.is_active() {
            drain_logs(&supervisor);
            let status = supervisor.status_snapshot();
            return match status.state {
                NodeState::Stopped => 0,
                NodeState::Error(msg) => {
                    eprintln!("node-host: {msg}");
                    1
                }
                _ => 1,
            };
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
}
