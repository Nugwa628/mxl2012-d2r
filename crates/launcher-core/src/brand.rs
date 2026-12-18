//! Product identity (`brand.json`): every name, URL and folder comes from here, never from code.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

pub const BRAND_SCHEMA_VERSION: u32 = 1;
pub const BRAND_FILE_ENV: &str = "LAUNCHER_BRAND_FILE";
const EMBEDDED_BRAND: &str = include_str!(concat!(env!("OUT_DIR"), "/embedded_brand.json"));

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Brand {
    pub schema_version: u32,
    pub product_id: String,
    pub display_name: String,
    pub launcher_name: String,
    pub exe_base_name: String,
    pub user_agent: String,
    pub site: String,
    #[serde(default)]
    pub backup_sites: Vec<String>,
    #[serde(default)]
    pub site_moves: Vec<SiteMove>,
    pub default_channel: String,
    pub channels: Vec<String>,
    pub data_folder: String,
    pub install_folder: String,
    pub archive_base: String,
    #[serde(default)]
    pub required_mods: Vec<String>,
    /// Extra player data paths relative to the install folder (additive to the built-in set).
    #[serde(default)]
    pub player_data: Vec<String>,
    #[serde(default)]
    pub allowed_dlls: Vec<AllowedDll>,
    #[serde(default)]
    pub protected_paths: Vec<String>,
    #[serde(default)]
    pub links: BrandLinks,
    #[serde(default, rename = "footerCredit")]
    pub footer_credit: String,
    #[serde(default)]
    pub assets: BrandAssets,
}

