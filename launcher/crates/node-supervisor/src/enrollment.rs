use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use launcher_core::brand::BrandRealm;
use launcher_core::confine;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::bundle::LinkBundle;
use crate::config::NodeConfig;
use crate::cookie_proof::IdentityProver;
use crate::error::{Error, Result};
use crate::identity::NodeIdentity;

pub const COMMUNITY_BUNDLE_FILENAME: &str = "community.bundle";
pub const COMMUNITY_META_FILENAME: &str = "community.meta.json";
pub const DEFAULT_RENEWAL_MARGIN_SECS: u64 = 4 * 3600;

pub fn community_bundle_path(node_dir: &Path) -> PathBuf {
    node_dir.join(COMMUNITY_BUNDLE_FILENAME)
}

pub fn community_meta_path(node_dir: &Path) -> PathBuf {
    node_dir.join(COMMUNITY_META_FILENAME)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnrollmentMode {
    #[default]
    CommunityAutoEnroll,
    BundleFile,
}

#[derive(Clone)]
pub struct EnrollmentCredentials {
    pub account: String,
    pub password: Zeroizing<String>,
}

impl EnrollmentCredentials {
    pub fn new(account: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            account: account.into(),
            password: Zeroizing::new(password.into()),
        }
    }
}

impl fmt::Debug for EnrollmentCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnrollmentCredentials")
            .field("account", &self.account)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct CookieProofInputs {
    pub cookie_path: Option<PathBuf>,
    pub machine_guid: Option<String>,
    pub volume_serial: Option<String>,
    pub wine_prefix: Option<PathBuf>,
    pub d2r_dir: Option<PathBuf>,
}

impl fmt::Debug for CookieProofInputs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CookieProofInputs")
            .field("cookie_path", &self.cookie_path)
            .field("machine_guid", &self.machine_guid.as_ref().map(|_| "<redacted>"))
            .field("volume_serial", &self.volume_serial.as_ref().map(|_| "<redacted>"))
            .field("wine_prefix", &self.wine_prefix)
            .field("d2r_dir", &self.d2r_dir)
            .finish()
    }
}

/// The `expires_at_unix` a realm sends for a node that never expires. Older realms send a real time.
pub const NEVER_EXPIRES_UNIX: u64 = u64::MAX;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommunityEnrollmentMeta {
    pub node_id: String,
    pub gsid: u16,
    /// As the realm sent it: [`NEVER_EXPIRES_UNIX`] for a node without expiry.
    pub expires_at_unix: u64,
    pub node_fp: String,
    pub hub_endpoint: String,
    pub account: Option<String>,
}

pub fn load_community_meta(node_dir: &Path) -> Option<CommunityEnrollmentMeta> {
    let text = std::fs::read_to_string(community_meta_path(node_dir)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save_community_meta(node_dir: &Path, meta: &CommunityEnrollmentMeta) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(meta)
        .map_err(|e| Error::Enrollment(format!("failed to serialize community metadata: {e}")))?;
    bytes.push(b'\n');
    confine::write_atomic(node_dir, COMMUNITY_META_FILENAME, &bytes)?;
    Ok(())
}

#[derive(Clone)]
pub struct EnrollmentRequest {
    pub identity: NodeIdentity,
    pub config: NodeConfig,
    pub realm_host: Option<String>,
    pub mods_dir: Option<PathBuf>,
    pub realm: Option<BrandRealm>,
    pub install_dir: Option<PathBuf>,
    pub node_dir: PathBuf,
    pub credentials: Option<EnrollmentCredentials>,
    pub cookie_inputs: CookieProofInputs,
    pub realm_ca_pem_override: Option<Vec<u8>>,
    pub spki_pins_override: Vec<[u8; 32]>,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl EnrollmentRequest {
    pub fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::SeqCst))
    }
}

impl fmt::Debug for EnrollmentRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnrollmentRequest")
            .field("identity", &self.identity)
            .field("config", &self.config)
            .field("realm_host", &self.realm_host)
            .field("mods_dir", &self.mods_dir)
            .field("realm", &self.realm)
            .field("install_dir", &self.install_dir)
            .field("node_dir", &self.node_dir)
            .field("credentials", &self.credentials)
            .field("cookie_inputs", &self.cookie_inputs)
            .field(
                "realm_ca_pem_override",
                &self.realm_ca_pem_override.as_ref().map(|b| format!("<{} bytes>", b.len())),
            )
            .field("spki_pins_override_len", &self.spki_pins_override.len())
            .field("cancel", &self.cancel.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnrollmentSource {
    BundleFile(PathBuf),
    CommunityEnrollment,
}

impl EnrollmentSource {
    pub fn label(&self) -> String {
        match self {
            Self::BundleFile(path) => format!("Bundle file ({})", path.display()),
            Self::CommunityEnrollment => "Community enrollment".to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct EnrollmentResult {
    pub bundle: LinkBundle,
    pub bundle_path: PathBuf,
    pub source: EnrollmentSource,
    /// `None`: no expiry, so nothing to renew.
    pub expires_at_unix: Option<u64>,
    pub enrolled_account: Option<String>,
}

pub trait EnrollmentProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn enroll(&self, req: &EnrollmentRequest) -> Result<EnrollmentResult>;
}

#[derive(Debug, Clone)]
pub struct BundleFileEnrollmentProvider {
    pub bundle_path: PathBuf,
}

impl BundleFileEnrollmentProvider {
    pub fn new(bundle_path: impl Into<PathBuf>) -> Self {
        Self {
            bundle_path: bundle_path.into(),
        }
    }
}

impl EnrollmentProvider for BundleFileEnrollmentProvider {
    fn name(&self) -> &'static str {
        "bundle-file"
    }

    fn enroll(&self, req: &EnrollmentRequest) -> Result<EnrollmentResult> {
        let bundle = LinkBundle::load_file(&self.bundle_path)?;
        let bundle_fp = bundle.node_cert_fingerprint_hex();
        if bundle_fp != req.identity.fingerprint {
            return Err(Error::Enrollment(format!(
                "link bundle {} targets node fingerprint {bundle_fp}, but local node identity is {}",
                self.bundle_path.display(),
                req.identity.fingerprint
            )));
        }
        Ok(EnrollmentResult {
            bundle,
            bundle_path: self.bundle_path.clone(),
            source: EnrollmentSource::BundleFile(self.bundle_path.clone()),
            expires_at_unix: None,
            enrolled_account: None,
        })
    }
}

#[derive(Clone, Default)]
pub struct QuicCommunityEnrollmentProvider {
    prover: Option<Arc<dyn IdentityProver>>,
}

impl fmt::Debug for QuicCommunityEnrollmentProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuicCommunityEnrollmentProvider")
            .field("has_custom_prover", &self.prover.is_some())
            .finish()
    }
}

