use std::fs;
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use d2_bnet::bncs_client as bc;
use d2_bnet::bncs_server::{self as bs, EnrollCommunityNodeError};
use d2_bnet::frame::{bncs_frame, split_bncs, PROTOCOL_BNCS};
use d2_bnet::hash::{password_hash, password_proof};
use d2_bnet::wire::{CBytes, Rest};
use d2_transport::quic::{
    compute_spki_sha256, Identity, QuicEndpoint, ServerEndpointConfig, ALPN_GATEWAY,
};
use node_supervisor::{
    community_bundle_path, community_meta_path, compute_mod_manifest_sha256,
    compute_mod_manifest_sha256_hex, load_community_meta, CookieProofInputs,
    EnrollmentCredentials, EnrollmentProvider, EnrollmentRequest, EnrollmentSource, Error,
    IdentityProofPayload, IdentityProver, LinkBundle, NodeConfig, NodeIdentity,
    QuicCommunityEnrollmentProvider, LINK_PROTOCOL_VERSION,
};
use sha2::{Digest, Sha256};

const SERVER_TOKEN: u32 = 0x5a6b_7c8d;
const CHALLENGE_NONCE: [u8; 32] = [0x42; 32];

fn sample_fingerprint() -> String {
    "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff".to_owned()
}

fn sample_fp_bytes() -> [u8; 32] {
    hex::decode(sample_fingerprint()).unwrap().try_into().unwrap()
}

fn der_to_pem(der: &[u8]) -> Vec<u8> {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::with_capacity(der.len().div_ceil(3) * 4);
    for chunk in der.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        b64.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        b64.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        b64.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        b64.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
    for line in b64.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).unwrap());
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem.into_bytes()
}

fn make_unrelated_ca_pem() -> Vec<u8> {
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    der_to_pem(cert.der())
}

fn write_test_mods(mods_dir: &Path) {
    let core_dir = mods_dir.join("01-core-rules");
    fs::create_dir_all(&core_dir).unwrap();
    fs::write(
        core_dir.join("mod.toml"),
        "id = \"realm-rules\"\nname = \"Realm Rules\"\nversion = \"1.4.2\"\nmin_version = \"1.4.0\"\nside = \"server\"\n",
    )
    .unwrap();

    let extra_dir = mods_dir.join("02-balance");
    fs::create_dir_all(&extra_dir).unwrap();
    fs::write(
        extra_dir.join("mod.toml"),
        "id = \"alpha-balance\"\nname = \"Alpha Balance\"\nversion = \"0.9.1\"\ngame_rules = \"extended\"\n",
    )
    .unwrap();

    let client_dir = mods_dir.join("03-ui-only");
    fs::create_dir_all(&client_dir).unwrap();
    fs::write(
        client_dir.join("mod.toml"),
        "id = \"ui-skin\"\nname = \"UI Skin\"\nversion = \"2.0.0\"\nside = \"client\"\n",
    )
    .unwrap();
}

struct BindingEchoProver {
    token: Vec<u8>,
    machine_hash: [u8; 20],
}

impl IdentityProver for BindingEchoProver {
    fn prove(
        &self,
        nonce: [u8; 32],
        exporter: [u8; 32],
    ) -> node_supervisor::Result<IdentityProofPayload> {
        let mut proof = Vec::with_capacity(64);
        proof.extend_from_slice(&nonce);
        proof.extend_from_slice(&exporter);
        Ok(IdentityProofPayload {
            token: self.token.clone(),
            machine_hash: self.machine_hash,
            proof,
        })
    }
}

#[derive(Clone)]
struct GatewayBehavior {
    expected_account: String,
    expected_password: String,
    identity_result: bs::RealmIdentityResult,
    enroll_reply: bs::EnrollCommunityNode,
}

#[derive(Debug)]
struct GatewayObservation {
    account: Option<String>,
    proof_token: Option<Vec<u8>>,
    proof_machine_hash: Option<[u8; 20]>,
    channel_binding: Option<[u8; 32]>,
    enroll_request: Option<bc::EnrollCommunityNode>,
}

struct MockQuicGateway {
    addr: SocketAddr,
    ca_pem: Vec<u8>,
    leaf_spki_pin: [u8; 32],
    endpoint: Arc<QuicEndpoint>,
    handle: Option<JoinHandle<GatewayObservation>>,
}

