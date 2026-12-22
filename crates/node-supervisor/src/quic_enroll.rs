use std::time::Duration;

use d2_bnet::bncs_client as bc;
use d2_bnet::bncs_server::{self as bs, EnrollCommunityNodeError};
use d2_bnet::mcp_client::is_valid_region_id;
use d2_bnet::mcp_server::MAX_REGION_LABEL_LEN;
use d2_bnet::session::{BncsSession, Config, RealmError, TransportPolicy, DEFAULT_BNCS_PORT};
use d2_transport::ServerTrust;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::CertificateDer;

use crate::bundle::LinkBundle;
use crate::cookie_proof::{BnetCryptVmProver, IdentityProver};
use crate::enrollment::{
    community_bundle_path, save_community_meta, CommunityEnrollmentMeta, EnrollmentRequest,
    EnrollmentResult, EnrollmentSource, NEVER_EXPIRES_UNIX,
};
use crate::error::{Error, Result};

const SIGN_IN_REQUIRED_MSG: &str =
    "Account sign-in required — enter your realm account and password";
const MAX_SERVER_MESSAGE_CHARS: usize = 200;
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

fn check_cancelled(req: &EnrollmentRequest) -> Result<()> {
    if req.is_cancelled() {
        return Err(Error::Enrollment("Enrollment cancelled".to_owned()));
    }
    Ok(())
}

pub fn enroll_community_node(
    req: &EnrollmentRequest,
    prover_override: Option<&dyn IdentityProver>,
) -> Result<EnrollmentResult> {
    check_cancelled(req)?;
    let creds = req
        .credentials
        .as_ref()
        .ok_or_else(|| Error::Enrollment(SIGN_IN_REQUIRED_MSG.to_owned()))?;
    let account = creds.account.trim();
    if account.is_empty() || creds.password.is_empty() {
        return Err(Error::Enrollment(SIGN_IN_REQUIRED_MSG.to_owned()));
    }

    let node_fp = parse_lower_sha256_hex("node fingerprint", &req.identity.fingerprint)?;
    validate_node_config(&req.config)?;

    let (host, port) = resolve_gateway(req)?;
    let trust = build_server_trust(req, &host)?;

    let mods_dir = req
        .mods_dir
        .clone()
        .or_else(|| req.install_dir.as_ref().map(|d| d.join("client").join("mods")))
        .ok_or_else(|| {
            Error::Enrollment(
                "Mods directory is not configured for community node enrollment".to_owned(),
            )
        })?;
    let mod_manifest_sha256 = crate::mod_manifest::compute_mod_manifest_sha256(&mods_dir)?;

    let owned_prover;
    let prover: &dyn IdentityProver = match prover_override {
        Some(p) => p,
        None => {
            owned_prover = BnetCryptVmProver::from_inputs(&req.cookie_inputs)?;
            &owned_prover
        }
    };

    let endpoint_str = format_endpoint(&host, port);
    enroll_over_quic(
        req,
        account,
        &creds.password,
        node_fp,
        mod_manifest_sha256,
        &endpoint_str,
        trust,
        prover,
    )
}

#[allow(clippy::too_many_arguments)]
fn enroll_over_quic(
    req: &EnrollmentRequest,
    account: &str,
    password: &str,
    node_fp: [u8; 32],
    mod_manifest_sha256: [u8; 32],
    endpoint_str: &str,
    trust: ServerTrust,
    prover: &dyn IdentityProver,
) -> Result<EnrollmentResult> {
    check_cancelled(req)?;
    let cfg = Config::resolve(endpoint_str)
        .map_err(|e| map_connect_error(endpoint_str, e))?
        .with_policy(TransportPolicy::QuicOnly)
        .with_trust(trust);
    let mut bncs =
        BncsSession::connect(cfg).map_err(|e| map_connect_error(endpoint_str, e))?;
    bncs.logon(account, password).map_err(map_logon_error)?;
    check_cancelled(req)?;

    complete_identity_proof(&mut bncs, prover)?;
    check_cancelled(req)?;

    let enroll_req = bc::EnrollCommunityNode {
        node_fp,
        region: req.config.region.clone(),
        label: req.config.label.clone(),
        max_seats: req.config.max_seats,
        mod_manifest_sha256,
    };
    let reply = bncs
        .request(
            "community node enrollment",
            bc::BncsClient::EnrollCommunityNode(enroll_req),
            bs::ENROLL_COMMUNITY_NODE_ID,
        )
        .map_err(|e| Error::Enrollment(format!("Community node enrollment request failed: {e}")))?;

    let bs::BncsServer::EnrollCommunityNode(enroll_reply) = reply else {
        return Err(Error::Enrollment(
            "Realm gateway sent an unexpected frame instead of an 0xE7 enrollment reply"
                .to_owned(),
        ));
    };

    match enroll_reply {
        bs::EnrollCommunityNode::Err { code, message } => {
            Err(enroll_reply_error(code, &message))
        }
        bs::EnrollCommunityNode::Ok {
            node_id,
            gsid,
            expires_at_unix,
            hub_endpoint,
            hub_fp,
            ticket_verify_key: _,
            bundle,
        } => {
            let parsed =
                validate_enroll_ok_bundle(node_fp, &node_id, gsid, hub_fp, &bundle)?;
            check_cancelled(req)?;
            let bundle_path = community_bundle_path(&req.node_dir);
            parsed.save_file(&bundle_path)?;

            let meta = CommunityEnrollmentMeta {
                node_id,
                gsid,
                expires_at_unix,
                node_fp: req.identity.fingerprint.clone(),
                hub_endpoint,
                account: Some(account.to_owned()),
            };
            check_cancelled(req)?;
            save_community_meta(&req.node_dir, &meta)?;

            let _ = bncs.finish_and_drain(DRAIN_TIMEOUT);

            Ok(EnrollmentResult {
                bundle: parsed,
                bundle_path,
                source: EnrollmentSource::CommunityEnrollment,
                expires_at_unix: Some(expires_at_unix).filter(|&at| at != NEVER_EXPIRES_UNIX),
                enrolled_account: Some(account.to_owned()),
            })
        }
    }
}

