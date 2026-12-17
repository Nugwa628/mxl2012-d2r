//! Portable D2R detection helpers shared by both platforms (spec 8); filled by the detect lane.

use std::path::Path;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::types::{D2rBuildInfo, SignInInfo};

/// Accepts a folder holding `D2R.exe` and `Data/`; returns its `.build.info` data when readable.
pub fn validate_d2r_dir(_dir: &Path) -> Result<Option<D2rBuildInfo>> {
    Err(Error::Unimplemented("detect::validate_d2r_dir"))
}

/// Parse the pipe-separated `.build.info` text.
pub fn parse_build_info(_text: &str) -> Option<D2rBuildInfo> {
    None
}

/// True when `dir` is, or lies inside, one of `brand.protectedPaths`.
pub fn is_protected(_dir: &Path, _brand: &Brand) -> bool {
    false
}

/// Verdict for an `ACCOUNT_TS` value (seconds) at time `now` (seconds): 30 days valid, 1 day clock slack.
pub fn sign_in_from_account_ts(account_ts: Option<i64>, _now: i64) -> SignInInfo {
    SignInInfo {
        verdict: crate::types::SignInVerdict::Unknown,
        account_ts,
        age_days: None,
        message: String::new(),
    }
}