/// A retired site host, stored as the sha256 of its name, and its replacement host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SiteMove {
    pub host_sha256: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AllowedDll {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrandLinks {
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub issues: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrandAssets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_png: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_png: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_ico: Option<String>,
}

impl Brand {
    /// The brand compiled in by `build.rs` (`LAUNCHER_BRAND`, default `brand.example.json`).
    pub fn embedded() -> Result<Brand> {
        Self::from_str(EMBEDDED_BRAND)
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Result<Brand> {
        let brand: Brand = serde_json::from_str(text).map_err(|e| Error::Brand(e.to_string()))?;
        brand.validate()?;
        Ok(brand)
    }

    pub fn from_file(path: &Path) -> Result<Brand> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::Brand(format!("cannot read {}: {e}", path.display())))?;
        Self::from_str(&text).map_err(|e| match e {
            Error::Brand(m) => Error::Brand(format!("{}: {m}", path.display())),
            other => other,
        })
    }

    /// Precedence: `--brand FILE`, then `LAUNCHER_BRAND_FILE`, then `<exe dir>/brand.json`, then the embedded brand.
    pub fn load(cli_path: Option<&Path>, exe_dir: Option<&Path>) -> Result<Brand> {
        let env_path = std::env::var_os(BRAND_FILE_ENV).filter(|v| !v.is_empty());
        Self::load_with(cli_path, env_path.as_deref().map(Path::new), exe_dir)
    }

    /// `load` with the environment value passed in, so precedence is testable without touching the process environment.
    pub fn load_with(cli_path: Option<&Path>, env_path: Option<&Path>, exe_dir: Option<&Path>) -> Result<Brand> {
        if let Some(path) = cli_path {
            return Self::from_file(path);
        }
        if let Some(path) = env_path {
            return Self::from_file(path);
        }
        if let Some(dir) = exe_dir {
            let beside = dir.join("brand.json");
            if beside.is_file() {
                return Self::from_file(&beside);
            }
        }
        Self::embedded()
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |m: String| Err(Error::Brand(m));
        if self.schema_version != BRAND_SCHEMA_VERSION {
            return bad(format!("schemaVersion must be {BRAND_SCHEMA_VERSION}, found {}", self.schema_version));
        }
        if !is_product_id(&self.product_id) {
            return bad(format!("productId '{}' must match [a-z0-9-]{{3,64}}", self.product_id));
        }
        for (name, value) in [
            ("displayName", &self.display_name),
            ("launcherName", &self.launcher_name),
            ("userAgent", &self.user_agent),
        ] {
            if value.trim().is_empty() || value.chars().any(char::is_control) {
                return bad(format!("{name} must be non-empty text without control characters"));
            }
        }
        for (name, value) in [
            ("exeBaseName", &self.exe_base_name),
            ("dataFolder", &self.data_folder),
            ("installFolder", &self.install_folder),
            ("archiveBase", &self.archive_base),
        ] {
            if !is_safe_segment(value) {
                return bad(format!("{name} '{value}' must be a single safe path segment"));
            }
        }
        if self.data_folder.eq_ignore_ascii_case(&self.install_folder) {
            return bad("dataFolder and installFolder must differ".to_string());
        }
        check_site("site", &self.site)?;
        for site in &self.backup_sites {
            check_site("backupSites entry", site)?;
        }
        for mv in &self.site_moves {
            if !is_sha256_hex(&mv.host_sha256) {
                return bad("siteMoves hostSha256 must be 64 lower-case hex characters".to_string());
            }
            if mv.to.trim().is_empty() || mv.to.contains(['/', '\\']) {
                return bad(format!("siteMoves target '{}' must be a bare host name", mv.to));
            }
        }
        if self.channels.is_empty() || !self.channels.iter().all(|c| is_safe_segment(c)) {
            return bad("channels must be a non-empty list of safe names".to_string());
        }
        if !self.channels.contains(&self.default_channel) {
            return bad(format!("defaultChannel '{}' is not in channels", self.default_channel));
        }
        for id in &self.required_mods {
            if !is_safe_segment(id) {
                return bad(format!("requiredMods entry '{id}' must be a single safe path segment"));
            }
        }
        for path in &self.player_data {
            if !is_client_path(path) {
                return bad(format!("playerData entry '{path}' must be a safe path under client/"));
            }
        }
        for dll in &self.allowed_dlls {
            if !is_client_path(&dll.path) {
                return bad(format!("allowedDlls path '{}' must be a safe path under client/", dll.path));
            }
            if !is_sha256_hex(&dll.sha256) {
                return bad(format!("allowedDlls sha256 for '{}' must be 64 lower-case hex characters", dll.path));
            }
        }
        if self.protected_paths.iter().any(|p| p.trim().is_empty()) {
            return bad("protectedPaths entries must not be empty".to_string());
        }
        if self.footer_credit.chars().any(char::is_control) {
            return bad("footerCredit must not contain control characters".to_string());
        }
        for (name, path) in [
            ("assets.backgroundPng", &self.assets.background_png),
            ("assets.panelPng", &self.assets.panel_png),
            ("assets.titleFont", &self.assets.title_font),
            ("assets.bodyFont", &self.assets.body_font),
            ("assets.iconIco", &self.assets.icon_ico),
        ] {
            if let Some(p) = path {
                if !is_safe_rel_path(p) {
                    return bad(format!("{name} '{p}' must be a safe relative path"));
                }
            }
        }
        Ok(())
    }
}

fn check_site(what: &str, site: &str) -> Result<()> {
    let ok = ["http://", "https://", "file://"].iter().any(|p| site.starts_with(p))
        && !site.chars().any(|c| c.is_control() || c.is_whitespace());
    if ok {
        Ok(())
    } else {
        Err(Error::Brand(format!("{what} '{site}' must be an http://, https:// or file:// URL")))
    }
}

pub fn is_product_id(s: &str) -> bool {
    (3..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

const DEVICE_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1",
    "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// One portable path segment: not empty, not `.`/`..`, no separators, `<>:"|?*`, control characters, trailing dot or space, DOS device names.
pub fn is_safe_segment(s: &str) -> bool {
    if s.is_empty() || s == "." || s == ".." || s.ends_with('.') || s.ends_with(' ') {
        return false;
    }
    if s.chars().any(|c| c.is_control() || "/\\<>:\"|?*".contains(c)) {
        return false;
    }
    let stem = s.split('.').next().unwrap_or(s).to_ascii_lowercase();
    !DEVICE_NAMES.contains(&stem.as_str())
}

/// `client/<safe segments>`, `/` separated.
fn is_client_path(s: &str) -> bool {
    let mut parts = s.split('/');
    parts.next() == Some("client") && {
        let rest: Vec<&str> = parts.collect();
        !rest.is_empty() && rest.iter().all(|p| is_safe_segment(p))
    }
}

fn is_safe_rel_path(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('/') && !s.contains('\\') && s.split('/').all(is_safe_segment)
}
