//! Blocking transport for `https://`, `http://`, `file://` and plain-folder sites; filled by the updater lane.

use std::path::Path;

use crate::error::{Error, Result};
use crate::events::Cancel;

pub struct Http {
    user_agent: String,
}

impl Http {
    pub fn new(user_agent: &str) -> Result<Http> {
        Ok(Http { user_agent: user_agent.to_string() })
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// Small document (channel file, manifest) with a size limit.
    pub fn get_bytes(&self, _url: &str, _max_bytes: u64, _cancel: &Cancel) -> Result<Vec<u8>> {
        Err(Error::Unimplemented("http::Http::get_bytes"))
    }

    /// Download into `part` (resumable with a `Range` request); returns the final size.
    pub fn get_to_file(&self, _url: &str, _part: &Path, _cancel: &Cancel) -> Result<u64> {
        Err(Error::Unimplemented("http::Http::get_to_file"))
    }
}

/// Turn a site setting (URL or plain folder) into a root URL with a trailing `/`.
pub fn site_root(_site: &str) -> Result<String> {
    Err(Error::Unimplemented("http::site_root"))
}

/// Join a site-relative path onto a root from `site_root`.
pub fn join_url(root: &str, rel: &str) -> String {
    format!("{root}{}", rel.trim_start_matches('/'))
}