pub fn is_permanent_enroll_refusal(code: EnrollCommunityNodeError) -> bool {
    match code {
        EnrollCommunityNodeError::AccountBanned | EnrollCommunityNodeError::Disabled => true,
        EnrollCommunityNodeError::IdentityRequired
        | EnrollCommunityNodeError::ManifestMismatch
        | EnrollCommunityNodeError::RateLimited
        | EnrollCommunityNodeError::InvalidRegion
        | EnrollCommunityNodeError::InvalidLabel
        | EnrollCommunityNodeError::InvalidMaxSeats
        | EnrollCommunityNodeError::NodeLimitReached
        | EnrollCommunityNodeError::InternalError => false,
    }
}

fn enroll_reply_error(code: EnrollCommunityNodeError, server_message: &str) -> Error {
    let msg = friendly_enroll_error(code, server_message);
    if is_permanent_enroll_refusal(code) {
        Error::EnrollmentRefused(msg)
    } else {
        Error::Enrollment(msg)
    }
}

pub fn friendly_enroll_error(code: EnrollCommunityNodeError, server_message: &str) -> String {
    let base = match code {
        EnrollCommunityNodeError::IdentityRequired => {
            "Account sign-in required — verify your Battle.net D2R ownership cookie in Settings"
        }
        EnrollCommunityNodeError::ManifestMismatch => {
            "Mods out of date — click Update in launcher"
        }
        EnrollCommunityNodeError::RateLimited => "Rate limited — try again shortly",
        EnrollCommunityNodeError::InvalidRegion => {
            "Invalid region slug — use lowercase letters, digits, and hyphens (e.g. us-west)"
        }
        EnrollCommunityNodeError::InvalidLabel => {
            "Invalid display label — use 1-48 printable characters"
        }
        EnrollCommunityNodeError::InvalidMaxSeats => {
            "Invalid max seats — choose between 1 and 256"
        }
        EnrollCommunityNodeError::NodeLimitReached => {
            "The realm could not add this node — ask its admins if this persists"
        }
        EnrollCommunityNodeError::AccountBanned => {
            "This account is not permitted to host community nodes"
        }
        EnrollCommunityNodeError::Disabled => {
            "Community node hosting is currently disabled on this realm"
        }
        EnrollCommunityNodeError::InternalError => {
            "Realm enrollment service error — try again shortly"
        }
    };

    let sanitized = sanitize_server_message(server_message);
    if sanitized.is_empty() || sanitized.eq_ignore_ascii_case(base) {
        base.to_owned()
    } else {
        format!("{base} ({sanitized})")
    }
}

fn sanitize_server_message(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    cleaned
        .trim()
        .chars()
        .take(MAX_SERVER_MESSAGE_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn parse_lower_sha256_hex(label: &str, value: &str) -> Result<[u8; 32]> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Error::Enrollment(format!(
            "Invalid {label}: expected 64 lowercase hex characters"
        )));
    }
    let bytes = hex::decode(value).map_err(|_| {
        Error::Enrollment(format!(
            "Invalid {label}: expected 64 lowercase hex characters"
        ))
    })?;
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn validate_node_config(config: &crate::config::NodeConfig) -> Result<()> {
    if !(1..=bs::MAX_ENROLL_SEATS).contains(&config.max_seats) {
        return Err(Error::Enrollment(
            "Invalid max seats — choose between 1 and 256".to_owned(),
        ));
    }
    if !is_valid_region_id(&config.region) {
        return Err(Error::Enrollment(
            "Invalid region slug — use lowercase letters, digits, and hyphens (e.g. us-west)"
                .to_owned(),
        ));
    }
    if !(1..=MAX_REGION_LABEL_LEN).contains(&config.label.len())
        || config.label.trim().is_empty()
        || config.label.chars().any(char::is_control)
    {
        return Err(Error::Enrollment(
            "Invalid display label — use 1-48 printable characters".to_owned(),
        ));
    }
    Ok(())
}

fn resolve_gateway(req: &EnrollmentRequest) -> Result<(String, u16)> {
    if let Some(realm) = &req.realm {
        let raw = realm.host.trim();
        if raw.is_empty() {
            return Err(Error::Enrollment(
                "Realm gateway host is not configured".to_owned(),
            ));
        }
        let default_port = realm.port.unwrap_or(DEFAULT_BNCS_PORT);
        if default_port == 0 {
            return Err(Error::Enrollment(
                "Realm gateway port must be between 1 and 65535".to_owned(),
            ));
        }
        return d2_transport::udp::parse_host_port(raw, default_port)
            .map_err(|e| Error::Enrollment(format!("Invalid realm gateway host {raw:?}: {e}")));
    }
    let raw = req
        .realm_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Enrollment("Realm gateway host is not configured".to_owned()))?;
    d2_transport::udp::parse_host_port(raw, DEFAULT_BNCS_PORT)
        .map_err(|e| Error::Enrollment(format!("Invalid realm gateway host {raw:?}: {e}")))
}