impl MockQuicGateway {
    fn start(behavior: GatewayBehavior) -> Self {
        let mut ca_params = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let ca_pem = der_to_pem(ca_cert.der());

        let leaf_params =
            rcgen::CertificateParams::new(vec!["localhost".to_owned(), "127.0.0.1".to_owned()])
                .unwrap();
        let leaf_key = rcgen::KeyPair::generate().unwrap();
        let issuer = rcgen::Issuer::new(ca_params, ca_key);
        let leaf_cert = leaf_params.signed_by(&leaf_key, &issuer).unwrap();
        let leaf_spki_pin = compute_spki_sha256(leaf_cert.der()).unwrap();

        let identity = Identity::from_der(
            vec![leaf_cert.der().to_vec()],
            leaf_key.serialize_der(),
        )
        .unwrap();

        let mut server_cfg = ServerEndpointConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            identity,
            vec![ALPN_GATEWAY.to_vec()],
        );
        server_cfg.enforce_gateway_stream_roles = false;
        let (endpoint, listener) = QuicEndpoint::server(server_cfg).unwrap();
        let addr = listener.local_addr().unwrap();

        let handle = thread::spawn(move || {
            let mut obs = GatewayObservation {
                account: None,
                proof_token: None,
                proof_machine_hash: None,
                channel_binding: None,
                enroll_request: None,
            };
            let Ok((mut stream, _)) = listener.accept() else {
                return obs;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let mut proto = [0u8; 1];
            if stream.read_exact(&mut proto).is_err() {
                return obs;
            }
            assert_eq!(proto[0], PROTOCOL_BNCS);

            let mut buf = Vec::new();
            let mut recv_msg = |stream: &mut d2_transport::PeerStream| -> Option<bc::BncsClient> {
                loop {
                    if let Some(frame) = split_bncs(&buf).unwrap() {
                        let msg = bc::BncsClient::decode(frame.id, frame.body).unwrap();
                        let size = frame.size;
                        buf.drain(..size);
                        return Some(msg);
                    }
                    let mut tmp = [0u8; 4096];
                    match stream.read(&mut tmp) {
                        Ok(0) | Err(_) => return None,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
            };
            let send_msg = |stream: &mut d2_transport::PeerStream, msg: bs::BncsServer| {
                let bytes = bncs_frame(msg.id(), &msg.encode_body().unwrap()).unwrap();
                stream.write_all(&bytes).unwrap();
            };

            let Some(bc::BncsClient::AuthInfo(_)) = recv_msg(&mut stream) else {
                panic!("expected 0x50 AuthInfo");
            };
            send_msg(
                &mut stream,
                bs::BncsServer::AuthInfo(bs::AuthInfo {
                    logon_type: 0,
                    server_token: SERVER_TOKEN,
                    udp_value: 0,
                    mpq_filetime: 0,
                    mpq_filename: "ver-IX86-1.mpq".to_owned(),
                    value_string: CBytes(
                        b"QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=".to_vec(),
                    ),
                    signature: Rest(Vec::new()),
                }),
            );

            let Some(bc::BncsClient::AuthCheck(_)) = recv_msg(&mut stream) else {
                panic!("expected 0x51 AuthCheck");
            };
            send_msg(
                &mut stream,
                bs::BncsServer::AuthCheck(bs::AuthCheck {
                    result: 0,
                    info: String::new(),
                }),
            );

            let Some(bc::BncsClient::LogonResponse2(logon)) = recv_msg(&mut stream) else {
                panic!("expected 0x3A LogonResponse2");
            };
            obs.account = Some(logon.account.clone());

            let expected_hash = password_hash(&behavior.expected_password);
            let expected_proof =
                password_proof(logon.client_token, SERVER_TOKEN, &expected_hash);
            let creds_ok = logon.account == behavior.expected_account
                && logon.server_token == SERVER_TOKEN
                && logon.password_proof == expected_proof;

            if !creds_ok {
                send_msg(
                    &mut stream,
                    bs::BncsServer::LogonResponse2(bs::LogonResponse2 {
                        status: bs::logon::WRONG_PASSWORD,
                        info: Some("invalid account or password".to_owned()),
                    }),
                );
                let _ = stream.finish_and_drain(Duration::from_secs(2));
                return obs;
            }

            send_msg(
                &mut stream,
                bs::BncsServer::LogonResponse2(bs::LogonResponse2 {
                    status: bs::logon::OK,
                    info: None,
                }),
            );

            send_msg(
                &mut stream,
                bs::BncsServer::RealmIdentityProof(bs::RealmIdentityProof::Challenge {
                    challenge: CHALLENGE_NONCE.to_vec(),
                }),
            );

            let Some(bc::BncsClient::RealmIdentityProof(proof_msg)) = recv_msg(&mut stream) else {
                panic!("expected 0xE6 RealmIdentityProof");
            };
            let server_exporter = stream.channel_binding().unwrap();
            assert_eq!(proof_msg.proof.len(), 64);
            assert_eq!(&proof_msg.proof[..32], &CHALLENGE_NONCE);
            assert_eq!(&proof_msg.proof[32..64], &server_exporter);
            obs.proof_token = Some(proof_msg.token);
            obs.proof_machine_hash = Some(proof_msg.machine_hash);
            obs.channel_binding = Some(server_exporter);

            send_msg(
                &mut stream,
                bs::BncsServer::RealmIdentityProof(bs::RealmIdentityProof::Result {
                    code: behavior.identity_result,
                }),
            );

            if !matches!(
                behavior.identity_result,
                bs::RealmIdentityResult::Ok | bs::RealmIdentityResult::NotRequired
            ) {
                let _ = stream.finish_and_drain(Duration::from_secs(2));
                return obs;
            }

            let Some(bc::BncsClient::EnrollCommunityNode(enroll_req)) = recv_msg(&mut stream)
            else {
                panic!("expected 0xE7 EnrollCommunityNode");
            };
            obs.enroll_request = Some(enroll_req);

            send_msg(
                &mut stream,
                bs::BncsServer::EnrollCommunityNode(behavior.enroll_reply),
            );
            let _ = stream.finish_and_drain(Duration::from_secs(2));
            obs
        });

        Self {
            addr,
            ca_pem,
            leaf_spki_pin,
            endpoint,
            handle: Some(handle),
        }
    }

    fn join(mut self) -> GatewayObservation {
        self.endpoint.close();
        self.handle.take().unwrap().join().unwrap()
    }
}

impl Drop for MockQuicGateway {
    fn drop(&mut self) {
        self.endpoint.close();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn make_ok_reply(node_fp: [u8; 32], expires_at_unix: u64) -> (LinkBundle, bs::EnrollCommunityNode) {
    let hub_fp = [0xbb; 32];
    let bundle = LinkBundle {
        version: LINK_PROTOCOL_VERSION,
        node_id: "node-west-01".to_owned(),
        gsid: 77,
        hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
        hub_cert_sha256: hub_fp,
        node_cert_sha256: node_fp,
        lease_ttl_ms: 30_000,
        fence_margin_ms: 5_000,
        heartbeat_ms: 2_000,
    };
    let reply = bs::EnrollCommunityNode::Ok {
        node_id: bundle.node_id.clone(),
        gsid: bundle.gsid as u16,
        expires_at_unix,
        hub_endpoint: "203.0.113.10:6114".to_owned(),
        hub_fp,
        ticket_verify_key: [0x55; 32],
        bundle: bundle.encode_text().unwrap(),
    };
    (bundle, reply)
}

fn test_prover() -> Arc<dyn IdentityProver> {
    Arc::new(BindingEchoProver {
        token: b"ownership-cookie-token".to_vec(),
        machine_hash: [0x24; 20],
    })
}

fn make_request(
    tmp: &Path,
    mods_dir: &Path,
    addr: SocketAddr,
    ca_pem: Vec<u8>,
    spki_pins: Vec<[u8; 32]>,
    account: &str,
    password: &str,
) -> EnrollmentRequest {
    EnrollmentRequest {
        identity: NodeIdentity {
            base_path: tmp.join("node").join("identity").join("node"),
            cert_path: tmp.join("node").join("identity").join("node.crt"),
            key_path: tmp.join("node").join("identity").join("node.key"),
            fingerprint: sample_fingerprint(),
        },
        config: NodeConfig {
            region: "us-west".to_owned(),
            label: "West Community Node".to_owned(),
            max_seats: 24,
            ..NodeConfig::default()
        },
        realm_host: Some(addr.to_string()),
        mods_dir: Some(mods_dir.to_path_buf()),
        realm: None,
        install_dir: None,
        node_dir: tmp.join("node"),
        credentials: Some(EnrollmentCredentials::new(account, password)),
        cookie_inputs: CookieProofInputs::default(),
        realm_ca_pem_override: Some(ca_pem),
        spki_pins_override: spki_pins,
        cancel: None,
    }
}

#[test]
fn strict_tls_pinning_enforces_ca_and_spki_pin() {
    let tmp = tempfile::tempdir().unwrap();
    let mods_dir = tmp.path().join("mods");
    write_test_mods(&mods_dir);
    let provider = QuicCommunityEnrollmentProvider::with_prover(test_prover());
    let expires_at = 1_900_000_000;

    let (_bundle, ok_reply) = make_ok_reply(sample_fp_bytes(), expires_at);
    let gw_wrong_ca = MockQuicGateway::start(GatewayBehavior {
        expected_account: "host-user".to_owned(),
        expected_password: "correct-horse-battery".to_owned(),
        identity_result: bs::RealmIdentityResult::Ok,
        enroll_reply: ok_reply.clone(),
    });
    let req_wrong_ca = make_request(
        &tmp.path().join("wrong-ca"),
        &mods_dir,
        gw_wrong_ca.addr,
        make_unrelated_ca_pem(),
        vec![gw_wrong_ca.leaf_spki_pin],
        "host-user",
        "correct-horse-battery",
    );
    let err = provider.enroll(&req_wrong_ca).unwrap_err();
    assert!(matches!(err, Error::Enrollment(_)), "expected TLS CA failure, got {err:?}");
    assert!(!community_bundle_path(&req_wrong_ca.node_dir).exists());
    let obs_wrong_ca = gw_wrong_ca.join();
    assert!(obs_wrong_ca.enroll_request.is_none());

    let gw_wrong_pin = MockQuicGateway::start(GatewayBehavior {
        expected_account: "host-user".to_owned(),
        expected_password: "correct-horse-battery".to_owned(),
        identity_result: bs::RealmIdentityResult::Ok,
        enroll_reply: ok_reply.clone(),
    });
    let req_wrong_pin = make_request(
        &tmp.path().join("wrong-pin"),
        &mods_dir,
        gw_wrong_pin.addr,
        gw_wrong_pin.ca_pem.clone(),
        vec![[0xde; 32]],
        "host-user",
        "correct-horse-battery",
    );
    let err = provider.enroll(&req_wrong_pin).unwrap_err();
    assert!(matches!(err, Error::Enrollment(_)), "expected SPKI pin failure, got {err:?}");
    assert!(!community_bundle_path(&req_wrong_pin.node_dir).exists());
    let obs_wrong_pin = gw_wrong_pin.join();
    assert!(obs_wrong_pin.enroll_request.is_none());

    let (expected_bundle, ok_reply) = make_ok_reply(sample_fp_bytes(), expires_at);
    let gw_ok = MockQuicGateway::start(GatewayBehavior {
        expected_account: "host-user".to_owned(),
        expected_password: "correct-horse-battery".to_owned(),
        identity_result: bs::RealmIdentityResult::Ok,
        enroll_reply: ok_reply,
    });
    let req_ok = make_request(
        &tmp.path().join("good-pin"),
        &mods_dir,
        gw_ok.addr,
        gw_ok.ca_pem.clone(),
        vec![gw_ok.leaf_spki_pin],
        "host-user",
        "correct-horse-battery",
    );
    let res = provider.enroll(&req_ok).unwrap();
    let obs_ok = gw_ok.join();
    assert_eq!(res.bundle, expected_bundle);
    assert_eq!(res.source, EnrollmentSource::CommunityEnrollment);
    assert_eq!(res.expires_at_unix, Some(expires_at));
    assert_eq!(res.enrolled_account.as_deref(), Some("host-user"));
    assert!(obs_ok.enroll_request.is_some());
}

#[test]
fn gateway_errors_map_to_friendly_messages_without_leaking_password() {
    let tmp = tempfile::tempdir().unwrap();
    let mods_dir = tmp.path().join("mods");
    write_test_mods(&mods_dir);
    let provider = QuicCommunityEnrollmentProvider::with_prover(test_prover());

    let wrong_pw = "WrongSecret#778899";
    let (_b, dummy_ok) = make_ok_reply(sample_fp_bytes(), 1_900_000_000);
    let gw_pw = MockQuicGateway::start(GatewayBehavior {
        expected_account: "host-user".to_owned(),
        expected_password: "actual-password".to_owned(),
        identity_result: bs::RealmIdentityResult::Ok,
        enroll_reply: dummy_ok.clone(),
    });
    let req_pw = make_request(
        &tmp.path().join("wrong-pw"),
        &mods_dir,
        gw_pw.addr,
        gw_pw.ca_pem.clone(),
        vec![gw_pw.leaf_spki_pin],
        "host-user",
        wrong_pw,
    );
    let err = provider.enroll(&req_pw).unwrap_err();
    let _ = gw_pw.join();
    let msg = err.to_string();
    assert!(msg.contains("wrong password"), "{msg}");
    assert!(!msg.contains(wrong_pw), "error leaked password: {msg}");
    assert!(!community_bundle_path(&req_pw.node_dir).exists());

    for (id_result, expected_substr, subdir) in [
        (
            bs::RealmIdentityResult::BadProof,
            "D2R ownership proof rejected",
            "bad-proof",
        ),
        (
            bs::RealmIdentityResult::BoundToAnotherIdentity,
            "different Battle.net identity",
            "bound-other",
        ),
    ] {
        let gw = MockQuicGateway::start(GatewayBehavior {
            expected_account: "host-user".to_owned(),
            expected_password: "actual-password".to_owned(),
            identity_result: id_result,
            enroll_reply: dummy_ok.clone(),
        });
        let req = make_request(
            &tmp.path().join(subdir),
            &mods_dir,
            gw.addr,
            gw.ca_pem.clone(),
            vec![gw.leaf_spki_pin],
            "host-user",
            "actual-password",
        );
        let err = provider.enroll(&req).unwrap_err();
        let obs = gw.join();
        assert!(obs.enroll_request.is_none());
        let msg = err.to_string();
        assert!(msg.contains(expected_substr), "expected {expected_substr:?} in {msg:?}");
        assert!(!msg.contains("actual-password"), "error leaked password: {msg}");
        assert!(!community_bundle_path(&req.node_dir).exists());
    }

    for (code, server_detail, expected_substr, subdir) in [
        (
            EnrollCommunityNodeError::ManifestMismatch,
            "realm requires newer manifest",
            "Mods out of date — click Update in launcher",
            "manifest-mismatch",
        ),
        (
            EnrollCommunityNodeError::IdentityRequired,
            "missing verified cookie",
            "Account sign-in required",
            "identity-required",
        ),
        (
            EnrollCommunityNodeError::RateLimited,
            "retry in 60s",
            "Rate limited — try again shortly",
            "rate-limited",
        ),
    ] {
        let gw = MockQuicGateway::start(GatewayBehavior {
            expected_account: "host-user".to_owned(),
            expected_password: "actual-password".to_owned(),
            identity_result: bs::RealmIdentityResult::Ok,
            enroll_reply: bs::EnrollCommunityNode::Err {
                code,
                message: server_detail.to_owned(),
            },
        });
        let req = make_request(
            &tmp.path().join(subdir),
            &mods_dir,
            gw.addr,
            gw.ca_pem.clone(),
            vec![gw.leaf_spki_pin],
            "host-user",
            "actual-password",
        );
        let err = provider.enroll(&req).unwrap_err();
        let obs = gw.join();
        assert!(obs.enroll_request.is_some());
        let msg = err.to_string();
        assert!(msg.contains(expected_substr), "expected {expected_substr:?} in {msg:?}");
        assert!(!msg.contains("actual-password"), "error leaked password: {msg}");
        assert!(!community_bundle_path(&req.node_dir).exists());
        assert!(!community_meta_path(&req.node_dir).exists());
    }
}

#[test]
fn canonical_mod_manifest_parity_synthetic_and_optional_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let mods_dir = tmp.path().join("mods");
    write_test_mods(&mods_dir);

    let disabled_dir = mods_dir.join("04-disabled");
    fs::create_dir_all(&disabled_dir).unwrap();
    fs::write(
        disabled_dir.join("mod.toml"),
        "id = \"disabled-mod\"\nname = \"Disabled\"\nversion = \"9.0.0\"\nside = \"server\"\nenabled = false\n",
    )
    .unwrap();

    let mut hasher = Sha256::new();
    hasher.update(b"d2-mod-manifest/v1\0");
    hasher.update(2u16.to_le_bytes());
    for (id, ver) in [("alpha-balance", "0.9.1"), ("realm-rules", "1.4.0")] {
        hasher.update((id.len() as u16).to_le_bytes());
        hasher.update(id.as_bytes());
        hasher.update((ver.len() as u16).to_le_bytes());
        hasher.update(ver.as_bytes());
    }
    let expected: [u8; 32] = hasher.finalize().into();

    assert_eq!(compute_mod_manifest_sha256(&mods_dir).unwrap(), expected);
    assert_eq!(
        compute_mod_manifest_sha256_hex(&mods_dir).unwrap(),
        hex::encode(expected)
    );

    if let Ok(dir) = std::env::var("NODE_SUPERVISOR_MODS_FIXTURE_DIR") {
        let fixture_path = Path::new(&dir);
        if fixture_path.is_dir() {
            let actual = compute_mod_manifest_sha256_hex(fixture_path).unwrap();
            if let Ok(expected_hex) = std::env::var("NODE_SUPERVISOR_MODS_FIXTURE_SHA256") {
                assert_eq!(actual, expected_hex.trim().to_ascii_lowercase());
            } else {
                assert_eq!(actual.len(), 64);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn end_to_end_quic_enroll_writes_bundle_and_starts_supervisor() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    host_community_node_end_to_end(now + 86_400, Some(now + 86_400));
}

#[cfg(unix)]
#[test]
fn a_node_without_expiry_runs_end_to_end_and_never_renews() {
    host_community_node_end_to_end(node_supervisor::NEVER_EXPIRES_UNIX, None);
}

#[cfg(unix)]
static SCRIPT_EXEC_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `expires_at` is what the realm sends, `shown_expiry` what the launcher makes of it.
#[cfg(unix)]
fn host_community_node_end_to_end(expires_at: u64, shown_expiry: Option<u64>) {
    // One at a time: a process forked while another test still writes its server script keeps that file busy.
    let _guard = SCRIPT_EXEC_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    use launcher_core::types::HostNodeSettings;
    use node_supervisor::{
        DiscoveredPaths, EnrollmentMode, LinkState, NodeState, NodeSupervisor, StartParams,
        STAGED_SERVER_FILENAME,
    };

    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let node_dir = data_dir.join("node");
    let identity_dir = node_dir.join("identity");
    let d2r_dir = tmp.path().join("d2r");
    let install_dir = tmp.path().join("install");
    let mods_dir = install_dir.join("client").join("mods");
    let source_server = install_dir.join("client").join(STAGED_SERVER_FILENAME);
    let recorded_bundle_arg = tmp.path().join("recorded-link-bundle.txt");

    fs::create_dir_all(&d2r_dir).unwrap();
    fs::create_dir_all(&mods_dir).unwrap();
    write_test_mods(&mods_dir);

    let fp = sample_fingerprint();
    let fp_bytes = sample_fp_bytes();
    let expected_manifest_sha = compute_mod_manifest_sha256(&mods_dir).unwrap();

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
         bundle_arg=\"\"\n\
         while [ \"$#\" -gt 0 ]; do\n\
             if [ \"$1\" = \"--link-bundle\" ]; then\n\
                 bundle_arg=\"$2\"\n\
                 shift 2\n\
             else\n\
                 shift\n\
             fi\n\
         done\n\
         printf '%s' \"$bundle_arg\" > '{}'\n\
         printf 'realm quic listening [::]:4000 {fp}\\n'\n\
         while IFS= read -r _line; do :; done\n\
         exit 0\n",
        recorded_bundle_arg.display()
    );
    fs::write(&source_server, script).unwrap();
    fs::set_permissions(&source_server, fs::Permissions::from_mode(0o755)).unwrap();

    let (expected_bundle, ok_reply) = make_ok_reply(fp_bytes, expires_at);
    let test_pass = "loopback-e2e-pass-99";

    let gw = MockQuicGateway::start(GatewayBehavior {
        expected_account: "community-host".to_owned(),
        expected_password: test_pass.to_owned(),
        identity_result: bs::RealmIdentityResult::Ok,
        enroll_reply: ok_reply,
    });

    let discovered = DiscoveredPaths {
        brand_product_id: "test-brand".into(),
        brand_display_name: "Test Brand".into(),
        realm_host: Some(gw.addr.to_string()),
        realm: None,
        data_dir,
        node_dir: node_dir.clone(),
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
        region: "us-west".into(),
        label: "West Community Node".into(),
        max_seats: 24,
        bundle_path: None,
        ..NodeConfig::default()
    };

    let mut params = StartParams::new(config, discovered);
    assert_eq!(params.enrollment_mode, EnrollmentMode::CommunityAutoEnroll);
    params.credentials = Some(EnrollmentCredentials::new("community-host", test_pass));
    params.realm_ca_pem_override = Some(gw.ca_pem.clone());
    params.spki_pins_override = vec![gw.leaf_spki_pin];
    params.enrollment = Some(Arc::new(QuicCommunityEnrollmentProvider::with_prover(
        test_prover(),
    )));

    let supervisor = NodeSupervisor::new();
    supervisor.start(params).unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let st = supervisor.status_snapshot();
        if st.state == NodeState::Running && st.link_state == LinkState::Listening {
            break;
        }
        if matches!(st.state, NodeState::Error(_)) {
            panic!("supervisor entered Error state: {st:?}");
        }
        thread::sleep(Duration::from_millis(25));
    }

    let running = supervisor.status_snapshot();
    assert_eq!(running.state, NodeState::Running);
    assert_eq!(running.link_state, LinkState::Listening);
    assert_eq!(running.node_id.as_deref(), Some("node-west-01"));
    assert_eq!(running.gsid, Some(77));
    assert_eq!(running.enrolled_account.as_deref(), Some("community-host"));
    assert_eq!(running.lease_expires_at_unix, shown_expiry);
    assert_eq!(running.never_expires(), shown_expiry.is_none());
    let enrolled_line = &running.logs.iter().find(|e| e.line.contains("Enrolled via")).unwrap().line;
    assert_eq!(enrolled_line.contains(", no expiry)"), shown_expiry.is_none(), "{enrolled_line}");
    assert_eq!(enrolled_line.contains("lease expires in"), shown_expiry.is_some(), "{enrolled_line}");
    assert_eq!(
        running.enrollment_source,
        Some(EnrollmentSource::CommunityEnrollment)
    );
    for entry in &running.logs {
        assert!(
            !entry.line.contains(test_pass),
            "plaintext password leaked in logs: {}",
            entry.line
        );
    }

    let bundle_path = community_bundle_path(&node_dir);
    assert!(bundle_path.is_file(), "community.bundle missing");
    let loaded_bundle = LinkBundle::load_file(&bundle_path).unwrap();
    assert_eq!(loaded_bundle, expected_bundle);
    assert_eq!(loaded_bundle.node_id, "node-west-01");
    assert_eq!(loaded_bundle.gsid, 77);
    assert_eq!(loaded_bundle.node_cert_sha256, fp_bytes);
    assert_eq!(loaded_bundle.hub_cert_sha256, [0xbb; 32]);

    let mode = fs::metadata(&bundle_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "community.bundle must be mode 0600");

    let meta_path = community_meta_path(&node_dir);
    assert!(meta_path.is_file(), "community.meta.json missing");
    let meta_raw = fs::read_to_string(&meta_path).unwrap();
    assert!(
        !meta_raw.contains(test_pass),
        "community.meta.json must never contain password"
    );
    let meta = load_community_meta(&node_dir).unwrap();
    assert_eq!(meta.node_id, "node-west-01");
    assert_eq!(meta.gsid, 77);
    assert_eq!(meta.expires_at_unix, expires_at);
    assert_eq!(meta.node_fp, fp);
    assert_eq!(meta.account.as_deref(), Some("community-host"));

    let passed_bundle = fs::read_to_string(&recorded_bundle_arg).unwrap();
    assert_eq!(
        Path::new(&passed_bundle),
        bundle_path.as_path(),
        "--link-bundle must point to community.bundle"
    );

    assert!(supervisor.drain_and_stop_blocking(Duration::from_secs(5)));
    let stopped = supervisor.status_snapshot();
    assert_eq!(stopped.state, NodeState::Stopped);
    assert_eq!(stopped.exit_code, Some(0));

    let obs = gw.join();
    assert_eq!(obs.account.as_deref(), Some("community-host"));
    assert_eq!(
        obs.proof_token.as_deref(),
        Some(b"ownership-cookie-token".as_slice())
    );
    assert_eq!(obs.proof_machine_hash, Some([0x24; 20]));
    assert!(obs.channel_binding.is_some());

    let seen_enroll = obs.enroll_request.expect("gateway must receive 0xE7 request");
    assert_eq!(seen_enroll.node_fp, fp_bytes);
    assert_eq!(seen_enroll.region, "us-west");
    assert_eq!(seen_enroll.label, "West Community Node");
    assert_eq!(seen_enroll.max_seats, 24);
    assert_eq!(seen_enroll.mod_manifest_sha256, expected_manifest_sha);
}

#[cfg(unix)]
#[test]
fn supervisor_sets_permanent_exit_code_on_banned_or_disabled_enrollment_and_none_on_transient() {
    let _guard = SCRIPT_EXEC_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    use launcher_core::types::HostNodeSettings;
    use node_supervisor::{
        DiscoveredPaths, NodeState, NodeSupervisor, StartParams, EXIT_CODE_SUPERSEDED,
        STAGED_SERVER_FILENAME,
    };

    for (code, expected_exit_code, expected_substr) in [
        (
            EnrollCommunityNodeError::AccountBanned,
            Some(EXIT_CODE_SUPERSEDED),
            "not permitted to host community nodes",
        ),
        (
            EnrollCommunityNodeError::Disabled,
            Some(EXIT_CODE_SUPERSEDED),
            "currently disabled on this realm",
        ),
        (
            EnrollCommunityNodeError::RateLimited,
            None,
            "Rate limited",
        ),
        (
            EnrollCommunityNodeError::InternalError,
            None,
            "Realm enrollment service error",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("data");
        let node_dir = data_dir.join("node");
        let identity_dir = node_dir.join("identity");
        let d2r_dir = tmp.path().join("d2r");
        let install_dir = tmp.path().join("install");
        let mods_dir = install_dir.join("client").join("mods");
        let source_server = install_dir.join("client").join(STAGED_SERVER_FILENAME);

        fs::create_dir_all(&d2r_dir).unwrap();
        fs::create_dir_all(&mods_dir).unwrap();
        write_test_mods(&mods_dir);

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
             exit 99\n"
        );
        fs::write(&source_server, script).unwrap();
        fs::set_permissions(&source_server, fs::Permissions::from_mode(0o755)).unwrap();

        let gw = MockQuicGateway::start(GatewayBehavior {
            expected_account: "community-host".to_owned(),
            expected_password: "test-password".to_owned(),
            identity_result: bs::RealmIdentityResult::Ok,
            enroll_reply: bs::EnrollCommunityNode::Err {
                code,
                message: "gateway refusal detail".to_owned(),
            },
        });

        let discovered = DiscoveredPaths {
            brand_product_id: "test-brand".into(),
            brand_display_name: "Test Brand".into(),
            realm_host: Some(gw.addr.to_string()),
            realm: None,
            data_dir,
            node_dir: node_dir.clone(),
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
            region: "us-west".into(),
            label: "West Community Node".into(),
            max_seats: 24,
            bundle_path: None,
            ..NodeConfig::default()
        };

        let mut params = StartParams::new(config, discovered);
        params.credentials = Some(EnrollmentCredentials::new("community-host", "test-password"));
        params.realm_ca_pem_override = Some(gw.ca_pem.clone());
        params.spki_pins_override = vec![gw.leaf_spki_pin];
        params.enrollment = Some(Arc::new(QuicCommunityEnrollmentProvider::with_prover(
            test_prover(),
        )));

        let supervisor = NodeSupervisor::new();
        supervisor.start(params).unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        while supervisor.is_active() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }

        let st = supervisor.status_snapshot();
        let _ = gw.join();
        assert_eq!(st.exit_code, expected_exit_code, "code={code:?}, status={st:?}");
        assert!(
            matches!(st.state, NodeState::Error(ref m) if m.contains(expected_substr)),
            "code={code:?}, state={:?}",
            st.state
        );
    }
}
