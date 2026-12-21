use std::path::PathBuf;

use crate::bundle::LinkBundle;
use crate::config::NodeConfig;
use crate::error::{Error, Result};
use crate::identity::NodeIdentity;

#[derive(Debug, Clone)]
pub struct EnrollmentRequest {
    pub identity: NodeIdentity,
    pub config: NodeConfig,
    pub realm_host: Option<String>,
    pub mods_dir: Option<PathBuf>,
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
        })
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CommunityEnrollmentStubProvider;

impl EnrollmentProvider for CommunityEnrollmentStubProvider {
    fn name(&self) -> &'static str {
        "community-enrollment-stub"
    }

    fn enroll(&self, _req: &EnrollmentRequest) -> Result<EnrollmentResult> {
        Err(Error::Enrollment(
            "online 0xE6 EnrollCommunityNode RPC enrollment is ready to plug in during Wave 2C; supply a --link-bundle file in the meantime"
                .to_owned(),
        ))
    }
}