impl QuicCommunityEnrollmentProvider {
    pub fn new() -> Self {
        Self { prover: None }
    }

    pub fn with_prover(prover: Arc<dyn IdentityProver>) -> Self {
        Self {
            prover: Some(prover),
        }
    }
}

impl EnrollmentProvider for QuicCommunityEnrollmentProvider {
    fn name(&self) -> &'static str {
        "quic-community-enrollment"
    }

    fn enroll(&self, req: &EnrollmentRequest) -> Result<EnrollmentResult> {
        crate::quic_enroll::enroll_community_node(req, self.prover.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_and_cookie_inputs_redact_secrets_in_debug() {
        let creds = EnrollmentCredentials::new("player-one", "super-secret-password");
        let creds_dbg = format!("{creds:?}");
        assert!(creds_dbg.contains("player-one"), "{creds_dbg}");
        assert!(creds_dbg.contains("<redacted>"), "{creds_dbg}");
        assert!(!creds_dbg.contains("super-secret-password"), "{creds_dbg}");

        let inputs = CookieProofInputs {
            cookie_path: Some(PathBuf::from("/opt/cookie.bin")),
            machine_guid: Some("00112233-4455-6677-8899-aabbccddeeff".into()),
            volume_serial: Some("DEADBEEF".into()),
            wine_prefix: Some(PathBuf::from("/opt/prefix")),
            d2r_dir: Some(PathBuf::from("/games/d2r")),
        };
        let inputs_dbg = format!("{inputs:?}");
        assert!(inputs_dbg.contains("/opt/cookie.bin"), "{inputs_dbg}");
        assert!(inputs_dbg.contains("<redacted>"), "{inputs_dbg}");
        assert!(!inputs_dbg.contains("00112233-4455-6677-8899-aabbccddeeff"), "{inputs_dbg}");
        assert!(!inputs_dbg.contains("DEADBEEF"), "{inputs_dbg}");
    }

    #[test]
    fn community_meta_round_trip_and_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let node_dir = tmp.path().join("node");
        assert_eq!(community_bundle_path(&node_dir), node_dir.join(COMMUNITY_BUNDLE_FILENAME));
        assert_eq!(community_meta_path(&node_dir), node_dir.join(COMMUNITY_META_FILENAME));
        assert_eq!(load_community_meta(&node_dir), None);

        let meta = CommunityEnrollmentMeta {
            node_id: "node-alpha".into(),
            gsid: 42,
            expires_at_unix: 1_800_000_000,
            node_fp: "ab".repeat(32),
            hub_endpoint: "203.0.113.10:6114".into(),
            account: Some("player-one".into()),
        };
        save_community_meta(&node_dir, &meta).unwrap();
        assert_eq!(load_community_meta(&node_dir), Some(meta));
    }

    #[test]
    fn enrollment_request_cancel_flag_and_debug_format() {
        let mut req = EnrollmentRequest {
            identity: NodeIdentity {
                base_path: PathBuf::from("/tmp/node"),
                cert_path: PathBuf::from("/tmp/node.crt"),
                key_path: PathBuf::from("/tmp/node.key"),
                fingerprint: "aa".repeat(32),
            },
            config: NodeConfig::default(),
            realm_host: None,
            mods_dir: None,
            realm: None,
            install_dir: None,
            node_dir: PathBuf::from("/tmp/node"),
            credentials: Some(EnrollmentCredentials::new("host", "top-secret-pw")),
            cookie_inputs: CookieProofInputs::default(),
            realm_ca_pem_override: None,
            spki_pins_override: Vec::new(),
            cancel: None,
        };
        assert!(!req.is_cancelled());
        let dbg_none = format!("{req:?}");
        assert!(dbg_none.contains("cancel: false"), "{dbg_none}");
        assert!(!dbg_none.contains("top-secret-pw"), "{dbg_none}");

        let flag = Arc::new(AtomicBool::new(false));
        req.cancel = Some(Arc::clone(&flag));
        assert!(!req.is_cancelled());
        let dbg_some = format!("{req:?}");
        assert!(dbg_some.contains("cancel: true"), "{dbg_some}");

        flag.store(true, Ordering::SeqCst);
        assert!(req.is_cancelled());
    }
}
