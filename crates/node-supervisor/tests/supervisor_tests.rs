use std::ffi::OsString;
use std::net::Ipv6Addr;
use std::path::Path;

use node_supervisor::{
    build_serve_realm_args, community_bundle_path, compute_next_renewal_unix,
    format_lease_countdown, parse_server_log_line, BundleFileEnrollmentProvider, CookieProofInputs,
    EnrollmentCredentials, EnrollmentMode, EnrollmentProvider, EnrollmentRequest, EnrollmentResult,
    EnrollmentSource, Error, LinkBundle, LinkState, LogStream, NodeConfig, NodeIdentity, NodeState,
    NodeStatus, QuicCommunityEnrollmentProvider, ServeRealmArgsInput, LINK_PROTOCOL_VERSION,
    LOG_RING_CAPACITY,
};

fn sample_fingerprint() -> String {
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned()
}

fn sample_bundle(node_cert_sha256: [u8; 32]) -> LinkBundle {
    LinkBundle {
        version: LINK_PROTOCOL_VERSION,
        node_id: "node-alpha".into(),
        gsid: 42,
        hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
        hub_cert_sha256: [0xaa; 32],
        node_cert_sha256,
        lease_ttl_ms: 30_000,
        fence_margin_ms: 5_000,
        heartbeat_ms: 2_000,
    }
}

fn sample_identity(dir: &Path, fp: &str) -> NodeIdentity {
    NodeIdentity {
        base_path: dir.join("node"),
        cert_path: dir.join("node.crt"),
        key_path: dir.join("node.key"),
        fingerprint: fp.to_owned(),
    }
}