fn format_endpoint(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn build_server_trust(req: &EnrollmentRequest, host: &str) -> Result<ServerTrust> {
    let ca_pem: Vec<u8> = if let Some(override_pem) = &req.realm_ca_pem_override {
        override_pem.clone()
    } else if let Some(ca_rel) = req.realm.as_ref().and_then(|r| r.ca_cert.as_deref()) {
        let install_dir = req.install_dir.as_deref().ok_or_else(|| {
            Error::Enrollment(
                "Realm CA certificate cannot be loaded because install_dir is not configured"
                    .to_owned(),
            )
        })?;
        launcher_core::launch::read_realm_ca(install_dir, ca_rel).map_err(|e| {
            Error::Enrollment(format!("Failed to load realm CA certificate: {e}"))
        })?
    } else {
        return Err(Error::Enrollment(
            "Realm CA certificate is required for QUIC community node enrollment".to_owned(),
        ));
    };

    if ca_pem.is_empty() {
        return Err(Error::Enrollment(
            "Realm CA certificate PEM is empty".to_owned(),
        ));
    }

    let mut roots_der = Vec::new();
    for item in CertificateDer::pem_slice_iter(&ca_pem) {
        let cert = item.map_err(|e| {
            Error::Enrollment(format!("Invalid realm CA certificate PEM: {e}"))
        })?;
        roots_der.push(cert.as_ref().to_vec());
    }
    if roots_der.is_empty() {
        return Err(Error::Enrollment(
            "Realm CA certificate PEM contains no certificates".to_owned(),
        ));
    }

    let spki_pins = if !req.spki_pins_override.is_empty() {
        req.spki_pins_override.clone()
    } else if let Some(realm) = &req.realm {
        let mut pins = Vec::with_capacity(realm.spki_pins.len());
        for pin in &realm.spki_pins {
            let parsed = d2_transport::parse_fingerprint_hex(pin).ok_or_else(|| {
                Error::Enrollment(format!(
                    "Invalid realm SPKI pin {pin:?}: expected 64 hex characters"
                ))
            })?;
            pins.push(parsed);
        }
        pins
    } else {
        Vec::new()
    };

    let trust = ServerTrust::RealmCa {
        roots_der,
        server_name: host.to_owned(),
        spki_pins,
    };
    trust.validate().map_err(|e| {
        Error::Enrollment(format!("Invalid realm TLS trust configuration: {e}"))
    })?;
    Ok(trust)
}

fn map_connect_error(endpoint: &str, err: RealmError) -> Error {
    match err {
        RealmError::Timeout { .. } => Error::Enrollment(format!(
            "Timed out connecting to realm gateway {endpoint}"
        )),
        RealmError::Closed => Error::Enrollment(format!(
            "Realm gateway {endpoint} closed the connection"
        )),
        other => Error::Enrollment(format!(
            "Failed to connect to realm gateway {endpoint}: {other}"
        )),
    }
}

fn map_logon_error(err: RealmError) -> Error {
    match err {
        RealmError::Refused { code, info, .. } => {
            let detail = info.as_deref().map(sanitize_server_message).unwrap_or_default();
            let base = match code {
                bs::logon::NO_ACCOUNT => "Realm sign-in failed — account not found",
                bs::logon::WRONG_PASSWORD => "Realm sign-in failed — wrong password",
                bs::logon::CLOSED => "Realm sign-in failed — account is closed",
                bs::logon::UPGRADE => "Realm sign-in failed — account upgrade required",
                _ => {
                    return Error::Enrollment(if detail.is_empty() {
                        format!("Realm sign-in refused (0x{code:x})")
                    } else {
                        format!("Realm sign-in refused (0x{code:x}): {detail}")
                    });
                }
            };
            Error::Enrollment(if detail.is_empty() {
                base.to_owned()
            } else {
                format!("{base} ({detail})")
            })
        }
        RealmError::Timeout { .. } => Error::Enrollment(
            "Realm sign-in timed out — check your connection and try again".to_owned(),
        ),
        RealmError::Closed => Error::Enrollment(
            "Realm gateway closed the connection during sign-in".to_owned(),
        ),
        other => Error::Enrollment(format!("Realm sign-in failed: {other}")),
    }
}

fn check_identity_result(code: bs::RealmIdentityResult) -> Result<()> {
    match code {
        bs::RealmIdentityResult::Ok | bs::RealmIdentityResult::NotRequired => Ok(()),
        bs::RealmIdentityResult::BadProof => Err(Error::Enrollment(
            "D2R ownership proof rejected — refresh your Battle.net cookie and try again"
                .to_owned(),
        )),
        bs::RealmIdentityResult::BoundToAnotherIdentity => Err(Error::Enrollment(
            "This account is already bound to a different Battle.net identity".to_owned(),
        )),
        bs::RealmIdentityResult::Expired => Err(Error::Enrollment(
            "D2R ownership proof challenge expired — try again".to_owned(),
        )),
    }
}

fn complete_identity_proof(bncs: &mut BncsSession, prover: &dyn IdentityProver) -> Result<()> {
    let timeout = bncs.config().timeout;
    let frame = bncs
        .wait_for(
            "realm identity challenge",
            bs::REALM_IDENTITY_PROOF_ID,
            timeout,
        )
        .map_err(|e| match e {
            RealmError::Timeout { .. } => Error::Enrollment(
                "Realm gateway did not send a D2R ownership identity challenge before timeout"
                    .to_owned(),
            ),
            other => Error::Enrollment(format!(
                "Failed waiting for realm identity challenge: {other}"
            )),
        })?;

    match frame {
        bs::BncsServer::RealmIdentityProof(bs::RealmIdentityProof::Challenge { challenge }) => {
            let nonce: [u8; 32] = challenge.try_into().map_err(|_| {
                Error::Enrollment(
                    "Realm gateway sent a malformed 0xE6 identity challenge".to_owned(),
                )
            })?;
            let exporter = bncs
                .quic_conn()
                .ok_or_else(|| {
                    Error::Enrollment(
                        "Community node enrollment requires a QUIC gateway connection".to_owned(),
                    )
                })?
                .channel_binding()
                .map_err(|e| {
                    Error::Enrollment(format!(
                        "Failed to derive QUIC TLS channel binding for 0xE6 proof: {e}"
                    ))
                })?;

            let payload = prover.prove(nonce, exporter)?;
            if payload.token.len() > bc::MAX_IDENTITY_TOKEN_LEN
                || payload.proof.len() > bc::MAX_IDENTITY_PROOF_LEN
            {
                return Err(Error::Enrollment(
                    "D2R ownership proof exceeds realm protocol size limits".to_owned(),
                ));
            }
            bncs.send(bc::BncsClient::RealmIdentityProof(
                bc::RealmIdentityProof {
                    token: payload.token,
                    machine_hash: payload.machine_hash,
                    proof: payload.proof,
                },
            ))
            .map_err(|e| {
                Error::Enrollment(format!("Failed to send realm identity proof: {e}"))
            })?;

            let verdict = bncs
                .wait_for("realm identity verdict", bs::REALM_IDENTITY_PROOF_ID, timeout)
                .map_err(|e| {
                    Error::Enrollment(format!("Failed waiting for realm identity verdict: {e}"))
                })?;
            match verdict {
                bs::BncsServer::RealmIdentityProof(bs::RealmIdentityProof::Result { code }) => {
                    check_identity_result(code)
                }
                _ => Err(Error::Enrollment(
                    "Realm gateway sent an unexpected 0xE6 frame instead of a verdict".to_owned(),
                )),
            }
        }
        bs::BncsServer::RealmIdentityProof(bs::RealmIdentityProof::Result { code }) => match code {
            bs::RealmIdentityResult::NotRequired => Ok(()),
            bs::RealmIdentityResult::Ok => Err(Error::Enrollment(
                "Realm gateway sent an unexpected 0xE6 Ok result without a challenge".to_owned(),
            )),
            other => check_identity_result(other),
        },
        _ => Err(Error::Enrollment(
            "Realm gateway sent an unexpected frame while waiting for 0xE6 identity challenge"
                .to_owned(),
        )),
    }
}

fn validate_enroll_ok_bundle(
    expected_node_fp: [u8; 32],
    expected_node_id: &str,
    expected_gsid: u16,
    expected_hub_fp: [u8; 32],
    bundle_text: &str,
) -> Result<LinkBundle> {
    let parsed = LinkBundle::decode_text(bundle_text)?;
    if parsed.node_cert_sha256 != expected_node_fp {
        return Err(Error::Enrollment(
            "Enrolled link bundle node_cert_sha256 does not match local node fingerprint"
                .to_owned(),
        ));
    }
    if parsed.hub_cert_sha256 != expected_hub_fp {
        return Err(Error::Enrollment(
            "Enrolled link bundle hub_cert_sha256 does not match gateway hub_fp".to_owned(),
        ));
    }
    if parsed.node_id != expected_node_id {
        return Err(Error::Enrollment(format!(
            "Enrolled link bundle node_id {:?} does not match gateway node_id {:?}",
            parsed.node_id, expected_node_id
        )));
    }
    if parsed.gsid != u32::from(expected_gsid) {
        return Err(Error::Enrollment(format!(
            "Enrolled link bundle gsid {} does not match gateway gsid {}",
            parsed.gsid, expected_gsid
        )));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use launcher_core::brand::BrandRealm;

    use super::*;
    use crate::bundle::LINK_PROTOCOL_VERSION;
    use crate::config::NodeConfig;
    use crate::enrollment::{CookieProofInputs, EnrollmentCredentials};
    use crate::identity::NodeIdentity;

    fn sample_realm() -> BrandRealm {
        serde_json::from_value(serde_json::json!({
            "host": "realm.example.invalid",
            "port": 6112,
            "rustGateway": true,
            "d2r": true,
            "quicOnly": true,
            "caCert": "client/realm/realm-ca.pem",
            "spkiPins": ["11".repeat(32)],
        }))
        .unwrap()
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

    fn sample_ca_pem() -> Vec<u8> {
        let cert = rcgen::generate_simple_self_signed(vec!["realm.example.invalid".to_owned()])
            .unwrap();
        der_to_pem(cert.cert.der())
    }

    fn sample_request() -> EnrollmentRequest {
        EnrollmentRequest {
            identity: NodeIdentity {
                base_path: PathBuf::from("/tmp/node/identity/node"),
                cert_path: PathBuf::from("/tmp/node/identity/node.crt"),
                key_path: PathBuf::from("/tmp/node/identity/node.key"),
                fingerprint: "aa".repeat(32),
            },
            config: NodeConfig {
                region: "us-west".to_owned(),
                label: "Community Box".to_owned(),
                max_seats: 32,
                ..NodeConfig::default()
            },
            realm_host: None,
            mods_dir: Some(PathBuf::from("/tmp/install/client/mods")),
            realm: Some(sample_realm()),
            install_dir: Some(PathBuf::from("/tmp/install")),
            node_dir: PathBuf::from("/tmp/node"),
            credentials: Some(EnrollmentCredentials::new("player-one", "s3cr3t-pass")),
            cookie_inputs: CookieProofInputs::default(),
            realm_ca_pem_override: Some(sample_ca_pem()),
            spki_pins_override: Vec::new(),
            cancel: None,
        }
    }

    #[test]
    fn friendly_enroll_error_maps_all_ten_variants_and_sanitizes() {
        let cases = [
            (
                EnrollCommunityNodeError::IdentityRequired,
                "Account sign-in required — verify your Battle.net D2R ownership cookie in Settings",
            ),
            (
                EnrollCommunityNodeError::ManifestMismatch,
                "Mods out of date — click Update in launcher",
            ),
            (
                EnrollCommunityNodeError::RateLimited,
                "Rate limited — try again shortly",
            ),
            (
                EnrollCommunityNodeError::InvalidRegion,
                "Invalid region slug — use lowercase letters, digits, and hyphens (e.g. us-west)",
            ),
            (
                EnrollCommunityNodeError::InvalidLabel,
                "Invalid display label — use 1-48 printable characters",
            ),
            (
                EnrollCommunityNodeError::InvalidMaxSeats,
                "Invalid max seats — choose between 1 and 256",
            ),
            (
                EnrollCommunityNodeError::NodeLimitReached,
                "The realm could not add this node — ask its admins if this persists",
            ),
            (
                EnrollCommunityNodeError::AccountBanned,
                "This account is not permitted to host community nodes",
            ),
            (
                EnrollCommunityNodeError::Disabled,
                "Community node hosting is currently disabled on this realm",
            ),
            (
                EnrollCommunityNodeError::InternalError,
                "Realm enrollment service error — try again shortly",
            ),
        ];

        for (code, expected) in cases {
            assert_eq!(friendly_enroll_error(code, ""), expected);
            assert_eq!(friendly_enroll_error(code, "   \r\n\t\x07  "), expected);
            assert_eq!(friendly_enroll_error(code, expected), expected);
            assert_eq!(
                friendly_enroll_error(code, "extra\x00detail\r\n\x1b"),
                format!("{expected} (extradetail)")
            );
        }

        let long_msg = "x".repeat(350);
        let rendered = friendly_enroll_error(EnrollCommunityNodeError::RateLimited, &long_msg);
        assert_eq!(
            rendered,
            format!("Rate limited — try again shortly ({})", "x".repeat(200))
        );
    }

    #[test]
    fn enroll_reply_error_marks_only_permanent_refusals() {
        for code in [
            EnrollCommunityNodeError::AccountBanned,
            EnrollCommunityNodeError::Disabled,
        ] {
            assert!(is_permanent_enroll_refusal(code), "{code:?}");
            let err = enroll_reply_error(code, "admin ban");
            assert!(
                matches!(err, Error::EnrollmentRefused(ref m) if m.contains("admin ban")),
                "code={code:?}, err={err:?}"
            );
        }

        for code in [
            EnrollCommunityNodeError::IdentityRequired,
            EnrollCommunityNodeError::ManifestMismatch,
            EnrollCommunityNodeError::RateLimited,
            EnrollCommunityNodeError::InvalidRegion,
            EnrollCommunityNodeError::InvalidLabel,
            EnrollCommunityNodeError::InvalidMaxSeats,
            EnrollCommunityNodeError::NodeLimitReached,
            EnrollCommunityNodeError::InternalError,
        ] {
            assert!(!is_permanent_enroll_refusal(code), "{code:?}");
            let err = enroll_reply_error(code, "retryable");
            assert!(
                matches!(err, Error::Enrollment(ref m) if m.contains("retryable")),
                "code={code:?}, err={err:?}"
            );
        }
    }

    #[test]
    fn preflight_rejects_missing_or_empty_credentials() {
        let mut req = sample_request();
        req.credentials = None;
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(matches!(err, Error::Enrollment(ref m) if m == SIGN_IN_REQUIRED_MSG), "{err}");

        req.credentials = Some(EnrollmentCredentials::new("   ", "s3cr3t-pass"));
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(matches!(err, Error::Enrollment(ref m) if m == SIGN_IN_REQUIRED_MSG), "{err}");
        assert!(!err.to_string().contains("s3cr3t-pass"));

        req.credentials = Some(EnrollmentCredentials::new("player-one", ""));
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(matches!(err, Error::Enrollment(ref m) if m == SIGN_IN_REQUIRED_MSG), "{err}");
    }

    #[test]
    fn preflight_rejects_invalid_node_fp_hex() {
        for bad in ["", &"aa".repeat(31), &"AA".repeat(32), &"zz".repeat(32)] {
            let mut req = sample_request();
            req.identity.fingerprint = bad.to_owned();
            let err = enroll_community_node(&req, None).unwrap_err();
            assert!(
                matches!(err, Error::Enrollment(ref m) if m.contains("node fingerprint")),
                "bad={bad:?}, err={err}"
            );
        }
    }

    #[test]
    fn preflight_rejects_invalid_node_config() {
        let mut req = sample_request();
        req.config.max_seats = 0;
        assert!(matches!(enroll_community_node(&req, None), Err(Error::Enrollment(m)) if m.contains("max seats")));

        req.config.max_seats = 257;
        assert!(matches!(enroll_community_node(&req, None), Err(Error::Enrollment(m)) if m.contains("max seats")));

        let mut req = sample_request();
        req.config.region = "US_WEST".to_owned();
        assert!(matches!(enroll_community_node(&req, None), Err(Error::Enrollment(m)) if m.contains("region")));

        let mut req = sample_request();
        req.config.label = "bad\nlabel".to_owned();
        assert!(matches!(enroll_community_node(&req, None), Err(Error::Enrollment(m)) if m.contains("label")));

        req.config.label = "a".repeat(49);
        assert!(matches!(enroll_community_node(&req, None), Err(Error::Enrollment(m)) if m.contains("label")));
    }

    #[test]
    fn preflight_rejects_missing_or_invalid_ca_pem() {
        let mut req = sample_request();
        req.realm_ca_pem_override = None;
        if let Some(realm) = req.realm.as_mut() {
            realm.ca_cert = None;
        }
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m.contains("CA certificate")),
            "{err}"
        );

        let mut req = sample_request();
        req.realm_ca_pem_override = Some(Vec::new());
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(matches!(err, Error::Enrollment(ref m) if m.contains("empty")), "{err}");

        let mut req = sample_request();
        req.realm_ca_pem_override = Some(b"not a pem certificate".to_vec());
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m.contains("no certificates")),
            "{err}"
        );

        let mut req = sample_request();
        req.realm_ca_pem_override =
            Some(b"-----BEGIN CERTIFICATE-----\n!!!invalid-base64!!!\n-----END CERTIFICATE-----\n".to_vec());
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m.contains("Invalid realm CA certificate PEM")),
            "{err}"
        );
    }

    #[test]
    fn preflight_rejects_invalid_spki_pin_hex() {
        for bad_pin in ["short", &"gg".repeat(32), &"11".repeat(31)] {
            let mut req = sample_request();
            req.realm.as_mut().unwrap().spki_pins = vec![bad_pin.to_owned()];
            let err = enroll_community_node(&req, None).unwrap_err();
            assert!(
                matches!(err, Error::Enrollment(ref m) if m.contains("SPKI pin")),
                "bad_pin={bad_pin:?}, err={err}"
            );
        }
    }

    #[test]
    fn preflight_rejects_missing_gateway_and_reserved_server_name() {
        let mut req = sample_request();
        req.realm = None;
        req.realm_host = None;
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m.contains("gateway host")),
            "{err}"
        );

        let mut req = sample_request();
        req.realm.as_mut().unwrap().host = "evil.d2.invalid".to_owned();
        let err = enroll_community_node(&req, None).unwrap_err();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m.contains("TLS trust")),
            "{err}"
        );
    }

    #[test]
    fn validate_enroll_ok_bundle_checks_every_field() {
        let node_fp = [0xaa; 32];
        let hub_fp = [0xbb; 32];
        let bundle = LinkBundle {
            version: LINK_PROTOCOL_VERSION,
            node_id: "node-1".to_owned(),
            gsid: 42,
            hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
            hub_cert_sha256: hub_fp,
            node_cert_sha256: node_fp,
            lease_ttl_ms: 30_000,
            fence_margin_ms: 5_000,
            heartbeat_ms: 2_000,
        };
        let text = bundle.encode_text().unwrap();

        let parsed = validate_enroll_ok_bundle(node_fp, "node-1", 42, hub_fp, &text).unwrap();
        assert_eq!(parsed, bundle);

        assert!(validate_enroll_ok_bundle([0xcc; 32], "node-1", 42, hub_fp, &text).is_err());
        assert!(validate_enroll_ok_bundle(node_fp, "node-1", 42, [0xdd; 32], &text).is_err());
        assert!(validate_enroll_ok_bundle(node_fp, "node-2", 42, hub_fp, &text).is_err());
        assert!(validate_enroll_ok_bundle(node_fp, "node-1", 43, hub_fp, &text).is_err());
    }

    #[test]
    fn identity_and_logon_error_mappings_are_user_friendly() {
        assert!(check_identity_result(bs::RealmIdentityResult::Ok).is_ok());
        assert!(check_identity_result(bs::RealmIdentityResult::NotRequired).is_ok());
        assert!(matches!(
            check_identity_result(bs::RealmIdentityResult::BadProof),
            Err(Error::Enrollment(m)) if m.contains("cookie")
        ));
        assert!(matches!(
            check_identity_result(bs::RealmIdentityResult::BoundToAnotherIdentity),
            Err(Error::Enrollment(m)) if m.contains("different Battle.net identity")
        ));
        assert!(matches!(
            check_identity_result(bs::RealmIdentityResult::Expired),
            Err(Error::Enrollment(m)) if m.contains("expired")
        ));

        let wrong_pw = map_logon_error(RealmError::Refused {
            step: "account logon",
            code: bs::logon::WRONG_PASSWORD,
            info: None,
        });
        assert!(matches!(wrong_pw, Error::Enrollment(m) if m.contains("wrong password")));

        let closed = map_logon_error(RealmError::Refused {
            step: "account logon",
            code: bs::logon::CLOSED,
            info: Some("policy\x07violation".to_owned()),
        });
        assert!(
            matches!(closed, Error::Enrollment(m) if m.contains("account is closed") && m.contains("policyviolation"))
        );
    }

    struct EchoProver {
        token: Vec<u8>,
        machine_hash: [u8; 20],
    }

    impl IdentityProver for EchoProver {
        fn prove(&self, nonce: [u8; 32], exporter: [u8; 32]) -> Result<crate::cookie_proof::IdentityProofPayload> {
            let mut proof = Vec::with_capacity(64);
            proof.extend_from_slice(&nonce);
            proof.extend_from_slice(&exporter);
            Ok(crate::cookie_proof::IdentityProofPayload {
                token: self.token.clone(),
                machine_hash: self.machine_hash,
                proof,
            })
        }
    }

    struct MockGateway {
        addr: std::net::SocketAddr,
        ca_pem: Vec<u8>,
        handle: std::thread::JoinHandle<(bc::EnrollCommunityNode, [u8; 32], Vec<u8>)>,
        _endpoint: std::sync::Arc<d2_transport::quic::QuicEndpoint>,
    }

    fn spawn_mock_quic_gateway(enroll_reply: bs::EnrollCommunityNode) -> MockGateway {
        spawn_mock_quic_gateway_with_cancel(enroll_reply, None)
    }

    fn spawn_mock_quic_gateway_with_cancel(
        enroll_reply: bs::EnrollCommunityNode,
        cancel_before_reply: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) -> MockGateway {
        use std::io::{Read, Write};

        use d2_bnet::frame::{bncs_frame, split_bncs, PROTOCOL_BNCS};
        use d2_bnet::wire::{CBytes, Rest};
        use d2_transport::quic::{Identity, QuicEndpoint, ServerEndpointConfig, ALPN_GATEWAY};

        let mut ca_params = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();
        let ca_pem = der_to_pem(ca_cert.der());

        let leaf_params = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
        let leaf_key = rcgen::KeyPair::generate().unwrap();
        let issuer = rcgen::Issuer::new(ca_params, ca_key);
        let leaf_cert = leaf_params.signed_by(&leaf_key, &issuer).unwrap();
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

        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut proto = [0u8; 1];
            stream.read_exact(&mut proto).unwrap();
            assert_eq!(proto[0], PROTOCOL_BNCS);

            let mut buf = Vec::new();
            let mut recv_msg = |stream: &mut d2_transport::PeerStream| -> bc::BncsClient {
                loop {
                    if let Some(frame) = split_bncs(&buf).unwrap() {
                        let msg = bc::BncsClient::decode(frame.id, frame.body).unwrap();
                        let size = frame.size;
                        buf.drain(..size);
                        return msg;
                    }
                    let mut tmp = [0u8; 4096];
                    let n = stream.read(&mut tmp).unwrap();
                    assert!(n > 0, "unexpected EOF on mock gateway");
                    buf.extend_from_slice(&tmp[..n]);
                }
            };
            let send_msg = |stream: &mut d2_transport::PeerStream, msg: bs::BncsServer| {
                let bytes = bncs_frame(msg.id(), &msg.encode_body().unwrap()).unwrap();
                stream.write_all(&bytes).unwrap();
            };

            assert!(matches!(recv_msg(&mut stream), bc::BncsClient::AuthInfo(_)));
            send_msg(
                &mut stream,
                bs::BncsServer::AuthInfo(bs::AuthInfo {
                    logon_type: 0,
                    server_token: 0x1234_5678,
                    udp_value: 0,
                    mpq_filetime: 0,
                    mpq_filename: "ver-IX86-1.mpq".to_owned(),
                    value_string: CBytes(b"QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=".to_vec()),
                    signature: Rest(Vec::new()),
                }),
            );
            assert!(matches!(recv_msg(&mut stream), bc::BncsClient::AuthCheck(_)));
            send_msg(
                &mut stream,
                bs::BncsServer::AuthCheck(bs::AuthCheck {
                    result: 0,
                    info: String::new(),
                }),
            );
            assert!(matches!(
                recv_msg(&mut stream),
                bc::BncsClient::LogonResponse2(_)
            ));
            send_msg(
                &mut stream,
                bs::BncsServer::LogonResponse2(bs::LogonResponse2 {
                    status: 0,
                    info: None,
                }),
            );

            let challenge = [0x42u8; 32];
            send_msg(
                &mut stream,
                bs::BncsServer::RealmIdentityProof(bs::RealmIdentityProof::Challenge {
                    challenge: challenge.to_vec(),
                }),
            );
            let bc::BncsClient::RealmIdentityProof(proof_msg) = recv_msg(&mut stream) else {
                panic!("expected 0xE6 proof");
            };
            let server_exporter = stream.channel_binding().unwrap();
            assert_eq!(&proof_msg.proof[..32], &challenge);
            assert_eq!(&proof_msg.proof[32..64], &server_exporter);
            send_msg(
                &mut stream,
                bs::BncsServer::RealmIdentityProof(bs::RealmIdentityProof::Result {
                    code: bs::RealmIdentityResult::Ok,
                }),
            );

            let bc::BncsClient::EnrollCommunityNode(enroll_req) = recv_msg(&mut stream) else {
                panic!("expected 0xE7 enroll request");
            };
            if let Some(flag) = cancel_before_reply {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            send_msg(
                &mut stream,
                bs::BncsServer::EnrollCommunityNode(enroll_reply),
            );
            let _ = stream.finish_and_drain(Duration::from_secs(2));
            (enroll_req, server_exporter, proof_msg.proof)
        });

        MockGateway {
            addr,
            ca_pem,
            handle,
            _endpoint: endpoint,
        }
    }

    #[test]
    fn loopback_quic_enroll_ok_writes_bundle_and_meta() {
        let tmp = tempfile::tempdir().unwrap();
        let node_fp = [0xaa; 32];
        let hub_fp = [0xbb; 32];
        let manifest_sha = [0x77; 32];
        let bundle = LinkBundle {
            version: LINK_PROTOCOL_VERSION,
            node_id: "node-alpha".to_owned(),
            gsid: 19,
            hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
            hub_cert_sha256: hub_fp,
            node_cert_sha256: node_fp,
            lease_ttl_ms: 30_000,
            fence_margin_ms: 5_000,
            heartbeat_ms: 2_000,
        };
        let reply = bs::EnrollCommunityNode::Ok {
            node_id: "node-alpha".to_owned(),
            gsid: 19,
            expires_at_unix: 1_900_000_000,
            hub_endpoint: "203.0.113.10:6114".to_owned(),
            hub_fp,
            ticket_verify_key: [0x55; 32],
            bundle: bundle.encode_text().unwrap(),
        };

        let gw = spawn_mock_quic_gateway(reply);
        let mut req = sample_request();
        req.realm = None;
        req.realm_host = Some(gw.addr.to_string());
        req.node_dir = tmp.path().join("node");
        req.realm_ca_pem_override = Some(gw.ca_pem);

        let (host, port) = resolve_gateway(&req).unwrap();
        let trust = build_server_trust(&req, &host).unwrap();
        let prover = EchoProver {
            token: b"test-token".to_vec(),
            machine_hash: [0x33; 20],
        };
        let res = enroll_over_quic(
            &req,
            "player-one",
            "s3cr3t-pass",
            node_fp,
            manifest_sha,
            &format_endpoint(&host, port),
            trust,
            &prover,
        )
        .unwrap();

        let (seen_req, _exporter, _proof) = gw.handle.join().unwrap();
        assert_eq!(seen_req.node_fp, node_fp);
        assert_eq!(seen_req.region, "us-west");
        assert_eq!(seen_req.label, "Community Box");
        assert_eq!(seen_req.max_seats, 32);
        assert_eq!(seen_req.mod_manifest_sha256, manifest_sha);

        assert_eq!(res.bundle, bundle);
        assert_eq!(res.bundle_path, community_bundle_path(&req.node_dir));
        assert_eq!(res.source, EnrollmentSource::CommunityEnrollment);
        assert_eq!(res.expires_at_unix, Some(1_900_000_000));
        assert_eq!(res.enrolled_account.as_deref(), Some("player-one"));
        assert_eq!(LinkBundle::load_file(&res.bundle_path).unwrap(), bundle);
        let meta = crate::enrollment::load_community_meta(&req.node_dir).unwrap();
        assert_eq!(meta.node_id, "node-alpha");
        assert_eq!(meta.gsid, 19);
        assert_eq!(meta.expires_at_unix, 1_900_000_000);
        assert_eq!(meta.node_fp, "aa".repeat(32));
        assert_eq!(meta.hub_endpoint, "203.0.113.10:6114");
        assert_eq!(meta.account.as_deref(), Some("player-one"));
    }

    #[test]
    fn loopback_quic_enroll_refusal_and_tampered_bundle_write_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let node_fp = [0xaa; 32];
        let manifest_sha = [0x77; 32];
        let prover = EchoProver {
            token: b"test-token".to_vec(),
            machine_hash: [0x33; 20],
        };

        let gw = spawn_mock_quic_gateway(bs::EnrollCommunityNode::Err {
            code: EnrollCommunityNodeError::ManifestMismatch,
            message: "expected v2".to_owned(),
        });
        let mut req = sample_request();
        req.realm = None;
        req.realm_host = Some(gw.addr.to_string());
        req.node_dir = tmp.path().join("node-err");
        req.realm_ca_pem_override = Some(gw.ca_pem);
        let (host, port) = resolve_gateway(&req).unwrap();
        let trust = build_server_trust(&req, &host).unwrap();
        let err = enroll_over_quic(
            &req,
            "player-one",
            "s3cr3t-pass",
            node_fp,
            manifest_sha,
            &format_endpoint(&host, port),
            trust,
            &prover,
        )
        .unwrap_err();
        gw.handle.join().unwrap();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m.contains("Mods out of date") && m.contains("expected v2")),
            "{err}"
        );
        assert!(!community_bundle_path(&req.node_dir).exists());

        for (code, expected_substr, subdir) in [
            (
                EnrollCommunityNodeError::AccountBanned,
                "not permitted to host community nodes",
                "node-banned",
            ),
            (
                EnrollCommunityNodeError::Disabled,
                "currently disabled on this realm",
                "node-disabled",
            ),
        ] {
            let gw_refused = spawn_mock_quic_gateway(bs::EnrollCommunityNode::Err {
                code,
                message: "revoked by admin".to_owned(),
            });
            let mut req_refused = sample_request();
            req_refused.realm = None;
            req_refused.realm_host = Some(gw_refused.addr.to_string());
            req_refused.node_dir = tmp.path().join(subdir);
            req_refused.realm_ca_pem_override = Some(gw_refused.ca_pem);
            let (h, p) = resolve_gateway(&req_refused).unwrap();
            let t = build_server_trust(&req_refused, &h).unwrap();
            let refused = enroll_over_quic(
                &req_refused,
                "player-one",
                "s3cr3t-pass",
                node_fp,
                manifest_sha,
                &format_endpoint(&h, p),
                t,
                &prover,
            )
            .unwrap_err();
            gw_refused.handle.join().unwrap();
            assert!(
                matches!(refused, Error::EnrollmentRefused(ref m) if m.contains(expected_substr) && m.contains("revoked by admin")),
                "code={code:?}, err={refused:?}"
            );
            assert!(!community_bundle_path(&req_refused.node_dir).exists());
        }

        let tampered_bundle = LinkBundle {
            version: LINK_PROTOCOL_VERSION,
            node_id: "node-alpha".to_owned(),
            gsid: 19,
            hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
            hub_cert_sha256: [0xbb; 32],
            node_cert_sha256: [0xff; 32],
            lease_ttl_ms: 30_000,
            fence_margin_ms: 5_000,
            heartbeat_ms: 2_000,
        };
        let gw2 = spawn_mock_quic_gateway(bs::EnrollCommunityNode::Ok {
            node_id: "node-alpha".to_owned(),
            gsid: 19,
            expires_at_unix: 1_900_000_000,
            hub_endpoint: "203.0.113.10:6114".to_owned(),
            hub_fp: [0xbb; 32],
            ticket_verify_key: [0x55; 32],
            bundle: tampered_bundle.encode_text().unwrap(),
        });
        let mut req2 = sample_request();
        req2.realm = None;
        req2.realm_host = Some(gw2.addr.to_string());
        req2.node_dir = tmp.path().join("node-tampered");
        req2.realm_ca_pem_override = Some(gw2.ca_pem);
        let (host2, port2) = resolve_gateway(&req2).unwrap();
        let trust2 = build_server_trust(&req2, &host2).unwrap();
        let err2 = enroll_over_quic(
            &req2,
            "player-one",
            "s3cr3t-pass",
            node_fp,
            manifest_sha,
            &format_endpoint(&host2, port2),
            trust2,
            &prover,
        )
        .unwrap_err();
        gw2.handle.join().unwrap();
        assert!(
            matches!(err2, Error::Enrollment(ref m) if m.contains("node_cert_sha256")),
            "{err2}"
        );
        assert!(!community_bundle_path(&req2.node_dir).exists());
    }

    #[test]
    fn resolve_gateway_normalizes_ipv6_and_host_port_for_brand_realm() {
        let mut req = sample_request();
        req.realm.as_mut().unwrap().host = "[::1]".to_owned();
        req.realm.as_mut().unwrap().port = Some(6112);
        let (host, port) = resolve_gateway(&req).unwrap();
        assert_eq!(host, "::1");
        assert_eq!(port, 6112);
        assert_eq!(format_endpoint(&host, port), "[::1]:6112");

        req.realm.as_mut().unwrap().host = "[::1]:7112".to_owned();
        let (host, port) = resolve_gateway(&req).unwrap();
        assert_eq!(host, "::1");
        assert_eq!(port, 7112);
        assert_eq!(format_endpoint(&host, port), "[::1]:7112");

        req.realm.as_mut().unwrap().host = "::1".to_owned();
        req.realm.as_mut().unwrap().port = None;
        let (host, port) = resolve_gateway(&req).unwrap();
        assert_eq!(host, "::1");
        assert_eq!(port, DEFAULT_BNCS_PORT);
        assert_eq!(format_endpoint(&host, port), format!("[::1]:{DEFAULT_BNCS_PORT}"));

        req.realm.as_mut().unwrap().host = "realm.example.invalid:7112".to_owned();
        req.realm.as_mut().unwrap().port = Some(6112);
        let (host, port) = resolve_gateway(&req).unwrap();
        assert_eq!(host, "realm.example.invalid");
        assert_eq!(port, 7112);
        assert_eq!(format_endpoint(&host, port), "realm.example.invalid:7112");

        req.realm.as_mut().unwrap().host = "realm.example.invalid".to_owned();
        req.realm.as_mut().unwrap().port = Some(0);
        assert!(matches!(resolve_gateway(&req), Err(Error::Enrollment(_))));

        req.realm.as_mut().unwrap().host = "[::1]:0".to_owned();
        req.realm.as_mut().unwrap().port = Some(6112);
        assert!(matches!(resolve_gateway(&req), Err(Error::Enrollment(_))));
    }

    #[test]
    fn cancelled_enrollment_aborts_before_dial_and_before_writing_bundle() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;

        let tmp = tempfile::tempdir().unwrap();
        let mut pre = sample_request();
        pre.node_dir = tmp.path().join("pre-cancel");
        pre.cancel = Some(Arc::new(AtomicBool::new(true)));
        let err = enroll_community_node(&pre, None).unwrap_err();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m == "Enrollment cancelled"),
            "{err}"
        );
        assert!(!community_bundle_path(&pre.node_dir).exists());

        let node_fp = [0xaa; 32];
        let hub_fp = [0xbb; 32];
        let manifest_sha = [0x77; 32];
        let bundle = LinkBundle {
            version: LINK_PROTOCOL_VERSION,
            node_id: "node-cancel".to_owned(),
            gsid: 21,
            hub_addrs: vec!["203.0.113.10:6114".parse().unwrap()],
            hub_cert_sha256: hub_fp,
            node_cert_sha256: node_fp,
            lease_ttl_ms: 30_000,
            fence_margin_ms: 5_000,
            heartbeat_ms: 2_000,
        };
        let reply = bs::EnrollCommunityNode::Ok {
            node_id: "node-cancel".to_owned(),
            gsid: 21,
            expires_at_unix: 1_900_000_000,
            hub_endpoint: "203.0.113.10:6114".to_owned(),
            hub_fp,
            ticket_verify_key: [0x55; 32],
            bundle: bundle.encode_text().unwrap(),
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let gw = spawn_mock_quic_gateway_with_cancel(reply, Some(Arc::clone(&cancel)));
        let mut req = sample_request();
        req.realm = None;
        req.realm_host = Some(gw.addr.to_string());
        req.node_dir = tmp.path().join("mid-cancel");
        req.realm_ca_pem_override = Some(gw.ca_pem);
        req.cancel = Some(cancel);

        let (host, port) = resolve_gateway(&req).unwrap();
        let trust = build_server_trust(&req, &host).unwrap();
        let prover = EchoProver {
            token: b"test-token".to_vec(),
            machine_hash: [0x33; 20],
        };
        let err = enroll_over_quic(
            &req,
            "player-one",
            "s3cr3t-pass",
            node_fp,
            manifest_sha,
            &format_endpoint(&host, port),
            trust,
            &prover,
        )
        .unwrap_err();
        gw.handle.join().unwrap();
        assert!(
            matches!(err, Error::Enrollment(ref m) if m == "Enrollment cancelled"),
            "{err}"
        );
        assert!(!community_bundle_path(&req.node_dir).exists());
        assert!(!crate::enrollment::community_meta_path(&req.node_dir).exists());
    }
}