#[test]
fn build_serve_realm_args_matches_exact_flags_and_ipv6_cap() {
    let config = NodeConfig {
        max_seats: 32,
        game_slots: 8,
        listen_port: 4000,
        ..NodeConfig::default()
    };
    let ipv6_addrs: Vec<Ipv6Addr> = vec![
        "fe80::1".parse().unwrap(),
        "2001:db8::1".parse().unwrap(),
        "2001:db8::2".parse().unwrap(),
        "2001:db8::2".parse().unwrap(),
        "2001:db8::3".parse().unwrap(),
        "2001:db8::4".parse().unwrap(),
        "2001:db8::5".parse().unwrap(),
    ];

    let args = build_serve_realm_args(&ServeRealmArgsInput {
        config: &config,
        d2r_dir: Path::new("/games/d2r"),
        mods_dir: Some(Path::new("/install/client/mods")),
        identity_base: Path::new("/data/node/identity/node"),
        bundle_path: Path::new("/data/node/node.bundle"),
        gsid: 42,
        advertise_ipv6: &ipv6_addrs,
    });

    let expected: Vec<OsString> = [
        "--mods-dir",
        "/install/client/mods",
        "serve-realm",
        "--d2r",
        "--shared-stash",
        "--write-saves",
        "--live-world",
        "--quic-only",
        "--realm-proof",
        "--quic-identity",
        "/data/node/identity/node",
        "--data-dir",
        "/games/d2r",
        "--gsid",
        "42",
        "--game-id",
        "1",
        "--game-count",
        "unlimited",
        "--game-slots",
        "8",
        "--seats",
        "4",
        "--listen",
        "[::]:4000",
        "--advertise",
        "[2001:db8::1]:4000",
        "--advertise",
        "[2001:db8::2]:4000",
        "--advertise",
        "[2001:db8::3]:4000",
        "--advertise",
        "[2001:db8::4]:4000",
        "--link-bundle",
        "/data/node/node.bundle",
        "--exit-on-input-end",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();

    assert_eq!(args, expected);

    let without_mods = build_serve_realm_args(&ServeRealmArgsInput {
        config: &config,
        d2r_dir: Path::new("/games/d2r"),
        mods_dir: None,
        identity_base: Path::new("/data/node/identity/node"),
        bundle_path: Path::new("/data/node/node.bundle"),
        gsid: 42,
        advertise_ipv6: &[],
    });
    assert_eq!(without_mods[0], OsString::from("serve-realm"));
    assert!(!without_mods.iter().any(|a| a == "--mods-dir"));
    assert!(!without_mods.iter().any(|a| a == "--advertise"));
}

#[test]
fn bundle_file_enrollment_validates_and_cross_checks_fingerprint() {
    let tmp = tempfile::tempdir().unwrap();
    let fp = sample_fingerprint();
    let fp_bytes: [u8; 32] = hex::decode(&fp).unwrap().try_into().unwrap();
    let bundle_path = tmp.path().join("node.bundle");
    sample_bundle(fp_bytes).save_file(&bundle_path).unwrap();

    let provider = BundleFileEnrollmentProvider::new(&bundle_path);
    assert_eq!(provider.name(), "bundle-file");

    let req = EnrollmentRequest {
        identity: sample_identity(tmp.path(), &fp),
        config: NodeConfig::default(),
        realm_host: Some("realm.example.org".into()),
        mods_dir: None,
        realm: None,
        install_dir: None,
        node_dir: tmp.path().join("node"),
        credentials: None,
        cookie_inputs: CookieProofInputs::default(),
        realm_ca_pem_override: None,
        spki_pins_override: Vec::new(),
        cancel: None,
    };
    let res = provider.enroll(&req).unwrap();
    assert_eq!(res.bundle.node_id, "node-alpha");
    assert_eq!(res.bundle.gsid, 42);
    assert_eq!(res.bundle_path, bundle_path);
    assert_eq!(res.source, EnrollmentSource::BundleFile(bundle_path.clone()));
    assert!(res.source.label().contains("node.bundle"));

    let mismatched_fp = "ff".repeat(32);
    let mismatched_req = EnrollmentRequest {
        identity: sample_identity(tmp.path(), &mismatched_fp),
        ..req
    };
    let err = provider.enroll(&mismatched_req).unwrap_err();
    match err {
        Error::Enrollment(msg) => {
            assert!(msg.contains(&fp), "error should show bundle fingerprint: {msg}");
            assert!(msg.contains(&mismatched_fp), "error should show local fingerprint: {msg}");
        }
        other => panic!("expected Error::Enrollment, got {other:?}"),
    }
}

#[test]
fn quic_community_provider_fails_fast_when_credentials_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let provider = QuicCommunityEnrollmentProvider::new();
    assert_eq!(provider.name(), "quic-community-enrollment");
    assert_eq!(
        EnrollmentSource::CommunityEnrollment.label(),
        "Community enrollment"
    );

    let mut req = EnrollmentRequest {
        identity: sample_identity(tmp.path(), &sample_fingerprint()),
        config: NodeConfig::default(),
        realm_host: Some("realm.example.invalid:6112".into()),
        mods_dir: None,
        realm: None,
        install_dir: None,
        node_dir: tmp.path().join("node"),
        credentials: None,
        cookie_inputs: CookieProofInputs::default(),
        realm_ca_pem_override: None,
        spki_pins_override: Vec::new(),
        cancel: None,
    };

    for creds in [
        None,
        Some(EnrollmentCredentials::new("   ", "secret-pass-must-not-leak")),
        Some(EnrollmentCredentials::new("player-one", "")),
    ] {
        req.credentials = creds;
        let err = provider.enroll(&req).unwrap_err();
        match err {
            Error::Enrollment(msg) => {
                assert!(
                    msg.contains("Account sign-in required"),
                    "expected sign-in prompt, got: {msg}"
                );
                assert!(
                    !msg.contains("secret-pass-must-not-leak"),
                    "error leaked password: {msg}"
                );
            }
            other => panic!("expected Error::Enrollment, got {other:?}"),
        }
    }

    let now = 1_700_000_000;
    assert_eq!(format_lease_countdown(now + 3660, now), "1h 1m");
    assert_eq!(compute_next_renewal_unix(now, now + 86_400, 14_400), Some(now + 72_000));
}

#[test]
fn log_ring_buffer_is_bounded_and_parses_events() {
    let mut status = NodeStatus::default();
    for i in 0..(LOG_RING_CAPACITY + 150) {
        status.push_log(LogStream::Stdout, format!("line-{i}"));
    }
    assert_eq!(status.logs.len(), LOG_RING_CAPACITY);
    assert_eq!(status.logs.front().unwrap().line, "line-150");
    assert_eq!(
        status.logs.back().unwrap().line,
        format!("line-{}", LOG_RING_CAPACITY + 149)
    );

    parse_server_log_line(&mut status, LogStream::Stdout, "realm quic listening [::]:4000 abc");
    assert_eq!(status.link_state, LinkState::Listening);
    parse_server_log_line(&mut status, LogStream::Stdout, "saved shutdown flush complete");
    assert_eq!(status.last_save_flush.as_deref(), Some("saved shutdown flush complete"));
    parse_server_log_line(&mut status, LogStream::Stderr, "hub refused connection: bad token");
    assert!(matches!(status.link_state, LinkState::Refused(_)));
    assert_eq!(status.last_error.as_deref(), Some("hub refused connection: bad token"));
    assert_eq!(status.logs.len(), LOG_RING_CAPACITY);
    assert_eq!(NodeState::Running.label(), "Running");
    assert!(NodeState::Draining.is_active());
    assert!(!NodeState::Stopped.is_active());
    assert!(!NodeState::Error("x".into()).is_active());
}

#[test]
fn parse_server_log_line_ignores_save_failures_and_per_client_refusals() {
    let mut status = NodeStatus::default();
    parse_server_log_line(&mut status, LogStream::Stdout, "hub welcome: node-alpha");
    assert_eq!(status.link_state, LinkState::Linked);

    for bad_save_line in [
        "realm link shutdown: saves did not commit within 10s; aborted games [1]",
        "save flush failed: disk full",
        "realm save commit error: io timeout",
        "save flush aborting due to shutdown",
        "realm save refused: stale sequence",
    ] {
        parse_server_log_line(&mut status, LogStream::Stderr, bad_save_line);
        assert_eq!(
            status.last_save_flush, None,
            "failure line must not populate last_save_flush: {bad_save_line}"
        );
    }

    for client_refusal in [
        "realm save refused: character locked",
        "realm stash refused: quota exceeded",
        "realm game name refused: duplicate name",
        "realm link game open refused: no free slots",
        "realm link game close refused: unknown game",
        "realm link capture refused: expired token",
    ] {
        parse_server_log_line(&mut status, LogStream::Stderr, client_refusal);
        assert_eq!(
            status.link_state,
            LinkState::Linked,
            "routine per-client refusal must not flip link_state: {client_refusal}"
        );
        assert_eq!(status.last_error.as_deref(), Some(client_refusal));
    }

    for hub_refusal in [
        "hub refused connection: unknown node",
        "version refused: expected 2",
        "hello refused: invalid cert",
        "realm link refused: banned",
    ] {
        status.link_state = LinkState::Linked;
        parse_server_log_line(&mut status, LogStream::Stderr, hub_refusal);
        assert_eq!(
            status.link_state,
            LinkState::Refused(hub_refusal.to_owned()),
            "hub refusal should flip link_state: {hub_refusal}"
        );
        assert_eq!(status.last_error.as_deref(), Some(hub_refusal));
    }
}

#[cfg(unix)]
mod unix_subprocess_tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::thread;
    use std::time::{Duration, Instant};

    use launcher_core::types::HostNodeSettings;
    use node_supervisor::{
        DiscoveredPaths, NodeSupervisor, StartParams, STAGED_SERVER_FILENAME,
    };

    use super::*;

    // Serialize subprocess tests so concurrent script writes and fork() cannot trigger Linux ETXTBSY.
    static SUBPROCESS_LOCK: Mutex<()> = Mutex::new(());

    fn lock_subprocess_test() -> MutexGuard<'static, ()> {
        SUBPROCESS_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn write_fake_server(path: &Path, serve_body: &str) {
        let fp = sample_fingerprint();
        let script = format!(
            "#!/bin/sh\n\
             set -eu\n\
             if [ \"${{1:-}}\" = \"node-identity\" ]; then\n\
                 shift\n\
                 base=\"\"\n\
                 while [ \"$#\" -gt 0 ]; do\n\
                     if [ \"$1\" = \"--quic-identity\" ]; then\n\
                         base=\"$2\"\n\
                         shift 2\n\
                     else\n\
                         shift\n\
                     fi\n\
                 done\n\
                 printf 'fake-cert' > \"${{base}}.crt\"\n\
                 printf 'fake-key' > \"${{base}}.key\"\n\
                 printf '%s\\n' '{fp}'\n\
                 exit 0\n\
             fi\n\
             {serve_body}\n"
        );
        fs::write(path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn setup_fixture(tmp: &Path, serve_body: &str) -> (DiscoveredPaths, NodeConfig) {
        let data_dir = tmp.join("data");
        let node_dir = data_dir.join("node");
        let identity_dir = node_dir.join("identity");
        let d2r_dir = tmp.join("d2r");
        let install_dir = tmp.join("install");
        let mods_dir = install_dir.join("client").join("mods");
        let source_server = install_dir.join("client").join(STAGED_SERVER_FILENAME);

        fs::create_dir_all(&d2r_dir).unwrap();
        fs::create_dir_all(&mods_dir).unwrap();
        write_fake_server(&source_server, serve_body);

        let fp_bytes: [u8; 32] = hex::decode(sample_fingerprint()).unwrap().try_into().unwrap();
        let bundle_path = data_dir.join("node.bundle");
        sample_bundle(fp_bytes).save_file(&bundle_path).unwrap();

        let discovered = DiscoveredPaths {
            brand_product_id: "test-brand".into(),
            brand_display_name: "Test Brand".into(),
            realm_host: Some("realm.example.org".into()),
            realm: None,
            data_dir,
            node_dir,
            identity_dir,
            d2r_dir: Some(d2r_dir),
            d2r_build: Some("95032".into()),
            install_dir: Some(install_dir),
            install_version: Some("1.0.0".into()),
            mods_dir: Some(mods_dir),
            source_server_exe: Some(source_server),
            saved_host_settings: HostNodeSettings::default(),
            cookie_path: None,
            machine_guid: None,
            volume_serial: None,
            wine_prefix: None,
        };

        let config = NodeConfig {
            region: "us-east".into(),
            label: "test-host".into(),
            bundle_path: Some(bundle_path),
            ..NodeConfig::default()
        };

        (discovered, config)
    }

    fn wait_until<F>(timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut() -> bool,
    {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        pred()
    }

    #[test]
    fn lifecycle_stage_identity_bundle_run_drain_clean_exit() {
        let _guard = lock_subprocess_test();
        let tmp = tempfile::tempdir().unwrap();
        let serve_body = format!(
            "if [ -n \"${{D2_SERVER_DEV_MENU_ACCOUNTS:-}}\" ]; then\n\
                 printf 'unexpected dev menu env\\n' >&2\n\
                 exit 99\n\
             fi\n\
             printf 'realm quic listening [::]:4000 {}\\n'\n\
             printf 'listening on [::]:4000\\n'\n\
             while IFS= read -r _line; do :; done\n\
             sleep 0.2\n\
             printf 'saved shutdown flush\\n'\n\
             exit 0",
            sample_fingerprint()
        );
        let (discovered, config) = setup_fixture(tmp.path(), &serve_body);
        let staged_expected = discovered.node_dir.join(STAGED_SERVER_FILENAME);
        let identity_dir = discovered.identity_dir.clone();

        let change_count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&change_count);
        let sup = NodeSupervisor::with_on_change(Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));

        let params = StartParams::new(config.clone(), discovered.clone());
        assert_eq!(params.enrollment_mode, EnrollmentMode::BundleFile);
        let expected_bundle = config.bundle_path.clone().unwrap();
        sup.start(params).unwrap();

        assert!(
            wait_until(Duration::from_secs(5), || {
                let st = sup.status_snapshot();
                st.state == NodeState::Running && st.link_state == LinkState::Listening
            }),
            "status never reached Running+Listening: {:?}",
            sup.status_snapshot()
        );

        let running = sup.status_snapshot();
        assert!(running.pid.is_some());
        assert_eq!(running.identity_fp.as_deref(), Some(sample_fingerprint().as_str()));
        assert_eq!(running.node_id.as_deref(), Some("node-alpha"));
        assert_eq!(running.gsid, Some(42));
        assert_eq!(
            running.enrollment_source,
            Some(EnrollmentSource::BundleFile(expected_bundle))
        );
        assert_eq!(running.enrolled_account, None);
        assert_eq!(running.lease_expires_at_unix, None);
        assert_eq!(running.lease_renewals, 0);
        assert!(staged_expected.is_file());
        assert!(identity_dir.join("node.crt").is_file());
        assert!(identity_dir.join("node.key").is_file());
        let id_mode = fs::metadata(&identity_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(id_mode, 0o700);
        assert!(running.logs.iter().any(|e| e.stream == LogStream::Stdout && e.line.contains("listening on [::]:4000")));
        assert!(change_count.load(Ordering::Relaxed) > 0);

        let double_start = sup.start(StartParams::new(config, discovered));
        assert!(matches!(double_start, Err(Error::Process(_))));

        sup.request_drain_and_stop();
        assert!(
            wait_until(Duration::from_secs(2), || {
                let st = sup.status_snapshot();
                st.state == NodeState::Draining || st.state == NodeState::Stopped
            }),
            "expected Draining or Stopped, got {:?}",
            sup.status_snapshot()
        );

        assert!(sup.drain_and_stop_blocking(Duration::from_secs(5)));
        let stopped = sup.status_snapshot();
        assert_eq!(stopped.state, NodeState::Stopped);
        assert_eq!(stopped.link_state, LinkState::Disconnected);
        assert_eq!(stopped.pid, None);
        assert_eq!(stopped.exit_code, Some(0));
        assert_eq!(stopped.last_save_flush.as_deref(), Some("saved shutdown flush"));
    }

    #[test]
    fn unresponsive_server_escalates_after_drain_timeout() {
        let _guard = lock_subprocess_test();
        let tmp = tempfile::tempdir().unwrap();
        let serve_body = "printf 'listening on [::]:4000\\n'\nexec sleep 30";
        let (discovered, config) = setup_fixture(tmp.path(), serve_body);

        let sup = NodeSupervisor::new();
        let mut params = StartParams::new(config, discovered);
        params.drain_timeout = Duration::from_millis(300);
        sup.start(params).unwrap();

        assert!(
            wait_until(Duration::from_secs(5), || {
                sup.status_snapshot().state == NodeState::Running
            }),
            "status never reached Running: {:?}",
            sup.status_snapshot()
        );

        let started = Instant::now();
        assert!(sup.drain_and_stop_blocking(Duration::from_secs(5)));
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "escalation took too long: {:?}",
            started.elapsed()
        );

        let final_status = sup.status_snapshot();
        assert_eq!(final_status.pid, None);
        match final_status.state {
            NodeState::Error(ref msg) => {
                assert!(msg.contains("Drain timed out"), "unexpected error: {msg}");
            }
            ref other => panic!("expected NodeState::Error after drain timeout, got {other:?}"),
        }
    }

    #[test]
    fn superseded_exit_code_75_reports_clear_error() {
        let _guard = lock_subprocess_test();
        let tmp = tempfile::tempdir().unwrap();
        let serve_body = "printf 'node superseded by newer session\\n' >&2\nexit 75";
        let (discovered, config) = setup_fixture(tmp.path(), serve_body);

        let sup = NodeSupervisor::new();
        sup.start(StartParams::new(config, discovered)).unwrap();

        assert!(
            wait_until(Duration::from_secs(5), || !sup.is_active()),
            "supervisor did not finish: {:?}",
            sup.status_snapshot()
        );

        let st = sup.status_snapshot();
        assert_eq!(st.pid, None);
        assert_eq!(st.exit_code, Some(75), "unexpected status: {st:?}");
        match st.state {
            NodeState::Error(ref msg) => {
                assert!(
                    msg.contains("replaced by another instance") && msg.contains("revoked by the realm"),
                    "expected both causes of exit code 75, got {msg}"
                );
            }
            ref other => panic!("expected NodeState::Error, got {other:?}"),
        }
    }

    #[test]
    fn welcome_timeout_76_and_version_refused_78_report_clear_errors() {
        let _guard = lock_subprocess_test();
        for (code, expected_substr) in [(76, "welcome"), (78, "version")] {
            let tmp = tempfile::tempdir().unwrap();
            let serve_body = format!("exit {code}");
            let (discovered, config) = setup_fixture(tmp.path(), &serve_body);

            let sup = NodeSupervisor::new();
            sup.start(StartParams::new(config, discovered)).unwrap();

            assert!(
                wait_until(Duration::from_secs(5), || !sup.is_active()),
                "supervisor did not finish for code {code}: {:?}",
                sup.status_snapshot()
            );

            let st = sup.status_snapshot();
            assert_eq!(st.exit_code, Some(code), "unexpected status for code {code}: {st:?}");
            match st.state {
                NodeState::Error(ref msg) => {
                    assert!(
                        msg.to_ascii_lowercase().contains(expected_substr),
                        "expected {expected_substr:?} in {msg:?}"
                    );
                }
                ref other => panic!("expected NodeState::Error for {code}, got {other:?}"),
            }
        }
    }

    #[test]
    fn start_on_change_callback_can_reenter_supervisor_without_deadlock() {
        let _guard = lock_subprocess_test();
        let tmp = tempfile::tempdir().unwrap();
        let serve_body = "while IFS= read -r _line; do :; done\nexit 0";
        let (discovered, config) = setup_fixture(tmp.path(), serve_body);

        let caller_tid = thread::current().id();
        let reentered = Arc::new(AtomicUsize::new(0));
        let sup_slot: Arc<std::sync::Mutex<Option<std::sync::Weak<NodeSupervisor>>>> =
            Arc::new(std::sync::Mutex::new(None));

        let reentered_cb = Arc::clone(&reentered);
        let sup_slot_cb = Arc::clone(&sup_slot);
        let sup = Arc::new(NodeSupervisor::with_on_change(Arc::new(move || {
            if thread::current().id() == caller_tid {
                if let Some(s) = sup_slot_cb.lock().unwrap().as_ref().and_then(|w| w.upgrade()) {
                    if reentered_cb.fetch_add(1, Ordering::SeqCst) == 0 {
                        assert!(s.drain_and_stop_blocking(Duration::from_secs(5)));
                    }
                }
            }
        })));
        *sup_slot.lock().unwrap() = Some(Arc::downgrade(&sup));

        sup.start(StartParams::new(config, discovered)).unwrap();
        assert_eq!(reentered.load(Ordering::SeqCst), 1);
        assert!(!sup.is_active());
    }

    struct ShortLeaseMockProvider {
        calls: AtomicUsize,
        fp_bytes: [u8; 32],
    }

    impl EnrollmentProvider for ShortLeaseMockProvider {
        fn name(&self) -> &'static str {
            "mock-short-lease"
        }

        fn enroll(&self, req: &EnrollmentRequest) -> node_supervisor::Result<EnrollmentResult> {
            let call_idx = self.calls.fetch_add(1, Ordering::SeqCst);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let expires_at = if call_idx == 0 { now + 4 } else { now + 600 };
            let bundle = sample_bundle(self.fp_bytes);
            let bundle_path = community_bundle_path(&req.node_dir);
            bundle.save_file(&bundle_path)?;
            let account = req
                .credentials
                .as_ref()
                .map(|c| c.account.clone())
                .unwrap_or_else(|| "host-account".to_owned());
            Ok(EnrollmentResult {
                bundle,
                bundle_path,
                source: EnrollmentSource::CommunityEnrollment,
                expires_at_unix: Some(expires_at),
                enrolled_account: Some(account),
            })
        }
    }

    #[test]
    fn automatic_lease_renewal_advances_expiry_without_leaking_password() {
        let _guard = lock_subprocess_test();
        let tmp = tempfile::tempdir().unwrap();
        let serve_body = format!(
            "printf 'realm quic listening [::]:4000 {}\\n'\n\
             while IFS= read -r _line; do :; done\n\
             exit 0",
            sample_fingerprint()
        );
        let (discovered, mut config) = setup_fixture(tmp.path(), &serve_body);
        config.bundle_path = None;

        let fp_bytes: [u8; 32] = hex::decode(sample_fingerprint()).unwrap().try_into().unwrap();
        let mock_provider = Arc::new(ShortLeaseMockProvider {
            calls: AtomicUsize::new(0),
            fp_bytes,
        });
        let test_pass = "renew-pass-never-log-991";

        let mut params = StartParams::new(config, discovered);
        assert_eq!(params.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);
        params.credentials = Some(EnrollmentCredentials::new("host-account", test_pass));
        params.renewal_margin = Some(Duration::from_secs(1));
        params.enrollment = Some(mock_provider.clone());

        let sup = NodeSupervisor::new();
        sup.start(params).unwrap();

        assert!(
            wait_until(Duration::from_secs(5), || {
                let st = sup.status_snapshot();
                st.state == NodeState::Running && st.lease_expires_at_unix.is_some()
            }),
            "supervisor never reached Running with initial lease: {:?}",
            sup.status_snapshot()
        );

        let initial = sup.status_snapshot();
        let initial_pid = initial.pid;
        let initial_expiry = initial.lease_expires_at_unix.unwrap();
        assert_eq!(initial.enrolled_account.as_deref(), Some("host-account"));
        assert_eq!(
            initial.enrollment_source,
            Some(EnrollmentSource::CommunityEnrollment)
        );

        assert!(
            wait_until(Duration::from_secs(10), || {
                let st = sup.status_snapshot();
                st.lease_renewals >= 1
                    && st
                        .lease_expires_at_unix
                        .is_some_and(|exp| exp > initial_expiry)
            }),
            "lease renewal did not advance expiry while running: {:?}",
            sup.status_snapshot()
        );

        let renewed = sup.status_snapshot();
        assert_eq!(renewed.state, NodeState::Running);
        assert_eq!(renewed.pid, initial_pid);
        assert!(renewed.lease_renewals >= 1);
        assert!(renewed.lease_expires_at_unix.unwrap() > initial_expiry);
        assert!(mock_provider.calls.load(Ordering::SeqCst) >= 2);
        for entry in &renewed.logs {
            assert!(
                !entry.line.contains(test_pass),
                "plaintext password leaked into log entry: {}",
                entry.line
            );
        }

        assert!(sup.drain_and_stop_blocking(Duration::from_secs(5)));
        let stopped = sup.status_snapshot();
        assert_eq!(stopped.state, NodeState::Stopped);
        assert_eq!(stopped.exit_code, Some(0));
        for entry in &stopped.logs {
            assert!(
                !entry.line.contains(test_pass),
                "plaintext password leaked into final log entry: {}",
                entry.line
            );
        }
    }
}
